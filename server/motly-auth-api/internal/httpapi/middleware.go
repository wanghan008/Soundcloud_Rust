package httpapi

import (
	"encoding/json"
	"net"
	"net/http"
	"runtime/debug"
	"strings"
	"time"

	"github.com/motly-suana/motly-auth-api/internal/store"
)

type apiError struct {
	Error   string `json:"error"`
	Message string `json:"message,omitempty"`
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func writeError(w http.ResponseWriter, status int, code, msg string) {
	writeJSON(w, status, apiError{Error: code, Message: msg})
}

type statusRecorder struct {
	http.ResponseWriter
	status int
	wrote  bool
}

func (r *statusRecorder) WriteHeader(code int) {
	if !r.wrote {
		r.status = code
		r.wrote = true
	}
	r.ResponseWriter.WriteHeader(code)
}

func (r *statusRecorder) Write(p []byte) (int, error) {
	if !r.wrote {
		r.status = http.StatusOK
		r.wrote = true
	}
	return r.ResponseWriter.Write(p)
}

func (r *statusRecorder) Unwrap() http.ResponseWriter {
	return r.ResponseWriter
}

func isPublicWebPath(path string) bool {
	return path == "/" || path == "/privacy" || path == "/terms" || path == "/install.sh" || path == "/install.ps1" || path == "/api/github-stats" || path == "/favicon.ico" || path == "/robots.txt" || strings.HasPrefix(path, "/assets/")
}

// chain applies panic recovery, security headers and access logging.
// The query string is never logged because it carries OAuth codes.
func (a *App) chain(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		start := time.Now()
		rec := &statusRecorder{ResponseWriter: w, status: http.StatusOK}

		h := w.Header()
		h.Set("X-Content-Type-Options", "nosniff")
		h.Set("X-Frame-Options", "DENY")
		h.Set("Referrer-Policy", "no-referrer")
		if isPublicWebPath(r.URL.Path) {
			h.Set("Content-Security-Policy", "default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' https://www.opensourcealternatives.to; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
		} else {
			h.Set("Cache-Control", "no-store")
			h.Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'")
		}

		defer func() {
			if rv := recover(); rv != nil {
				a.Log.Error("panic in handler", "panic", rv, "stack", string(debug.Stack()))
				if !rec.wrote {
					writeError(rec, http.StatusInternalServerError, "internal_error", "unexpected server error")
				}
			}
			a.Log.Info("request", "method", r.Method, "path", r.URL.Path,
				"status", rec.status, "ms", time.Since(start).Milliseconds())
		}()
		next.ServeHTTP(rec, r)
	})
}

func (a *App) clientIP(r *http.Request) string {
	if a.Cfg.TrustProxy {
		for _, hdr := range []string{"Fly-Client-IP", "CF-Connecting-IP", "X-Real-IP"} {
			if v := strings.TrimSpace(r.Header.Get(hdr)); v != "" && net.ParseIP(v) != nil {
				return v
			}
		}
		if v := r.Header.Get("X-Forwarded-For"); v != "" {
			parts := strings.Split(v, ",")
			for i := len(parts) - 1; i >= 0; i-- {
				if ip := strings.TrimSpace(parts[i]); ip != "" && net.ParseIP(ip) != nil {
					return ip
				}
			}
		}
	}
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		return r.RemoteAddr
	}
	return host
}

// session authenticates the x-session-id header, applies the per-session rate limit and
// hands the live session to h.
func (a *App) session(h func(http.ResponseWriter, *http.Request, *store.Session)) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		sid := r.Header.Get("X-Session-Id")
		if sid == "" || len(sid) > 128 {
			writeError(w, http.StatusUnauthorized, "missing_session", "x-session-id header is required")
			return
		}
		s, ok := a.Store.GetSession(sid)
		if !ok {
			writeError(w, http.StatusUnauthorized, "invalid_session", "session is unknown or expired; sign in again")
			return
		}
		if !a.SessionLimiter.Allow(sid) {
			w.Header().Set("Retry-After", "2")
			writeError(w, http.StatusTooManyRequests, "rate_limited", "slow down")
			return
		}
		a.Store.Touch(s)
		h(w, r, s)
	}
}

func (a *App) health(w http.ResponseWriter, _ *http.Request) {
	sessions, logins := a.Store.Stats()
	writeJSON(w, http.StatusOK, map[string]any{"status": "ok", "sessions": sessions, "pending_logins": logins})
}
