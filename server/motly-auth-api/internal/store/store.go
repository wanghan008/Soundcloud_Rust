// Package store keeps OAuth sessions and pending sign-in requests in memory.
package store

import (
	"context"
	"encoding/json"
	"errors"
	"sync"
	"sync/atomic"
	"time"

	"github.com/motly-suana/motly-auth-api/internal/pkce"
)

// Sign-in request lifecycle states (also the values returned by /auth/login/status).
const (
	StatusPending    = "pending"
	StatusExchanging = "exchanging"
	StatusCompleted  = "completed"
	StatusFailed     = "failed"
	StatusExpired    = "expired"
)

const maxPendingLogins = 5000

// ErrTooManyLogins is returned when too many sign-in requests are pending at once.
var ErrTooManyLogins = errors.New("too many pending sign-in requests")

type login struct {
	verifier  string
	created   time.Time
	status    string
	sessionID string
	errMsg    string
}

// LoginResult is what a client sees when polling a sign-in request.
type LoginResult struct {
	Status    string
	SessionID string
	Error     string
}

// Store holds all server state. Safe for concurrent use.
type Store struct {
	mu         sync.RWMutex
	sessions   map[string]*Session
	logins     map[string]*login
	dirty      atomic.Bool
	flushCh    chan struct{}
	key        [32]byte
	remote     RemoteBackend
	loginTTL   time.Duration
	sessionTTL time.Duration
	now        func() time.Time
}

// New creates an empty store.
func New(loginTTL, sessionTTL time.Duration) *Store {
	return &Store{
		sessions:   make(map[string]*Session),
		logins:     make(map[string]*login),
		flushCh:    make(chan struct{}, 1),
		loginTTL:   loginTTL,
		sessionTTL: sessionTTL,
		now:        time.Now,
	}
}

// ConfigureEncryption sets the key and optional remote backend used for durable sessions.
func (s *Store) ConfigurePersistence(key [32]byte, remote RemoteBackend) {
	s.mu.Lock()
	s.key = key
	s.remote = remote
	s.mu.Unlock()
}

// MarkDirty flags that persistent state changed and wakes the background disk flusher.
func (s *Store) MarkDirty() {
	s.dirty.Store(true)
	select {
	case s.flushCh <- struct{}{}:
	default:
	}
}

// PersistSession immediately marks the disk snapshot dirty and, if a RemoteBackend is
// configured, writes the encrypted session right away so rotated single-use refresh tokens
// are never lost on sudden restarts.
func (s *Store) PersistSession(ctx context.Context, sess *Session) error {
	s.MarkDirty()
	s.mu.RLock()
	remote, key := s.remote, s.key
	s.mu.RUnlock()
	if remote == nil {
		return nil
	}
	access, refresh, exp := sess.Tokens()
	plain, err := json.Marshal(persistedSession{
		ID:           sess.ID,
		AccessToken:  access,
		RefreshToken: refresh,
		ExpiresAt:    exp,
		CreatedAt:    sess.CreatedAt,
		LastUsed:     sess.LastUsed(),
	})
	if err != nil {
		return err
	}
	blob, err := seal(key, plain)
	if err != nil {
		return err
	}
	return remote.Put(ctx, sess.ID, blob, s.sessionTTL)
}

// Stats returns the number of live sessions and pending logins.
func (s *Store) Stats() (sessions, logins int) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return len(s.sessions), len(s.logins)
}

// AddLogin registers a new pending sign-in request keyed by its OAuth state value.
func (s *Store) AddLogin(id, verifier string) error {
	now := s.now()
	entry := &login{verifier: verifier, created: now, status: StatusPending}

	s.mu.Lock()
	if len(s.logins) >= maxPendingLogins {
		s.purgeLoginsLocked()
		if len(s.logins) >= maxPendingLogins {
			s.mu.Unlock()
			return ErrTooManyLogins
		}
	}
	s.logins[id] = entry
	kv, _ := s.remote.(KVBackend)
	key, ttl := s.key, s.loginTTL
	s.mu.Unlock()

	if err := saveRemoteLogin(kv, key, id, entry, ttl); err != nil {
		s.mu.Lock()
		delete(s.logins, id)
		s.mu.Unlock()
		return err
	}
	return nil
}

