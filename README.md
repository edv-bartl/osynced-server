# osynced-server

Server and daemon of osynced: simple sync for Obsidian vaults and plain Markdown folders. The server is the
single source of truth and merges line by line. Conflicts end up as a callout in the same
file. Concept and rules are described in [SPEC.md](SPEC.md).

| Part | What |
|---|---|
| `crates/osynced-server` | Server (Rust, SQLite + blob folder) |
| `crates/osyncedd` | Daemon, syncs a plain folder (for machines without Obsidian, e.g. for the AI client) |
| `crates/osynced-proto` | shared API types |
| `crates/osynced-server/plugin-dist/` | built copy of the Obsidian plugin for the starter ZIP |

The Obsidian plugin lives in its own project: **osynced-plugin**.

## Building

```sh
cargo build --release            # target/release/osynced-server, target/release/osyncedd
cargo test                       # merge rules, security, end-to-end with two clients
docker buildx build --platform linux/arm64 -f deploy/Dockerfile -t <image> .
```

**Pull a new plugin version into the server** (for the starter vault):

```sh
scripts/update-plugin.sh            # latest plugin release from GitHub (= catalog version)
scripts/update-plugin.sh 0.3.0      # specific version
scripts/update-plugin.sh --local    # build ../osynced-plugin locally instead
```

Node is only needed to build the plugin, not for the server.

## Server

```sh
OSYNCED_ADMIN_PASSWORD=… osynced-server --data ./data serve --listen 127.0.0.1:8787
```

- **Web interface** at `/`: view notes (Markdown is rendered in the browser), history,
  restore old versions, view and revoke devices.
- **Admin password:** taken from `OSYNCED_ADMIN_PASSWORD`. Without the variable, the server
  generates a random password on first start and writes it to the log **once**. Reset it
  with `osynced-server reset-admin-password`. It can also be changed in the web interface.
- **Web interface security:**
  - Password stored as argon2id hash, login limited to 10 failed attempts per 10 minutes.
  - Cookie `__Host-osynced` (`HttpOnly`, `Secure`, `SameSite=Strict`), session ends after
    8 h of inactivity, at the latest after 7 days.
  - Every change requires a CSRF token, a matching `Origin` header and a JSON body.
  - Strict CSP, HSTS, no embedding in frames.
- The server only speaks HTTP. TLS comes from the reverse proxy or tunnel, which must pass
  WebSockets through (`/v1/<vault>/ws`).
- **History:** Old versions are kept for 40 days (configurable in the web interface or fixed
  via `OSYNCED_KEEP_DAYS`, which then takes precedence). The current version of every file is always kept.
  If a device arrives with a base that is older than that, there is no merge: the server state
  wins, and the device's version is stored in the history as "stale, not applied". New
  files are uploaded normally.
- **Search:** `off` (file names only), `text` (default, exact search over the text) or `index`
  (additionally word search with an FTS5 index). Switchable in the web interface, or fixed via
  `OSYNCED_SEARCH`, which then takes precedence.
- `--no-auto-merge`: never merge automatically. If both sides have changed,
  it always becomes a callout.
- **Backup:** back up the `data/` folder. `backup/osync.db` is an hourly,
  consistent copy of the database, `blobs/` contains every version ever synced.

## Pairing devices (OAuth 2.0 Device Flow, RFC 8628)

No token to type in. The device shows a link
(`https://<server>/pair?user_code=ABCD-EFGH`). You open it, sign in, check the
code and click "Allow". The device then fetches its token by itself.

- Endpoints: `POST /oauth/device_authorization` and `POST /oauth/token`.
- Requests expire after 10 minutes. The token is handed out exactly once.
- Only the device knows the `device_code`. Someone who only has the link cannot fetch the token.

## Daemon (folders without Obsidian)

`osyncedd` keeps a plain folder in sync, e.g. for an AI client or a
machine without Obsidian.

**Quick install** (Linux and macOS, x86_64 and arm64; downloads the matching binary from the
GitHub releases, verifies the SHA-256 checksum, connects the folder and, on Linux, sets up the
systemd user service):

```sh
curl -fsSL https://raw.githubusercontent.com/edv-bartl/osynced-server/main/scripts/install-osyncedd.sh \
  | sh -s -- --server https://osynced.example.com --dir ~/Notes --vault main
```

Without `--server`/`--dir`, only the binary is installed to `~/.local/bin/osyncedd`.

