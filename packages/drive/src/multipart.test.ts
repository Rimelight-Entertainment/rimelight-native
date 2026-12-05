import { describe, expect, it } from "vite-plus/test";
import { partCount, partRange, R2Multipart, validatePart } from "./multipart.ts";

const MB = 1024 * 1024;

describe("partCount", () => {
  it("rounds up and gives an empty file one part", () => {
    expect(partCount(0, 50 * MB)).toBe(1);
    expect(partCount(50 * MB, 50 * MB)).toBe(1);
    expect(partCount(50 * MB + 1, 50 * MB)).toBe(2);
    expect(partCount(120 * MB, 50 * MB)).toBe(3);
  });
});

describe("partRange", () => {
  it("gives 1-based parts, full size except the last", () => {
    const size = 120 * MB;
    expect(partRange(1, size, 50 * MB)).toEqual({ offset: 0, length: 50 * MB });
    expect(partRange(2, size, 50 * MB)).toEqual({ offset: 50 * MB, length: 50 * MB });
    expect(partRange(3, size, 50 * MB)).toEqual({ offset: 100 * MB, length: 20 * MB });
  });
});

describe("validatePart", () => {
  const size = 120 * MB;
  const part = 50 * MB;

  it("accepts the right length for each part", () => {
    expect(validatePart(1, 50 * MB, size, part)).toBeNull();
    expect(validatePart(3, 20 * MB, size, part)).toBeNull();
  });

  it("refuses a wrong length", () => {
    expect(validatePart(1, 49 * MB, size, part)).toMatch(/Part 1 must be/);
    expect(validatePart(3, 50 * MB, size, part)).toMatch(/Part 3 must be/);
  });

  it("refuses a part number outside 1..count", () => {
    expect(validatePart(0, 50 * MB, size, part)).toMatch(/from 1 to 3/);
    expect(validatePart(4, 50 * MB, size, part)).toMatch(/from 1 to 3/);
    expect(validatePart(1.5, 50 * MB, size, part)).toMatch(/from 1 to 3/);
  });
});

describe("R2Multipart", () => {
  it("passes the key, id and part number through to the bucket", async () => {
    const calls: unknown[][] = [];
    const upload = {
      uploadPart: async (n: number) => {
        calls.push(["uploadPart", n]);
        return { partNumber: n, etag: `etag-${n}` };
      },
      complete: async (parts: unknown[]) => {
        calls.push(["complete", parts]);
        return { key: "k" };
      },
      abort: async () => {
        calls.push(["abort"]);
      },
    };
    const bucket = {
      createMultipartUpload: async (key: string, opts: { httpMetadata: { contentType: string } }) => {
        calls.push(["create", key, opts.httpMetadata.contentType]);
        return { uploadId: "u1" };
      },
      resumeMultipartUpload: (key: string, id: string) => {
        calls.push(["resume", key, id]);
        return upload;
      },
    } as unknown as R2Bucket;

    const id = await R2Multipart.begin(bucket, "drive/a/f", "video/mp4");
    expect(id).toBe("u1");
    const part = await R2Multipart.uploadPart(bucket, "drive/a/f", id, 2, new Uint8Array(4));
    expect(part).toEqual({ partNumber: 2, etag: "etag-2" });
    await R2Multipart.complete(bucket, "drive/a/f", id, [part]);
    await R2Multipart.abort(bucket, "drive/a/f", id);

    expect(calls).toEqual([
      ["create", "drive/a/f", "video/mp4"],
      ["resume", "drive/a/f", "u1"],
      ["uploadPart", 2],
      ["resume", "drive/a/f", "u1"],
      ["complete", [{ partNumber: 2, etag: "etag-2" }]],
      ["resume", "drive/a/f", "u1"],
      ["abort"],
    ]);
  });
});
