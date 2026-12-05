import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import type { UploadLimits } from "../src/drive-do/index.ts";
import type { DriveEnv } from "../src/types.ts";

const bindings = env as unknown as DriveEnv;
const ACTOR = "user-1";
const MB = 1024 * 1024;
const LIMITS: UploadLimits = { quotaBytes: 5_000 * MB, maxFileBytes: 5 * 1024 * MB, partBytes: 50 * MB };

let counter = 0;
/** A fresh, initialised drive for one test. */
async function drive() {
  counter += 1;
  const driveId = `user:test-${counter}-${crypto.randomUUID()}` as const;
  const stub = bindings.DRIVE_DO.get(bindings.DRIVE_DO.idFromName(driveId));
  const init = await stub.init(driveId, 30);
  expect(init).toEqual({ ok: true });
  return { stub, driveId };
}

type Stub = Awaited<ReturnType<typeof drive>>["stub"];

/** Uploads a small file in one PUT and returns its ready row. */
async function putFile(stub: Stub, folderId: string | null, name: string, text: string, mime = "text/plain") {
  const bytes = new TextEncoder().encode(text);
  const begun = await stub.beginUpload({ folderId, name, size: bytes.byteLength, mime }, ACTOR, LIMITS);
  if (!begun.ok) throw new Error(`beginUpload failed: ${JSON.stringify(begun)}`);
  const done = await stub.putSingle(begun.file.id, bytes.buffer as ArrayBuffer, bytes.byteLength);
  if (!done.ok) throw new Error(`putSingle failed: ${JSON.stringify(done)}`);
  return done.file;
}

describe("DriveDO folders", () => {
  it("creates, lists, renames and moves folders with breadcrumbs", async () => {
    const { stub } = await drive();
    const docs = await stub.createFolder(null, "Docs", ACTOR);
    if (!docs.ok) throw new Error("create failed");
    const work = await stub.createFolder(docs.folder.id, "Work", ACTOR);
    if (!work.ok) throw new Error("create failed");

    const root = await stub.list(null, false);
    expect(root.ok && root.folders.map((f) => f.name)).toEqual(["Docs"]);

    const inside = await stub.list(work.folder.id, false);
    expect(inside.ok && inside.path.map((p) => p.name)).toEqual(["Docs", "Work"]);

    const renamed = await stub.updateFolder(work.folder.id, { name: "Archive" });
    expect(renamed.ok && renamed.folder.name).toBe("Archive");

    const moved = await stub.updateFolder(work.folder.id, { parentId: null });
    expect(moved.ok && moved.folder.parentId).toBe(null);
    const rootAfter = await stub.list(null, false);
    expect(rootAfter.ok && rootAfter.folders.map((f) => f.name).sort()).toEqual(["Archive", "Docs"]);
  });

  it("counts live subfolders per folder, ignoring trashed ones", async () => {
    const { stub } = await drive();
    const docs = await stub.createFolder(null, "Docs", ACTOR);
    if (!docs.ok) throw new Error("create failed");
    const empty = await stub.createFolder(null, "Empty", ACTOR);
    if (!empty.ok) throw new Error("create failed");
    const work = await stub.createFolder(docs.folder.id, "Work", ACTOR);
    if (!work.ok) throw new Error("create failed");
    await stub.createFolder(docs.folder.id, "Notes", ACTOR);

    const root = await stub.list(null, false);
    expect(root.ok && root.folders.map((f) => [f.name, f.childFolderCount])).toEqual([
      ["Docs", 2],
      ["Empty", 0],
    ]);

    await stub.trash({ files: [], folders: [work.folder.id] }, ACTOR, false);
    const after = await stub.list(null, false);
    expect(after.ok && after.folders[0]?.childFolderCount).toBe(1);
  });

  it("suggests the first free name when a folder name is taken", async () => {
    const { stub } = await drive();
    await stub.createFolder(null, "Photos", ACTOR);
    const again = await stub.createFolder(null, "Photos", ACTOR);
    expect(again).toEqual({ ok: false, error: "name_taken", suggestion: "Photos (2)" });

    await stub.createFolder(null, "Photos (2)", ACTOR);
    const third = await stub.createFolder(null, "Photos", ACTOR);
    expect(third).toEqual({ ok: false, error: "name_taken", suggestion: "Photos (3)" });
  });

  it("suggests name (2).ext for files and refuses names with slashes", async () => {
    const { stub } = await drive();
    await putFile(stub, null, "report.pdf", "a", "application/pdf");
    const begun = await stub.beginUpload({ folderId: null, name: "report.pdf", size: 1, mime: "application/pdf" }, ACTOR, LIMITS);
    expect(begun).toEqual({ ok: false, error: "name_taken", suggestion: "report (2).pdf" });

    const bad = await stub.createFolder(null, "a/b", ACTOR);
    expect(bad.ok).toBe(false);
    expect(bad.ok === false && bad.error).toBe("invalid");
    const empty = await stub.createFolder(null, "   ", ACTOR);
    expect(empty.ok === false && empty.error).toBe("invalid");
  });

  it("refuses to move a folder into its own subtree", async () => {
    const { stub } = await drive();
    const a = await stub.createFolder(null, "A", ACTOR);
    if (!a.ok) throw new Error("create failed");
    const b = await stub.createFolder(a.folder.id, "B", ACTOR);
    if (!b.ok) throw new Error("create failed");
    const c = await stub.createFolder(b.folder.id, "C", ACTOR);
    if (!c.ok) throw new Error("create failed");

    expect((await stub.updateFolder(a.folder.id, { parentId: c.folder.id })).ok).toBe(false);
    expect((await stub.updateFolder(a.folder.id, { parentId: a.folder.id })).ok).toBe(false);
    const refused = await stub.updateFolder(a.folder.id, { parentId: c.folder.id });
    expect(refused.ok === false && refused.error).toBe("invalid");
    // A sibling move is fine.
    const ok = await stub.updateFolder(c.folder.id, { parentId: null });
    expect(ok.ok).toBe(true);
  });
});

