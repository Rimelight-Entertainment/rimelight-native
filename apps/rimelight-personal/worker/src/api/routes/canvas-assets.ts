import { auditArea } from "../../audit.ts";
/**
 * Canvas asset routes (Space CV.1/CV.2 and CV-V, decisions 0045 and 0046, ported to Personal): upload, import from an
 * https URL, the original bytes (streamed, with Range for video seeking), the thumbnails, and videos in parts through an
 * R2 multipart upload (a request body is at most 100 MB). Bytes live in the PERSONAL_BLOB bucket under
 * space/canvases/{canvas}/assets and space/canvases/{canvas}/thumbs. One owner per install: no shares, no roles.
 */
import { Hono } from "hono";
import type { Context } from "hono";
import { env } from "cloudflare:workers";
import { and, eq } from "drizzle-orm";
import { db } from "#db";
import { canvasAssets, canvasItems, type Canvas, type CanvasAsset } from "#db/schema";
import { ownerId } from "#api/lib/owner";
import {
  type CanvasEnv,
  apiError,
  assetView,
  badRequest,
  cleanFileName,
  json,
  loadCanvas,
  notFound,
  percentDecode,
  quotaUsage,
  readBody,
  serverError,
  uuidOr404,
} from "#api/lib/canvas-access";
import {
  CANVAS_ASSET_MAX_BYTES,
  CANVAS_VIDEO_MAX_BYTES,
  VIDEO_PART_BYTES,
  type VideoMeta,
  assetObjectKey,
  parseThumbSize,
  parseVideoMeta,
  thumbObjectKey,
  videoPartCount,
} from "#api/lib/canvas-image";
import { R2Multipart } from "@rimelight/drive/multipart";
import {
  checkImportUrl,
  inspectImage,
  inspectVideo,
  parseRange,
  quotaRefusal,
  sha256Hex,
  videoExt,
} from "@rimelight/drive/media";

const THUMB_MAX_BYTES = 2 * 1024 * 1024;
const NO_IMAGE = "There is no such image.";
const NO_THUMB = "There is no such thumbnail.";

/** The personal bucket, read from the Worker env per call. */
const bucket = (): R2Bucket => (env as unknown as CanvasEnv).PERSONAL_BLOB;

/** The Content-Length header as a number, or 0 when it is missing or not a number. */
function declaredLength(c: Context): number {
  const n = Number(c.req.header("Content-Length") ?? "0");
  return Number.isFinite(n) ? n : 0;
}

async function assetRow(canvasId: string, assetId: string): Promise<CanvasAsset | undefined> {
  const [row] = await db
    .select()
    .from(canvasAssets)
    .where(and(eq(canvasAssets.id, assetId), eq(canvasAssets.canvasId, canvasId)))
    .limit(1);
  return row;
}

async function assetBySha(canvasId: string, sha256: string): Promise<CanvasAsset | undefined> {
  const [row] = await db
    .select()
    .from(canvasAssets)
    .where(and(eq(canvasAssets.canvasId, canvasId), eq(canvasAssets.sha256, sha256)))
    .limit(1);
  return row;
}

/** The image response: the bytes with their type and a long, private cache keyed by the content hash. */
function imageResponse(bytes: ArrayBuffer, mime: string, etag: string): Response {
  return new Response(bytes, {
    status: 200,
    headers: {
      "Content-Type": mime,
      "Cache-Control": "private, max-age=31536000, immutable",
      ETag: `"${etag}"`,
    },
  });
}

/**
 * Checks the bytes, stores them once per canvas and counts them against the owner's quota. A file the canvas already
 * holds is 200 with no new charge. The R2 object is written after the row; if that write fails the row is removed.
 * The object is never deleted, since its key is shared by content.
 */
