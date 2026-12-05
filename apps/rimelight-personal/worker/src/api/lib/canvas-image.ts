/**
 * Pure helpers for Rimelight Space canvases (CV.2, decision 0045, and CV-V, decision 0046): canvas size limits, the
 * canvas key builders, thumbnail sizes and the video metadata check. The generic parts (image and video inspection,
 * SHA-256, Range, quota text, the import URL check) come from @rimelight/drive. No I/O, so it is unit tested.
 */
import { MAX_IMAGE_SIDE, videoExt, type VideoMime } from "@rimelight/drive/media";
import { partCount } from "@rimelight/drive/multipart";

export const CANVAS_ASSET_MAX_BYTES = 50 * 1024 * 1024;
/** The largest video file: 500 MB (CV-V, decision 0046). */
export const CANVAS_VIDEO_MAX_BYTES = 500 * 1024 * 1024;
/**
 * The size of each part of a video upload (the last one may be smaller). Cloudflare caps a request body at 100 MB
 * on the Free plan, and R2 needs every part but the last to be the same size and at least 5 MB.
 */
export const VIDEO_PART_BYTES = 64 * 1024 * 1024;
/** The longest video a canvas accepts: 24 hours. */
export const MAX_VIDEO_MS = 24 * 60 * 60 * 1000;
/** The thumbnail sizes, in pixels on the longest side. */
export const THUMB_SIZES = [256, 1024] as const;
/** One of the thumbnail sizes in THUMB_SIZES. */
export type ThumbSize = (typeof THUMB_SIZES)[number];

/** space/canvases/{canvasId}/assets/{sha256}.{ext} */
export function assetObjectKey(canvasId: string, sha256: string, ext: string): string {
  return `space/canvases/${canvasId}/assets/${sha256}.${ext}`;
}

/** space/canvases/{canvasId}/thumbs/{sha256}-{px}.webp */
export function thumbObjectKey(canvasId: string, sha256: string, px: ThumbSize): string {
  return `space/canvases/${canvasId}/thumbs/${sha256}-${px}.webp`;
}

/** "256" or "1024" as a ThumbSize, else null. */
export function parseThumbSize(raw: string): ThumbSize | null {
  for (const size of THUMB_SIZES) {
    if (raw === String(size)) return size;
  }
  return null;
}

/** How many parts a video of `bytes` is uploaded in (each VIDEO_PART_BYTES, the last one smaller). */
export function videoPartCount(bytes: number): number {
  return partCount(bytes, VIDEO_PART_BYTES);
}

/** What the client says about a video it uploads; it reads these with FFmpeg, the Worker cannot decode video. */
export type VideoMeta = {
  sha256: string;
  mime: VideoMime;
  bytes: number;
  fileName: string;
  width: number;
  height: number;
  durationMs: number;
  hasAudio: boolean;
};

/** The video metadata of a request body, or a message saying what is wrong. */
export function parseVideoMeta(
  body: Record<string, unknown>,
): { ok: true; meta: VideoMeta } | { ok: false; message: string } {
  const sha = body["sha256"];
  if (typeof sha !== "string" || !/^[0-9a-f]{64}$/.test(sha)) {
    return { ok: false, message: "sha256 is the file's SHA-256 in lower-case hex." };
  }
  const mime = body["mime"];
  if (typeof mime !== "string" || videoExt(mime) === null) {
    return {
      ok: false,
      message: "mime is video/mp4, video/quicktime, video/webm or video/x-matroska.",
    };
  }
  const bytes = body["bytes"];
  if (typeof bytes !== "number" || !Number.isSafeInteger(bytes) || bytes < 1) {
    return { ok: false, message: "bytes is the file size." };
  }
  const dims = [body["width"], body["height"]];
  if (
    dims.some((d) => typeof d !== "number" || !Number.isInteger(d) || d < 1 || d > MAX_IMAGE_SIDE)
  ) {
    return { ok: false, message: `width and height are whole pixels from 1 to ${MAX_IMAGE_SIDE}.` };
  }
  const duration = body["duration_ms"];
  if (
    typeof duration !== "number" ||
    !Number.isInteger(duration) ||
    duration < 1 ||
    duration > MAX_VIDEO_MS
  ) {
    return { ok: false, message: "duration_ms is the length in milliseconds, at most 24 hours." };
  }
  const hasAudio = body["has_audio"];
  if (typeof hasAudio !== "boolean") return { ok: false, message: "has_audio is true or false." };
  const fileName = typeof body["file_name"] === "string" ? body["file_name"] : "";
  return {
    ok: true,
    meta: {
      sha256: sha,
      mime: mime as VideoMime,
      bytes,
      fileName,
      width: dims[0] as number,
      height: dims[1] as number,
      durationMs: duration,
      hasAudio,
    },
  };
}
