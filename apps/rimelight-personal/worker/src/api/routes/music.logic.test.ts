import { describe, expect, it } from "vite-plus/test";
import { driveRefsOf, driveUri, parseDriveUri, refsToRemove } from "./music.logic";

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
    expect(parseDriveUri("https://example.com/a.mp3")).toBeNull();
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
          { id: "att3", url: "/files/old.mp3" },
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