async function storeAsset(
  canvas: Canvas,
  bytes: Uint8Array,
  fileName: string,
  sourceUrl: string,
): Promise<Response> {
  if (bytes.byteLength === 0) return badRequest("The upload is empty.");
  if (bytes.byteLength > CANVAS_ASSET_MAX_BYTES) {
    return apiError(413, "payload_too_large", "Images are at most 50 MB.");
  }
  const info = inspectImage(bytes);
  if (info === null) {
    return apiError(
      415,
      "unsupported_media",
      "Only PNG, JPEG, WebP and GIF images up to 32768 px a side can be added.",
    );
  }
  const sha = await sha256Hex(bytes);
  const existing = await assetBySha(canvas.id, sha);
  if (existing) return json(assetView(canvas.id, existing), 200);

  const { usage, limit } = await quotaUsage(canvas.ownerId);
  const refusal = quotaRefusal(usage, limit, bytes.byteLength);
  if (refusal !== null) return json({ error: "quota_exceeded", message: refusal }, 413);

  const key = assetObjectKey(canvas.id, sha, info.ext);
  const inserted = await db
    .insert(canvasAssets)
    .values({
      id: crypto.randomUUID(),
      canvasId: canvas.id,
      sha256: sha,
      media: "Image",
      mime: info.mime,
      bytes: bytes.byteLength,
      width: info.width,
      height: info.height,
      frameCount: info.frameCount,
      fileName,
      sourceUrl,
      objectKey: key,
      createdBy: canvas.ownerId,
      createdAt: new Date(),
    })
    .onConflictDoNothing()
    .returning();
  const row = inserted[0];
  if (row === undefined) {
    // A concurrent upload of the same file wrote the row first.
    const won = await assetBySha(canvas.id, sha);
    return won ? json(assetView(canvas.id, won), 200) : serverError();
  }

  try {
    await bucket().put(key, bytes, { httpMetadata: { contentType: info.mime } });
  } catch (err) {
    console.error("canvas asset put failed", err);
    await db.delete(canvasAssets).where(eq(canvasAssets.id, row.id)).catch(() => undefined);
    return serverError();
  }
  return json(assetView(canvas.id, row), 201);
}

/** Reads a response body, or null when it runs past the asset size limit. */
async function readCapped(res: Response): Promise<Uint8Array | null> {
  if (res.body === null) return new Uint8Array(0);
  const reader = res.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const part = await reader.read();
    if (part.done) break;
    total += part.value.byteLength;
    if (total > CANVAS_ASSET_MAX_BYTES) {
      await reader.cancel();
      return null;
    }
    chunks.push(part.value);
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}

async function drop(res: Response): Promise<void> {
  await res.body?.cancel().catch(() => undefined);
}

/**
 * Fetches an image for import. Redirects are followed by hand, at most 5, and every hop is checked with
 * checkImportUrl before it is requested. The bytes must be at most 50 MB. Returns the bytes, the final URL and the
 * file name from its last path segment, or a response to send.
 */
async function fetchImage(
  url: URL,
): Promise<{ bytes: Uint8Array; finalUrl: string; fileName: string } | Response> {
  const MAX_REDIRECTS = 5;
  let current = url;
  let res: Response | null = null;
  for (let hop = 0; ; hop += 1) {
    res = await fetch(current, { redirect: "manual", headers: { Accept: "image/*" } }).catch(
      () => null,
    );
    if (res === null) return apiError(422, "fetch_failed", "The link could not be fetched.");
    const location = res.headers.get("Location");
    if (res.status < 300 || res.status >= 400 || location === null) break;
    await drop(res);
    if (hop >= MAX_REDIRECTS) {
      return apiError(422, "fetch_failed", "The link redirects too many times.");
    }
    let next: URL;
    try {
      next = new URL(location, current);
    } catch {
      return apiError(422, "fetch_failed", "The link redirects to an invalid address.");
    }
    const checked = checkImportUrl(next.href);
    if (!checked.ok) return badRequest(checked.message);
    current = checked.url;
  }
  if (!res.ok) {
    await drop(res);
    return apiError(422, "fetch_failed", `The link answered ${res.status}.`);
  }
  const declared = Number(res.headers.get("Content-Length") ?? "0");
  if (Number.isFinite(declared) && declared > CANVAS_ASSET_MAX_BYTES) {
    await drop(res);
    return apiError(413, "payload_too_large", "Images are at most 50 MB.");
  }

  let bytes: Uint8Array | null;
  try {
    bytes = await readCapped(res);
  } catch {
    return apiError(422, "fetch_failed", "The link could not be fetched.");
  }
  if (bytes === null) {
    return apiError(413, "payload_too_large", "Images are at most 50 MB.");
  }

  const last = current.pathname.split("/").pop() ?? "";
  let decoded = last;
  try {
    decoded = decodeURIComponent(last);
  } catch {
    decoded = last;
  }
  return { bytes, finalUrl: current.toString(), fileName: cleanFileName(decoded) };
}

/** Loads the owner's canvas for an asset route, or the response to send. Archived canvases are included. */
async function ownedCanvas(c: Context, includeArchived = false): Promise<Canvas | Response> {
  return loadCanvas(ownerId(), c.req.param("id") ?? "", { includeArchived });
}

