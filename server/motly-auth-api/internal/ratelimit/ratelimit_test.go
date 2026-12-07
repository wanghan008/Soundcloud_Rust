package ratelimit

import (
	"testing"
	"time"
)

func TestBurstThenRefill(t *testing.T) {
	l := New(60, 3) // 1 token/second, burst 3
	now := time.Unix(1_000, 0)
	l.now = func() time.Time { return now }

	for i := 0; i < 3; i++ {
		if !l.Allow("a") {
			t.Fatalf("request %d should pass within burst", i)
		}
	}
	if l.Allow("a") {
		t.Fatal("4th immediate request must be limited")
	}
	if !l.Allow("b") {
		t.Fatal("other keys must be independent")
	}
	now = now.Add(1100 * time.Millisecond)
	if !l.Allow("a") {
		t.Fatal("token should have refilled after ~1s")
	}
	if l.Allow("a") {
		t.Fatal("only one token should have refilled")
	}
}

func TestMaxBucketsCapsMemoryGrowth(t *testing.T) {
	l := New(60, 1)
	now := time.Unix(2_000, 0)
	l.now = func() time.Time { return now }

	for i := 0; i < maxBuckets+500; i++ {
		key := string(rune('a'+i%26)) + "_" + time.Duration(i).String()
		l.Allow(key)
	}
	l.mu.Lock()
	got := len(l.buckets)
	l.mu.Unlock()
	if got > maxBuckets {
		t.Fatalf("buckets grew to %d, max allowed %d", got, maxBuckets)
	}
	if l.Allow("") {
		t.Fatal("empty key must be rejected")
	}
}
