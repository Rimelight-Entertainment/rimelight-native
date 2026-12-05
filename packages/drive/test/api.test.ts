import { SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";

const ORIGIN = "https://drive.test";
type Role = "viewer" | "editor" | "manager";

/** The test host's part size (5 MiB, the R2 minimum for every part but the last). */
const PART = 5 * 1024 * 1024;
/** Two full parts and a short last part: three parts in all. */
const BIG_SIZE = 2 * PART + 1000;

/** A fresh drive id, so each test starts from empty storage. */
function driveOf(kind: "user" | "project" | "org", label = "t"): string {
  return `${kind}:${label}-${crypto.randomUUID()}`;
}

/** One request to the test worker as the given role (null means no role header, so no access). */
async function call(
  role: Role | null,
  method: string,
  path: string,
  opts: { json?: unknown; bytes?: Uint8Array; headers?: Record<string, string> } = {},
): Promise<Response> {
  const headers: Record<string, string> = { ...(opts.headers ?? {}) };
  if (role !== null) headers["x-test-role"] = role;
  let body: BodyInit | undefined;
  if (opts.json !== undefined) {
    headers["content-type"] = "application/json";
    body = JSON.stringify(opts.json);
  } else if (opts.bytes !== undefined) {
    headers["content-length"] = String(opts.bytes.byteLength);
    body = opts.bytes;
  }
  return SELF.fetch(`${ORIGIN}${path}`, { method, headers, ...(body !== undefined ? { body } : {}) });
}

const enc = (s: string) => new TextEncoder().encode(s);

/** Deterministic bytes of length n, so a range can be checked against the source. */
function pattern(n: number): Uint8Array {
  const out = new Uint8Array(n);
  for (let i = 0; i < n; i += 1) out[i] = i % 251;
  return out;
}

const BIG = pattern(BIG_SIZE);

async function sha(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Uploads bytes the way a client does: one PUT parts/1 for a single-part file, or one PUT per part plus complete
 * for a multipart file. Returns the file row.
 */
async function uploadBytes(role: Role, drive: string, name: string, bytes: Uint8Array, folder: string | null = null) {
  const created = await call(role, "POST", `/drives/${drive}/uploads`, {
    json: { folder, name, size: bytes.byteLength, mime: "text/plain" },
  });
  expect(created.status).toBe(201);
  const { file, uploadId, partBytes, totalParts } = (await created.json()) as {
    file: { id: string; name: string; size: number };
    uploadId: string | null;
    partBytes: number;
    totalParts: number;
  };
  if (uploadId === null) {
    const put = await call(role, "PUT", `/drives/${drive}/uploads/${file.id}/parts/1`, { bytes });
    expect(put.status).toBe(200);
  } else {
    expect(totalParts).toBe(Math.ceil(bytes.byteLength / partBytes));
    for (let n = 1; n <= totalParts; n += 1) {
      const start = (n - 1) * partBytes;
      const put = await call(role, "PUT", `/drives/${drive}/uploads/${file.id}/parts/${n}`, {
        bytes: bytes.slice(start, start + partBytes),
      });
      expect(put.status).toBe(200);
    }
    const done = await call(role, "POST", `/drives/${drive}/uploads/${file.id}/complete`, { json: {} });
    expect(done.status).toBe(200);
  }
  return file;
}

const uploadText = (role: Role, drive: string, name: string, text: string, folder: string | null = null) =>
  uploadBytes(role, drive, name, enc(text), folder);

async function listFiles(role: Role, drive: string, folder?: string) {
  const q = folder ? `?folder=${folder}` : "";
  const res = await call(role, "GET", `/drives/${drive}/list${q}`);
  expect(res.status).toBe(200);
  return (await res.json()) as { files: { id: string; name: string; uploadState: string }[] };
}

describe("public route", () => {
  it("serves a public file under its own name at the mount prefix, with no session", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "pub.txt", "open");
    const shared = await call("manager", "PATCH", `/drives/${drive}/files/${file.id}`, { json: { public: true } });
    expect(shared.status).toBe(200);

    const res = await call(null, "GET", `/public/drive/${drive}/${file.id}/pub.txt`);
    expect(res.status).toBe(200);
    expect(await res.text()).toBe("open");

    const wrongName = await call(null, "GET", `/public/drive/${drive}/${file.id}/other.txt`);
    expect(wrongName.status).toBe(404);
  });

  it("refuses a file that is not public", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "private.txt", "shh");
    const res = await call(null, "GET", `/public/drive/${drive}/${file.id}/private.txt`);
    expect(res.status).toBe(404);
  });
});

