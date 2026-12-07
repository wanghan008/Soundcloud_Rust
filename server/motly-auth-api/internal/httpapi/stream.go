package httpapi

import (
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"strings"

	"github.com/motly-suana/motly-auth-api/internal/soundcloud"
	"github.com/motly-suana/motly-auth-api/internal/store"
)

// Preferred transcodings. SoundCloud's current public streams are AAC/MP3/Opus; 30-second
// preview clips are strictly rejected because they are not full-length playable streams.
var (
	hqOrder = []string{
		"hls_aac_256_url",
		"hls_aac_160_url",
		"hls_aac_96_url",
		"hls_mp3_128_url",
		"http_mp3_128_url",
		"hls_opus_64_url",
	}
	sqOrder = []string{
		"hls_aac_96_url",
		"hls_aac_160_url",
		"hls_mp3_128_url",
		"http_mp3_128_url",
		"hls_opus_64_url",
		"hls_aac_256_url",
	}
)

// stream resolves a full-length playable URL for the signed-in user and answers with a 302 to it,
// so audio bytes flow from SoundCloud's CDN straight to the app and never through this server.
//
//	GET /tracks/{urn}/stream?quality=hq|sq   (hq=true is accepted as an alias for quality=hq)
func (a *App) stream(w http.ResponseWriter, r *http.Request, s *store.Session) {
	urn := r.PathValue("urn")
	if !trackURN.MatchString(urn) {
		writeError(w, http.StatusBadRequest, "bad_urn", "expected soundcloud:tracks:<id>")
		return
	}
	order := sqOrder
	if q := r.URL.Query(); q.Get("quality") == "hq" || q.Get("hq") == "true" {
		order = hqOrder
	}

	candidates, err := a.pickStreamURLs(r, s, urn, order)
	if err != nil && !canFallbackStreamError(err) {
		a.fail(w, err)
		return
	}

	var lastErr error = errNoStream
	for _, candidate := range candidates {
		final, resolveErr := a.resolvePlayableCDN(r, s, candidate)
		if resolveErr == nil {
			w.Header().Set("Location", final)
			w.WriteHeader(http.StatusFound)
			return
		}
		if !canFallbackStreamError(resolveErr) {
			a.fail(w, resolveErr)
			return
		}
		lastErr = resolveErr
	}

	direct, derr := a.directStreamRedirect(r, s, urn)
	if derr != nil {
		if errors.Is(derr, errNoStream) && lastErr != nil {
			a.fail(w, lastErr)
			return
		}
		a.fail(w, derr)
		return
	}
	final, resolveErr := a.resolvePlayableCDN(r, s, direct)
	if resolveErr != nil {
		a.fail(w, resolveErr)
		return
	}
	w.Header().Set("Location", final)
	w.WriteHeader(http.StatusFound)
}

// errNoStream means SoundCloud has no full-length stream for the track.
var errNoStream = errors.New("no stream available")

func canFallbackStreamError(err error) bool {
	if errors.Is(err, errNoStream) {
		return true
	}
	var ue *upstreamError
	if errors.As(err, &ue) {
		return ue.Status == http.StatusNotFound || ue.Status == http.StatusForbidden
	}
	return false
}

// isPreviewURL reports whether a URL resolves to a SoundCloud 30-second preview clip.
func isPreviewURL(raw string) bool {
	lower := strings.ToLower(strings.TrimSpace(raw))
	if lower == "" {
		return false
	}
	if strings.Contains(lower, "preview_mp3") {
		return true
	}
	u, err := url.Parse(lower)
	if err != nil {
		return false
	}
	if strings.Contains(u.Host, "preview-media") {
		return true
	}
	p := u.Path
	return strings.Contains(p, "/preview/") ||
		strings.Contains(p, "/0/30/") ||
		strings.HasSuffix(p, "/0/30")
}

// safeRedirect only allows https targets (or the API's own scheme, for local testing).
func (a *App) safeRedirect(raw string) bool {
	if isPreviewURL(raw) {
		return false
	}
	u, err := url.Parse(raw)
	if err != nil || u.Host == "" {
		return false
	}
	return u.Scheme == "https" || (u.Scheme == "http" && u.Host == a.SC.APIHost())
}

