// Command server runs the MotlySCL OAuth + API gateway.
package main

import (
	"context"
	"errors"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"sync"
	"syscall"
	"time"

	"github.com/motly-suana/motly-auth-api/internal/config"
	"github.com/motly-suana/motly-auth-api/internal/httpapi"
	"github.com/motly-suana/motly-auth-api/internal/soundcloud"
	"github.com/motly-suana/motly-auth-api/internal/store"
)

func main() {
	log := slog.New(slog.NewTextHandler(os.Stdout, nil))

	cfg, err := config.Load(os.Getenv)
	if err != nil {
		log.Error("invalid configuration", "err", err)
		os.Exit(1)
	}

	st := store.New(cfg.LoginTTL, cfg.SessionTTL)
	var remote store.RemoteBackend
	if cfg.HasRemoteStore() {
		remote = store.NewUpstashBackend(cfg.UpstashURL, cfg.UpstashToken)
		log.Info("upstash remote session store enabled")
	}
	st.ConfigurePersistence(cfg.SessionKey, remote)

	persistPath := ""
	if cfg.DataDir != "" {
		if err := os.MkdirAll(cfg.DataDir, 0o700); err != nil {
			log.Error("cannot create DATA_DIR", "err", err)
			os.Exit(1)
		}
		persistPath = filepath.Join(cfg.DataDir, "sessions.enc")
		if err := st.LoadFile(persistPath, cfg.SessionKey); err != nil {
			log.Warn("starting with an empty session store", "err", err)
		}
	} else if !cfg.HasRemoteStore() {
		log.Warn("no DATA_DIR or Upstash configured: sessions live in memory only across restarts")
	}

	sc, err := soundcloud.New(soundcloud.Config{
		ClientID:     cfg.ClientID,
		ClientSecret: cfg.ClientSecret,
		RedirectURI:  cfg.RedirectURI(),
		AuthBase:     cfg.AuthBaseURL,
		APIBase:      cfg.APIBaseURL,
	}, st)
	if err != nil {
		log.Error("cannot create SoundCloud client", "err", err)
		os.Exit(1)
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		st.RunMaintenance(ctx, persistPath, cfg.SessionKey, 2*time.Second, log)
	}()

	app := httpapi.New(cfg, st, sc, log)
	srv := &http.Server{
		Addr:              cfg.Addr,
		Handler:           app.Routes(),
		ReadHeaderTimeout: 10 * time.Second,
		ReadTimeout:       30 * time.Second,
		WriteTimeout:      60 * time.Second,
		IdleTimeout:       90 * time.Second,
		MaxHeaderBytes:    16 << 10,
	}

	go func() {
		log.Info("listening", "addr", cfg.Addr, "redirect_uri", cfg.RedirectURI())
		if err := srv.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
			log.Error("server stopped", "err", err)
			stop()
		}
	}()

	<-ctx.Done()
	log.Info("shutting down")
	shutdownCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	_ = srv.Shutdown(shutdownCtx)
	wg.Wait() // final session flush
}