describe("permission matrix", () => {
  it("viewer lists and downloads but cannot upload, rename or trash", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "notes.txt", "hello");

    const list = await call("viewer", "GET", `/drives/${drive}/list`);
    expect(list.status).toBe(200);

    const download = await call("viewer", "GET", `/drives/${drive}/files/${file.id}/content`);
    expect(download.status).toBe(200);
    expect(await download.text()).toBe("hello");

    const upload = await call("viewer", "POST", `/drives/${drive}/uploads`, {
      json: { folder: null, name: "x.txt", size: 1, mime: "text/plain" },
    });
    expect(upload.status).toBe(403);
    expect(await upload.json()).toEqual({ error: "forbidden", permission: "drive.upload" });

    const rename = await call("viewer", "PATCH", `/drives/${drive}/files/${file.id}`, { json: { name: "y.txt" } });
    expect(rename.status).toBe(403);
    expect(await rename.json()).toEqual({ error: "forbidden", permission: "drive.rename" });

    const trash = await call("viewer", "POST", `/drives/${drive}/trash`, { json: { files: [file.id], folders: [] } });
    expect(trash.status).toBe(403);
    expect(await trash.json()).toEqual({ error: "forbidden", permission: "drive.trash" });
  });

  it("editor cannot purge or change public links; manager can purge", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "a.txt", "a");
    await call("editor", "POST", `/drives/${drive}/trash`, { json: { files: [file.id], folders: [] } });

    const purge = await call("editor", "DELETE", `/drives/${drive}/purge`, { json: { files: [file.id], folders: [] } });
    expect(purge.status).toBe(403);
    expect(await purge.json()).toEqual({ error: "forbidden", permission: "drive.purge" });

    const pub = await call("editor", "PATCH", `/drives/${drive}/files/${file.id}`, { json: { public: true } });
    expect(pub.status).toBe(403);
    expect(await pub.json()).toEqual({ error: "forbidden", permission: "drive.public_link" });

    const done = await call("manager", "DELETE", `/drives/${drive}/purge`, { json: { files: [file.id], folders: [] } });
    expect(done.status).toBe(200);
    expect(await done.json()).toEqual({ purged: { files: 1, folders: 0 } });
  });

  it("a caller without view gets 404, not 403, so existence is not leaked", async () => {
    const drive = driveOf("project");
    await uploadText("editor", drive, "a.txt", "a");
    const res = await call(null, "GET", `/drives/${drive}/list`);
    expect(res.status).toBe(404);
    expect(await res.json()).toEqual({ error: "not_found" });
  });

  it("a malformed drive id is 400", async () => {
    const res = await call("manager", "GET", `/drives/bogus/list`);
    expect(res.status).toBe(400);
  });

  it("GET /drives/:id reports usage, limits and the caller's permissions", async () => {
    const drive = driveOf("project");
    await uploadText("editor", drive, "a.txt", "abcd");
    const res = await call("viewer", "GET", `/drives/${drive}`);
    expect(res.status).toBe(200);
    const body = (await res.json()) as Record<string, unknown>;
    expect(body["usage"]).toBe(4);
    expect(body["limit"]).toBe(100 * 1024 * 1024);
    expect(body["limits"]).toEqual({ maxFileBytes: 64 * 1024 * 1024, partBytes: PART, trashRetentionDays: 30 });
    expect(body["permissions"]).toEqual(expect.arrayContaining(["drive.view", "drive.download", "drive.quota.view"]));
    expect(body["permissions"]).not.toContain("drive.upload");
  });
});

