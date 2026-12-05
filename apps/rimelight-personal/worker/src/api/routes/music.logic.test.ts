import { describe, expect, it } from "vite-plus/test";
import {
  driveRefsOf,
  driveUri,
  parseDriveUri,
  refsToRemove,
  replaceStorageKey,
  storageKeyOf,
} from "./music.logic";

/** A music blob with the given piano repertoire; only the fields the rules read are filled in. */
function blob(repertoire: { id: string; title: string; attachments: { id: string; url: string }[] }[]) {
  return {
    piano: { routine: [], exercises: [], repertoire, repertoireStates: [], repertoireComposers: [] },
    guitar: { routine: [], exercises: [], repertoire: [], repertoireStates: [], repertoireComposers: [] },
    dj: { routine: [], exercises: [], mixes: [], djGenres: [] },
  };
}

describe("drive references", () => {
  it("formats and parses drive://<driveId>/<fileId>", () => {
    const uri = driveUri("user:owner", "f1");
    expect(uri).toBe("drive://user:owner/f1");
    expect(parseDriveUri(uri)).toEqual({ driveId: "user:owner", fileId: "f1" });
  });

  it("rejects anything that is not a complete drive reference", () => {
    expect(parseDriveUri("drive://user:owner/")).toBeNull();
    expect(parseDriveUri("drive:///f1")).toBeNull();
    expect(parseDriveUri("/api/storage/files?key=a")).toBeNull();
    expect(parseDriveUri("https://example.com/a.mp3")).toBeNull();
  });
});

describe("storageKeyOf", () => {
  it("reads the key of a storage files URL, relative or on an origin", () => {
    expect(storageKeyOf("/api/storage/files?key=music%2Frepertoire%2Fa.mp3")).toBe("music/repertoire/a.mp3");
    expect(storageKeyOf("https://host.example/api/storage/files?key=music%2Fb.mp3")).toBe("music/b.mp3");
  });

  it("takes a bare value as the key itself", () => {
    expect(storageKeyOf("music/c.mp3")).toBe("music/c.mp3");
  });

  it("returns null for external URLs, drive references and empty values", () => {
    expect(storageKeyOf("https://example.com/a.mp3")).toBeNull();
    expect(storageKeyOf("/api/other?key=a")).toBeNull();
    expect(storageKeyOf("drive://user:owner/f1")).toBe("drive://user:owner/f1");
    expect(storageKeyOf("")).toBeNull();
  });
});

describe("driveRefsOf", () => {
  it("lists one ref per drive attachment, titled by its piece", () => {
    const data = blob([
      {
        id: "pr1",
        title: "Clair de Lune",
        attachments: [
          { id: "att1", url: "drive://user:owner/f1" },
          { id: "att2", url: "https://example.com/score.pdf" },
          { id: "att3", url: "/api/storage/files?key=old.mp3" },
        ],
      },
    ]);
    expect(driveRefsOf(data)).toEqual([
      { driveId: "user:owner", fileId: "f1", sourceId: "att1", title: "Clair de Lune" },
    ]);
  });

  it("yields nothing for a blob of another shape", () => {
    expect(driveRefsOf(undefined)).toEqual([]);
    expect(driveRefsOf({ piano: { repertoire: "nope" } })).toEqual([]);
  });
});

describe("refsToRemove", () => {
  it("returns the previous refs that the next blob drops or repoints", () => {
    const before = driveRefsOf(
      blob([
        {
          id: "pr1",
          title: "A",
          attachments: [
            { id: "keep", url: "drive://user:owner/f1" },
            { id: "gone", url: "drive://user:owner/f2" },
            { id: "moved", url: "drive://user:owner/f3" },
          ],
        },
      ]),
    );
    const after = driveRefsOf(
      blob([
        {
          id: "pr1",
          title: "A",
          attachments: [
            { id: "keep", url: "drive://user:owner/f1" },
            { id: "moved", url: "drive://user:owner/f4" },
          ],
        },
      ]),
    );
    expect(refsToRemove(before, after).map((r) => `${r.fileId}/${r.sourceId}`)).toEqual(["f2/gone", "f3/moved"]);
  });
});

describe("replaceStorageKey", () => {
  it("points every attachment of the old key at the drive reference, without touching the input", () => {
    const input = blob([
      {
        id: "pr1",
        title: "A",
        attachments: [
          { id: "a1", url: "/api/storage/files?key=music%2Fa.mp3" },
          { id: "a2", url: "https://example.com/keep.pdf" },
        ],
      },
      { id: "pr2", title: "B", attachments: [{ id: "a3", url: "music/a.mp3" }] },
    ]);
    const next = replaceStorageKey(input, "music/a.mp3", "drive://user:owner/f9");
    expect(next).not.toBeNull();
    expect(next!.piano.repertoire[0]!.attachments.map((a) => a.url)).toEqual([
      "drive://user:owner/f9",
      "https://example.com/keep.pdf",
    ]);
    expect(next!.piano.repertoire[1]!.attachments[0]!.url).toBe("drive://user:owner/f9");
    expect(input.piano.repertoire[0]!.attachments[0]!.url).toBe("/api/storage/files?key=music%2Fa.mp3");
  });

  it("returns null when no attachment names the key", () => {
    const input = blob([{ id: "pr1", title: "A", attachments: [{ id: "a1", url: "https://example.com/x.mp3" }] }]);
    expect(replaceStorageKey(input, "music/a.mp3", "drive://user:owner/f9")).toBeNull();
  });
});