const canvasAssetRoutes = new Hono();
// Only the asset and upload paths: this router is mounted at "/", so a wildcard here would also catch other areas.
for (const path of ["/canvases/:id/assets", "/canvases/:id/assets/*", "/canvases/:id/uploads", "/canvases/:id/uploads/*"]) {
  canvasAssetRoutes.use(path, auditArea("canvas-assets"));
}

/**
 * POST /api/canvases/{id}/assets: the body is the image, `X-File-Name` names it (percent-encoded). At most 50 MB.
 * 201 with the asset, or 200 when the canvas already holds the same file.
 */
canvasAssetRoutes.post("/canvases/:id/assets", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    if (declaredLength(c) > CANVAS_ASSET_MAX_BYTES) {
      return apiError(413, "payload_too_large", "Images are at most 50 MB.");
    }
    const bytes = new Uint8Array(await c.req.arrayBuffer());
    const rawName = c.req.header("X-File-Name");
    const fileName = cleanFileName(rawName === undefined ? undefined : percentDecode(rawName));
    return await storeAsset(canvas, bytes, fileName, "");
  } catch (err) {
    console.error("canvas POST /canvases/:id/assets failed", err);
    return serverError();
  }
});

/** POST /api/canvases/{id}/assets/from-url { url }: imports an image from an https link. Same answers as the upload. */
canvasAssetRoutes.post("/canvases/:id/assets/from-url", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const body = await readBody(c);
    if (body === null) return badRequest("The body must be a JSON object.");
    if (typeof body["url"] !== "string") return badRequest("url is the link to an image.");
    const requested = checkImportUrl(body["url"]);
    if (!requested.ok) return badRequest(requested.message);

    const fetched = await fetchImage(requested.url);
    if (fetched instanceof Response) return fetched;
    return await storeAsset(canvas, fetched.bytes, fetched.fileName, fetched.finalUrl);
  } catch (err) {
    console.error("canvas POST /canvases/:id/assets/from-url failed", err);
    return serverError();
  }
});

/**
 * GET /api/canvases/{id}/assets/{asset}: the original bytes, streamed. A `Range: bytes=a-b` header gets 206 with that
 * part (416 when it is past the end), so a video player can seek.
 */
canvasAssetRoutes.get("/canvases/:id/assets/:asset", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const assetId = uuidOr404(c.req.param("asset"), NO_IMAGE);
    if (assetId instanceof Response) return assetId;
    const row = await assetRow(canvas.id, assetId);
    if (!row) return notFound(NO_IMAGE);
    const key = row.objectKey;
    const total = Number(row.bytes);
    const headers: Record<string, string> = {
      "Content-Type": row.mime,
      "Cache-Control": "private, max-age=31536000, immutable",
      ETag: `"${row.sha256}"`,
      "Accept-Ranges": "bytes",
    };
    // The body streams from R2: a video is larger than a Worker's memory.
    const range = parseRange(c.req.header("Range"), total);
    if (range === "unsatisfiable") {
      return new Response(null, { status: 416, headers: { "Content-Range": `bytes */${total}` } });
    }
    if (range !== null) {
      const part = await bucket().get(key, { range });
      if (!part) return notFound(NO_IMAGE);
      return new Response(part.body, {
        status: 206,
        headers: {
          ...headers,
          "Content-Length": String(range.length),
          "Content-Range": `bytes ${range.offset}-${range.offset + range.length - 1}/${total}`,
        },
      });
    }
    const object = await bucket().get(key);
    if (!object) return notFound(NO_IMAGE);
    return new Response(object.body, {
      status: 200,
      headers: { ...headers, "Content-Length": String(object.size) },
    });
  } catch (err) {
    console.error("canvas GET /canvases/:id/assets/:asset failed", err);
    return serverError();
  }
});

/** GET /api/canvases/{id}/assets/{asset}/thumbs/{px}: the WebP thumbnail at 256 or 1024 pixels. 404 until it exists. */
canvasAssetRoutes.get("/canvases/:id/assets/:asset/thumbs/:px", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const px = parseThumbSize(c.req.param("px"));
    if (px === null) return notFound(NO_IMAGE);
    const assetId = uuidOr404(c.req.param("asset"), NO_IMAGE);
    if (assetId instanceof Response) return assetId;
    const row = await assetRow(canvas.id, assetId);
    if (!row) return notFound(NO_IMAGE);
    const key = row.thumbKeys[String(px)];
    if (key === undefined) return notFound(NO_THUMB);
    const object = await bucket().get(key);
    if (!object) return notFound(NO_THUMB);
    return imageResponse(await object.arrayBuffer(), "image/webp", `${row.sha256}-${px}`);
  } catch (err) {
    console.error("canvas GET /canvases/:id/assets/:asset/thumbs/:px failed", err);
    return serverError();
  }
});

