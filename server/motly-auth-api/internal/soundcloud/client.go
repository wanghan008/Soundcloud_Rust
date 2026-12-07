// Package soundcloud talks to SoundCloud's official OAuth 2.1 (PKCE) and REST API on behalf of
// stored sessions, transparently refreshing single-use refresh tokens.
package soundcloud

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"

	"github.com/motly-suana/motly-auth-api/internal/store"
)

const (
	refreshSkew     = 60 * time.Second
	maxResponseBody = 16 << 20
)

// ErrSessionRevoked means SoundCloud rejected the refresh token; the user must sign in again.
var ErrSessionRevoked = errors.New("soundcloud session revoked")

// Config is the subset of server configuration this package needs.
type Config struct {
	ClientID     string
	ClientSecret string
	RedirectURI  string
	AuthBase     string
	APIBase      string
}

// TokenError is a non-200 response from the OAuth token endpoint.
type TokenError struct {
	Status int
	Code   string
}

func (e *TokenError) Error() string {
	return fmt.Sprintf("token endpoint returned HTTP %d (%s)", e.Status, e.Code)
}

// Revoked reports whether the error means the grant is no longer valid.
func (e *TokenError) Revoked() bool {
	return e.Code == "invalid_grant" || e.Status == http.StatusUnauthorized
}

// Client performs authorised SoundCloud requests.
type Client struct {
	cfg      Config
	store    *store.Store
	http     *http.Client
	noFollow *http.Client
	apiURL   *url.URL
}

// New builds a Client with pooled, timeout-bounded HTTP transports.
func New(cfg Config, st *store.Store) (*Client, error) {
	api, err := url.Parse(cfg.APIBase)
	if err != nil || api.Host == "" {
		return nil, fmt.Errorf("invalid API base URL %q", cfg.APIBase)
	}
	tr := &http.Transport{
		Proxy:               http.ProxyFromEnvironment,
		MaxIdleConns:        16,
		MaxIdleConnsPerHost: 8,
		IdleConnTimeout:     60 * time.Second,
		TLSHandshakeTimeout: 10 * time.Second,
		ForceAttemptHTTP2:   true,
	}
	return &Client{
		cfg:    cfg,
		store:  st,
		apiURL: api,
		http:   &http.Client{Transport: tr, Timeout: 20 * time.Second},
		noFollow: &http.Client{
			Transport:     tr,
			Timeout:       15 * time.Second,
			CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
		},
	}, nil
}

// APIHost returns the host[:port] of the SoundCloud API.
func (c *Client) APIHost() string { return c.apiURL.Host }

// AuthorizeURL builds the consent-page URL for a sign-in request.
func (c *Client) AuthorizeURL(state, challenge string) string {
	q := url.Values{}
	q.Set("client_id", c.cfg.ClientID)
	q.Set("redirect_uri", c.cfg.RedirectURI)
	q.Set("response_type", "code")
	q.Set("code_challenge_method", "S256")
	q.Set("code_challenge", challenge)
	q.Set("state", state)
	return c.cfg.AuthBase + "/authorize?" + q.Encode()
}

// URL joins an already-escaped API path with an optional query.
func (c *Client) URL(path string, q url.Values) string {
	u := c.cfg.APIBase + path
	if len(q) > 0 {
		u += "?" + q.Encode()
	}
	return u
}

// TokenSet is the result of a token grant.
type TokenSet struct {
	Access    string
	Refresh   string
	ExpiresIn time.Duration
}

type tokenResponse struct {
	AccessToken  string `json:"access_token"`
	RefreshToken string `json:"refresh_token"`
	ExpiresIn    int64  `json:"expires_in"`
}

func (c *Client) postToken(ctx context.Context, form url.Values) (*TokenSet, error) {
	form.Set("client_id", c.cfg.ClientID)
	form.Set("client_secret", c.cfg.ClientSecret)
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, c.cfg.AuthBase+"/oauth/token", strings.NewReader(form.Encode()))
	if err != nil {
		return nil, err
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	req.Header.Set("Accept", "application/json; charset=utf-8")

	resp, err := c.http.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(io.LimitReader(resp.Body, 1<<20))

	if resp.StatusCode != http.StatusOK {
		var e struct {
			Error string `json:"error"`
		}
		_ = json.Unmarshal(body, &e)
		return nil, &TokenError{Status: resp.StatusCode, Code: e.Error}
	}
	var tr tokenResponse
	if err := json.Unmarshal(body, &tr); err != nil || tr.AccessToken == "" {
		return nil, errors.New("token endpoint returned an invalid payload")
	}
	exp := time.Duration(tr.ExpiresIn) * time.Second
	if exp <= 0 {
		exp = time.Hour
	}
	return &TokenSet{Access: tr.AccessToken, Refresh: tr.RefreshToken, ExpiresIn: exp}, nil
}

