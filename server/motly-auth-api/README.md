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

## Deploy on Fly.io

The repository includes `fly.toml` and a manual GitHub Actions deployment
workflow. The service is configured for the Tokyo region (`nrt`), HTTPS,
a single 512 MB shared-CPU Machine, and a 1 GB persistent volume mounted at
`/data`. A single Machine is intentional: Fly Volumes are local to one
Machine, and the encrypted session snapshot must remain on that volume.

### One-time setup

1. Create/sign in to a Fly.io account and install `flyctl`.
2. From the repository root, create a unique Fly app name (Fly app names are
   globally unique):
   ```powershell
   fly auth login
   fly apps create YOUR_UNIQUE_APP_NAME
   ```
3. Edit `server/motly-auth-api/fly.toml` and replace
   `replace-with-your-unique-soundcloud-gateway-name` with that exact app name.
4. Set the SoundCloud app credentials and public callback origin as Fly secrets:
   ```powershell
   fly secrets set SC_CLIENT_ID="YOUR_SOUNDCLOUD_CLIENT_ID" SC_CLIENT_SECRET="YOUR_SOUNDCLOUD_CLIENT_SECRET" PUBLIC_BASE_URL="https://YOUR_UNIQUE_APP_NAME.fly.dev" --app YOUR_UNIQUE_APP_NAME
   ```
   Do not commit these values or paste them into chat.
5. In your SoundCloud app's redirect/callback URL settings, register
   `https://YOUR_UNIQUE_APP_NAME.fly.dev/auth/callback`.
6. Create an app-scoped deploy token and save it in GitHub:
   ```powershell
   fly tokens create deploy -a YOUR_UNIQUE_APP_NAME
   ```
   Copy the generated token into GitHub repository **Settings → Secrets and
   variables → Actions → Secrets** as `FLY_API_TOKEN`. Do not put it in a
   repository variable or source file.
7. In GitHub **Settings → Secrets and variables → Actions → Variables**, set
   `SOUNDCLOUD_RUST_OAUTH_GATEWAY` to
   `https://YOUR_UNIQUE_APP_NAME.fly.dev` (origin only, no trailing slash).
8. Open **Actions → Deploy OAuth Gateway to Fly.io → Run workflow** and start
   the manual deployment. The `gateway_data` volume is created from the
   `initial_size` setting on the first deploy.

Check the deployment with:

```powershell
fly status --app YOUR_UNIQUE_APP_NAME
fly logs --app YOUR_UNIQUE_APP_NAME
```

Then open `https://YOUR_UNIQUE_APP_NAME.fly.dev/healthz`; it should return
HTTP 200. The SoundCloud callback must be registered before testing one-click
login. After the gateway is healthy, run the Windows EXE build workflow again
so the client embeds the new gateway origin.

For later gateway updates, push changes to this branch and manually run the
same Fly deployment workflow. Fly.io's `fly.toml` controls the image build,
HTTPS service, health check, volume mount and Machine size. See the
[Fly app configuration docs](https://fly.io/docs/reference/configuration/)
and [Fly secrets docs](https://fly.io/docs/apps/secrets/).

## Important

Committing this source does not update the existing `motlysuana.org` server.
The Fly.io workflow is currently on the `feat/playlist-gateway` branch.
GitHub only enables the **Run workflow** button after a `workflow_dispatch`
workflow exists on the repository's default branch, so merge this branch into
`main` before the first manual Fly deployment. The workflow can then deploy
the selected branch from the Actions page.

After Fly is healthy, set the Actions variable
`SOUNDCLOUD_RUST_OAUTH_GATEWAY` to the Fly HTTPS origin and run the Windows
build workflow again. The desktop build embeds this origin as the trusted
one-click OAuth gateway. Keep the `/data` volume attached; deleting it or
changing the SoundCloud client secret (which derives the encryption key when
`SESSION_SECRET` is unset) will invalidate stored sessions.
