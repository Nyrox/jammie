# Deploying Jammie

Jammie is one process in one container. The web client is compiled into the server binary,
so there is nothing else to host. A deployment needs four things:

| What | Where | Size | Notes |
|---|---|---|---|
| **Data directory** (`JAMMIE_DATA_DIR`) | persistent volume | small (tens of MB per 10k tracks) | SQLite database `jammie.db` (+ `-wal`/`-shm`), and `tools/` (self-updated yt-dlp). Single writer. |
| **Object storage** | S3 bucket, or a local folder | your library | Audio, artwork and database backups. Content-addressed keys. |
| **Cache** (`JAMMIE_CACHE_DIR`) | any disk; may be wiped | `JAMMIE_CACHE_MAX_GB` (default 20) | Transcodes, originals fetched from S3, artwork sizes, staging for imports and downloads. |
| **Tools** | in the image | | `ffmpeg`/`ffprobe` (required), `yt-dlp` and `deno` (YouTube/SoundCloud/Bandcamp streaming and downloads). |

Run **exactly one replica**. SQLite has one writer, and devices, sessions and jobs live in that
one process. Kubernetes uses a StatefulSet with `replicas: 1`. Expect a short gap during
upgrades.

Three ways to run it:

1. [Docker Compose with MinIO](#1-docker-compose) (a single machine or home server)
2. [Kubernetes](#2-kubernetes)
3. [A plain binary](#3-plain-binary) (no containers)

Read [Public URL and reverse proxies](#public-url-and-reverse-proxies) whatever you pick:
most first-day problems come from there.

---

## Building the image

```sh
docker build -t jammie:0.1.0 .
```

The multi-stage `Dockerfile` does the following:

1. Builds the web client.
2. Builds the server with cargo-chef layer caching.
3. Produces a Debian trixie runtime image with ffmpeg, yt-dlp, deno and tini.
4. Runs as uid/gid `10001` with `/data` and `/cache` as volumes.
5. Includes a `HEALTHCHECK` on `/healthz`.

Build arguments:

| Arg | Default | |
|---|---|---|
| `RUST_VERSION` | `1.100.1` | toolchain used for the build |
| `NODE_VERSION` | `24` | web build |
| `YTDLP_VERSION` | `latest` | pin a release tag (e.g. `2026.12.06`) for reproducible images |
| `DENO_VERSION` | `v2.5.6` | JavaScript runtime yt-dlp uses for YouTube |

For other architectures (amd64 and arm64 are supported):

```sh
docker buildx build --platform linux/amd64,linux/arm64 -t registry.example.com/jammie:0.1.0 --push .
```

The Rust build under QEMU emulation is slow. Native builders per architecture are much faster.

---

## 1. Docker Compose

`deploy/docker-compose.yml` runs Jammie with MinIO as its S3 store:

- `minio-init` creates the `jammie` bucket once.
- Jammie listens on port 8080.
- The MinIO console is at `http://127.0.0.1:9001`, on this machine only.

```sh
cd deploy
cp jammie.env.example jammie.env      # optional Jammie settings; never commit it
printf 'MINIO_ROOT_USER=jammie\nMINIO_ROOT_PASSWORD=%s\n' "$(openssl rand -hex 24)" > .env
docker compose up -d --build
docker compose logs -f jammie
```

Then open **http://127.0.0.1:8080** and create the owner account. To skip the setup screen, set
`JAMMIE_OWNER_USERNAME`/`JAMMIE_OWNER_PASSWORD` in `jammie.env`.

Before using it for real:

- **MinIO password.** `deploy/.env` (the `printf` line above) holds `MINIO_ROOT_USER` and
  `MINIO_ROOT_PASSWORD`. Compose reads it for variable substitution, and both MinIO and Jammie
  pick the values up. Without it, the default password `change-me-please` is used. Create it
  before the first start, because MinIO keeps the first credentials it sees. `.env` is
  git-ignored.
- **Set the public URL.** If you open Jammie at anything other than `http://127.0.0.1:8080` (a
  LAN IP, a hostname, HTTPS through a proxy), set `JAMMIE_PUBLIC_URL` in `.env` to exactly that
  URL.
- **Choose who can reach port 8080.** `"8080:8080"` listens on every interface. Use
  `"127.0.0.1:8080:8080"` if only a local reverse proxy should reach it.
- **Server-side folder import.** `./import` (or `JAMMIE_IMPORT_DIR`) is mounted read-only at
  `/import` and offered under Import → Server folder.

Volumes: `data` (SQLite), `cache` (disposable), `minio` (your media). Back up `minio` and `data`.

Upgrade: `git pull && docker compose up -d --build`.

---

## 2. Kubernetes

Manifests are in `deploy/kubernetes` (kustomize):

| File | What |
|---|---|
| `namespace.yaml` | namespace `jammie` |
| `configmap.yaml` | non-secret configuration (public URL, S3 endpoint/bucket, cache size, backups, logging) |
| `secret.example.yaml` | **template only**, not applied by kustomize: S3 keys, optional owner account |
| `statefulset.yaml` | 1 replica, 5 GiB PVC for `/data`, `emptyDir` for `/cache` (25 GiB) and `/tmp`, probes, non-root, read-only root filesystem |
| `service.yaml` | ClusterIP on port 80 → 8080 |
| `ingress.yaml` | ingress-nginx with TLS, no body-size limit, long timeouts, buffering off |

Steps:

1. **Push the image** to a registry the cluster can pull from. Set `images[0].newName`/`newTag`
   in `kustomization.yaml`.
2. **Create the bucket** in your S3 service. The key needs `s3:GetObject`, `s3:PutObject`,
   `s3:DeleteObject` and `s3:ListBucket` on it. `jammie check` and `/readyz` verify the access.
3. **Edit `configmap.yaml`:**
   - `JAMMIE_PUBLIC_URL`: the HTTPS URL users will open.
   - `JAMMIE_S3_ENDPOINT`: remove it for AWS.
   - `JAMMIE_S3_REGION` and `JAMMIE_S3_BUCKET`.
4. **Create the secret.** Use your secret manager, or:
   ```sh
   kubectl create namespace jammie
   kubectl -n jammie create secret generic jammie \
     --from-literal=JAMMIE_S3_ACCESS_KEY_ID=… \
     --from-literal=JAMMIE_S3_SECRET_ACCESS_KEY=…
   ```
5. **Edit `ingress.yaml`:** set the host, the TLS secret and the ingress class. With
   cert-manager, add its issuer annotation.
6. **Apply and watch:**
   ```sh
   kubectl apply -k deploy/kubernetes
   kubectl -n jammie rollout status statefulset/jammie
   kubectl -n jammie logs -f statefulset/jammie
   ```
7. Open the public URL and create the owner account.

Notes:

- **The PVC is effectively disposable.** If the database file is missing at start-up, the newest
  backup is restored from the bucket (see [Backups](#backups-and-restore)). The startup probe
  allows 5 minutes for that.
- **`emptyDir` cache.** A restarted pod refills its cache from S3 on demand. If cache hits matter
  more to you than node disk, use a PVC instead.
- **Memory.** The 2 GiB limit covers ffmpeg transcodes and imports. Raise it for large batch
  imports. Fewer analysis workers (`JAMMIE_WORKERS_ANALYSIS`) also lower the peak.
- **Other ingress controllers** need the same things: websockets on `/api/v1/ws`, no request
  body limit (uploads), no response buffering (streaming), and read/send timeouts of at least
  an hour (the websocket and long downloads).

---

## 3. Plain binary

```sh
cd web && pnpm install --frozen-lockfile && pnpm build && cd ..   # build the web client first
cargo build --release -p jammie-server                             # embeds web/dist
./target/release/jammie check
./target/release/jammie serve
```

Building the web client first matters. The binary embeds `web/dist` at compile time, and a
build without it serves no UI. `JAMMIE_WEB_DIR` can point at a directory to serve instead.

You need `ffmpeg` and `ffprobe` on `PATH`, or set `JAMMIE_FFMPEG`/`JAMMIE_FFPROBE`. For
YouTube, SoundCloud and Bandcamp you also need `yt-dlp` and `deno`.

Relative paths resolve against the **working directory**. With no configuration, everything
lands in `./data`: the database, `./data/media` for local storage, and `./data/cache`. Starting
the server from a different folder gives you a fresh, empty instance. Set `JAMMIE_DATA_DIR` to an
absolute path for anything long-lived.

As a systemd service:

```ini
[Service]
User=jammie
Environment=JAMMIE_DATA_DIR=/var/lib/jammie
Environment=JAMMIE_CACHE_DIR=/var/cache/jammie
Environment=JAMMIE_PUBLIC_URL=https://music.example.com
EnvironmentFile=-/etc/jammie/jammie.env
ExecStart=/usr/local/bin/jammie serve
Restart=on-failure
```

### Local development

Two terminals, from the repository root:

```sh
cargo run                        # backend on :8080, data in ./data
cd web && pnpm dev               # Vite on :5173, proxies /api and the websocket to :8080
```

`JAMMIE_BACKEND` points Vite somewhere else. Open the Vite URL; the proxy keeps the browser
origin, so the server's same-origin check passes. `pnpm test:e2e` runs the Playwright suite
against its own server and ports, with throwaway data.

---

## Public URL and reverse proxies

`JAMMIE_PUBLIC_URL` is the address users type, for example `https://music.example.com`. It is
used for these things:

- **OAuth redirect URIs** (Spotify, Last.fm). The URIs are
  `<public URL>/api/v1/integrations/{spotify|lastfm}/callback`, and Settings →
  Integrations shows the exact values to register.
- **The `Secure` flag on cookies**, which is on automatically for `https://` URLs
  (`JAMMIE_SECURE_COOKIES` overrides it).
- **Accepting signed-in requests.** Cookie-authenticated changes and the websocket must come from
  one of these origins, otherwise the server answers `403 cross-origin request rejected`:
  - the request's own `Host`;
  - the first `X-Forwarded-Host`;
  - `JAMMIE_PUBLIC_URL`;
  - anything listed in `JAMMIE_ALLOWED_ORIGINS`.

  If a proxy rewrites `Host` and doesn't send `X-Forwarded-Host`, list the public origin in
  `JAMMIE_ALLOWED_ORIGINS`. The server never sends CORS headers. Native apps use bearer tokens
  and aren't affected.

Spotify only accepts `https://` redirect URIs or `http://127.0.0.1:<port>`, never
`http://localhost`.

### `localhost` or `127.0.0.1` without HTTPS

Both reach the same server, but neither works for everything:

| | `http://localhost:8080` | `http://127.0.0.1:8080` |
|---|---|---|
| YouTube in the embedded player (instant start) | Plays | Most music refused (error 150), falls back to the slower server stream |
| Connecting Spotify | Refused by Spotify | Works |

YouTube won't play most label music (auto-generated "Topic" uploads) in an embedded player on a
page served from a bare IP address. The same videos play from `localhost`, any `*.localhost` name
(e.g. `http://jammie.localhost:8080`, which Chrome resolves to this machine) or a real domain.
Over HTTPS on a real domain, both work.

For daily use without HTTPS, open **`http://localhost:8080`**. To connect Spotify, open
`http://127.0.0.1:8080` once, with `JAMMIE_PUBLIC_URL=http://127.0.0.1:8080`, and connect it in
Settings → Integrations. Sessions are stored per address, so you sign in separately at each one.

nginx:

```nginx
server {
  listen 443 ssl;
  server_name music.example.com;
  client_max_body_size 0;               # uploads
  proxy_buffering off;                  # streaming
  proxy_request_buffering off;
  proxy_read_timeout 1h;
  proxy_send_timeout 1h;
  location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header Upgrade $http_upgrade;       # websocket
    proxy_set_header Connection $connection_upgrade;
  }
}
# in the http block:
map $http_upgrade $connection_upgrade { default upgrade; '' close; }
```

Caddy (handles websockets, streaming and forwarded headers by default):

```
music.example.com {
  reverse_proxy 127.0.0.1:8080 {
    flush_interval -1
  }
}
```

---

## Storage

**Local folder** (`JAMMIE_STORAGE=fs`) is the default when `JAMMIE_S3_BUCKET` is unset. Objects
go under `JAMMIE_FS_ROOT`, which defaults to `<data dir>/media`. It suits single-machine setups
and development.

**S3** (`JAMMIE_STORAGE=s3`) is the default when `JAMMIE_S3_BUCKET` is set. It works with AWS,
MinIO, Garage, Ceph, Backblaze B2, Cloudflare R2 and other S3-compatible services. Path-style
addressing is on automatically when a custom endpoint is set. `JAMMIE_S3_PREFIX` lets several
things share a bucket.

Both use the same layout, keyed by the SHA-256 of the content:

```
audio/<h0h1>/<h2h3>/<sha256>.<ext>
art/<h0h1>/<sha256>.<ext>
backups/jammie-<timestamp>.db
```

All metadata lives in SQLite; the objects mean nothing without the database. To move a library
from a local folder to S3:

1. Stop Jammie.
2. Copy the tree with the keys unchanged, e.g. `mc mirror ./data/media myminio/jammie`, or
   `aws s3 sync`.
3. Switch the environment to S3.
4. Run `jammie check` and play a few tracks.

**Presigned redirects** (`JAMMIE_S3_REDIRECT=true`) send clients to S3 directly instead of
proxying audio through Jammie. This saves bandwidth on the pod. The bucket then needs a CORS rule
that allows `GET` from your public URL, because the web player reads audio through Web Audio.
It is off by default.

---

## First start

1. Open the public URL and create the owner account. Alternatively, set
   `JAMMIE_OWNER_USERNAME`/`JAMMIE_OWNER_PASSWORD`; they are used only when no owner exists yet,
   so you can remove them afterwards.
2. Settings → Integrations: connect Spotify and Last.fm through their sign-in pages, and paste
   the rest (Discogs token, AcoustID key, Bandcamp/RYM cookies). SoundCloud works without setup;
   to use your likes and private playlists, paste its `oauth_token` cookie there too.
   - The integration environment variables in `jammie.env.example` only fill **empty** settings
     at start-up. After that the UI wins, so change keys in the UI.
3. Import: upload files, pick a server folder (`JAMMIE_IMPORT_ROOTS`), or connect Jellyfin.

`jammie check` verifies configuration, database, storage and tools, then exits:

```
database: ok (/data/jammie.db)
storage:  ok (s3)
ffmpeg:   7.1.1
ffprobe:  7.1.1
yt-dlp:   2026.12.06
```

---

## Backups and restore

- Every `JAMMIE_BACKUP_INTERVAL_HOURS` (default 6), Jammie writes a consistent snapshot of the
  database (`VACUUM INTO`) to `backups/` in object storage. It keeps the newest
  `JAMMIE_BACKUP_KEEP` (default 14).
- Settings → Maintenance → **Back up database now** creates one on demand and lists the
  existing ones. The API equivalents are `POST /api/v1/admin/backup` and `GET /api/v1/admin/backups`.
- **Automatic restore:** if `jammie.db` is missing at start-up and `JAMMIE_BACKUP_RESTORE` is on
  (the default), the newest backup is downloaded first. Losing the data volume costs at most the
  last backup interval.
- **Restoring an older backup:**
  1. Stop Jammie.
  2. Move `jammie.db`, `jammie.db-wal` and `jammie.db-shm` out of the data directory.
  3. Download the backup you want from `backups/` and save it as `<data dir>/jammie.db`.
  4. Start Jammie.
- **Backups contain secrets.** API keys, OAuth tokens, cookies and the Jellyfin access token kept
  with import jobs are all in the database, so protect the bucket accordingly.
- **Local storage keeps backups on the same disk as the database.** That is not a real backup:
  copy the data directory and the media folder somewhere else as well.

---

## Upgrades

1. Take a backup (Settings → Maintenance).
2. Deploy the new image or binary and restart.

Database migrations run automatically at start-up and are forward-only. To roll back past a
migration, restore the backup taken before the upgrade, together with the old version.

On Kubernetes the StatefulSet replaces the pod in place, so expect a short gap. Clients
reconnect on their own and replay any offline changes.

yt-dlp has to keep up with site changes:

- With `JAMMIE_YTDLP_AUTO_UPDATE=true` (set in the Docker image), Jammie checks GitHub at start-up
  and daily, and installs a newer release into `<data dir>/tools`.
- Settings → Integrations can update it on demand.
- A copy in `tools/` takes precedence over the image's version.

---

## Health, logs and operations

| | |
|---|---|
| `GET /healthz` | process is up (liveness) |
| `GET /readyz` | database answers and storage is reachable (readiness; `503` with the reason otherwise) |
| `JAMMIE_LOG_FORMAT=json` | one JSON object per line (set in the image) |
| `JAMMIE_LOG` | tracing filter, e.g. `info`, `debug`, `info,jammie=debug`. Falls back to `RUST_LOG`; default `info,tower_http=warn,hyper=warn,reqwest=warn`. |

Admin commands run against the same environment as the server:

```sh
jammie check                          # verify config, DB, storage and tools
jammie reset-password 'new password'  # owner password
jammie revoke-all                     # sign every device out
jammie openapi > openapi.json         # API description

docker compose exec jammie jammie reset-password '…'
kubectl -n jammie exec statefulset/jammie -- jammie reset-password '…'
```

---

## Configuration reference

All configuration is environment variables. Runtime preferences and integration credentials are
stored in the database and edited in Settings.

| Variable | Default | |
|---|---|---|
| `JAMMIE_LISTEN` | `0.0.0.0:8080` | bind address |
| `JAMMIE_PUBLIC_URL` | — | externally visible base URL (see above) |
| `JAMMIE_ALLOWED_ORIGINS` | — | extra origins allowed to make signed-in changes, comma-separated `scheme://host[:port]`; a malformed entry stops start-up |
| `JAMMIE_SECURE_COOKIES` | on if the public URL is `https://` | `Secure` flag on the session cookie |
| `JAMMIE_DATA_DIR` | `./data` | SQLite database and `tools/` |
| `JAMMIE_CACHE_DIR` | `<data>/cache` | disposable cache |
| `JAMMIE_CACHE_MAX_GB` | `20` | soft cache limit |
| `JAMMIE_STORAGE` | `s3` if a bucket is set, else `fs` | `fs` or `s3` |
| `JAMMIE_FS_ROOT` | `<data>/media` | local storage folder |
| `JAMMIE_S3_BUCKET` | — | bucket name |
| `JAMMIE_S3_ENDPOINT` (`AWS_ENDPOINT_URL`) | AWS | e.g. `http://minio:9000` |
| `JAMMIE_S3_REGION` (`AWS_REGION`) | `us-east-1` | |
| `JAMMIE_S3_ACCESS_KEY_ID` / `JAMMIE_S3_SECRET_ACCESS_KEY` (`AWS_*`) | — | credentials |
| `JAMMIE_S3_PATH_STYLE` | on with a custom endpoint | path-style addressing |
| `JAMMIE_S3_PREFIX` | — | key prefix inside the bucket |
| `JAMMIE_S3_REDIRECT` | `false` | presigned redirects for media (needs bucket CORS) |
| `JAMMIE_OWNER_USERNAME` / `JAMMIE_OWNER_PASSWORD` | — | create the owner on first start |
| `JAMMIE_IMPORT_ROOTS` | — | server folders the folder importer may read (`:`-separated; `;` on Windows) |
| `JAMMIE_BACKUP_INTERVAL_HOURS` | `6` | `0` disables scheduled backups |
| `JAMMIE_BACKUP_KEEP` | `14` | snapshots retained |
| `JAMMIE_BACKUP_RESTORE` | `true` | restore the newest backup when the database is missing |
| `JAMMIE_WORKERS_DOWNLOAD` | `3` | concurrent downloads |
| `JAMMIE_WORKERS_ANALYSIS` | cores / 2 | concurrent analysis/transcode jobs |
| `JAMMIE_WORKERS_GENERAL` | `4` | other background jobs |
| `JAMMIE_FFMPEG` / `JAMMIE_FFPROBE` / `JAMMIE_YTDLP` | from `PATH` | tool paths |
| `JAMMIE_YTDLP_AUTO_UPDATE` | `false` (`true` in the image) | keep yt-dlp current (see Upgrades) |
| `JAMMIE_WEB_DIR` | embedded | serve the web client from a folder |
| `JAMMIE_HTTP_CONTACT` | — | contact appended to the HTTP user agent (MusicBrainz etiquette) |
| `JAMMIE_MILKDROP_URL` | GitHub | where the visualizer's MilkDrop presets come from (see below) |
| `JAMMIE_LOG` / `JAMMIE_LOG_FORMAT` | see above | logging |

### Visualizer presets

The web client's MilkDrop visualizer uses the presets of projectM's
[Cream of the Crop](https://github.com/projectM-visualizer/presets-cream-of-the-crop) pack
(about 9,800 presets, pinned to one commit). Jammie doesn't ship them. The server downloads them
the first time they're needed: the preset list from the GitHub API (one request) and each preset
from `raw.githubusercontent.com` the first time someone shows it. Both are kept in the disk
cache. The browser converts presets for WebGL itself and keeps them in IndexedDB, so a preset it
has shown before loads without asking the server.

Without access to GitHub, set `JAMMIE_MILKDROP_URL`:

- **A local checkout** (air-gapped setups): `git clone https://github.com/projectM-visualizer/presets-cream-of-the-crop`
  somewhere the server can read, then `JAMMIE_MILKDROP_URL=/srv/milkdrop-presets`. The server
  lists the folder itself, any commit works, and files are read directly instead of being cached.
- **A mirror over HTTP(S)**: a static copy of the pack at commit
  `0180df21f5e0bd39b9060cc5de420ed2f1f9e509`, plus the GitHub tree listing for that commit saved
  as `tree.json` next to it (`curl -o tree.json 'https://api.github.com/repos/projectM-visualizer/presets-cream-of-the-crop/git/trees/0180df21f5e0bd39b9060cc5de420ed2f1f9e509?recursive=1'`).
  Then set `JAMMIE_MILKDROP_URL=https://mirror.example/presets`.

The presets were made by many people, credited in their file names. The pack has no formal
license: its note (served at `/api/v1/visualizer/license` and linked in the visualizer) assumes
they're in the public domain and asks authors who object to contact the projectM team.

Integration credentials can be seeded from the environment; they only fill empty settings:

- **Stored as secrets:** `JAMMIE_SPOTIFY_CLIENT_SECRET`, `JAMMIE_SOUNDCLOUD_OAUTH_TOKEN`, `JAMMIE_BANDCAMP_IDENTITY_COOKIE`, `JAMMIE_LASTFM_API_SECRET`,
  `JAMMIE_ACOUSTID_API_KEY`, `JAMMIE_DISCOGS_TOKEN`, `JAMMIE_RYM_COOKIE`.
- **Stored as public settings:** `JAMMIE_SPOTIFY_CLIENT_ID`, `JAMMIE_LASTFM_API_KEY`.

---

## Troubleshooting

| Symptom | Cause / fix |
|---|---|
| `403 cross-origin request rejected` on saves, imports or the websocket | The browser's origin isn't the server's. Set `JAMMIE_PUBLIC_URL` to the URL you actually open, have the proxy send `X-Forwarded-Host`, or add the origin to `JAMMIE_ALLOWED_ORIGINS`. |
| Sign-in succeeds but you're immediately signed out | `Secure` cookies over plain HTTP: the public URL says `https://` but you opened `http://`, or `JAMMIE_SECURE_COOKIES=true` without TLS. |
| Library is empty after a restart | Different working directory with a relative `JAMMIE_DATA_DIR`, or a different storage setting. `jammie check` prints the database path and storage kind. |
| `/readyz` says `storage: …` | Wrong endpoint, bucket, keys or path style. The message comes from the S3 client. |
| Spotify sign-in fails with "invalid redirect URI" | Register the exact URI shown in Settings → Integrations. Spotify refuses `http://localhost`; use `http://127.0.0.1` or HTTPS. |
| YouTube songs don't start instantly; the browser console says "YouTube won't embed … (error 150)" | You opened Jammie at an IP address such as `http://127.0.0.1:8080`. YouTube refuses to embed most music there. Use `http://localhost:8080` or a domain name. See [localhost or 127.0.0.1](#localhost-or-127001-without-https). |
| YouTube/SoundCloud playback or downloads fail | yt-dlp is out of date: update it in Settings → Integrations, or let auto-update run. YouTube also needs `deno`. |
| Imports or transcodes fail with "ffmpeg not found" | Install ffmpeg or set `JAMMIE_FFMPEG`/`JAMMIE_FFPROBE`. The image includes both. |
| Pod restarts during large imports | Memory limit. Raise it, or lower `JAMMIE_WORKERS_ANALYSIS`. |