```sh
osyncedd connect ~/Obsidian/main --server https://osynced.example.com   # once: open link, allow
osyncedd run ~/Obsidian/main                                            # keep in sync
osyncedd run ~/Obsidian/main --once                                     # sync once and exit
```

- `connect` creates the folder if it is missing, shows a link for approval in the
  web interface and stores server, vault (`--vault`, default `main`) and token in
  `<folder>/.osynced/` (token with permissions `0600`).
- `run` needs no further arguments afterwards. If a folder is not paired yet, `run`
  pairs it itself and writes the link to the log or journal.
- Uploads changes 1 s after the last write and receives changes immediately via
  WebSocket. If the WebSocket drops, it polls every 30 s. Every 10 minutes it checks the
  whole folder.
- **Existing folders:** Identical files are adopted. Differing Markdown files
  are concatenated on the first sync. The cleanest way is to start with an empty
  folder.
- **Ignore file:** `<folder>/.osyncedignore` uses `.gitignore` syntax (`build/`, `*.log`,
  `!keep.log`, `/only-at-root.md`). Matching files are neither uploaded, downloaded nor
  deleted on either side. The file is local to this device (it starts with a dot, so it is not
  synced). Changes are picked up right away; files that are no longer ignored are then fetched.

### Building the Linux binary

Without Rust on the target machine, via cross-compile in Docker (no emulation):

```sh
docker buildx build -f deploy/Dockerfile.osyncedd-linux --build-arg TARGET=x86_64  --output dist .
docker buildx build -f deploy/Dockerfile.osyncedd-linux --build-arg TARGET=aarch64 --output dist .
```

### As a systemd user service

Runs as a normal user, without root:

```sh
# 1. Install the binary
install -Dm755 osyncedd-x86_64-linux ~/.local/bin/osyncedd

# 2. Connect the folder once (open the link in the browser, compare the code, "Allow")
~/.local/bin/osyncedd connect ~/Obsidian/main --server https://osynced.example.com

# 3. Set up and start the service
install -Dm644 deploy/osyncedd.service ~/.config/systemd/user/osyncedd.service
systemctl --user daemon-reload
systemctl --user enable --now osyncedd

# 4. Keep it running without a logged-in session (once, needs sudo)
sudo loginctl enable-linger $USER
```

Check:

```sh
systemctl --user status osyncedd
journalctl --user -u osyncedd -f      # log, incl. pairing link if needed
```

A different folder: adjust the path in `ExecStart` in `~/.config/systemd/user/osyncedd.service`.
Several folders: copy the file (e.g. `osyncedd-health.service`).

## Plugin

The Obsidian plugin **osynced** is in Obsidian's community catalog
([plugin page](https://obsidian.md/plugins?id=osynced), source code:
[edv-bartl/osynced-plugin](https://github.com/edv-bartl/osynced-plugin)). In Obsidian, go to
Settings → Community plugins, search for "osynced", install it, enter server and vault,
then "Connect".

The web interface shows all options with the matching values under **Devices**, including a
**starter vault** (empty vault with the catalog plugin, server and vault prefilled).
For this, the server contains a copy of the published plugin (`crates/osynced-server/plugin-dist/`),
updated with `scripts/update-plugin.sh [VERSION]` directly from the plugin release.

## Initial setup

- Device 1 brings the existing vault and uploads everything.
- Every further device is best started with an **empty folder** or an
  **identical copy**. Identical files are simply adopted. A file that exists
  on both sides but differs is concatenated according to the rule
  "both start empty".
- Do not run the Obsidian plugin and the daemon on the same folder at the same time.

## Not synced

Anything whose path contains a component with a leading `.`: `.obsidian/`,
`.trash/`, `.git/`, `.DS_Store`. With the daemon, additionally everything matched by
`.osyncedignore` (see above).

## CI/CD

- `.github/workflows/ci.yml`: on every push `cargo fmt --check`, `clippy -D warnings` and all
  tests. On `main` and on tags `v*` additionally the server image for amd64 and arm64 (each
  built natively) to `ghcr.io/<owner>/osynced-server` (tags: `sha-xxxxxxx`, `latest`, version).
- `.github/workflows/release.yml`: on tags `v*` the binaries `osyncedd` and `osynced-server`
  for Linux (x86_64, aarch64; glibc ≥ 2.35) and macOS (aarch64, x86_64) as a GitHub release
  with `SHA256SUMS` and the install script.

Release: `git tag v0.3.0 && git push origin v0.3.0`.

## License

Licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option. Unless explicitly stated otherwise, contributions are accepted under the same
two licenses (as is customary for Rust).
