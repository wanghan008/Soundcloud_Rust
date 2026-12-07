package store

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"time"
)

type persistedSession struct {
	ID           string    `json:"id"`
	AccessToken  string    `json:"access_token"`
	RefreshToken string    `json:"refresh_token"`
	ExpiresAt    time.Time `json:"expires_at"`
	CreatedAt    time.Time `json:"created_at"`
	LastUsed     time.Time `json:"last_used"`
}

type persistedFile struct {
	Version  int                `json:"version"`
	Sessions []persistedSession `json:"sessions"`
}

// SaveFile writes all sessions to path, encrypted with AES-256-GCM, via an atomic rename.
func (s *Store) SaveFile(path string, key [32]byte) error {
	s.mu.RLock()
	out := persistedFile{Version: 1, Sessions: make([]persistedSession, 0, len(s.sessions))}
	for _, sess := range s.sessions {
		access, refresh, exp := sess.Tokens()
		out.Sessions = append(out.Sessions, persistedSession{
			ID: sess.ID, AccessToken: access, RefreshToken: refresh,
			ExpiresAt: exp, CreatedAt: sess.CreatedAt, LastUsed: sess.LastUsed(),
		})
	}
	s.mu.RUnlock()

	plain, err := json.Marshal(out)
	if err != nil {
		return err
	}
	blob, err := seal(key, plain)
	if err != nil {
		return err
	}

	tmp, err := os.CreateTemp(filepath.Dir(path), ".sessions-*.tmp")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	defer os.Remove(tmpName)
	if err := tmp.Chmod(0o600); err != nil {
		tmp.Close()
		return err
	}
	if _, err := tmp.Write(blob); err != nil {
		tmp.Close()
		return err
	}
	if err := tmp.Sync(); err != nil {
		tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	return os.Rename(tmpName, path)
}

// LoadFile restores sessions saved by SaveFile. A missing file is not an error.
func (s *Store) LoadFile(path string, key [32]byte) error {
	blob, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	plain, err := open(key, blob)
	if err != nil {
		return fmt.Errorf("cannot decrypt %s (was SESSION_SECRET changed?): %w", path, err)
	}
	var in persistedFile
	if err := json.Unmarshal(plain, &in); err != nil {
		return err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, p := range in.Sessions {
		s.sessions[p.ID] = newSession(p.ID, p.AccessToken, p.RefreshToken, p.ExpiresAt, p.CreatedAt, p.LastUsed)
	}
	return nil
}

// RunMaintenance periodically purges expired state and flushes dirty sessions to path
// (when path is non-empty). It performs a final flush when ctx is cancelled.
func (s *Store) RunMaintenance(ctx context.Context, path string, key [32]byte, every time.Duration, log *slog.Logger) {
	flush := func() {
		if path == "" || !s.dirty.Swap(false) {
			return
		}
		if err := s.SaveFile(path, key); err != nil {
			s.dirty.Store(true)
			log.Error("persisting sessions failed", "err", err)
		}
	}

	t := time.NewTicker(every)
	defer t.Stop()
	ticks := 0
	for {
		select {
		case <-ctx.Done():
			flush()
			return
		case <-s.flushCh:
			flush()
		case <-t.C:
			ticks++
			if ticks%30 == 0 {
				s.Purge()
			}
			flush()
		}
	}
}