/** PUT /api/canvases/{id}/assets/{asset}/thumbs/{px}: stores a WebP thumbnail made by the client. At most 2 MB. */
canvasAssetRoutes.put("/canvases/:id/assets/:asset/thumbs/:px", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const px = parseThumbSize(c.req.param("px"));
    if (px === null) return notFound(NO_IMAGE);
    const assetId = uuidOr404(c.req.param("asset"), NO_IMAGE);
    if (assetId instanceof Response) return assetId;
    if (declaredLength(c) > THUMB_MAX_BYTES) {
      return apiError(413, "payload_too_large", "A thumbnail is at most 2 MB.");
    }
    const bytes = new Uint8Array(await c.req.arrayBuffer());
    if (bytes.byteLength > THUMB_MAX_BYTES) {
      return apiError(413, "payload_too_large", "A thumbnail is at most 2 MB.");
    }
    const info = inspectImage(bytes);
    if (info === null || info.mime !== "image/webp") {
      return apiError(415, "unsupported_media", "Thumbnails are WebP.");
    }
    const row = await assetRow(canvas.id, assetId);
    if (!row) return notFound(NO_IMAGE);

    const key = thumbObjectKey(canvas.id, row.sha256, px);
    await bucket().put(key, bytes, { httpMetadata: { contentType: "image/webp" } });
    const [updated] = await db
      .update(canvasAssets)
      .set({ thumbKeys: { ...row.thumbKeys, [String(px)]: key } })
      .where(and(eq(canvasAssets.id, assetId), eq(canvasAssets.canvasId, canvas.id)))
      .returning();
    if (!updated) return serverError();
    return json(assetView(canvas.id, updated), 200);
  } catch (err) {
    console.error("canvas PUT /canvases/:id/assets/:asset/thumbs/:px failed", err);
    return serverError();
  }
});

/* ---------- video upload in parts (CV-V.1, decision 0046) ---------- */

/** The R2 key of a video upload: the asset key of its hash and type, so a finished upload is the asset's object. */
function videoKey(canvasId: string, sha256: string, mime: string): string | null {
  const ext = videoExt(mime);
  if (ext === null || !/^[0-9a-f]{64}$/.test(sha256)) return null;
  return assetObjectKey(canvasId, sha256, ext);
}

/** The video's metadata from the body, or a 400 answer; also checks the 500 MB limit. */
function videoMetaOr400(body: Record<string, unknown> | null): VideoMeta | Response {
  if (body === null) return badRequest("The body must be a JSON object.");
  const parsed = parseVideoMeta(body);
  if (!parsed.ok) return badRequest(parsed.message);
  if (parsed.meta.bytes > CANVAS_VIDEO_MAX_BYTES) {
    return apiError(413, "payload_too_large", "Videos are at most 500 MB.");
  }
  return { ...parsed.meta, fileName: cleanFileName(parsed.meta.fileName) };
}

/**
 * POST /api/canvases/{id}/uploads { sha256, mime, bytes, file_name, width, height, duration_ms, has_audio }: starts a
 * video upload. 200 with `{ asset }` when the canvas already holds the same file; 413 when it does not fit the quota;
 * else 201 with `{ upload_id, part_bytes, parts }`. The client reads the metadata itself (the Worker cannot decode video).
 */
canvasAssetRoutes.post("/canvases/:id/uploads", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const meta = videoMetaOr400(await readBody(c));
    if (meta instanceof Response) return meta;
    const existing = await assetBySha(canvas.id, meta.sha256);
    if (existing) return json({ asset: assetView(canvas.id, existing) }, 200);

    const { usage, limit } = await quotaUsage(canvas.ownerId);
    const refusal = quotaRefusal(usage, limit, meta.bytes);
    if (refusal !== null) return json({ error: "quota_exceeded", message: refusal }, 413);

    const key = videoKey(canvas.id, meta.sha256, meta.mime);
    if (key === null) return badRequest("The video type is not supported.");
    const uploadId = await R2Multipart.begin(bucket(), key, meta.mime);
    return json(
      {
        upload_id: uploadId,
        part_bytes: VIDEO_PART_BYTES,
        parts: videoPartCount(meta.bytes),
      },
      201,
    );
  } catch (err) {
    console.error("canvas POST /canvases/:id/uploads failed", err);
    return serverError();
  }
});

