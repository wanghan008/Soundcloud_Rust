package config

import (
	"strings"
	"testing"
	"time"
)

func env(m map[string]string) func(string) string {
	return func(k string) string { return m[k] }
}

func minimalEnv() map[string]string {
	return map[string]string{
		"SC_CLIENT_ID":     "id",
		"SC_CLIENT_SECRET": "secret",
	}
}

func TestLoadMinimalOnlyNeedsCredentials(t *testing.T) {
	c, err := Load(env(minimalEnv()))
	if err != nil {
		t.Fatal(err)
	}
	if c.PublicBaseURL != DefaultPublicBaseURL {
		t.Fatalf("public base = %q, want %q", c.PublicBaseURL, DefaultPublicBaseURL)
	}
	if c.RedirectURI() != "https://motlysuana.org/auth/callback" {
		t.Fatalf("redirect uri = %q", c.RedirectURI())
	}
	if c.Addr != ":8080" || c.SessionTTL != 3650*24*time.Hour || c.LoginTTL != 10*time.Minute || !c.TrustProxy {
		t.Fatalf("unexpected defaults: %+v", c)
	}
	if c.SessionKey == ([32]byte{}) {
		t.Fatal("auto-derived session key must be non-zero")
	}
}

func TestLoadExplicitSessionSecretOverridesDerivedKey(t *testing.T) {
	m1 := minimalEnv()
	c1, _ := Load(env(m1))

	m2 := minimalEnv()
	m2["SESSION_SECRET"] = strings.Repeat("x", 32)
	c2, err := Load(env(m2))
	if err != nil {
		t.Fatal(err)
	}
	if c1.SessionKey == c2.SessionKey {
		t.Fatal("explicit SESSION_SECRET should produce distinct key")
	}
}

func TestLoadRejectsBadConfig(t *testing.T) {
	cases := map[string]func(map[string]string){
		"missing id":       func(m map[string]string) { delete(m, "SC_CLIENT_ID") },
		"missing secret":   func(m map[string]string) { delete(m, "SC_CLIENT_SECRET") },
		"http non-local":   func(m map[string]string) { m["PUBLIC_BASE_URL"] = "http://motlysuana.org" },
		"base with path":   func(m map[string]string) { m["PUBLIC_BASE_URL"] = "https://motlysuana.org/api" },
		"short secret":     func(m map[string]string) { m["SESSION_SECRET"] = "short" },
		"bad session days": func(m map[string]string) { m["SESSION_TTL_DAYS"] = "0" },
		"bad login mins":   func(m map[string]string) { m["LOGIN_TTL_MINUTES"] = "999" },
		"partial upstash":  func(m map[string]string) { m["UPSTASH_REDIS_REST_URL"] = "https://x.upstash.io" },
		"insecure upstash": func(m map[string]string) {
			m["UPSTASH_REDIS_REST_URL"] = "http://x.upstash.io"
			m["UPSTASH_REDIS_REST_TOKEN"] = "tok"
		},
	}
	for name, mutate := range cases {
		m := minimalEnv()
		mutate(m)
		if _, err := Load(env(m)); err == nil {
			t.Errorf("%s: expected error", name)
		}
	}
}

func TestLoadAllowsLocalhostHTTP(t *testing.T) {
	m := minimalEnv()
	m["PUBLIC_BASE_URL"] = "http://127.0.0.1:8080"
	if _, err := Load(env(m)); err != nil {
		t.Fatalf("localhost http should be allowed: %v", err)
	}
}
