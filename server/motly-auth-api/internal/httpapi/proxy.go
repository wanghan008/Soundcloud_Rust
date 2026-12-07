package httpapi

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"strings"

	"github.com/motly-suana/motly-auth-api/internal/soundcloud"
	"github.com/motly-suana/motly-auth-api/internal/store"
)

const maxPageWalk = 200

var (
	trackURN = regexp.MustCompile(`^soundcloud:tracks:\d{1,20}$`)
	userURN  = regexp.MustCompile(`^soundcloud:users:\d{1,20}$`)
	trackID  = regexp.MustCompile(`^\d{1,20}$`)
)

// upstreamError carries a non-2xx SoundCloud status through helpers.
type upstreamError struct {
	Status     int
	RetryAfter string
}

func (e *upstreamError) Error() string { return fmt.Sprintf("upstream returned HTTP %d", e.Status) }

// fail maps an upstream/client error to a JSON error response.
func (a *App) fail(w http.ResponseWriter, err error) {
	var ue *upstreamError
	switch {
	case errors.Is(err, soundcloud.ErrSessionRevoked):
		writeError(w, http.StatusUnauthorized, "session_revoked", "SoundCloud revoked this session; sign in again")
	case errors.Is(err, errNoStream):
		writeError(w, http.StatusNotFound, "no_full_stream", "no full-length stream is available for this track")
	case errors.As(err, &ue):
		status := http.StatusBadGateway
		switch ue.Status {
		case http.StatusUnauthorized, http.StatusForbidden, http.StatusNotFound, http.StatusTooManyRequests:
			status = ue.Status
		}
		if ue.RetryAfter != "" {
			w.Header().Set("Retry-After", ue.RetryAfter)
		}
		writeError(w, status, "upstream_error", fmt.Sprintf("SoundCloud returned HTTP %d", ue.Status))
	default:
		a.Log.Warn("upstream request failed", "err", err)
		writeError(w, http.StatusBadGateway, "upstream_unreachable", "could not reach SoundCloud")
	}
}

// call performs an authorised request and returns the body of a 2xx response.
func (a *App) call(r *http.Request, s *store.Session, req soundcloud.Request) (int, []byte, error) {
	resp, err := a.SC.Do(r.Context(), s, req)
	if err != nil {
		return 0, nil, err
	}
	defer resp.Body.Close()
	body, err := soundcloud.ReadBody(resp)
	if err != nil {
		return 0, nil, err
	}
	if resp.StatusCode < 200 || resp.StatusCode > 299 {
		return resp.StatusCode, nil, &upstreamError{Status: resp.StatusCode, RetryAfter: resp.Header.Get("Retry-After")}
	}
	return resp.StatusCode, body, nil
}

func (a *App) proxyJSONGet(w http.ResponseWriter, r *http.Request, s *store.Session, targetURL string) {
	_, body, err := a.call(r, s, soundcloud.Request{Method: http.MethodGet, URL: targetURL})
	if err != nil {
		a.fail(w, err)
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	_, _ = w.Write(body)
}

// me proxies GET /me unchanged (includes the plan/subscription fields the app inspects).
func (a *App) me(w http.ResponseWriter, r *http.Request, s *store.Session) {
	a.proxyJSONGet(w, r, s, a.SC.URL("/me", nil))
}

// fetchOne loads a single upstream page and normalises both response shapes
// (bare array or {"collection","next_href"}).
func (a *App) fetchOne(r *http.Request, s *store.Session, pageURL string) ([]json.RawMessage, string, error) {
	_, body, err := a.call(r, s, soundcloud.Request{Method: http.MethodGet, URL: pageURL})
	if err != nil {
		return nil, "", err
	}
	trimmed := strings.TrimSpace(string(body))
	if strings.HasPrefix(trimmed, "[") {
		var arr []json.RawMessage
		if err := json.Unmarshal(body, &arr); err != nil {
			return nil, "", errors.New("invalid upstream payload")
		}
		return arr, "", nil
	}
	var obj struct {
		Collection []json.RawMessage `json:"collection"`
		NextHref   string            `json:"next_href"`
	}
	if err := json.Unmarshal(body, &obj); err != nil {
		return nil, "", errors.New("invalid upstream payload")
	}
	if obj.Collection == nil {
		obj.Collection = []json.RawMessage{}
	}
	return obj.Collection, obj.NextHref, nil
}

// paged serves "?limit=&page=" lists by translating the app's page numbers into SoundCloud's
// cursor pagination (next_href), caching cursors per session.
func (a *App) paged(kind, path string) func(http.ResponseWriter, *http.Request, *store.Session) {
	return func(w http.ResponseWriter, r *http.Request, s *store.Session) {
		limit := clampInt(r.URL.Query().Get("limit"), 50, 1, 200)
		page := clampInt(r.URL.Query().Get("page"), 0, 0, maxPageWalk)

		items, hasMore, err := a.fetchPage(r, s, kind, path, limit, page)
		if err != nil {
			a.fail(w, err)
			return
		}
		writeJSON(w, http.StatusOK, map[string]any{"collection": items, "page": page, "has_more": hasMore})
	}
}

func (a *App) fetchPage(r *http.Request, s *store.Session, kind, path string, limit, page int) ([]json.RawMessage, bool, error) {
	cursorKey := func(p int) string { return fmt.Sprintf("%s|%d|%d", kind, limit, p) }
	first := a.SC.URL(path, url.Values{
		"limit":               {strconv.Itoa(limit)},
		"linked_partitioning": {"true"},
		"access":              {"playable,preview,blocked"},
	})

	start, cur := 0, first
	for p := page; p >= 1; p-- {
		if href, ok := s.Cursor(cursorKey(p)); ok {
			start, cur = p, href
			break
		}
	}
	for p := start; ; p++ {
		items, next, err := a.fetchOne(r, s, cur)
		if err != nil {
			return nil, false, err
		}
		if next != "" {
			s.SetCursor(cursorKey(p+1), next)
		}
		if p == page {
			return items, next != "", nil
		}
		if next == "" {
			return []json.RawMessage{}, false, nil // requested page is beyond the end
		}
		cur = next
	}
}

// track returns authenticated metadata (full_duration, monetization_model, access) for one track.
//
//	GET /tracks/{urn}
func (a *App) track(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !trackURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:tracks:<id>")
		return
	}
	a.proxyJSONGet(w, r, s, a.SC.URL("/tracks/"+urn, url.Values{"access": {"playable,preview,blocked"}}))
}