// ExchangeCode trades an authorization code (plus PKCE verifier) for tokens.
func (c *Client) ExchangeCode(ctx context.Context, code, verifier string) (*TokenSet, error) {
	form := url.Values{}
	form.Set("grant_type", "authorization_code")
	form.Set("redirect_uri", c.cfg.RedirectURI)
	form.Set("code", code)
	form.Set("code_verifier", verifier)
	return c.postToken(ctx, form)
}

// refreshLocked refreshes tokens; the caller must hold the session's refresh lock.
func (c *Client) refreshLocked(ctx context.Context, s *store.Session, stale string) (string, error) {
	if c.store.ReloadSession(ctx, s, stale) {
		acc, _, _ := s.Tokens()
		return acc, nil
	}
	_, refresh, _ := s.Tokens()
	if refresh == "" {
		c.store.DeleteSession(s.ID)
		return "", ErrSessionRevoked
	}
	form := url.Values{}
	form.Set("grant_type", "refresh_token")
	form.Set("refresh_token", refresh)
	ts, err := c.postToken(ctx, form)
	if err != nil {
		var te *TokenError
		if errors.As(err, &te) && te.Revoked() {
			c.store.DeleteSession(s.ID)
			return "", ErrSessionRevoked
		}
		return "", err
	}
	if ts.Refresh == "" {
		ts.Refresh = refresh
	}
	s.SetTokens(ts.Access, ts.Refresh, time.Now().Add(ts.ExpiresIn))
	_ = c.store.PersistSession(ctx, s)
	return ts.Access, nil
}

func (c *Client) freshToken(ctx context.Context, s *store.Session) (string, error) {
	if acc, _, exp := s.Tokens(); acc != "" && time.Until(exp) > refreshSkew {
		return acc, nil
	}
	s.LockRefresh()
	defer s.UnlockRefresh()
	if acc, _, exp := s.Tokens(); acc != "" && time.Until(exp) > refreshSkew {
		return acc, nil // another request refreshed while we waited
	}
	acc, _, _ := s.Tokens()
	return c.refreshLocked(ctx, s, acc)
}

func (c *Client) forceRefresh(ctx context.Context, s *store.Session, stale string) (string, error) {
	s.LockRefresh()
	defer s.UnlockRefresh()
	if acc, _, _ := s.Tokens(); acc != "" && acc != stale {
		return acc, nil
	}
	return c.refreshLocked(ctx, s, stale)
}

// Request describes one upstream call.
type Request struct {
	Method      string
	URL         string
	Body        []byte
	ContentType string
	NoFollow    bool // return redirects instead of following them
}

func (c *Client) checkURL(raw string) error {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != c.apiURL.Scheme || u.Host != c.apiURL.Host {
		return errors.New("refusing to send credentials to a non-SoundCloud host")
	}
	return nil
}

func (c *Client) send(ctx context.Context, token string, r Request) (*http.Response, error) {
	var body io.Reader
	if len(r.Body) > 0 {
		body = bytes.NewReader(r.Body)
	}
	req, err := http.NewRequestWithContext(ctx, r.Method, r.URL, body)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "OAuth "+token)
	req.Header.Set("Accept", "application/json; charset=utf-8")
	if r.ContentType != "" {
		req.Header.Set("Content-Type", r.ContentType)
	}
	hc := c.http
	if r.NoFollow {
		hc = c.noFollow
	}
	return hc.Do(req)
}

// Do sends an authorised request, refreshing the token proactively and retrying once on 401.
// The caller must close the returned body.
func (c *Client) Do(ctx context.Context, s *store.Session, r Request) (*http.Response, error) {
	if err := c.checkURL(r.URL); err != nil {
		return nil, err
	}
	token, err := c.freshToken(ctx, s)
	if err != nil {
		return nil, err
	}
	resp, err := c.send(ctx, token, r)
	if err != nil || resp.StatusCode != http.StatusUnauthorized {
		return resp, err
	}
	resp.Body.Close()
	token, err = c.forceRefresh(ctx, s, token)
	if err != nil {
		return nil, err
	}
	return c.send(ctx, token, r)
}

// ReadBody reads at most maxResponseBody bytes of an upstream response.
func ReadBody(resp *http.Response) ([]byte, error) {
	return io.ReadAll(io.LimitReader(resp.Body, maxResponseBody))
}
