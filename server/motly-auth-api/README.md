# SoundCloud OAuth Gateway (vendored)

This directory contains the GPL-3.0-licensed OAuth session gateway adapted from
[motly-suana/motly-auth-api](https://github.com/motly-suana/motly-auth-api).

The upstream OAuth PKCE login, encrypted session storage, token refresh and
rate-limiting implementation are retained. This copy adds the playlist API
routes required by Soundcloud_Rust. The gateway is a separate Go service from
the Windows desktop executable.

## Added playlist routes

- `POST /playlists` — create a playlist
- `GET /playlists/{urn}` — read playlist metadata
- `GET /playlists/{urn}/tracks` — read playlist tracks
- `PUT /playlists/{urn}` — rename or replace ordered tracks
- `DELETE /playlists/{urn}` — delete a playlist

All routes require the existing `X-Session-Id` header and use the existing
session refresh and per-session rate limiting. OAuth tokens remain server-side.

## Run and test

Requires Go 1.25 or newer.

```sh
cd server/motly-auth-api
go test ./...
go vet ./...
```

Set `SC_CLIENT_ID` and `SC_CLIENT_SECRET` in the server environment. For
persistent sessions, mount a persistent `DATA_DIR` or configure both
`UPSTASH_REDIS_REST_URL` and `UPSTASH_REDIS_REST_TOKEN`. Set
`PUBLIC_BASE_URL` to the deployed HTTPS origin and register
`<PUBLIC_BASE_URL>/auth/callback` as the SoundCloud OAuth redirect URI.

Build the container with `docker build -t soundcloud-rust-oauth-gateway .`
from this directory. The service listens on port 8080 by default. Put an HTTPS
reverse proxy or Cloudflare Tunnel in front of it.

## Deployment note

Committing this source does not update the existing `motlysuana.org` server.
Deploy this directory to a Go/Docker-capable host, then configure the desktop
build to use that HTTPS gateway. In the GitHub repository, open **Settings →
Secrets and variables → Actions → Variables** and create the repository variable
`SOUNDCLOUD_RUST_OAUTH_GATEWAY` with the origin only, for example
`https://music-api.example.com` (no trailing slash). The Windows Actions build
embeds this origin as the trusted one-click OAuth gateway. Keep the session
store persistent or users will need to sign in again after a restart.