/**
 * PUT /api/canvases/{id}/uploads/{upload}/parts/{n}?sha256=..&mime=..: one part, streamed to R2 (at most part_bytes;
 * Content-Length is required). 200 with `{ part, etag }`.
 */
canvasAssetRoutes.put("/canvases/:id/uploads/:upload/parts/:n", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const n = Number(c.req.param("n"));
    if (!Number.isInteger(n) || n < 1 || n > videoPartCount(CANVAS_VIDEO_MAX_BYTES)) {
      return badRequest("The part number is out of range.");
    }
    const key = videoKey(canvas.id, c.req.query("sha256") ?? "", c.req.query("mime") ?? "");
    if (key === null) return badRequest("sha256 and mime name the video being uploaded.");
    const length = declaredLength(c);
    if (length < 1)
      return apiError(411, "length_required", "Send the part with its Content-Length.");
    if (length > VIDEO_PART_BYTES) {
      return apiError(413, "payload_too_large", "A part is at most 64 MB.");
    }
    const body = c.req.raw.body;
    if (body === null) return badRequest("The part is empty.");
    const part = await R2Multipart.uploadPart(bucket(), key, c.req.param("upload"), n, body);
    return json({ part: part.partNumber, etag: part.etag }, 200);
  } catch (err) {
    console.error("canvas PUT /canvases/:id/uploads/:upload/parts/:n failed", err);
    return serverError();
  }
});

/**
 * POST /api/canvases/{id}/uploads/{upload}/complete { the start's fields, parts: [{ part, etag }] }: joins the parts.
 * The object must have the declared size and start like the declared video type, and the quota is checked again;
 * otherwise the object is removed and the upload refused. 201 with the asset (200 when the same file won a race).
 */
canvasAssetRoutes.post("/canvases/:id/uploads/:upload/complete", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const body = await readBody(c);
    const meta = videoMetaOr400(body);
    if (meta instanceof Response) return meta;
    const rawParts = body?.["parts"];
    if (!Array.isArray(rawParts) || rawParts.length !== videoPartCount(meta.bytes)) {
      return badRequest("parts lists every uploaded part with its etag.");
    }
    const parts: R2UploadedPart[] = [];
    for (const raw of rawParts as unknown[]) {
      const entry = raw as Record<string, unknown> | null;
      if (typeof entry?.["part"] !== "number" || typeof entry["etag"] !== "string") {
        return badRequest("Each part is { part, etag }.");
      }
      parts.push({ partNumber: entry["part"], etag: entry["etag"] });
    }
    const key = videoKey(canvas.id, meta.sha256, meta.mime);
    if (key === null) return badRequest("The video type is not supported.");

    const r2 = bucket();
    const object = await R2Multipart.complete(r2, key, c.req.param("upload"), parts);
    const removeObject = async (): Promise<void> => {
      // Only when no asset row points at this key (a finished duplicate shares it).
      if (await assetBySha(canvas.id, meta.sha256)) return;
      await r2
        .delete(key)
        .catch((err: unknown) => console.error("canvas video object delete failed", err));
    };
    if (object.size !== meta.bytes) {
      await removeObject();
      return badRequest("The uploaded size does not match bytes.");
    }
    const head = await r2.get(key, { range: { offset: 0, length: 256 } });
    const first = head ? new Uint8Array(await head.arrayBuffer()) : new Uint8Array(0);
    const info = inspectVideo(first);
    if (info === null || info.mime !== meta.mime) {
      await removeObject();
      return apiError(415, "unsupported_media", "Only MP4, MOV, WebM and MKV videos can be added.");
    }

    const { usage, limit } = await quotaUsage(canvas.ownerId);
    const refusal = quotaRefusal(usage, limit, meta.bytes);
    if (refusal !== null) {
      await removeObject();
      return json({ error: "quota_exceeded", message: refusal }, 413);
    }
    const inserted = await db
      .insert(canvasAssets)
      .values({
        id: crypto.randomUUID(),
        canvasId: canvas.id,
        sha256: meta.sha256,
        media: "Video",
        mime: meta.mime,
        bytes: meta.bytes,
        width: meta.width,
        height: meta.height,
        frameCount: 1,
        fileName: meta.fileName,
        sourceUrl: "",
        objectKey: key,
        durationMs: meta.durationMs,
        hasAudio: meta.hasAudio,
        createdBy: canvas.ownerId,
        createdAt: new Date(),
      })
      .onConflictDoNothing()
      .returning();
    const row = inserted[0];
    if (row === undefined) {
      const won = await assetBySha(canvas.id, meta.sha256);
      return won ? json(assetView(canvas.id, won), 200) : serverError();
    }
    return json(assetView(canvas.id, row), 201);
  } catch (err) {
    console.error("canvas POST /canvases/:id/uploads/:upload/complete failed", err);
    return serverError();
  }
});