// tracksBatch resolves up to 50 track IDs with user OAuth so clients can hydrate Go+ duration
// and entitlement metadata via the gateway instead of falling back to anonymous API calls.
//
//	GET /tracks?ids=123,456
func (a *App) tracksBatch(w http.ResponseWriter, r *http.Request, s *store.Session) {
	raw := strings.TrimSpace(r.URL.Query().Get("ids"))
	if raw == "" {
		writeError(w, http.StatusBadRequest, "bad_request", "ids query parameter is required")
		return
	}
	parts := strings.Split(raw, ",")
	if len(parts) > 50 {
		writeError(w, http.StatusBadRequest, "bad_request", "at most 50 track ids per request")
		return
	}
	clean := make([]string, 0, len(parts))
	for _, p := range parts {
		id := strings.TrimSpace(p)
		if !trackID.MatchString(id) {
			writeError(w, http.StatusBadRequest, "bad_request", "ids must be comma-separated numeric track IDs")
			return
		}
		clean = append(clean, id)
	}
	a.proxyJSONGet(w, r, s, a.SC.URL("/tracks", url.Values{
		"ids":    {strings.Join(clean, ",")},
		"access": {"playable,preview,blocked"},
	}))
}

// likeTrack handles POST/DELETE /likes/tracks/{urn}.
func (a *App) likeTrack(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !trackURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:tracks:<id>")
		return
	}
	if _, _, err := a.call(r, s, soundcloud.Request{Method: r.Method, URL: a.SC.URL("/likes/tracks/"+urn, nil)}); err != nil {
		a.fail(w, err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

// follow handles PUT/DELETE /me/followings/{urn}.
func (a *App) follow(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !userURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:users:<id>")
		return
	}
	if _, _, err := a.call(r, s, soundcloud.Request{Method: r.Method, URL: a.SC.URL("/me/followings/"+urn, nil)}); err != nil {
		a.fail(w, err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

// isFollowing answers GET /users/{me}/followings/{urn} with a bare JSON boolean.
// SoundCloud returns the user when followed and 404 otherwise.
func (a *App) isFollowing(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !userURN.MatchString(urn) || !userURN.MatchString(r.PathValue("me")) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:users:<id>")
		return
	}
	_, _, err := a.call(r, s, soundcloud.Request{Method: http.MethodGet, URL: a.SC.URL("/me/followings/"+urn, nil)})
	var ue *upstreamError
	switch {
	case err == nil:
		writeJSON(w, http.StatusOK, true)
	case errors.As(err, &ue) && ue.Status == http.StatusNotFound:
		writeJSON(w, http.StatusOK, false)
	default:
		a.fail(w, err)
	}
}

func clampInt(raw string, def, lo, hi int) int {
	n, err := strconv.Atoi(raw)
	if err != nil {
		return def
	}
	return min(max(n, lo), hi)
}
