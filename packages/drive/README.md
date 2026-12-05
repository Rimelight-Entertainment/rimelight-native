# @rimelight/drive

Shared Cloudflare Workers drive (file storage) module for Rimelight Space and Rimelight Personal, built like
`@rimelight/mail`: a Durable Object per drive holds the metadata, R2 holds the bytes, and each app implements a
`DriveHost` for identity, permissions, limits and audit. The Slint browser UI is the separate crate `packages/drive_ui`.

## Drives (scopes)

A drive is identified by a `DriveId` string `"<kind>:<subject>"`:

| kind       | app      | subject      | quota (from the app's `limits.ts`) | who reads / writes                    |
|------------|----------|--------------|------------------------------------|---------------------------------------|
| `user`     | Space    | user uuid    | 5 GB                               | the owner (all permissions)           |
| `project`  | Space    | project uuid | 500 GB                             | roles (see Permissions)               |
| `org`      | Space    | `org`        | 500 GB                             | everyone reads, admins write          |
| `user`     | Personal | owner id     | 500 GB                             | the Owner role (all permissions)      |

One `DriveDO` instance per drive (`idFromName(driveId)`), SQLite storage. Bytes live in the app's R2 bucket under
`drive/<driveId with ":" replaced by "/">/<fileId>` and thumbnails under `drive-thumbs/<...>/<fileId>.webp`.
Every upload is its own object (no content dedupe).

## Limits (central per-app config)

The module never hardcodes limits. Each app has one `limits.ts` that exports a `DriveLimits` object
(`quotaBytes(kind)`, `maxFileBytes` = 5 GiB, `partBytes` = 50 MiB, `trashRetentionDays` = 30; canvas quotas are separate per-app constants in the same file)
and passes it to `driveApi(...)`. Clients read limits and usage from `GET /drives/:id` — never hardcode them in Rust.
The same `limits.ts` file is the home for other per-app constants later.

## Data model (inside DriveDO SQLite)

- `meta(key, value)` — `driveId` and `trashRetentionDays`, written by `init()`.
- `folders(id, parent_id NULL=root, name, created_at, created_by, trashed_at NULL, trashed_by, trashed_via NULL)` — unique (parent_id, name) among non-trashed. `trashed_via` is the id of the trashed folder that took this row along (NULL when trashed directly); restore and the list-in-trash view use it.
- `files(id, folder_id NULL=root, name, mime, size, r2_key, has_thumb, width, height, duration_ms, public INTEGER 0/1,
  created_at, created_by, updated_at, trashed_at NULL, trashed_by, trashed_via NULL, upload_state 'pending'|'ready')` — unique (folder_id, name) among non-trashed rows (ready and pending).
- `file_tags(file_id, tag_id)` — tag ids come from the app's admin-managed tag set (validated through the host).
- `refs(file_id, source_kind, source_id, source_title, created_at)` — who references a file (pages, docs, issues, canvases…).
- `uploads(file_id, r2_upload_id, part_bytes, total_parts, parts_json, created_at)` — open multipart uploads (resumable).

Usage = sum(size) of all files including trashed ones (trash counts toward quota). Pending uploads reserve their
declared size. Trash older than `trashRetentionDays` is purged by `alarm()`.

Names: no overwrite ever. A create/rename/move/copy into a name that exists returns `409 {error:"name_taken", suggestion:"name (2).ext"}`;
the client offers the suggestion as a rename.

## Permissions (granular, per action)

```
drive.view  drive.download  drive.upload  drive.folder.create  drive.rename  drive.move  drive.copy_out
drive.tag  drive.trash  drive.restore  drive.purge  drive.public_link  drive.permissions.manage  drive.quota.view
```

Roles are bundles of these permissions, granted for a whole drive (no folder overrides yet; the model must allow
adding them later). The module exports `DRIVE_PERMISSIONS`, the default role bundles and a pure
`resolvePermissions(roles)` helper; the host's `permissions(c, driveId)` returns the caller's effective set.
Defaults: `viewer` = view, download, quota.view; `editor` = viewer + upload, folder.create, rename, move, tag, trash, restore, copy_out;
`manager` = everything; `owner` = everything. Space project roles map admin→manager, member→editor, viewer→viewer
unless an admin assigned a custom role. Org drive: everyone viewer, global admins manager. Personal: the single user has `owner`.
Global admins bypass everything.

## Cross-drive copy / move and references

Allowed: org → project, org → user (copy or move); project → user (copy only). Nothing else. The host decides
which pairs exist (`canTransfer`). Copy streams the R2 object into a new key and counts against the destination quota.

References use the stable URI `drive://<driveId>/<fileId>`. A source may reference only files in its own drive or the
org drive (the host enforces). Deleting (trash or purge) a referenced file returns `409 {error:"referenced", refs:[...]}`
unless `?force=1`; after deletion a reference resolves to `{missing:true}`.

## Search

Name, folder path, mime type group and tags. `GET /search?q=&type=&tag=` per drive; the app's global search fans out
to the drives the caller can view.

## HTTP API (mounted by each app, e.g. at `/v1/drive` in Space and `/api/drive` in Personal)

```
GET    /drives                                   drives the caller can see, with usage/limit/permissions
GET    /drives/:id                               { drive, usage, limit, limits, permissions }
GET    /drives/:id/list?folder=&trash=0|1        { folders, files, path }
GET    /drives/:id/search?q=&type=&tag=          { files, folders }
POST   /drives/:id/folders {parent,name}
PATCH  /drives/:id/folders/:fid {name?, parent?}
PATCH  /drives/:id/files/:fid {name?, folder?, tags?, public?}
POST   /drives/:id/trash   {files:[], folders:[]}   ?force=1
POST   /drives/:id/restore {files:[], folders:[]}
DELETE /drives/:id/purge   {files:[], folders:[]}   (permanent)
POST   /drives/:id/transfer {to, files, folders, mode:"copy"|"move", folder?}
POST   /drives/:id/uploads {folder, name, size, mime} -> { file, uploadId?, partBytes, totalParts } (single PUT when size<=partBytes)
PUT    /drives/:id/uploads/:fid/parts/:n          raw bytes -> { part:n, etag }
GET    /drives/:id/uploads/:fid                   { receivedParts:[...] } (resume)
POST   /drives/:id/uploads/:fid/complete          -> { file }
DELETE /drives/:id/uploads/:fid                   abort
PUT    /drives/:id/files/:fid/thumb               webp bytes (client-generated)
GET    /drives/:id/files/:fid/content             streamed, Range supported, Content-Disposition
GET    /drives/:id/files/:fid/thumb
GET    /drives/:id/files/:fid/refs  ; POST /refs {source_kind, source_id, source_title} ; DELETE /refs
GET    /:driveId/:fid/:name                       public route, mount-relative; no session; only files with public=1.
                                                  The app picks the prefix it mounts it at (Personal /public/drive, Space /v1/drive-public)
```

Every mutating action, and downloads, call `host.audit({driveId, actor, action, target, detail})`.

## Shared pieces also used by canvases

`src/multipart.ts` (part maths, resumable multipart over R2) and `src/media.ts` (image/video inspection, Range
parsing, sha256, quota refusal text) are generic; both apps' canvas routes import them instead of their own copies.