describe("uploads and downloads", () => {
  it("uploads a single-part file through PUT parts/1 and downloads it", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "hello.txt", "hello world");
    expect(file.size).toBe(11);

    const list = await listFiles("viewer", drive);
    expect(list.files.map((f) => f.name)).toEqual(["hello.txt"]);
    expect(list.files[0]?.uploadState).toBe("ready");

    const res = await call("viewer", "GET", `/drives/${drive}/files/${file.id}/content`);
    expect(res.headers.get("content-type")).toBe("text/plain");
    expect(res.headers.get("content-disposition")).toMatch(/^inline; filename="hello\.txt"/);
    expect(res.headers.get("etag")).toBeTruthy();
    expect(await res.text()).toBe("hello world");
  });

  it("uploads in parts with resume status, then completes", async () => {
    const drive = driveOf("project");
    const created = await call("editor", "POST", `/drives/${drive}/uploads`, {
      json: { folder: null, name: "big.bin", size: BIG_SIZE, mime: "application/octet-stream" },
    });
    expect(created.status).toBe(201);
    const { file, uploadId, partBytes, totalParts } = (await created.json()) as {
      file: { id: string };
      uploadId: string;
      partBytes: number;
      totalParts: number;
    };
    expect(uploadId).toBeTruthy();
    expect([partBytes, totalParts]).toEqual([PART, 3]);

    // Part 1 arrives, then the upload is interrupted: resume reports only part 1.
    const p1 = await call("editor", "PUT", `/drives/${drive}/uploads/${file.id}/parts/1`, {
      bytes: BIG.slice(0, PART),
    });
    expect(p1.status).toBe(200);
    const partial = await call("editor", "GET", `/drives/${drive}/uploads/${file.id}`);
    expect(await partial.json()).toEqual({ receivedParts: [1], totalParts: 3 });

    // A part of the wrong size is refused before anything is stored.
    const bad = await call("editor", "PUT", `/drives/${drive}/uploads/${file.id}/parts/2`, { bytes: enc("short") });
    expect(bad.status).toBe(400);

    // Completing with parts missing is refused.
    const early = await call("editor", "POST", `/drives/${drive}/uploads/${file.id}/complete`, { json: {} });
    expect(early.status).toBe(400);

    const p2 = await call("editor", "PUT", `/drives/${drive}/uploads/${file.id}/parts/2`, {
      bytes: BIG.slice(PART, 2 * PART),
    });
    expect(p2.status).toBe(200);
    const p3 = await call("editor", "PUT", `/drives/${drive}/uploads/${file.id}/parts/3`, {
      bytes: BIG.slice(2 * PART),
    });
    expect(p3.status).toBe(200);
    const resume = await call("editor", "GET", `/drives/${drive}/uploads/${file.id}`);
    expect(await resume.json()).toEqual({ receivedParts: [1, 2, 3], totalParts: 3 });

    const done = await call("editor", "POST", `/drives/${drive}/uploads/${file.id}/complete`, { json: {} });
    expect(done.status).toBe(200);
    const body = (await done.json()) as { file: { uploadState: string; size: number } };
    expect(body.file.uploadState).toBe("ready");
    expect(body.file.size).toBe(BIG_SIZE);

    const tail = await call("viewer", "GET", `/drives/${drive}/files/${file.id}/content`, {
      headers: { range: "bytes=-1000" },
    });
    expect(tail.status).toBe(206);
    expect(new Uint8Array(await tail.arrayBuffer())).toEqual(BIG.slice(-1000));
  });

  it("serves Range requests with 206 and Content-Range, and 416 when unsatisfiable", async () => {
    const drive = driveOf("project");
    const file = await uploadBytes("editor", drive, "range.bin", BIG);
    const url = `/drives/${drive}/files/${file.id}/content`;

    const head = await call("viewer", "GET", url, { headers: { range: "bytes=0-4" } });
    expect(head.status).toBe(206);
    expect(head.headers.get("content-range")).toBe(`bytes 0-4/${BIG_SIZE}`);
    expect(head.headers.get("content-length")).toBe("5");
    expect(new Uint8Array(await head.arrayBuffer())).toEqual(BIG.slice(0, 5));

    // A range that crosses the first part boundary.
    const cross = await call("viewer", "GET", url, { headers: { range: `bytes=${PART - 5}-${PART + 4}` } });
    expect(cross.status).toBe(206);
    expect(new Uint8Array(await cross.arrayBuffer())).toEqual(BIG.slice(PART - 5, PART + 5));

    const none = await call("viewer", "GET", url, { headers: { range: `bytes=${BIG_SIZE}-` } });
    expect(none.status).toBe(416);
    expect(none.headers.get("content-range")).toBe(`bytes */${BIG_SIZE}`);
  });

  it("download=1 sends an attachment disposition and the download is audited", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "report (final).txt", "x");
    const res = await call("viewer", "GET", `/drives/${drive}/files/${file.id}/content?download=1`);
    expect(res.headers.get("content-disposition")).toMatch(/^attachment; filename=/);
    expect(res.headers.get("content-disposition")).toContain("filename*=UTF-8''report%20%28final%29.txt");

    const audit = (await (await SELF.fetch(`${ORIGIN}/__audit`)).json()) as { driveId: string; action: string }[];
    expect(audit.some((e) => e.driveId === drive && e.action === "file.download")).toBe(true);
  });

  it("a thumb is stored and read back", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "pic.png", "not really a png");
    const none = await call("viewer", "GET", `/drives/${drive}/files/${file.id}/thumb`);
    expect(none.status).toBe(404);

    const put = await call("editor", "PUT", `/drives/${drive}/files/${file.id}/thumb`, { bytes: enc("webp-bytes") });
    expect(put.status).toBe(200);
    const got = await call("viewer", "GET", `/drives/${drive}/files/${file.id}/thumb`);
    expect(got.headers.get("content-type")).toBe("image/webp");
    expect(new TextDecoder().decode(await got.arrayBuffer())).toBe("webp-bytes");
  });
});

