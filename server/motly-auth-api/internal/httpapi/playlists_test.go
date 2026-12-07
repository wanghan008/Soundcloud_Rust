package httpapi

import "testing"

func TestValidPlaylistURN(t *testing.T) {
	for _, urn := range []string{"soundcloud:playlists:1", "soundcloud:playlists:123456"} {
		if !playlistURN.MatchString(urn) {
			t.Fatalf("expected valid playlist URN: %s", urn)
		}
	}
	for _, urn := range []string{"", "soundcloud:tracks:1", "soundcloud:playlists:x", "https://example.com"} {
		if playlistURN.MatchString(urn) {
			t.Fatalf("unexpected valid playlist URN: %s", urn)
		}
	}
}

func TestValidPlaylistPayload(t *testing.T) {
	valid := []struct {
		body string
		requireTitle bool
	}{
		{ `{"playlist":{"title":"My playlist","sharing":"private","tracks":[]}}`, true },
		{ `{"playlist":{"title":"Renamed"}}`, false },
		{ `{"playlist":{"tracks":[{"id":1,"urn":"soundcloud:tracks:1"}]}}`, false },
	}
	for _, tc := range valid {
		if err := validPlaylistPayload([]byte(tc.body), tc.requireTitle); err != nil {
			t.Errorf("unexpected validation error for %s: %v", tc.body, err)
		}
	}
	invalid := []string{
		`{}`,
		`{"playlist":[]}`,
		`{"playlist":{"title":""}}`,
		`{"playlist":{"title":42}}`,
	}
	for _, body := range invalid {
		if err := validPlaylistPayload([]byte(body), true); err == nil {
			t.Errorf("expected validation error for %s", body)
		}
	}
}
