# Lockstep protocol

This document is the contract between the server (`server/`), the Linux client
(`linux-client/`), the Android client (`android-client/`) and the read-only web
client (`server/web/`). Shared test data lives in `test-vectors/`; the server and
the two syncing clients run it in their test suites.

## Guiding rule

> The server never overwrites anything, and a client never replaces a copy it
> cannot prove is healthy.

## Concepts

- **File**: identified by its name. The namespace is flat (no folders).
- **Version**: immutable snapshot of a file. Content is stored by SHA-256.
  A version is either content (`sha256` set) or a deletion tombstone
  (`deleted: true`).
- **Head**: the newest version of a file. A file whose head is a tombstone is
  *deleted*; it stays listed (with `deleted: true`) until retention purges it.
- **Hash**: lowercase hex SHA-256 of the file content. Used as ETag and as the
  optimistic-concurrency token.

### File names

Valid names: 1–200 UTF-8 bytes, no `/`, `\`, NUL or other control characters,
not `.` or `..`, must not start with `.` and must not end with `~`, ` ` or `.`.
Clients ignore local files whose names are invalid or temporary (see
"Ignored local files").

## Authentication

All endpoints except `GET /api/health`, `POST /api/login` and
`POST /api/web-login` require `Authorization: Bearer <token>` or a web session
cookie.

`POST /api/login` with JSON `{ "password": "...", "deviceName": "laptop" }`
returns `201 { "token": "...", "deviceId": 3 }`. The token is a random 32-byte
value (base64url). The server stores only its SHA-256. Wrong password →
`401`. The server's password comes from the `LOCKSTEP_PASSWORD` environment variable (`.env` file).

`POST /api/logout` revokes the calling token. `GET /api/devices` lists
devices (`access` is `full` or `read`), `DELETE /api/devices/:id` revokes one.

### Web sessions (read-only)

`POST /api/web-login` takes the same body as `/api/login` but returns
`201 { "deviceId": 4 }` and sets the token as the cookie `lockstep_session`
(`HttpOnly`, `SameSite=Strict`, `Path=/api`, and `Secure` if the proxy sends
`X-Forwarded-Proto: https`).

- The session is a device with `access: "read"`. It may only `GET` below
  `/api/files` and `/api/events`, and `POST /api/logout`. Everything else →
  `403 read_only`, also when the token is sent as a bearer token.
- Tokens with `full` access are not accepted as a cookie (→ `401`).
- It ends after 24 hours without a request.

## Endpoints

All JSON timestamps are server-side milliseconds since the epoch.
`:name` is URL-encoded (`encodeURIComponent`).

| Method & path | Purpose |
|---|---|
| `GET /api/health` | `200 { "ok": true }` (no auth) |
| `POST /api/login` | Log in a syncing client (full access) |
| `POST /api/web-login` | Log in a browser (read-only) |
| `GET /api/files` | List all files incl. deleted ones |
| `GET /api/files/:name` | Download head content |
| `PUT /api/files/:name` | Upload new version |
| `DELETE /api/files/:name` | Delete (tombstone) |
| `GET /api/files/:name/versions` | Version history, newest first |
| `GET /api/files/:name/versions/:id` | Download a specific version |
| `POST /api/files/:name/versions/:id/restore` | Make an old version head again |
| `GET /api/events` | Server-Sent Events change feed |

### File object

```json
{
  "name": "Passwords.kdbx",
  "sha256": "ab12…",          // null if deleted
  "size": 24101,              // 0 if deleted
  "deleted": false,
  "createdAt": 1766250000000, // first version ever
  "modifiedAt": 1766259999000,// head version
  "modifiedBy": "laptop",     // device name of head version
  "versionId": 17,            // head version id
  "versionCount": 12
}
```

`GET /api/files` → `{ "files": [File…], "serverTime": 1766… }`.

### Download

`GET /api/files/:name` → `200`, body = content, headers `ETag: "<sha256>"`,
`X-Content-SHA256: <sha256>`. Deleted or unknown → `404`.
Clients **must** hash the body and compare with `X-Content-SHA256` before
using it. Exception: browsers offer no hashing over plain `http://`, so the web
client warns and skips the check there.

### Upload

`PUT /api/files/:name`, body = raw content, headers:

- `X-Content-SHA256: <sha256>` — required.
- Exactly one precondition:
  - `If-Match: "<base sha256>"` — replace the head whose content is `<base>`.
  - `If-None-Match: *` — create; succeeds if the file does not exist **or is
    deleted**.

Server procedure: stream body to a temp file while hashing → `fsync` →
compare hash with header (`422 hash_mismatch` on difference) → validate
content (`422 validation_failed`) → move blob into place → in one SQLite
transaction check the precondition and insert the version.

Responses:

- `201` + File object — stored. If the uploaded hash equals the current head
  hash the server does not create a new version and answers `200`.