// ClaimLogin atomically moves a pending request to "exchanging" and returns its PKCE verifier.
// A request can be claimed only once, so replayed callbacks are rejected across instances.
func (s *Store) ClaimLogin(id string) (verifier string, ok bool) {
	kv, key, ttl := s.kvBackend()
	if kv != nil && !acquireRemoteOnce(kv, remoteClaimPrefix+id, ttl) {
		return "", false
	}

	s.mu.RLock()
	hasLocal := s.logins[id] != nil
	s.mu.RUnlock()
	if !hasLocal && kv != nil {
		if remoteL, found := loadRemoteLogin(kv, key, id); found {
			s.mu.Lock()
			if s.logins[id] == nil {
				s.logins[id] = remoteL
			}
			s.mu.Unlock()
		}
	}

	var snapshot *login
	s.mu.Lock()
	l := s.logins[id]
	if l != nil && l.status == StatusPending && s.now().Sub(l.created) <= s.loginTTL {
		l.status = StatusExchanging
		cp := *l
		snapshot = &cp
		verifier, ok = l.verifier, true
	}
	s.mu.Unlock()

	if ok && kv != nil && snapshot != nil {
		_ = saveRemoteLogin(kv, key, id, snapshot, ttl)
	}
	return verifier, ok
}

// CompleteLogin records the session issued for a sign-in request.
func (s *Store) CompleteLogin(id, sessionID string) {
	kv, key, ttl := s.kvBackend()
	var snapshot *login

	s.mu.Lock()
	l := s.logins[id]
	if l == nil && kv != nil {
		l = &login{created: s.now()}
		s.logins[id] = l
	}
	if l != nil {
		l.status = StatusCompleted
		l.sessionID = sessionID
		l.verifier = ""
		cp := *l
		snapshot = &cp
	}
	s.mu.Unlock()

	if kv != nil && snapshot != nil {
		_ = saveRemoteLogin(kv, key, id, snapshot, ttl)
	}
}

// FailLogin records a terminal failure for a sign-in request.
func (s *Store) FailLogin(id, msg string) {
	if id == "" {
		return
	}
	kv, key, ttl := s.kvBackend()

	s.mu.RLock()
	hasLocal := s.logins[id] != nil
	s.mu.RUnlock()
	if !hasLocal && kv != nil {
		if remoteL, found := loadRemoteLogin(kv, key, id); found {
			s.mu.Lock()
			if s.logins[id] == nil {
				s.logins[id] = remoteL
			}
			s.mu.Unlock()
		}
	}

	var snapshot *login
	s.mu.Lock()
	if l := s.logins[id]; l != nil && l.status != StatusCompleted {
		l.status = StatusFailed
		l.errMsg = msg
		l.verifier = ""
		cp := *l
		snapshot = &cp
	}
	s.mu.Unlock()

	if kv != nil && snapshot != nil {
		_ = saveRemoteLogin(kv, key, id, snapshot, ttl)
	}
}

// PollLogin reports a request's state. Terminal results (completed/failed) are delivered once
// and then deleted, so a session ID can never be fetched twice even across replicas.
func (s *Store) PollLogin(id string) LoginResult {
	kv, key, ttl := s.kvBackend()

	s.mu.RLock()
	l := s.logins[id]
	needRemote := kv != nil && (l == nil || l.status == StatusPending || l.status == StatusExchanging)
	s.mu.RUnlock()

	if needRemote {
		if remoteL, found := loadRemoteLogin(kv, key, id); found {
			s.mu.Lock()
			cur := s.logins[id]
			if cur == nil || ((cur.status == StatusPending || cur.status == StatusExchanging) &&
				(remoteL.status == StatusCompleted || remoteL.status == StatusFailed)) {
				s.logins[id] = remoteL
			}
			s.mu.Unlock()
		}
	}

	s.mu.Lock()
	l = s.logins[id]
	if l == nil {
		s.mu.Unlock()
		return LoginResult{Status: StatusExpired}
	}
	switch l.status {
	case StatusCompleted:
		sid := l.sessionID
		delete(s.logins, id)
		s.mu.Unlock()
		if kv != nil && !acquireRemoteOnce(kv, remotePollPrefix+id, ttl) {
			return LoginResult{Status: StatusExpired}
		}
		deleteRemoteLogin(kv, id)
		return LoginResult{Status: StatusCompleted, SessionID: sid}
	case StatusFailed:
		errMsg := l.errMsg
		delete(s.logins, id)
		s.mu.Unlock()
		if kv != nil && !acquireRemoteOnce(kv, remotePollPrefix+id, ttl) {
			return LoginResult{Status: StatusExpired}
		}
		deleteRemoteLogin(kv, id)
		return LoginResult{Status: StatusFailed, Error: errMsg}
	default:
		if s.now().Sub(l.created) > s.loginTTL {
			delete(s.logins, id)
			s.mu.Unlock()
			deleteRemoteLogin(kv, id)
			return LoginResult{Status: StatusExpired}
		}
		s.mu.Unlock()
		return LoginResult{Status: StatusPending}
	}
}

