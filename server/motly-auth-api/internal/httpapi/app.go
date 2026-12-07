// Package httpapi exposes the MotlySCL-compatible HTTP API.
package httpapi

import (
	"log/slog"
	"net/http"

	"github.com/motly-suana/motly-auth-api/internal/config"
	"github.com/motly-suana/motly-auth-api/internal/ratelimit"
	"github.com/motly-suana/motly-auth-api/internal/soundcloud"
	"github.com/motly-suana/motly-auth-api/internal/store"
)

// App wires handlers to their dependencies.
type App struct {
	Cfg            *config.Config
	Store          *store.Store
	SC             *soundcloud.Client
	AuthLimiter    *ratelimit.Limiter // per client IP, protects /auth/login
	StatusLimiter  *ratelimit.Limiter // per client IP, protects /auth/login/status polling
	SessionLimiter *ratelimit.Limiter // per session, protects the SoundCloud quota
	Log            *slog.Logger
}

// New builds an App with sane default limits.
func New(cfg *config.Config, st *store.Store, sc *soundcloud.Client, log *slog.Logger) *App {
	return &App{
		Cfg:            cfg,
		Store:          st,
		SC:             sc,
		AuthLimiter:    ratelimit.New(20, 10),
		StatusLimiter:  ratelimit.New(240, 60),
		SessionLimiter: ratelimit.New(240, 60),
		Log:            log,
	}
}

// Routes returns the fully wrapped HTTP handler.
func (a *App) Routes() http.Handler {
	mux := http.NewServeMux()


	mux.HandleFunc("GET /healthz", a.health)

	mux.HandleFunc("GET /auth/login", a.login)
	mux.HandleFunc("GET /auth/callback", a.callback)
	mux.HandleFunc("GET /auth/login/status", a.loginStatus)
	mux.HandleFunc("POST /auth/logout", a.session(a.logout))

	mux.HandleFunc("GET /me", a.session(a.me))
	mux.HandleFunc("GET /me/likes/tracks", a.session(a.paged("likes_tracks", "/me/likes/tracks")))
	mux.HandleFunc("GET /me/likes/playlists", a.session(a.paged("likes_playlists", "/me/likes/playlists")))
	mux.HandleFunc("GET /me/playlists", a.session(a.paged("playlists", "/me/playlists")))
	mux.HandleFunc("POST /playlists", a.session(a.createPlaylist))
	mux.HandleFunc("GET /playlists/{urn}", a.session(a.getPlaylist))
	mux.HandleFunc("GET /playlists/{urn}/tracks", a.session(a.getPlaylistTracks))
	mux.HandleFunc("PUT /playlists/{urn}", a.session(a.updatePlaylist))
	mux.HandleFunc("DELETE /playlists/{urn}", a.session(a.deletePlaylist))

	mux.HandleFunc("POST /likes/tracks/{urn}", a.session(a.likeTrack))
	mux.HandleFunc("DELETE /likes/tracks/{urn}", a.session(a.likeTrack))

	mux.HandleFunc("PUT /me/followings/{urn}", a.session(a.follow))
	mux.HandleFunc("DELETE /me/followings/{urn}", a.session(a.follow))
	mux.HandleFunc("GET /users/{me}/followings/{urn}", a.session(a.isFollowing))

	mux.HandleFunc("GET /tracks", a.session(a.tracksBatch))
	mux.HandleFunc("GET /tracks/{urn}", a.session(a.track))
	mux.HandleFunc("GET /tracks/{urn}/stream", a.session(a.stream))

	return a.chain(gzipMiddleware(mux))
}
