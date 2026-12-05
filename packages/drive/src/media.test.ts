import { describe, expect, it } from "vite-plus/test";
import {
  checkImportUrl,
  cleanFileName,
  inspectImage,
  inspectVideo,
  MAX_IMAGE_SIDE,
  parseRange,
  quotaRefusal,
  sha256Hex,
  videoExt,
} from "./media.ts";

const bytes = (...values: number[]) => new Uint8Array(values);
const ascii = (s: string) => Array.from(s, (c) => c.charCodeAt(0));

/** A minimal PNG header: signature then IHDR with the given size. */
function png(width: number, height: number): Uint8Array {
  const be = (n: number) => [(n >>> 24) & 0xff, (n >>> 16) & 0xff, (n >>> 8) & 0xff, n & 0xff];
  return bytes(
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
    0, 0, 0, 13, ...ascii("IHDR"), ...be(width), ...be(height), 8, 6, 0, 0, 0,
  );
}

/** A minimal GIF89a with a logical screen size and `frames` image descriptors. */
function gif(width: number, height: number, frames: number): Uint8Array {
  const out: number[] = [...ascii("GIF89a"), width & 0xff, width >> 8, height & 0xff, height >> 8, 0x00, 0, 0];
  for (let i = 0; i < frames; i += 1) {
    // Image descriptor, no local table, LZW min code size, one empty data sub-block.
    out.push(0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 0);
  }
  out.push(0x3b);
  return new Uint8Array(out);
}

describe("inspectImage", () => {
  it("reads a PNG size from IHDR", () => {
    expect(inspectImage(png(640, 480))).toEqual({
      mime: "image/png",
      ext: "png",
      width: 640,
      height: 480,
      frameCount: 1,
    });
  });

  it("reads a GIF size and counts frames", () => {
    expect(inspectImage(gif(10, 20, 3))).toMatchObject({
      mime: "image/gif",
      width: 10,
      height: 20,
      frameCount: 3,
    });
  });

  it("reads a lossy WebP size", () => {
    const b = bytes(
      ...ascii("RIFF"), 0, 0, 0, 0, ...ascii("WEBP"), ...ascii("VP8 "), 0, 0, 0, 0,
      0, 0, 0, // frame tag
      0x9d, 0x01, 0x2a, // start code
      0x40, 0x01, 0x10, 0x00, // width 320, height 16 (little-endian, low 14 bits)
    );
    expect(inspectImage(b)).toMatchObject({ mime: "image/webp", width: 320, height: 16 });
  });

  it("reads a JPEG size from the start-of-frame marker", () => {
    // SOI, then SOF0 with length 17, precision 8, height 200, width 300.
    const b = bytes(0xff, 0xd8, 0xff, 0xc0, 0, 17, 8, 0, 200, 1, 44, 3);
    expect(inspectImage(b)).toMatchObject({ mime: "image/jpeg", ext: "jpg", width: 300, height: 200 });
  });

  it("returns null for unknown bytes, empty input and sides beyond the bound", () => {
    expect(inspectImage(bytes(1, 2, 3, 4))).toBeNull();
    expect(inspectImage(new Uint8Array(0))).toBeNull();
    expect(inspectImage(png(0, 10))).toBeNull();
    expect(inspectImage(png(MAX_IMAGE_SIDE + 1, 10))).toBeNull();
    expect(inspectImage(png(MAX_IMAGE_SIDE, 10))).not.toBeNull();
  });
});

describe("inspectVideo", () => {
  it("reads MP4 and MOV from the ftyp brand", () => {
    expect(inspectVideo(bytes(0, 0, 0, 24, ...ascii("ftypisom")))).toEqual({
      mime: "video/mp4",
      ext: "mp4",
    });
    expect(inspectVideo(bytes(0, 0, 0, 24, ...ascii("ftypqt  ")))).toEqual({
      mime: "video/quicktime",
      ext: "mov",
    });
  });

  it("refuses HEIF and AVIF stills", () => {
    expect(inspectVideo(bytes(0, 0, 0, 24, ...ascii("ftypheic")))).toBeNull();
    expect(inspectVideo(bytes(0, 0, 0, 24, ...ascii("ftypavif")))).toBeNull();
  });

  it("reads WebM and Matroska from the EBML DocType", () => {
    // EBML id, size, then DocType element 0x42 0x82 with size 4 "webm".
    const webm = bytes(0x1a, 0x45, 0xdf, 0xa3, 0x8f, 0x42, 0x82, 0x84, ...ascii("webm"));
    const mkv = bytes(0x1a, 0x45, 0xdf, 0xa3, 0x8f, 0x42, 0x82, 0x88, ...ascii("matroska"));
    expect(inspectVideo(webm)).toEqual({ mime: "video/webm", ext: "webm" });
    expect(inspectVideo(mkv)).toEqual({ mime: "video/x-matroska", ext: "mkv" });
  });

  it("returns null for other bytes", () => {
    expect(inspectVideo(bytes(...ascii("RIFF")))).toBeNull();
  });
});