describe("DriveDO trash and restore", () => {
  it("trashes a folder with its contents, lists it in trash, and restores it", async () => {
    const { stub } = await drive();
    const folder = await stub.createFolder(null, "Trip", ACTOR);
    if (!folder.ok) throw new Error("create failed");
    const photo = await putFile(stub, folder.folder.id, "beach.jpg", "jpg", "image/jpeg");

    const trashed = await stub.trash({ files: [], folders: [folder.folder.id] }, ACTOR, false);
    expect(trashed).toEqual({ ok: true, trashed: { files: 1, folders: 1 } });

    const root = await stub.list(null, false);
    expect(root.ok && root.folders).toEqual([]);
    const trashList = await stub.list(null, true);
    expect(trashList.ok && trashList.folders.map((f) => f.id)).toEqual([folder.folder.id]);
    expect(trashList.ok && trashList.files).toEqual([]);

    const restored = await stub.restore({ files: [], folders: [folder.folder.id] });
    expect(restored.ok && restored.renamed).toEqual([]);
    const back = await stub.list(folder.folder.id, false);
    expect(back.ok && back.files.map((f) => f.id)).toEqual([photo.id]);
    expect(back.ok && back.files[0]?.trashedAt).toBe(null);
  });

  it("restores a file to the root when its folder is still trashed", async () => {
    const { stub } = await drive();
    const folder = await stub.createFolder(null, "Old", ACTOR);
    if (!folder.ok) throw new Error("create failed");
    const note = await putFile(stub, folder.folder.id, "note.txt", "hi");
    await stub.trash({ files: [note.id], folders: [] }, ACTOR, false);
    await stub.trash({ files: [], folders: [folder.folder.id] }, ACTOR, false);

    const restored = await stub.restore({ files: [note.id], folders: [] });
    expect(restored.ok).toBe(true);
    const root = await stub.list(null, false);
    expect(root.ok && root.files.map((f) => f.name)).toEqual(["note.txt"]);
  });

  it("renames a restored file when its name is now taken", async () => {
    const { stub } = await drive();
    const old = await putFile(stub, null, "x.txt", "old");
    await stub.trash({ files: [old.id], folders: [] }, ACTOR, false);
    await putFile(stub, null, "x.txt", "new");

    const restored = await stub.restore({ files: [old.id], folders: [] });
    expect(restored.ok && restored.renamed).toEqual([{ id: old.id, from: "x.txt", to: "x (2).txt" }]);
    const root = await stub.list(null, false);
    expect(root.ok && root.files.map((f) => f.name).sort()).toEqual(["x (2).txt", "x.txt"]);
  });

  it("blocks trashing a referenced file unless forced", async () => {
    const { stub } = await drive();
    const file = await putFile(stub, null, "deck.pdf", "pdf", "application/pdf");
    await stub.addRef(file.id, { sourceKind: "doc", sourceId: "d1", sourceTitle: "Plan" });

    const blocked = await stub.trash({ files: [file.id], folders: [] }, ACTOR, false);
    expect(blocked.ok).toBe(false);
    expect(blocked.ok === false && blocked.error).toBe("referenced");
    expect(blocked.ok === false && blocked.error === "referenced" && blocked.refs.map((r) => r.sourceId)).toEqual(["d1"]);

    const forced = await stub.trash({ files: [file.id], folders: [] }, ACTOR, true);
    expect(forced.ok).toBe(true);
  });

  it("finds references inside a folder being trashed", async () => {
    const { stub } = await drive();
    const folder = await stub.createFolder(null, "Shared", ACTOR);
    if (!folder.ok) throw new Error("create failed");
    const file = await putFile(stub, folder.folder.id, "logo.png", "png", "image/png");
    await stub.addRef(file.id, { sourceKind: "page", sourceId: "p1", sourceTitle: "Home" });

    const blocked = await stub.trash({ files: [], folders: [folder.folder.id] }, ACTOR, false);
    expect(blocked.ok === false && blocked.error).toBe("referenced");
  });
});