// resolvePlayableCDN turns a stream candidate into a validated, non-preview CDN Location URL.
func (a *App) resolvePlayableCDN(r *http.Request, s *store.Session, candidate string) (string, error) {
	if isPreviewURL(candidate) {
		return "", errNoStream
	}
	final, err := a.resolveToCDN(r, s, candidate)
	if err != nil {
		return "", err
	}
	if isPreviewURL(final) {
		return "", errNoStream
	}
	if !a.safeRedirect(final) {
		return "", errors.New("upstream returned an unusable stream URL")
	}
	return final, nil
}

// pickStreamURLs asks GET /tracks/{urn}/streams and returns ordered non-preview stream URLs.
func (a *App) pickStreamURLs(r *http.Request, s *store.Session, urn string, order []string) ([]string, error) {
	_, body, err := a.call(r, s, soundcloud.Request{Method: http.MethodGet, URL: a.SC.URL("/tracks/"+urn+"/streams", nil)})
	if err != nil {
		return nil, err
	}
	var streams map[string]any
	if err := json.Unmarshal(body, &streams); err != nil {
		return nil, errors.New("invalid streams payload")
	}
	urls := make([]string, 0, len(order))
	seen := make(map[string]struct{}, len(order))
	for _, key := range order {
		v, ok := streams[key].(string)
		if !ok || v == "" || isPreviewURL(v) {
			continue
		}
		if _, dup := seen[v]; dup {
			continue
		}
		seen[v] = struct{}{}
		urls = append(urls, v)
	}
	if len(urls) == 0 {
		return nil, errNoStream
	}
	return urls, nil
}

// directStreamRedirect falls back to GET /tracks/{urn}/stream, rejecting 30s preview redirects.
func (a *App) directStreamRedirect(r *http.Request, s *store.Session, urn string) (string, error) {
	resp, err := a.SC.Do(r.Context(), s, soundcloud.Request{
		Method: http.MethodGet, URL: a.SC.URL("/tracks/"+urn+"/stream", nil), NoFollow: true,
	})
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	if loc := resp.Header.Get("Location"); resp.StatusCode/100 == 3 && loc != "" {
		if isPreviewURL(loc) {
			return "", errNoStream
		}
		return loc, nil
	}
	if resp.StatusCode == http.StatusNotFound || resp.StatusCode == http.StatusForbidden {
		return "", errNoStream
	}
	return "", &upstreamError{Status: resp.StatusCode, RetryAfter: resp.Header.Get("Retry-After")}
}

// resolveToCDN turns an API-hosted stream URL (which needs the OAuth header) into the signed CDN
// URL the app can fetch anonymously (up to 2 SoundCloud hops). URLs already on another host are used as-is.
func (a *App) resolveToCDN(r *http.Request, s *store.Session, candidate string) (string, error) {
	cur := candidate
	for hop := 0; hop < 3; hop++ {
		u, err := url.Parse(cur)
		if err != nil || (u.Scheme != "https" && u.Host != a.SC.APIHost()) {
			return "", errors.New("upstream returned an unusable stream URL")
		}
		if u.Host != a.SC.APIHost() {
			return cur, nil
		}
		resp, err := a.SC.Do(r.Context(), s, soundcloud.Request{Method: http.MethodGet, URL: cur, NoFollow: true})
		if err != nil {
			return "", err
		}
		loc := resp.Header.Get("Location")
		code := resp.StatusCode
		retryAfter := resp.Header.Get("Retry-After")
		resp.Body.Close()

		if code/100 == 3 && loc != "" {
			if nextU, parseErr := u.Parse(loc); parseErr == nil {
				resolved := nextU.String()
				if nextU.Host != "" && nextU.Host != a.SC.APIHost() {
					return resolved, nil
				}
				cur = resolved
				continue
			}
			return "", errors.New("upstream returned an invalid redirect URL")
		}
		if code == http.StatusNotFound || code == http.StatusForbidden {
			return "", errNoStream
		}
		return "", &upstreamError{Status: code, RetryAfter: retryAfter}
	}
	return "", errors.New("too many stream redirect hops")
}
