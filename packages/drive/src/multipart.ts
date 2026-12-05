/**
 * Resumable multipart uploads over R2. The part maths is pure (no I/O); R2Multipart wraps the bucket calls.
 * Part numbers are 1-based, as R2 uses them.
 */

/** How many parts a file of `size` bytes is split into (each `partBytes`, the last one smaller). An empty file is one part. */
export function partCount(size: number, partBytes: number): number {
  return Math.max(1, Math.ceil(size / partBytes));
}

/** The byte range of part n (1-based) in a file of `size` bytes. */
export function partRange(
  n: number,
  size: number,
  partBytes: number,
): { offset: number; length: number } {
  const offset = (n - 1) * partBytes;
  return { offset, length: Math.max(0, Math.min(partBytes, size - offset)) };
}

/**
 * null when a part of `length` bytes is the right size for part n, else a message saying what is wrong. Every part
 * but the last must be exactly `partBytes`; the last must be what is left of the file.
 */
export function validatePart(
  n: number,
  length: number,
  size: number,
  partBytes: number,
): string | null {
  const total = partCount(size, partBytes);
  if (!Number.isInteger(n) || n < 1 || n > total) {
    return `The part number must be a whole number from 1 to ${total}.`;
  }
  const expected = partRange(n, size, partBytes).length;
  if (length !== expected) {
    return `Part ${n} must be ${expected} bytes but is ${length}.`;
  }
  return null;
}

/** Wraps the R2 multipart calls for one object key. */
export const R2Multipart = {
  /** Starts an upload and returns its id. The object gets the given content type. */
  async begin(bucket: R2Bucket, key: string, mime: string): Promise<string> {
    const upload = await bucket.createMultipartUpload(key, {
      httpMetadata: { contentType: mime },
    });
    return upload.uploadId;
  },

  /** Uploads one part (1-based) and returns its etag for complete(). */
  async uploadPart(
    bucket: R2Bucket,
    key: string,
    uploadId: string,
    n: number,
    body: ArrayBuffer | ArrayBufferView | ReadableStream | Blob,
  ): Promise<{ partNumber: number; etag: string }> {
    const upload = bucket.resumeMultipartUpload(key, uploadId);
    const part = await upload.uploadPart(n, body);
    return { partNumber: part.partNumber, etag: part.etag };
  },

  /** Assembles the parts into the object and returns it. */
  async complete(
    bucket: R2Bucket,
    key: string,
    uploadId: string,
    parts: readonly { partNumber: number; etag: string }[],
  ): Promise<R2Object> {
    const upload = bucket.resumeMultipartUpload(key, uploadId);
    return upload.complete(parts.map((p) => ({ partNumber: p.partNumber, etag: p.etag })));
  },

  /** Discards the upload and its parts. */
  async abort(bucket: R2Bucket, key: string, uploadId: string): Promise<void> {
    await bucket.resumeMultipartUpload(key, uploadId).abort();
  },
};