describe("names and references", () => {
  it("a taken name is 409 name_taken with a suggestion, and nothing is overwritten", async () => {
    const drive = driveOf("project");
    await uploadText("editor", drive, "dup.txt", "first");
    const again = await call("editor", "POST", `/drives/${drive}/uploads`, {
      json: { folder: null, name: "dup.txt", size: 2, mime: "text/plain" },
    });
    expect(again.status).toBe(409);
    expect(await again.json()).toEqual({ error: "name_taken", suggestion: "dup (2).txt" });

    const folder = await call("editor", "POST", `/drives/${drive}/folders`, { json: { parent: null, name: "Docs" } });
    expect(folder.status).toBe(201);
    const dupFolder = await call("editor", "POST", `/drives/${drive}/folders`, { json: { parent: null, name: "Docs" } });
    expect(dupFolder.status).toBe(409);
    expect(await dupFolder.json()).toEqual({ error: "name_taken", suggestion: "Docs (2)" });
  });

  it("a referenced file cannot be trashed until forced", async () => {
    const drive = driveOf("project");
    const file = await uploadText("editor", drive, "page-asset.txt", "asset");
    const ref = await call("viewer", "POST", `/drives/${drive}/files/${file.id}/refs`, {
      json: { source_kind: "page", source_id: "p1", source_title: "Home" },
    });
    expect(ref.status).toBe(201);

    const refused = await call("editor", "POST", `/drives/${drive}/trash`, { json: { files: [file.id], folders: [] } });
    expect(refused.status).toBe(409);
    const refusedBody = (await refused.json()) as { error: string; refs: { sourceId: string }[] };
    expect(refusedBody.error).toBe("referenced");
    expect(refusedBody.refs.map((r) => r.sourceId)).toEqual(["p1"]);

    const forced = await call("editor", "POST", `/drives/${drive}/trash?force=1`, {
      json: { files: [file.id], folders: [] },
    });
    expect(forced.status).toBe(200);
    expect(await forced.json()).toEqual({ trashed: { files: 1, folders: 0 } });
  });
});