/** DELETE /api/canvases/{id}/uploads/{upload}?sha256=..&mime=..: abandons an upload and its parts. 204. */
canvasAssetRoutes.delete("/canvases/:id/uploads/:upload", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const key = videoKey(canvas.id, c.req.query("sha256") ?? "", c.req.query("mime") ?? "");
    if (key === null) return badRequest("sha256 and mime name the video being uploaded.");
    await R2Multipart.abort(bucket(), key, c.req.param("upload"));
    return new Response(null, { status: 204, headers: { "Cache-Control": "no-store" } });
  } catch (err) {
    console.error("canvas DELETE /canvases/:id/uploads/:upload failed", err);
    return serverError();
  }
});

/**
 * GET /api/canvases/{id}/assets: every asset of the canvas, each with how many live items use it (`uses`), for the
 * manage-images dialog. Archived canvases are listed too.
 */
canvasAssetRoutes.get("/canvases/:id/assets", async (c) => {
  try {
    const canvas = await ownedCanvas(c, true);
    if (canvas instanceof Response) return canvas;
    const rows = await db
      .select()
      .from(canvasAssets)
      .where(eq(canvasAssets.canvasId, canvas.id))
      .orderBy(canvasAssets.createdAt);
    const uses = await liveUseCounts(canvas.id);
    return json(
      {
        assets: rows.map((r) => ({ ...assetView(canvas.id, r), uses: uses.get(r.id) ?? 0 })),
      },
      200,
    );
  } catch (err) {
    console.error("canvas GET /canvases/:id/assets failed", err);
    return serverError();
  }
});

/** How many live items of the canvas use each asset (by the item's props.asset). */
async function liveUseCounts(canvasId: string): Promise<Map<string, number>> {
  const items = await db
    .select({ props: canvasItems.props })
    .from(canvasItems)
    .where(and(eq(canvasItems.canvasId, canvasId), eq(canvasItems.deleted, false)));
  const counts = new Map<string, number>();
  for (const item of items) {
    const asset = item.props["asset"];
    if (typeof asset === "string") counts.set(asset, (counts.get(asset) ?? 0) + 1);
  }
  return counts;
}

/**
 * DELETE /api/canvases/{id}/assets/{asset}: removes an image no live item uses. 409 `in_use` while one does. The row
 * goes first; then its original and every thumbnail are removed from R2 (R2 errors are logged, not returned). 204.
 */
canvasAssetRoutes.delete("/canvases/:id/assets/:asset", async (c) => {
  try {
    const canvas = await ownedCanvas(c);
    if (canvas instanceof Response) return canvas;
    const assetId = uuidOr404(c.req.param("asset"), NO_IMAGE);
    if (assetId instanceof Response) return assetId;
    const row = await assetRow(canvas.id, assetId);
    if (!row) return notFound(NO_IMAGE);

    const uses = (await liveUseCounts(canvas.id)).get(assetId) ?? 0;
    if (uses > 0) return apiError(409, "in_use", "This image is still used on the canvas.");

    await db
      .delete(canvasAssets)
      .where(and(eq(canvasAssets.id, assetId), eq(canvasAssets.canvasId, canvas.id)));
    const thumbKeys = Object.values(row.thumbKeys);
    for (const key of [row.objectKey, ...thumbKeys]) {
      await bucket()
        .delete(key)
        .catch((err: unknown) => console.error("canvas asset delete failed", key, err));
    }
    return new Response(null, { status: 204, headers: { "Cache-Control": "no-store" } });
  } catch (err) {
    console.error("canvas DELETE /canvases/:id/assets/:asset failed", err);
    return serverError();
  }
});

export default canvasAssetRoutes;
