# @rimelight/audit

Shared audit log for Rimelight Space (Postgres) and Rimelight Personal (D1 / Durable Objects). Apps implement one
storage interface (`AuditStore`); this package provides the hash chain, queries, cursors, exports, alert rules,
scheduled exports, retention, and the HTTP API.

## Entry points

| Import                    | File            | Contents                                                                                     |
| ------------------------- | --------------- | -------------------------------------------------------------------------------------------- |
| `@rimelight/audit`        | `src/index.ts`  | Everything below                                                                             |
| `@rimelight/audit/api`    | `src/api.ts`    | `auditApi`, `settingsSchema`                                                                 |
| `@rimelight/audit/export` | `src/export.ts` | `toCsv`, `toJsonl`, `toXlsx`, `toPdf`, `exportFilename`, `contentTypeFor`, `MAX_EXPORT_ROWS` |

## Types (`src/types.ts`)

- `AuditEventInput`: `{ actorId, area, action, targetKind, targetId, scope?, detail?, ip?, userAgent?, requestId? }`.
- `AuditRecord`: the stored event with `id`, ISO `at`, `seq`, `actor: {id, name} | null`, `prevHash`, `hash`.
- `AuditQuery`: `area?, action?, actor?, scope?, targetKind?, targetId?, q?, after?, before?, cursor?, limit`.
  `after` is inclusive, `before` exclusive.
- `AuditSettings`: `retention` (per area or `"*"`, days or `null` for forever), `logReads` (default true),
  `alertRules`, `schedules`. Default: `DEFAULT_AUDIT_SETTINGS`.
- `AlertRule`, `ExportSchedule`, `ExportFormat` (`csv | jsonl | xlsx | pdf`).
- `AuditStore`: the interface each app implements (below).
- `Recorder`: `(e: AuditEventInput) => Promise<void>`. Never throws.

## Implementing `AuditStore`

- `append(e, chain)`: serialise the write (transaction or single-writer lock). Read the last row's `seq` and `hash`
  (use `0` and the 64-zero genesis hash when the log is empty), call `chain(prevHash, lastSeq)`, and persist the
  returned `seq`, `prevHash`, `hash` with the row. Return the stored record.
- `list(q)`: matching events ordered `at DESC, id DESC`. With a cursor, keep rows where `(at, id) < (cursor.at, cursor.id)`.
  Return at most `q.limit`.
- `stream(q)`: every matching event in the same order, paged internally.
- `chain(fromSeq, limit)`: events with `seq > fromSeq`, ordered `seq ASC`, at most `limit`.
- `stats(q)`: `byArea`, `byActor` (with name), `byDay` (`YYYY-MM-DD`).
- `count(q)`, `getSettings()`, `putSettings(s)`.
- `purge(area | "*", olderThan)`: privileged delete of events older than `olderThan`. Bypasses append-only.

Store `at` with at least millisecond precision. The chain hashes the ISO string, so it must round-trip exactly.

## Hash chain (`src/chain.ts`)

`hashEvent(prevHash, fields)` is the SHA-256 hex (WebCrypto) of `prevHash` plus `canonical(fields)`. The canonical
form is JSON with sorted keys (recursively, so jsonb key reordering is harmless) over: `seq, at, actorId, area,
action, targetKind, targetId, scope, detail, ip, userAgent, requestId`. Absent optional fields hash as `null`.

`verifyChain(store, { batch })` walks `chain()` and returns `{ ok, checked, firstBadSeq }`. It checks contiguous
`seq`, `prevHash` links, and each recomputed hash. Purge removes a prefix, so the first retained event anchors the
walk and its stored `prevHash` is trusted. Purge is itself audited and archived first.

## Queries (`src/query.ts`, `src/cursor.ts`)

- `parseAuditQuery(params)` returns `{ ok: true, query }` or `{ ok: false, message }`. It trims values, lowercases a
  UUID `actor`, normalises `after`/`before` to UTC ISO, and checks `limit` (default 50, max 200) and `cursor`.
- `encodeCursor({at, id})` is base64url of `${at}|${id}`. `decodeCursor` is its inverse, or null.
- `nextCursor(events, limit)` returns the cursor of the last event when the page is full, otherwise null.
  The `id` is the tie-break for events sharing an `at`, so no event is skipped or repeated.
- `filterOf(query)` drops paging.

## Recording (`src/recorder.ts`, `src/alerts.ts`, `src/reads.ts`, `src/middleware.ts`)

