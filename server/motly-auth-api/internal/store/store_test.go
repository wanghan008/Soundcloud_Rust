package store

import (
	"path/filepath"
	"testing"
	"time"
)

func newTestStore() (*Store, *time.Time) {
	st := New(10*time.Minute, 24*time.Hour)
	now := time.Unix(1_700_000_000, 0)
	st.now = func() time.Time { return now }
	return st, &now
}

func TestLoginLifecycleIsOneShot(t *testing.T) {
	st, _ := newTestStore()
	if err := st.AddLogin("state1", "verifier1"); err != nil {
		t.Fatal(err)
	}
	if got := st.PollLogin("state1"); got.Status != StatusPending {
		t.Fatalf("status = %s", got.Status)
	}
	v, ok := st.ClaimLogin("state1")
	if !ok || v != "verifier1" {
		t.Fatalf("claim = %q %v", v, ok)
	}
	if _, ok := st.ClaimLogin("state1"); ok {
		t.Fatal("a login must only be claimable once (callback replay)")
	}
	st.CompleteLogin("state1", "sid")
	got := st.PollLogin("state1")
	if got.Status != StatusCompleted || got.SessionID != "sid" {
		t.Fatalf("poll = %+v", got)
	}
	if again := st.PollLogin("state1"); again.Status != StatusExpired || again.SessionID != "" {
		t.Fatalf("session id must be delivered once, got %+v", again)
	}
}

func TestLoginExpiryAndFailure(t *testing.T) {
	st, now := newTestStore()
	_ = st.AddLogin("a", "v")
	*now = now.Add(11 * time.Minute)
	if _, ok := st.ClaimLogin("a"); ok {
		t.Fatal("expired login must not be claimable")
	}
	if got := st.PollLogin("a"); got.Status != StatusExpired {
		t.Fatalf("status = %s", got.Status)
	}

	_ = st.AddLogin("b", "v")
	st.FailLogin("b", "access_denied")
	if got := st.PollLogin("b"); got.Status != StatusFailed || got.Error != "access_denied" {
		t.Fatalf("poll = %+v", got)
	}
}

func TestSessionIdleExpiry(t *testing.T) {
	st, now := newTestStore()
	sess, err := st.CreateSession("acc", "ref", time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := st.GetSession(sess.ID); !ok {
		t.Fatal("fresh session must be found")
	}
	*now = now.Add(25 * time.Hour)
	if _, ok := st.GetSession(sess.ID); ok {
		t.Fatal("idle session must expire")
	}
}

func TestPersistenceRoundTripAndWrongKey(t *testing.T) {
	st, _ := newTestStore()
	sess, _ := st.CreateSession("acc-1", "ref-1", time.Hour)
	path := filepath.Join(t.TempDir(), "sessions.enc")
	key := [32]byte{1, 2, 3}
	if err := st.SaveFile(path, key); err != nil {
		t.Fatal(err)
	}

	restored, _ := newTestStore()
	if err := restored.LoadFile(path, key); err != nil {
		t.Fatal(err)
	}
	got, ok := restored.GetSession(sess.ID)
	if !ok {
		t.Fatal("session should survive a restart")
	}
	if acc, ref, _ := got.Tokens(); acc != "acc-1" || ref != "ref-1" {
		t.Fatalf("tokens = %q %q", acc, ref)
	}

	other, _ := newTestStore()
	if err := other.LoadFile(path, [32]byte{9}); err == nil {
		t.Fatal("loading with a different key must fail")
	}
	missing, _ := newTestStore()
	if err := missing.LoadFile(filepath.Join(t.TempDir(), "none"), key); err != nil {
		t.Fatalf("missing file must not be an error: %v", err)
	}
}

func TestCursorCacheIsBounded(t *testing.T) {
	st, _ := newTestStore()
	sess, _ := st.CreateSession("a", "r", time.Hour)
	for i := 0; i < maxCursors*2; i++ {
		sess.SetCursor(string(rune('a'+i%26))+time.Duration(i).String(), "x")
	}
	sess.curMu.Lock()
	n := len(sess.cursors)
	sess.curMu.Unlock()
	if n > maxCursors {
		t.Fatalf("cursor cache grew to %d", n)
	}
}