describe("DriveDO uploads", () => {
  it("refuses an upload that would pass the quota, with the message", async () => {
    const { stub } = await drive();
    const small = { quotaBytes: 100, maxFileBytes: 1000, partBytes: 50 };
    const first = await stub.beginUpload({ folderId: null, name: "a.bin", size: 60, mime: "application/octet-stream" }, ACTOR, small);
    expect(first.ok).toBe(true);

    const second = await stub.beginUpload({ folderId: null, name: "b.bin", size: 60, mime: "application/octet-stream" }, ACTOR, small);
    expect(second.ok).toBe(false);
    expect(second.ok === false && second.error).toBe("quota");
    expect(second.ok === false && second.error === "quota" && second.message).toMatch(/quota is left/);
    expect(await stub.usage()).toBe(60);
  });

  it("refuses a file over the maximum size", async () => {
    const { stub } = await drive();
    const res = await stub.beginUpload({ folderId: null, name: "big.bin", size: 2000, mime: "application/octet-stream" }, ACTOR, {
      quotaBytes: 10_000,
      maxFileBytes: 1000,
      partBytes: 50,
    });
    expect(res.ok === false && res.error).toBe("invalid");
  });

  it("uploads in parts, resumes, and completes with the bytes in R2", async () => {
    const { stub } = await drive();
    // R2 requires every part but the last to be at least 5 MiB, so the parts here are real-sized.
    const part = 5 * MB;
    const small = { quotaBytes: 100 * MB, maxFileBytes: 100 * MB, partBytes: part };
    const data = new Uint8Array(2 * part + 1000).map((_, i) => i % 251);
    const begun = await stub.beginUpload({ folderId: null, name: "big.bin", size: data.byteLength, mime: "application/octet-stream" }, ACTOR, small);
    if (!begun.ok) throw new Error("begin failed");
    expect(begun.uploadId).not.toBeNull();
    expect(begun.totalParts).toBe(3);
    expect(begun.partBytes).toBe(part);

    const id = begun.file.id;
    const wrongSize = await stub.uploadPart(id, 1, data.slice(0, 1000).buffer as ArrayBuffer, 1000);
    expect(wrongSize.ok === false && wrongSize.error).toBe("invalid");

    const p1 = await stub.uploadPart(id, 1, data.slice(0, part).buffer as ArrayBuffer, part);
    expect(p1.ok).toBe(true);
    const p2 = await stub.uploadPart(id, 2, data.slice(part, 2 * part).buffer as ArrayBuffer, part);
    expect(p2.ok).toBe(true);

    const mid = await stub.uploadStatus(id);
    expect(mid.ok && mid.receivedParts).toEqual([1, 2]);

    const early = await stub.completeUpload(id);
    expect(early.ok).toBe(false);

    const p3 = await stub.uploadPart(id, 3, data.slice(2 * part).buffer as ArrayBuffer, 1000);
    expect(p3.ok).toBe(true);
    const done = await stub.completeUpload(id, { width: 1, height: 2 });
    expect(done.ok && done.file.uploadState).toBe("ready");
    expect(done.ok && done.file.size).toBe(data.byteLength);

    const got = await stub.getFile(id);
    if (!got.ok) throw new Error("getFile failed");
    const object = await bindings.DRIVE_BUCKET.get(got.r2Key);
    expect(object?.size).toBe(data.byteLength);
    const stored = new Uint8Array((await object?.arrayBuffer()) ?? new ArrayBuffer(0));
    expect(stored.every((byte, i) => byte === data[i])).toBe(true);
  });

  it("aborts an open upload and removes its row", async () => {
    const { stub } = await drive();
    const begun = await stub.beginUpload({ folderId: null, name: "x.bin", size: 10, mime: "application/octet-stream" }, ACTOR, {
      quotaBytes: 10_000,
      maxFileBytes: 10_000,
      partBytes: 4,
    });
    if (!begun.ok) throw new Error("begin failed");
    expect(await stub.abortUpload(begun.file.id)).toEqual({ ok: true });
    expect(await stub.getFile(begun.file.id)).toEqual({ ok: false, error: "not_found" });
    expect(await stub.usage()).toBe(0);
  });
});

