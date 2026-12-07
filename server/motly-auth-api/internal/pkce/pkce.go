// Package pkce implements RFC 7636 helpers plus a CSPRNG token generator.
package pkce

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
)

// RandomToken returns nBytes of CSPRNG output encoded as unpadded base64url.
func RandomToken(nBytes int) (string, error) {
	b := make([]byte, nBytes)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(b), nil
}

// NewVerifier returns a 43-character code_verifier (256 bits of entropy).
func NewVerifier() (string, error) { return RandomToken(32) }

// Challenge derives the S256 code_challenge for a verifier.
func Challenge(verifier string) string {
	sum := sha256.Sum256([]byte(verifier))
	return base64.RawURLEncoding.EncodeToString(sum[:])
}