describe("videoExt", () => {
  it("maps accepted video types and nothing else", () => {
    expect(videoExt("video/mp4")).toBe("mp4");
    expect(videoExt("video/quicktime")).toBe("mov");
    expect(videoExt("video/webm")).toBe("webm");
    expect(videoExt("video/x-matroska")).toBe("mkv");
    expect(videoExt("image/png")).toBeNull();
  });
});

describe("sha256Hex", () => {
  it("gives the lower-case hex digest", async () => {
    expect(await sha256Hex(new TextEncoder().encode("abc"))).toBe(
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
  });
});

describe("parseRange", () => {
  it("returns null when there is no usable range", () => {
    expect(parseRange(undefined, 100)).toBeNull();
    expect(parseRange("items=0-1", 100)).toBeNull();
    expect(parseRange("bytes=0-1,5-6", 100)).toBeNull();
    expect(parseRange("bytes=-", 100)).toBeNull();
  });

  it("parses start-end, open-ended and suffix ranges", () => {
    expect(parseRange("bytes=0-9", 100)).toEqual({ offset: 0, length: 10 });
    expect(parseRange("bytes=90-", 100)).toEqual({ offset: 90, length: 10 });
    expect(parseRange("bytes=-10", 100)).toEqual({ offset: 90, length: 10 });
    expect(parseRange("bytes=-500", 100)).toEqual({ offset: 0, length: 100 });
    expect(parseRange("bytes=0-500", 100)).toEqual({ offset: 0, length: 100 });
  });

  it("marks unsatisfiable ranges", () => {
    expect(parseRange("bytes=100-", 100)).toBe("unsatisfiable");
    expect(parseRange("bytes=5-2", 100)).toBe("unsatisfiable");
    expect(parseRange("bytes=-0", 100)).toBe("unsatisfiable");
  });
});

describe("quotaRefusal", () => {
  const MB = 1024 * 1024;
  const GB = 1024 * MB;

  it("is null while the bytes fit, including exactly full", () => {
    expect(quotaRefusal(GB - MB, GB, MB)).toBeNull();
  });

  it("explains the shortfall in MB and the quota in GB", () => {
    expect(quotaRefusal(GB - 3.5 * MB, GB, 12 * MB)).toBe(
      "This upload needs 12.0 MB but only 3.5 MB of the 1.0 GB quota is left.",
    );
  });

  it("never reports negative space left", () => {
    expect(quotaRefusal(2 * GB, GB, 1)).toMatch(/only 0.0 MB of the 1.0 GB/);
  });
});

describe("cleanFileName", () => {
  it("strips the path and replaces unsafe characters", () => {
    expect(cleanFileName("C:\\Users\\me\\holiday photo.jpg")).toBe("holiday photo.jpg");
    expect(cleanFileName("a/b:c?.png")).toBe("b_c_.png");
  });

  it("removes leading and trailing dots and falls back to file", () => {
    expect(cleanFileName("..hidden..")).toBe("hidden");
    expect(cleanFileName("")).toBe("file");
    expect(cleanFileName(undefined)).toBe("file");
    expect(cleanFileName("...")).toBe("file");
  });
});

describe("checkImportUrl", () => {
  it("accepts a plain https link and trims it", () => {
    const r = checkImportUrl("  https://example.com/a.png ");
    expect(r.ok).toBe(true);
  });

  it("refuses non-https, credentials and bad input", () => {
    expect(checkImportUrl("http://example.com/a.png")).toMatchObject({ ok: false });
    expect(checkImportUrl("https://user:pw@example.com/a.png")).toMatchObject({ ok: false });
    expect(checkImportUrl("not a url")).toMatchObject({ ok: false });
  });

  it("refuses private and local hosts", () => {
    for (const raw of [
      "https://localhost/x",
      "https://nas.local/x",
      "https://10.1.2.3/x",
      "https://192.168.0.5/x",
      "https://172.20.0.1/x",
      "https://169.254.1.1/x",
      "https://[::1]/x",
      "https://example.com:8443/x",
    ]) {
      expect(checkImportUrl(raw), raw).toMatchObject({ ok: false, message: "That address cannot be fetched." });
    }
  });
});