describe("DriveDO purge", () => {
  it("deletes the R2 object and thumbnail of a purged file", async () => {
    const { stub } = await drive();
    const file = await putFile(stub, null, "gone.png", "png", "image/png");
    expect((await stub.setThumb(file.id, new TextEncoder().encode("webp").buffer as ArrayBuffer)).ok).toBe(true);
    const got = await stub.getFile(file.id);
    if (!got.ok) throw new Error("getFile failed");
    expect(await bindings.DRIVE_BUCKET.head(got.r2Key)).not.toBeNull();

    await stub.trash({ files: [file.id], folders: [] }, ACTOR, false);
    const purged = await stub.purge({ files: [file.id], folders: [] });
    expect(purged.ok).toBe(true);
    expect(await bindings.DRIVE_BUCKET.head(got.r2Key)).toBeNull();
    expect(await stub.getFile(file.id)).toEqual({ ok: false, error: "not_found" });
    expect(await stub.usage()).toBe(0);
  });

  it("purging a referenced file needs force, and then drops its references", async () => {
    const { stub } = await drive();
    const file = await putFile(stub, null, "ref.txt", "r");
    await stub.addRef(file.id, { sourceKind: "doc", sourceId: "d", sourceTitle: "Doc" });
    const blocked = await stub.purge({ files: [file.id], folders: [] });
    expect(blocked.ok === false && blocked.error).toBe("referenced");

    const forced = await stub.purge({ files: [file.id], folders: [] }, true);
    expect(forced.ok).toBe(true);
    expect(await stub.listRefs(file.id)).toEqual([]);
  });
});