- `createRecorder(store, { now? })` returns `record(e)`. It never throws (errors are logged). Read actions
  (suffixes `.download .thumb .view .read .export .list`) are skipped when `settings.logReads` is false. Settings
  are cached for 60 seconds.
- Alerts: after an append, each enabled rule whose `area`/`action`/`actor` filters match counts matching events in
  its window. When the count reaches `threshold.count`, one `area "audit"`, `action "alert.fired"` event is appended
  (`targetKind "alert-rule"`, `targetId` = rule id, `detail {name, count, windowMinutes, trigger}`). A rule fires at
  most once per window. Events in area `audit` never evaluate alerts.
- `auditMiddleware({ record, area, actor, action?, target? })` records one event after a 2xx POST, PUT, PATCH or
  DELETE. Defaults: action `${method} ${routePattern}`, target kind `route` with the first route parameter as id
  (or the path). It uses `executionCtx.waitUntil` when available.
- `requestMeta(c)` returns `{ ip, userAgent, requestId }` from `cf-connecting-ip`, `user-agent`, and `cf-ray`
  (or a generated id).

## Exports (`src/export.ts`)

- `toCsv(records)`: a byte stream, RFC 4180, CRLF. Columns: `at, seq, actor_id, actor_name, area, action,
  target_kind, target_id, scope, ip, user_agent, request_id, detail_json, hash`.
- `toJsonl(records)`: a byte stream, one record per line. `jsonlText(records)` renders the same bytes as a string.
- `toXlsx(records)`: one sheet, frozen bold header, typed `at` dates. Built with fflate.
- `toPdf(records, { title, exportedBy, exportedAt, filter, count })`: landscape, paginated, "Page n of N". The
  header block includes the SHA-256 of the JSONL rendering of the records, so a PDF can be checked against a JSONL
  export of the same records.
- `xlsx` and `pdf` throw `ExportTooLargeError` above `MAX_EXPORT_ROWS` (50,000).
- `exportFilename(format, at)` returns `audit-<ISO with : and . replaced by ->.<ext>`. `contentTypeFor(format)`
  returns the MIME type.

## HTTP API (`auditApi`)

```ts
app.route("/v1/admin", auditApi({ store, record, gate, archive, driveSink }));
```

`gate(c)` runs before every route. It returns `{ actorId, name? }` or a `Response` to send instead.

| Route                                         | Behaviour                                                                                                                                                                                           |
| --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /audit`                                  | `{ events, next }`. Records `audit.view` on the first page only.                                                                                                                                    |
| `GET /audit/export?format=&…filters`          | File download with `Content-Disposition`. Records `audit.export` with filter and count. The export is bounded to `before = now`, so its own record is excluded. 413 for xlsx/pdf above 50,000 rows. |
| `GET /audit/verify`                           | `verifyChain` result. Records `audit.verify`.                                                                                                                                                       |
| `GET /audit/stats?…filters`                   | `AuditStats`.                                                                                                                                                                                       |
| `GET /audit/alerts`                           | `alert.fired` events, same paging as `/audit`.                                                                                                                                                      |
| `GET /audit/settings` / `PUT /audit/settings` | Zod-validated. The PUT records `audit.settings.update` with `detail {before, after}`.                                                                                                               |
| `POST /audit/purge` `{area, olderThanDays}`   | Archives matching events to R2 as `audit/archive/<area>/<iso>.jsonl.gz` (`all` in place of `*`), then purges. Records `audit.purge`. 400 `no_archive` without a bucket.                             |

Errors are `{ error, message }` with the matching status (400 `bad_request`, 413 `too_large`, 400 `no_archive`).
`driveSink` is accepted for contract compatibility; scheduled uploads go through `runAuditJobs`.

## Jobs (`src/jobs.ts`)

`runAuditJobs({ store, record, archive?, driveSink?, now? })` runs in a cron:

1. Due export schedules (`cadence` since `lastRunAt`, or never run). The window is from `lastRunAt` (or the
   filter's `after`) up to now. The file is uploaded through `driveSink` and `lastRunAt` advances. Records `audit.export`.
2. Retention. Each explicit area with a number of days is archived then purged. The `"*"` default applies to every
   other area seen in stats. Records `audit.retention`. Skipped when no archive bucket is configured: events are
   never purged without an archive.

`archiveAndPurge(store, archive, area, olderThan, now)` is shared with the purge route.

## Tests

`vp test` runs the suite in `test/`. `test/memory-store.ts` is an in-memory `AuditStore` that follows the contract.
Coverage: cursor tie-break, query parsing, hash chain and tamper detection, CSV escaping, exports, alert thresholds,
read skipping, middleware, API routes, and jobs.
