/**
 * Pure rules for the music blob's file attachments: how an attachment URL names a drive file, and which drive refs a
 * blob holds. No database or bindings here, so the rules are testable on their own. The I/O lives in drive.ts.
 */

/** The `source_kind` the music blob registers its drive refs under. */
export const MUSIC_SOURCE_KIND = "music";

/** One drive ref a music attachment holds: the drive file, the attachment (the source id), and the piece title. */
export type MusicDriveRef = {
  driveId: string;
  fileId: string;
  sourceId: string;
  title: string;
};

type AttachmentLike = { id: string; url: string } & Record<string, unknown>;
type PieceLike = { title: string; attachments: AttachmentLike[] };

const DRIVE_URI = /^drive:\/\/([^/]+)\/([^/]+)$/;

/** The stable reference to a drive file: `drive://<driveId>/<fileId>`. */
export function driveUri(driveId: string, fileId: string): string {
  return `drive://${driveId}/${fileId}`;
}

/** The drive id and file id a `drive://` reference names, or null for any other URL. */
export function parseDriveUri(url: string): { driveId: string; fileId: string } | null {
  const match = DRIVE_URI.exec(url);
  return match ? { driveId: match[1]!, fileId: match[2]! } : null;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isAttachment(value: unknown): value is AttachmentLike {
  return isRecord(value) && typeof value.id === "string" && typeof value.url === "string";
}

/**
 * Every repertoire piece of the blob (piano and guitar) with its attachments. The objects are the blob's own, so a
 * caller that changes an attachment changes the blob. A blob of any other shape yields nothing.
 */
function piecesOf(data: unknown): PieceLike[] {
  if (!isRecord(data)) return [];
  const pieces: PieceLike[] = [];
  for (const studio of ["piano", "guitar"]) {
    const instrument = data[studio];
    if (!isRecord(instrument) || !Array.isArray(instrument.repertoire)) continue;
    for (const piece of instrument.repertoire) {
      if (!isRecord(piece) || !Array.isArray(piece.attachments)) continue;
      pieces.push({
        title: typeof piece.title === "string" ? piece.title : "",
        attachments: piece.attachments.filter(isAttachment),
      });
    }
  }
  return pieces;
}

/** The drive refs the blob holds: one per attachment whose URL is a `drive://` reference. */
export function driveRefsOf(data: unknown): MusicDriveRef[] {
  const refs: MusicDriveRef[] = [];
  for (const piece of piecesOf(data)) {
    for (const attachment of piece.attachments) {
      const parsed = parseDriveUri(attachment.url);
      if (!parsed) continue;
      refs.push({ driveId: parsed.driveId, fileId: parsed.fileId, sourceId: attachment.id, title: piece.title });
    }
  }
  return refs;
}

/** The refs of `previous` that `next` no longer holds (same drive file and attachment). */
export function refsToRemove(previous: MusicDriveRef[], next: MusicDriveRef[]): MusicDriveRef[] {
  const kept = new Set(next.map(refKey));
  return previous.filter((ref) => !kept.has(refKey(ref)));
}

function refKey(ref: MusicDriveRef): string {
  return `${ref.driveId}\u0000${ref.fileId}\u0000${ref.sourceId}`;
}