- `409 { "error": "conflict", "current": File|null }` — precondition failed.
- `422` — rejected content (see Validation). Nothing stored.
- `428` — no precondition header.

### Delete

`DELETE /api/files/:name` with `If-Match: "<base sha256>"` → `200` + File
object (now `deleted: true`). Precondition failure → `409` as above.
Deleting a deleted/unknown file → `404`.

### Versions and restore

`GET /api/files/:name/versions` →
`{ "versions": [{ "id", "sha256", "size", "deleted", "createdAt", "deviceName" }] }`.

`POST …/versions/:id/restore` creates a new head version with that version's
content (no precondition; restore is an explicit user action). → `201` File.

### Events

`GET /api/events` is a `text/event-stream`. On connect and on every change the
server sends

```
event: change
data: {"name":"Passwords.kdbx","versionId":18}
```

plus `: ping` comments every 25 s. Clients treat any `change` event as
"run a sync now"; they never apply data from the event itself. On (re)connect
clients run a full sync.

## Validation

Applied by the server on upload and by clients before upload and before
applying a download. Shared vectors: `test-vectors/kdbx/manifest.json`.

All files: content must not be empty (0 bytes) → `empty_file`.

Files whose name ends with `.kdbx` (case-insensitive) must be structurally
complete KeePass databases. Checks run without the master password:

1. Signature 1 `0x9AA2D903`, signature 2 `0xB54BFB67` (little-endian u32).
   KeePass 1.x (`0xB54BFB65`) and others → `not_kdbx`.
2. Version u32 at offset 8: major = high u16. Major 3 or 4 accepted, else
   `unsupported_version`.
3. Header fields: `id` (u8), `size` (u16 for v3, u32 for v4), `data`. The field
   with id 0 ends the header. Running past the end → `truncated`.
4. **KDBX 4**: after the header follow a 32-byte SHA-256 of the header bytes
   (must match → else `header_corrupt`) and a 32-byte HMAC. Then the HMAC
   block stream: each block is a 32-byte HMAC, an i32 LE length, and `length`
   bytes. A block of length 0 is the last block and must end exactly at EOF
   (`truncated` if the data ends early, `trailing_data` if bytes follow,
   `invalid_block` for a negative length).
5. **KDBX 3.1**: the payload after the header must be non-empty. If the cipher
   (header field 2) is AES or Twofish, its length must be a multiple of 16
   (`truncated`).

## Sync algorithm (clients)

Per file name a client stores the **base** hash: the hash both sides agreed on
at the last successful sync (absent if never synced). With
`L` = local hash (absent if no local file), `R` = remote head hash (absent if
unknown or deleted) and `B` = base:

| Condition | Action |
|---|---|
| `L == R` | set `B = L` (drop state if both absent) |
| `L == B`, `R != B`, `R` absent | delete local file (to local backup) |
| `L == B`, `R != B` | download `R` |
| `R == B`, `L != B`, `L` absent | `DELETE` with `If-Match: B` |
| `R == B`, `L != B` | upload with `If-Match: B` (or `If-None-Match: *` if `B` absent) |
| all differ, `L` absent | download `R` (modification beats deletion) |
| all differ, `R` absent | upload with `If-None-Match: *` (modification beats deletion) |
| all differ | **conflict**: upload local content as a conflict copy, then download `R` |

Shared vectors: `test-vectors/sync/decisions.json`.

Rules:

- A `409` from the server means "state changed under us": fetch the list again
  and redo the decision. Never retry blindly with a different precondition.
- **Conflict copy name**: `<stem> (conflict <device> <YYYY-MM-DD HHMMSS>)<ext>`
  where `<ext>` is the last extension including the dot (e.g. `.kdbx`), local
  time. Uploaded with `If-None-Match: *`. The user merges manually
  (KeePassXC: *Database → Merge from database*).
- **Stability**: a local file is only uploaded if its size and mtime did not
  change for 3 s.
- **Validation before upload**: content that fails validation is not uploaded;
  the client shows an error and keeps the base unchanged.
- **Safe download**: write to a temp file in the same directory, `fsync`,
  verify hash and validation, re-hash the current local file and abort if it
  changed since the decision, copy the current local file to the local backup
  folder, then atomically rename the temp file over it.
- **Local backups**: every local file that is replaced or deleted by sync is
  copied to a backup folder first; the newest 20 copies per file are kept.

### Ignored local files

Names starting with `.`, ending with `~`, `.tmp`, `.part`, `.swp`, `.lock`,
names matching `*.kdbx.??????` (KeePassXC/Qt save temp files) and anything
that is not a valid file name.

## Retention (server)

A version is kept if any of these holds:

- it is a file's head (except tombstones older than 30 days — then the whole
  file and its history are purged),
- it is younger than 30 days,
- it is the newest version of its calendar day (UTC) and younger than 365 days,
- it is the newest version of its calendar month (UTC).

Blobs no longer referenced by any version are deleted. Retention runs at
startup and every 6 hours.