// CreateSession stores a new OAuth session and returns it.
func (s *Store) CreateSession(access, refresh string, expiresIn time.Duration) (*Session, error) {
	id, err := pkce.RandomToken(32)
	if err != nil {
		return nil, err
	}
	now := s.now()
	sess := newSession(id, access, refresh, now.Add(expiresIn), now, now)
	s.mu.Lock()
	s.sessions[id] = sess
	s.mu.Unlock()

	pctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	_ = s.PersistSession(pctx, sess)
	return sess, nil
}

// GetSession returns a live session from memory or the remote backend, evicting idle-expired ones.
func (s *Store) GetSession(id string) (*Session, bool) {
	s.mu.RLock()
	sess := s.sessions[id]
	remote, key := s.remote, s.key
	s.mu.RUnlock()

	if sess == nil && remote != nil {
		rctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		blob, found, err := remote.Get(rctx, id)
		if err == nil && found {
			if plain, decErr := open(key, blob); decErr == nil {
				var p persistedSession
				if json.Unmarshal(plain, &p) == nil && p.ID == id {
					sess = newSession(p.ID, p.AccessToken, p.RefreshToken, p.ExpiresAt, p.CreatedAt, p.LastUsed)
					s.mu.Lock()
					if existing := s.sessions[id]; existing != nil {
						sess = existing
					} else {
						s.sessions[id] = sess
					}
					s.mu.Unlock()
					s.MarkDirty()
				}
			}
		}
	}

	if sess == nil {
		return nil, false
	}
	if s.now().Sub(sess.LastUsed()) > s.sessionTTL {
		s.DeleteSession(id)
		return nil, false
	}
	return sess, true
}

// ReloadSession checks the remote backend for a newer token pair (rotated by another instance)
// and updates sess in memory if found, avoiding burning SoundCloud's single-use refresh token.
func (s *Store) ReloadSession(ctx context.Context, sess *Session, staleAccess string) bool {
	s.mu.RLock()
	remote, key := s.remote, s.key
	s.mu.RUnlock()
	if remote == nil || sess == nil {
		return false
	}
	rctx, cancel := context.WithTimeout(ctx, 4*time.Second)
	defer cancel()
	blob, found, err := remote.Get(rctx, sess.ID)
	if err != nil || !found {
		return false
	}
	plain, decErr := open(key, blob)
	if decErr != nil {
		return false
	}
	var p persistedSession
	if json.Unmarshal(plain, &p) != nil || p.ID != sess.ID || p.AccessToken == "" {
		return false
	}
	_, curRefresh, _ := sess.Tokens()
	if p.AccessToken != staleAccess && (p.RefreshToken != curRefresh || time.Until(p.ExpiresAt) > 60*time.Second) {
		sess.SetTokens(p.AccessToken, p.RefreshToken, p.ExpiresAt)
		s.MarkDirty()
		return true
	}
	return false
}

// Touch records activity on a session; refreshes TTLs on persistent stores at most about once an hour.
func (s *Store) Touch(sess *Session) {
	now := s.now()
	if now.Sub(sess.touch(now)) > time.Hour {
		pctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
		defer cancel()
		_ = s.PersistSession(pctx, sess)
	}
}

// DeleteSession removes a session locally and remotely.
func (s *Store) DeleteSession(id string) {
	s.mu.Lock()
	delete(s.sessions, id)
	remote := s.remote
	s.mu.Unlock()
	s.MarkDirty()
	if remote != nil {
		dctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
		defer cancel()
		_ = remote.Delete(dctx, id)
	}
}

// Purge removes expired sign-in requests and idle sessions.
func (s *Store) Purge() {
	s.mu.Lock()
	s.purgeLoginsLocked()
	removed := false
	now := s.now()
	for id, sess := range s.sessions {
		if now.Sub(sess.LastUsed()) > s.sessionTTL {
			delete(s.sessions, id)
			removed = true
		}
	}
	s.mu.Unlock()
	if removed {
		s.MarkDirty()
	}
}

func (s *Store) purgeLoginsLocked() {
	now := s.now()
	for id, l := range s.logins {
		if now.Sub(l.created) > 2*s.loginTTL {
			delete(s.logins, id)
		}
	}
}
