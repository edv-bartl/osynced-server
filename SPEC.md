# osynced: Specification

Simple sync for Obsidian vaults and plain Markdown folders. Deliberately built on fixed rules.

## Principles

1. **The server is the single source of truth.** Every file has a linear revision number
   (1, 2, 3, …). Every change gets a global sequence number `seq`.
2. **The server merges, the clients are thin.** A client uploads "my version,
   based on revision N". The server responds with the result. There is
   no retry loop and no merge dialog.
3. **Nothing gets lost.** Every version is kept as a blob on the server.
4. **No conflict files.** Conflicts end up as a callout in the same file.
5. **No Obsidian knowledge.** To the server, Markdown is just text in lines.

## Merge rules (only `.md` and `.txt`, valid UTF-8)

Given are `base` (the revision the client based its change on), `cur`
(the current state on the server) and `mine` (the upload).

| Situation | Result |
|---|---|
| `base_rev` == current revision | fast-forward, `mine` is applied |
| `mine` == `cur` | nothing to do |
| `base` empty or missing (both start empty) | **Concatenate:** `cur` + blank line + `mine` |
| Both sides change different lines | automatic line merge (diff3) |
| Both sides change the same or directly adjacent lines | conflict callout with both blocks |
| Server started with `--no-auto-merge` | every merge with changes on both sides becomes a callout |

Merging never happens below line level.

Conflict format:

```
> [!conflict] laptop · 2026-12-21 14:02
lines from the server
> [!conflict] ai-box · 2026-12-21 14:03
lines from the upload
> [!conflict] end
```

If the conflict lies inside an already open callout, the new block is added as
another block to that callout. Callouts are never nested.

**Expired base:** Versions are only kept for a limited time (default 40
days, `OSYNCED_KEEP_DAYS` or web interface). If the base of an upload no longer exists,
no merge happens: the server state stays current, the upload is only stored as a revision
"stale, not applied", and the client adopts the server state
(`stale: true` in the response). Files that do not exist on the server are always
accepted.

**Other files (attachments):** The newest version wins, the older one stays in the
history on the server.

**Delete vs. edit:** The edit wins. A delete based on a
stale revision is rejected, and the client restores the file.

## No infinite loops

- **Echo suppression:** A client only uploads if the hash of the local
  file differs from the last synced hash.
- Merging only happens for an upload on a stale base, and exactly
  once. The response is the latest state, and the client adopts it as its base.
- The server processes all writes strictly one after another (a single
  write lock).
- **Emergency brake:** more than 60 writes per minute to the same file from the
  same device result in HTTP 429. The client then pauses that file.

## API

All calls require `Authorization: Bearer <token>`. For the WebSocket from the browser
(plugin), the token is sent as a subprotocol (`Sec-WebSocket-Protocol: osynced, <token>`),
never in the URL.

| Call | Purpose |
|---|---|
| `GET  /v1/{vault}/changes?since=SEQ` | files whose last change has `seq > SEQ` |
| `GET  /v1/blob/{sha256}` | content of a version |
| `PUT  /v1/{vault}/file?path=P&base_rev=N` | body = raw bytes; response `{rev, seq, hash, merged, conflicts}` |
| `DELETE /v1/{vault}/file?path=P&base_rev=N` | response `{deleted, rev, hash}` |
| `GET  /v1/{vault}/history?path=P` | all revisions of a file |
| `GET  /v1/{vault}/ws` | WebSocket, sends `{"seq":N}` on every change |

`base_rev=0` means: "I don't know this file yet."

## Storage

- **Server:** SQLite file `osync.db` with the tables `devices`, `files` and
  `revisions`. Plus the folder `blobs/xx/<sha256>` with contents, addressed by
  their hash.
- **Daemon:** `<folder>/.osynced/state.db` with `path → (rev, hash)` and `last_seq`.
- **Plugin:** the same state in the plugin data.

## What gets synced

All files except paths with a component starting with `.` (i.e. not
`.obsidian`, `.trash`, `.git`, `.osynced` and `.DS_Store`). Empty folders are not
synced.

**Daemon ignore file:** `<folder>/.osyncedignore` (gitignore syntax, local per device, never
synced). Matching paths are skipped in both directions: no upload, no download, no delete
(neither local nor on the server). When the file changes, the daemon pulls again from `seq` 0
so that files which are no longer ignored arrive.