describe("DriveDO search", () => {
  it("finds items by name, type and tag, with their paths", async () => {
    const { stub } = await drive();
    const photos = await stub.createFolder(null, "Photos", ACTOR);
    if (!photos.ok) throw new Error("create failed");
    const holiday = await putFile(stub, photos.folder.id, "Holiday.PNG", "png", "image/png");
    const notes = await putFile(stub, null, "notes.txt", "n", "text/plain");
    await stub.updateFile(notes.id, { tags: ["t-work"] });

    const byName = await stub.search("holi");
    expect(byName.ok && byName.files.map((f) => f.path)).toEqual(["Photos/Holiday.PNG"]);
    expect(byName.ok && byName.folders).toEqual([]);

    const folders = await stub.search("PHOTO");
    expect(folders.ok && folders.folders.map((f) => f.path)).toEqual(["Photos"]);

    const images = await stub.search("", "image");
    expect(images.ok && images.files.map((f) => f.id)).toEqual([holiday.id]);

    const documents = await stub.search("", "document");
    expect(documents.ok && documents.files.map((f) => f.id)).toEqual([notes.id]);

    const tagged = await stub.search("", undefined, "t-work");
    expect(tagged.ok && tagged.files.map((f) => f.id)).toEqual([notes.id]);
  });

  it("leaves trashed items out of search", async () => {
    const { stub } = await drive();
    const file = await putFile(stub, null, "secret.txt", "s");
    await stub.trash({ files: [file.id], folders: [] }, ACTOR, false);
    const res = await stub.search("secret");
    expect(res.ok && res.files).toEqual([]);
  });
});

describe("DriveDO tags", () => {
  it("returns each file's tags from every read path, sorted, and replaces them as a set", async () => {
    const { stub } = await drive();
    const tagged = await putFile(stub, null, "tagged.txt", "t");
    const plain = await putFile(stub, null, "plain.txt", "p");
    expect(tagged.tags).toEqual([]);

    const updated = await stub.updateFile(tagged.id, { tags: ["zeta", "alpha", "zeta"] });
    expect(updated.ok && updated.file.tags).toEqual(["alpha", "zeta"]);

    const got = await stub.getFile(tagged.id);
    expect(got.ok && got.file.tags).toEqual(["alpha", "zeta"]);

    const root = await stub.list(null, false);
    const listed = root.ok ? root.files : [];
    expect(listed.find((f) => f.id === tagged.id)?.tags).toEqual(["alpha", "zeta"]);
    expect(listed.find((f) => f.id === plain.id)?.tags).toEqual([]);

    const found = await stub.search("tagged", undefined, "alpha");
    expect(found.ok && found.files.map((f) => [f.id, f.tags])).toEqual([[tagged.id, ["alpha", "zeta"]]]);

    const cleared = await stub.updateFile(tagged.id, { tags: [] });
    expect(cleared.ok && cleared.file.tags).toEqual([]);
  });

  it("keeps tags on trashed files and on exported files", async () => {
    const { stub } = await drive();
    const file = await putFile(stub, null, "moved.txt", "m");
    await stub.updateFile(file.id, { tags: ["keep"] });

    const exported = await stub.exportFiles([file.id]);
    expect(exported.ok && exported.files.map((f) => f.file.tags)).toEqual([["keep"]]);

    const trashed = await stub.trash({ files: [file.id], folders: [] }, ACTOR, false);
    expect(trashed.ok).toBe(true);
    const trash = await stub.list(null, true);
    expect(trash.ok && trash.files.map((f) => f.tags)).toEqual([["keep"]]);
  });
});
