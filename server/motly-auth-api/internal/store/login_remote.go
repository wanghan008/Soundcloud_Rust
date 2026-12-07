package store

import (
	"context"
	"encoding/json"
	"time"
)

const (
	remoteLoginPrefix = "motly:login:"
	remoteClaimPrefix = "motly:lock:claim:"
	remotePollPrefix  = "motly:lock:poll:"
)

type persistedLogin struct {
	Verifier  string    `json:"verifier,omitempty"`
	Created   time.Time `json:"created"`
	Status    string    `json:"status"`
	SessionID string    `json:"session_id,omitempty"`
	Error     string    `json:"error,omitempty"`
}

func (s *Store) kvBackend() (KVBackend, [32]byte, time.Duration) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	kv, _ := s.remote.(KVBackend)
	return kv, s.key, s.loginTTL
}

func saveRemoteLogin(kv KVBackend, key [32]byte, id string, l *login, ttl time.Duration) error {
	if kv == nil || l == nil {
		return nil
	}
	plain, err := json.Marshal(persistedLogin{
		Verifier:  l.verifier,
		Created:   l.created,
		Status:    l.status,
		SessionID: l.sessionID,
		Error:     l.errMsg,
	})
	if err != nil {
		return err
	}
	blob, err := seal(key, plain)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	return kv.PutKey(ctx, remoteLoginPrefix+id, blob, 2*ttl)
}

func loadRemoteLogin(kv KVBackend, key [32]byte, id string) (*login, bool) {
	if kv == nil {
		return nil, false
	}
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	blob, found, err := kv.GetKey(ctx, remoteLoginPrefix+id)
	if err != nil || !found {
		return nil, false
	}
	plain, err := open(key, blob)
	if err != nil {
		return nil, false
	}
	var p persistedLogin
	if err := json.Unmarshal(plain, &p); err != nil {
		return nil, false
	}
	return &login{
		verifier:  p.Verifier,
		created:   p.Created,
		status:    p.Status,
		sessionID: p.SessionID,
		errMsg:    p.Error,
	}, true
}

func deleteRemoteLogin(kv KVBackend, id string) {
	if kv == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	_ = kv.DeleteKey(ctx, remoteLoginPrefix+id)
}

func acquireRemoteOnce(kv KVBackend, fullKey string, ttl time.Duration) bool {
	if kv == nil {
		return true
	}
	ctx, cancel := context.WithTimeout(context.Background(), 4*time.Second)
	defer cancel()
	ok, err := kv.AcquireKey(ctx, fullKey, 2*ttl)
	return err == nil && ok
}
