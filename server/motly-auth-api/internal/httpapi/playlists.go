package httpapi

import (
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strings"

	"github.com/motly-suana/motly-auth-api/internal/soundcloud"
	"github.com/motly-suana/motly-auth-api/internal/store"
)

var playlistURN = regexp.MustCompile(`^soundcloud:playlists:\d{1,20}$`)

const maxPlaylistBody = 1 << 20

func validPlaylistPayload(body []byte, requireTitle bool) error {
	var root map[string]json.RawMessage
	if err := json.Unmarshal(body, &root); err != nil {
		return errors.New("request body must be valid JSON")
	}
	raw, ok := root["playlist"]
	if !ok {
		return errors.New("request body must contain a playlist object")
	}
	var playlist map[string]json.RawMessage
	if err := json.Unmarshal(raw, &playlist); err != nil || playlist == nil {
		return errors.New("playlist must be a JSON object")
	}
	titleRaw, hasTitle := playlist["title"]
	if requireTitle && !hasTitle {
		return errors.New("playlist.title is required")
	}
	if hasTitle {
		var title string
		if err := json.Unmarshal(titleRaw, &title); err != nil || strings.TrimSpace(title) == "" {
			return errors.New("playlist.title must be a non-empty string")
		}
	}
	if _, hasTracks := playlist["tracks"]; !hasTitle && !hasTracks {
		return errors.New("playlist must include title or tracks")
	}
	return nil
}

func (a *App) readPlaylistBody(w http.ResponseWriter, r *http.Request, requireTitle bool) ([]byte, bool) {
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxPlaylistBody))
	if err != nil {
		writeError(w, http.StatusRequestEntityTooLarge, "body_too_large", "playlist request body is too large")
		return nil, false
	}
	if err := validPlaylistPayload(body, requireTitle); err != nil {
		writeError(w, http.StatusBadRequest, "bad_request", err.Error())
		return nil, false
	}
	return body, true
}

func (a *App) writePlaylistResult(w http.ResponseWriter, status int, body []byte) {
	if len(body) == 0 {
		w.WriteHeader(status)
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_, _ = w.Write(body)
}

// createPlaylist handles POST /playlists using the authenticated user's SoundCloud session.
func (a *App) createPlaylist(w http.ResponseWriter, r *http.Request, s *store.Session) {
	body, ok := a.readPlaylistBody(w, r, true)
	if !ok {
		return
	}
	status, result, err := a.call(r, s, soundcloud.Request{
		Method: http.MethodPost, URL: a.SC.URL("/playlists", nil),
		Body: body, ContentType: "application/json",
	})
	if err != nil {
		a.fail(w, err)
		return
	}
	a.writePlaylistResult(w, status, result)
}

// getPlaylist handles GET /playlists/{urn}.
func (a *App) getPlaylist(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !playlistURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:playlists:<id>")
		return
	}
	a.proxyJSONGet(w, r, s, a.SC.URL("/playlists/"+urn, r.URL.Query()))
}

// getPlaylistTracks handles GET /playlists/{urn}/tracks.
func (a *App) getPlaylistTracks(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !playlistURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:playlists:<id>")
		return
	}
	q := r.URL.Query()
	if q.Get("limit") == "" {
		q.Set("limit", "500")
	}
	if q.Get("linked_partitioning") == "" {
		q.Set("linked_partitioning", "true")
	}
	a.proxyJSONGet(w, r, s, a.SC.URL("/playlists/"+urn+"/tracks", q))
}

// updatePlaylist handles PUT /playlists/{urn} for rename and ordered track replacement.
func (a *App) updatePlaylist(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !playlistURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:playlists:<id>")
		return
	}
	body, ok := a.readPlaylistBody(w, r, false)
	if !ok {
		return
	}
	status, result, err := a.call(r, s, soundcloud.Request{
		Method: http.MethodPut, URL: a.SC.URL("/playlists/"+urn, nil),
		Body: body, ContentType: "application/json",
	})
	if err != nil {
		a.fail(w, err)
		return
	}
	a.writePlaylistResult(w, status, result)
}

// deletePlaylist handles DELETE /playlists/{urn}.
func (a *App) deletePlaylist(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !playlistURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:playlists:<id>")
		return
	}
	status, result, err := a.call(r, s, soundcloud.Request{
		Method: http.MethodDelete, URL: a.SC.URL("/playlists/"+urn, url.Values{}),
	})
	if err != nil {
		a.fail(w, err)
		return
	}
	a.writePlaylistResult(w, status, result)
}
