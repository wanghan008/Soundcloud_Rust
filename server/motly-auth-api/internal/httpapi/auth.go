package httpapi

import (
	"net/http"

	"github.com/motly-suana/motly-auth-api/internal/pkce"
	"github.com/motly-suana/motly-auth-api/internal/store"
)

const (
	colorOK  = "#34d399"
	colorBad = "#f87171"
)

// login starts a sign-in: GET /auth/login -> {"url", "loginRequestId"}.
// The desktop app opens "url" in the user's browser and polls /auth/login/status.
func (a *App) login(w http.ResponseWriter, r *http.Request) {
	if !a.AuthLimiter.Allow(a.clientIP(r)) {
		w.Header().Set("Retry-After", "10")
		writeError(w, http.StatusTooManyRequests, "rate_limited", "too many sign-in attempts, try again shortly")
		return
	}
	verifier, err := pkce.NewVerifier()
	if err != nil {
		writeError(w, http.StatusInternalServerError, "internal_error", "could not generate PKCE verifier")
		return
	}
	state, err := pkce.RandomToken(32)
	if err != nil {
		writeError(w, http.StatusInternalServerError, "internal_error", "could not generate state")
		return
	}
	if err := a.Store.AddLogin(state, verifier); err != nil {
		writeError(w, http.StatusServiceUnavailable, "busy", "server is busy, try again shortly")
		return
	}
	writeJSON(w, http.StatusOK, map[string]string{
		"url":            a.SC.AuthorizeURL(state, pkce.Challenge(verifier)),
		"loginRequestId": state,
	})
}

// callback is the OAuth redirect target registered on the SoundCloud app.
func (a *App) callback(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	state := q.Get("state")

	if q.Get("error") != "" {
		if len(state) > 0 && len(state) <= 128 {
			a.Store.FailLogin(state, "authorization was denied")
		}
		writePage(w, http.StatusOK, "Sign-in cancelled",
			"Authorization was not granted. You can close this tab and try again from the app.", colorBad)
		return
	}

	code := q.Get("code")
	if state == "" || len(state) > 128 || code == "" {
		writePage(w, http.StatusBadRequest, "Invalid sign-in link",
			"This link is incomplete. Start the sign-in again from the app.", colorBad)
		return
	}
	verifier, ok := a.Store.ClaimLogin(state)
	if !ok {
		writePage(w, http.StatusBadRequest, "Sign-in link expired",
			"This sign-in link is invalid, already used, or has expired. Start again from the app.", colorBad)
		return
	}

	tokens, err := a.SC.ExchangeCode(r.Context(), code, verifier)
	if err != nil {
		a.Log.Warn("token exchange failed", "err", err)
		a.Store.FailLogin(state, "token exchange failed")
		writePage(w, http.StatusBadGateway, "Sign-in failed",
			"SoundCloud did not accept the authorization. Close this tab and try again.", colorBad)
		return
	}
	sess, err := a.Store.CreateSession(tokens.Access, tokens.Refresh, tokens.ExpiresIn)
	if err != nil {
		a.Store.FailLogin(state, "could not create session")
		writePage(w, http.StatusInternalServerError, "Sign-in failed", "Internal error. Please try again.", colorBad)
		return
	}
	a.Store.CompleteLogin(state, sess.ID)
	writePage(w, http.StatusOK, "Signed in",
		"You are connected. You can close this tab and return to the app.", colorOK)
}

// loginStatus is polled by the app: GET /auth/login/status?id=... -> {"status","session_id","error"}.
func (a *App) loginStatus(w http.ResponseWriter, r *http.Request) {
	if a.StatusLimiter != nil && !a.StatusLimiter.Allow(a.clientIP(r)) {
		w.Header().Set("Retry-After", "2")
		writeError(w, http.StatusTooManyRequests, "rate_limited", "polling too fast")
		return
	}
	id := r.URL.Query().Get("id")
	if id == "" || len(id) > 128 {
		writeError(w, http.StatusBadRequest, "bad_request", "id is required")
		return
	}
	res := a.Store.PollLogin(id)
	out := map[string]string{"status": res.Status}
	if res.SessionID != "" {
		out["session_id"] = res.SessionID
	}
	if res.Error != "" {
		out["error"] = res.Error
	}
	writeJSON(w, http.StatusOK, out)
}

// logout deletes the session server-side. POST /auth/logout with x-session-id.
func (a *App) logout(w http.ResponseWriter, _ *http.Request, s *store.Session) {
	a.Store.DeleteSession(s.ID)
	w.WriteHeader(http.StatusNoContent)
}
