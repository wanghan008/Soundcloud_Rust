package pkce

import "testing"

// RFC 7636 Appendix B test vector.
func TestChallengeMatchesRFC7636Vector(t *testing.T) {
	const verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
	const want = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
	if got := Challenge(verifier); got != want {
		t.Fatalf("challenge = %q, want %q", got, want)
	}
}

func TestVerifierLengthAndUniqueness(t *testing.T) {
	a, err := NewVerifier()
	if err != nil {
		t.Fatal(err)
	}
	b, _ := NewVerifier()
	if len(a) != 43 || a == b {
		t.Fatalf("verifier len=%d unique=%v", len(a), a != b)
	}
}
