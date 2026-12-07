package store

import (
	"sync"
	"time"
)

const maxCursors = 256

// Session is one signed-in user. SoundCloud refresh tokens are single-use, so refreshes for the
// same session must be serialised with LockRefresh/UnlockRefresh.
type Session struct {
	ID        string
	CreatedAt time.Time

	refreshMu sync.Mutex

	mu      sync.RWMutex
	access  string
	refresh string
	expires time.Time
	lastUse time.Time

	curMu   sync.Mutex
	cursors map[string]string
}

func newSession(id, access, refresh string, expires, created, lastUse time.Time) *Session {
	return &Session{
		ID:        id,
		CreatedAt: created,
		access:    access,
		refresh:   refresh,
		expires:   expires,
		lastUse:   lastUse,
		cursors:   make(map[string]string),
	}
}

// LockRefresh serialises token refreshes for this session.
func (s *Session) LockRefresh() { s.refreshMu.Lock() }

// UnlockRefresh releases the refresh lock.
func (s *Session) UnlockRefresh() { s.refreshMu.Unlock() }

// Tokens returns the current access token, refresh token and access-token expiry.
func (s *Session) Tokens() (access, refresh string, expires time.Time) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.access, s.refresh, s.expires
}

// SetTokens replaces the token set (called after a refresh).
func (s *Session) SetTokens(access, refresh string, expires time.Time) {
	s.mu.Lock()
	s.access, s.refresh, s.expires = access, refresh, expires
	s.mu.Unlock()
}

// LastUsed returns the time of the most recent request on this session.
func (s *Session) LastUsed() time.Time {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.lastUse
}

// touch sets lastUse to now and returns the previous value.
func (s *Session) touch(now time.Time) time.Time {
	s.mu.Lock()
	defer s.mu.Unlock()
	prev := s.lastUse
	s.lastUse = now
	return prev
}

// Cursor returns a cached SoundCloud pagination cursor (next_href) for key.
func (s *Session) Cursor(key string) (string, bool) {
	s.curMu.Lock()
	defer s.curMu.Unlock()
	v, ok := s.cursors[key]
	return v, ok
}

// SetCursor caches a pagination cursor; the cache is bounded.
func (s *Session) SetCursor(key, href string) {
	s.curMu.Lock()
	defer s.curMu.Unlock()
	if len(s.cursors) >= maxCursors {
		s.cursors = make(map[string]string)
	}
	s.cursors[key] = href
}
