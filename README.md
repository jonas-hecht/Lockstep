# Lockstep

Personal file sync for a handful of small, important files — above all a KeePass database.
One server in the local network, a KDE tray client for Linux and an Android app.

```
server/          Node 26 + TypeScript (no runtime dependencies), Docker
linux-client/    Rust: KDE tray icon (StatusNotifierItem) + Slint window
android-client/  Kotlin + Jetpack Compose, exposes files to KeePassDX via the system file picker
docs/protocol.md API, validation rules and the sync algorithm (the contract between all three)
test-vectors/    Shared test data every component's test suite runs
assets/          Logo and icon generation
```

<p>
  <img src="docs/screenshots/linux-files.png" width="300" alt="Linux tray window">
  <img src="docs/screenshots/android-files.png" width="300" alt="Android app">
</p>

## How files are protected

> The server never overwrites anything, and a client never replaces a copy it cannot prove is healthy.

- **Versions:** every upload is a new immutable, content-addressed version. Retention: everything from
  30 days, then one per day for a year, then one per month. Deleted files stay restorable for 30 days.
  Any version can be restored from either client.
- **No blind overwrites:** uploads carry the hash they are based on (`If-Match`). If another device changed
  the file in the meantime the server answers `409`, and the client keeps both versions (conflict copy).
- **End-to-end hashes:** client → server and server → client transfers are verified by SHA-256. The server
  stores to a temp file, fsyncs, verifies, then commits. Clients swap files in atomically.
- **KeePass structure check (without the password):** truncated or corrupted `.kdbx` files (KDBX 3.1 and 4)
  are rejected by the server and never uploaded or applied by clients.
- **Android write guard:** KeePassDX saves go to a temp file. Damaged saves never replace the file. If the
  database was updated from another device while it was open, the save becomes a conflict copy instead
  of overwriting the newer version.
- **Local backups:** every local file replaced or deleted by sync is backed up first (newest 20 per file).
  Linux: `~/.local/share/lockstep/backups/`. Android: app storage.
- **Safety stops:** if the Linux sync folder disappears, sync stops instead of deleting files on the server.

Conflict copies are named `Passwords (conflict <device> <date time>).kdbx`. Merge them with
KeePassXC (*Database → Merge from database…*) or KeePassDX (*Merge*), then delete the copy.

## Server

```sh
cd server
cp .env.example .env                               # set LOCKSTEP_PASSWORD
cp docker-compose.example.yml docker-compose.yml   # adjust, then:
docker compose up -d
```

The data lives in the `lockstep-data` volume (SQLite + blobs). Include it in your backups.
Changing the password does not log out existing devices. Revoke them via `DELETE /api/devices/:id`
or by logging out on the device.

Environment (from `.env`): `LOCKSTEP_PASSWORD` (required), `LOCKSTEP_DATA_DIR` (`/data`),
`PORT` (`8080`), `LOCKSTEP_MAX_FILE_SIZE` (100 MiB). Local runs (`npm start`) read `server/.env`
themselves; `ENV_FILE` points to a different file.

### Caddy

```caddy
lockstep.home.lan {
    tls internal
    reverse_proxy lockstep:8080
}
```

Caddy streams `text/event-stream` responses without buffering, so the clients' live change feed
(`/api/events`) works as-is. With other proxies, disable response buffering for that path.

## Linux client

```sh
cd linux-client
./install.sh        # builds, installs to ~/.local/bin, adds menu entry + autostart
~/.local/bin/lockstep &
```

On first start the window opens on *Settings*: server URL, password, device name and sync folder
(default `~/Lockstep`). The device token is stored in KWallet (Secret Service). Then:

- **Left click** on the tray icon: status, files, version history with restore.
- **Middle click**: sync now. **Right click**: menu (open folder, sync now, pause, settings, quit).
- Icon badge: green = up to date, blue = syncing, red = needs attention, grey = paused/offline.

Point KeePassXC at the database inside the sync folder. KeePassXC reloads it automatically when
Lockstep brings in a newer version.

If Caddy's root CA is not in the system trust store (`/usr/local/share/ca-certificates` +
`update-ca-certificates`), add `ca_cert = "/path/to/root.crt"` to `~/.config/lockstep/config.toml`.

Build needs Rust ≥ 1.96 via [rustup](https://rustup.rs) (Debian's packaged Rust is too old) and no `-dev` packages. Runtime: Plasma (or any StatusNotifierItem host), D-Bus.

## Android app

```sh
cd android-client
./gradlew assembleRelease   # or assembleDebug / installDebug
```

Log in with the server URL, the password and a device name. In **KeePassDX** choose
*Open existing database* → *Lockstep* in the file picker. Saves are synced immediately. Before
KeePassDX opens the file, Lockstep fetches the newest version. Background sync also runs every
15 minutes, and every 30 s while the app is open.

The app trusts user-installed CAs (Caddy's internal CA). `http://` URLs are allowed but flagged as
unencrypted (useful for testing only).

On Android 17 and newer the app asks for the *Nearby devices* permission on first start. Android
needs it before an app may connect to anything in the local network. If you deny it, the app can't
reach the server; allow it later under *Settings → Apps → Lockstep → Permissions*.

## Development

```sh
cd server && npm install && npm test && npm run typecheck
cd linux-client && cargo test           # includes an end-to-end test against a real server (needs node)
cd linux-client && cargo run --example screenshot -- /tmp   # renders the window pages to PNG
cd android-client && ./gradlew testDebugUnitTest
node test-vectors/generate.mjs          # regenerates the derived KDBX vectors
assets/make-icons.sh                    # regenerates tray icons (needs `resvg`)
```

Run a dev server without Docker:

```sh
cd server
cp .env.example .env    # set LOCKSTEP_PASSWORD
LOCKSTEP_DATA_DIR=/tmp/lockstep-data npm start
```

For the phone over USB: `adb reverse tcp:8080 tcp:8080` and use `http://localhost:8080`.

## Security notes

Lockstep is built for a trusted home network behind a TLS-terminating reverse proxy. There is a single
password and no login rate limiting, so do not expose the server to the internet. Clients store only a
revocable per-device token (KWallet / Android Keystore), never the password. File contents are not
encrypted by Lockstep itself; KeePass databases are encrypted by KeePass.

The `.kdbx` files in `test-vectors/` are dummy databases (password `testpass`).

## License

[Mozilla Public License 2.0](LICENSE).

The Linux client uses [Slint](https://slint.dev) under its royalty-free license:

<a href="https://slint.dev"><img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" height="60"></a>