describe("transfer between drives", () => {
  it("copy respects canTransfer, keeps the source, and refuses when the target quota is full", async () => {
    const source = driveOf("project", "src");
    const target = driveOf("user", "dst");
    const first = await uploadText("editor", source, "doc.txt", "x".repeat(600));
    const second = await uploadText("editor", source, "doc2.txt", "y".repeat(600));

    const denied = await call("editor", "POST", `/drives/${source}/transfer`, {
      json: { to: driveOf("project", "other"), files: [first.id], folders: [], mode: "move" },
    });
    expect(denied.status).toBe(403);
    expect(await denied.json()).toEqual({ error: "transfer_not_allowed" });

    const copied = await call("editor", "POST", `/drives/${source}/transfer`, {
      json: { to: target, files: [first.id], folders: [], mode: "copy" },
    });
    expect(copied.status).toBe(200);
    expect(await copied.json()).toEqual({ transferred: { files: 1, folders: 0 }, mode: "copy" });

    // Still in the source, and present in the target with the same bytes.
    expect((await listFiles("viewer", source)).files.map((f) => f.name).sort()).toEqual(["doc.txt", "doc2.txt"]);
    const target1 = await listFiles("viewer", target);
    expect(target1.files.map((f) => f.name)).toEqual(["doc.txt"]);
    const copy = await call("viewer", "GET", `/drives/${target}/files/${target1.files[0]!.id}/content`);
    expect(await copy.text()).toBe("x".repeat(600));

    // The user drive holds 600 of its 1000 bytes; a second 600-byte copy does not fit.
    const full = await call("editor", "POST", `/drives/${source}/transfer`, {
      json: { to: target, files: [second.id], folders: [], mode: "copy" },
    });
    expect(full.status).toBe(413);
    const fullBody = (await full.json()) as { error: string; message: string };
    expect(fullBody.error).toBe("quota");
    expect(fullBody.message).toMatch(/quota/);
  });

  it("copies a multipart file from an org drive into a project with its bytes intact", async () => {
    const source = driveOf("org", "src");
    const target = driveOf("project", "dst");
    const file = await uploadBytes("editor", source, "archive.bin", BIG);

    const res = await call("editor", "POST", `/drives/${source}/transfer`, {
      json: { to: target, files: [file.id], folders: [], mode: "copy" },
    });
    expect(res.status).toBe(200);

    const moved = await listFiles("viewer", target);
    expect(moved.files.map((f) => f.name)).toEqual(["archive.bin"]);
    const content = await call("viewer", "GET", `/drives/${target}/files/${moved.files[0]!.id}/content`);
    expect(content.status).toBe(200);
    const copied = new Uint8Array(await content.arrayBuffer());
    expect(copied.byteLength).toBe(BIG_SIZE);
    expect(await sha(copied)).toBe(await sha(BIG));
  });

  it("move copies the file over and removes it from the source (org -> user)", async () => {
    const source = driveOf("org", "src");
    const target = driveOf("user", "dst");
    const file = await uploadText("editor", source, "moved.txt", "moving bytes");

    const res = await call("editor", "POST", `/drives/${source}/transfer`, {
      json: { to: target, files: [file.id], folders: [], mode: "move" },
    });
    expect(res.status).toBe(200);
    expect((await listFiles("viewer", source)).files).toEqual([]);
    const moved = await listFiles("viewer", target);
    expect(moved.files.map((f) => f.name)).toEqual(["moved.txt"]);
    const content = await call("viewer", "GET", `/drives/${target}/files/${moved.files[0]!.id}/content`);
    expect(await content.text()).toBe("moving bytes");
  });

  it("a name that is already on the target stops the transfer with 409 before any copy", async () => {
    const source = driveOf("project", "src");
    const target = driveOf("user", "dst");
    await uploadText("editor", target, "same.txt", "already here");
    const file = await uploadText("editor", source, "same.txt", "incoming");

    const res = await call("editor", "POST", `/drives/${source}/transfer`, {
      json: { to: target, files: [file.id], folders: [], mode: "copy" },
    });
    expect(res.status).toBe(409);
    expect(await res.json()).toEqual({ error: "name_taken", suggestion: "same (2).txt" });
    expect((await listFiles("viewer", target)).files.map((f) => f.name)).toEqual(["same.txt"]);
  });

  it("copies a folder tree into the target folder", async () => {
    const source = driveOf("project", "src");
    const target = driveOf("user", "dst");
    const folder = await call("editor", "POST", `/drives/${source}/folders`, { json: { parent: null, name: "Pics" } });
    const pics = ((await folder.json()) as { folder: { id: string } }).folder.id;
    await uploadText("editor", source, "cat.txt", "meow", pics);

    const res = await call("editor", "POST", `/drives/${source}/transfer`, {
      json: { to: target, files: [], folders: [pics], mode: "copy" },
    });
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ transferred: { files: 1, folders: 1 }, mode: "copy" });

    const root = await listFiles("viewer", target);
    expect(root.files).toEqual([]);
    const copiedFolder = await call("viewer", "GET", `/drives/${target}/list`);
    const { folders } = (await copiedFolder.json()) as { folders: { id: string; name: string }[] };
    expect(folders.map((f) => f.name)).toEqual(["Pics"]);
    const inside = await listFiles("viewer", target, folders[0]!.id);
    expect(inside.files.map((f) => f.name)).toEqual(["cat.txt"]);
  });
});
