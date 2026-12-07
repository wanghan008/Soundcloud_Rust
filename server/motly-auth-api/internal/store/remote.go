package store

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"
	"time"
)

// RemoteBackend persists sealed per-session blobs on an external store so even stateless
// ephemeral hosts keep users signed in across cold restarts and sleep/wake cycles.
type RemoteBackend interface {
	Put(ctx context.Context, id string, blob []byte, ttl time.Duration) error
	Get(ctx context.Context, id string) (blob []byte, found bool, err error)
	Delete(ctx context.Context, id string) error
}

// KVBackend extends RemoteBackend with namespaced key operations and atomic one-shot locking
// so distributed OAuth login state (PKCE verifiers + terminal results) works across replicas
// and scale-to-zero restarts.
type KVBackend interface {
	RemoteBackend
	PutKey(ctx context.Context, key string, blob []byte, ttl time.Duration) error
	GetKey(ctx context.Context, key string) (blob []byte, found bool, err error)
	DeleteKey(ctx context.Context, key string) error
	AcquireKey(ctx context.Context, key string, ttl time.Duration) (bool, error)
}

// UpstashBackend talks to Upstash Redis REST API using pure standard library net/http.
type UpstashBackend struct {
	baseURL string
	token   string
	prefix  string
	http    *http.Client
}

// NewUpstashBackend constructs an HTTP REST client for Upstash Redis with connection pooling.
func NewUpstashBackend(baseURL, token string) *UpstashBackend {
	tr := &http.Transport{
		Proxy:               http.ProxyFromEnvironment,
		MaxIdleConns:        16,
		MaxIdleConnsPerHost: 8,
		IdleConnTimeout:     60 * time.Second,
		TLSHandshakeTimeout: 8 * time.Second,
		ForceAttemptHTTP2:   true,
	}
	return &UpstashBackend{
		baseURL: strings.TrimRight(baseURL, "/"),
		token:   token,
		prefix:  "motly:sess:",
		http:    &http.Client{Transport: tr, Timeout: 6 * time.Second},
	}
}

func (u *UpstashBackend) key(id string) string { return u.prefix + id }

type upstashResp struct {
	Result json.RawMessage `json:"result"`
	Error  string          `json:"error"`
}

func (u *UpstashBackend) exec(ctx context.Context, cmd []string) (json.RawMessage, error) {
	payload, err := json.Marshal(cmd)
	if err != nil {
		return nil, err
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, u.baseURL, bytes.NewReader(payload))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "Bearer "+u.token)
	req.Header.Set("Content-Type", "application/json")

	resp, err := u.http.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	body, err := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if err != nil {
		return nil, err
	}
	if resp.StatusCode < 200 || resp.StatusCode > 299 {
		return nil, fmt.Errorf("upstash HTTP %d", resp.StatusCode)
	}
	var out upstashResp
	if err := json.Unmarshal(body, &out); err != nil {
		return nil, err
	}
	if out.Error != "" {
		return nil, errors.New(out.Error)
	}
	return out.Result, nil
}

// Put writes a base64-encoded sealed session blob with TTL.
func (u *UpstashBackend) Put(ctx context.Context, id string, blob []byte, ttl time.Duration) error {
	return u.PutKey(ctx, u.key(id), blob, ttl)
}

// Get fetches and decodes a sealed session blob by session ID.
func (u *UpstashBackend) Get(ctx context.Context, id string) ([]byte, bool, error) {
	return u.GetKey(ctx, u.key(id))
}

// Delete removes a session from Upstash Redis.
func (u *UpstashBackend) Delete(ctx context.Context, id string) error {
	return u.DeleteKey(ctx, u.key(id))
}

// PutKey writes a base64-encoded blob under an explicit Redis key with TTL.
func (u *UpstashBackend) PutKey(ctx context.Context, key string, blob []byte, ttl time.Duration) error {
	secs := max(int(ttl.Seconds()), 60)
	encoded := base64.StdEncoding.EncodeToString(blob)
	_, err := u.exec(ctx, []string{"SET", key, encoded, "EX", strconv.Itoa(secs)})
	return err
}

// GetKey fetches and decodes a base64-encoded blob stored under key.
func (u *UpstashBackend) GetKey(ctx context.Context, key string) ([]byte, bool, error) {
	raw, err := u.exec(ctx, []string{"GET", key})
	if err != nil {
		return nil, false, err
	}
	trimmed := strings.TrimSpace(string(raw))
	if trimmed == "" || trimmed == "null" {
		return nil, false, nil
	}
	var encoded string
	if err := json.Unmarshal(raw, &encoded); err != nil {
		return nil, false, err
	}
	if encoded == "" {
		return nil, false, nil
	}
	blob, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		return nil, false, err
	}
	return blob, true, nil
}

// DeleteKey deletes an arbitrary key from Upstash Redis.
func (u *UpstashBackend) DeleteKey(ctx context.Context, key string) error {
	_, err := u.exec(ctx, []string{"DEL", key})
	return err
}

// AcquireKey atomically sets key only if it does not already exist (Redis SET NX EX).
func (u *UpstashBackend) AcquireKey(ctx context.Context, key string, ttl time.Duration) (bool, error) {
	secs := max(int(ttl.Seconds()), 60)
	raw, err := u.exec(ctx, []string{"SET", key, "1", "EX", strconv.Itoa(secs), "NX"})
	if err != nil {
		return false, err
	}
	var res string
	if err := json.Unmarshal(raw, &res); err != nil {
		return false, nil
	}
	return res == "OK", nil
}
