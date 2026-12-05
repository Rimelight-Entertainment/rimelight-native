import { describe, expect, it } from "vite-plus/test";
import {
  ALL_PERMISSIONS,
  can,
  DEFAULT_ROLES,
  DRIVE_PERMISSIONS,
  resolvePermissions,
} from "./permissions.ts";

describe("DRIVE_PERMISSIONS", () => {
  it("lists the 14 permissions from the README, in order", () => {
    expect(DRIVE_PERMISSIONS).toEqual([
      "drive.view",
      "drive.download",
      "drive.upload",
      "drive.folder.create",
      "drive.rename",
      "drive.move",
      "drive.copy_out",
      "drive.tag",
      "drive.trash",
      "drive.restore",
      "drive.purge",
      "drive.public_link",
      "drive.permissions.manage",
      "drive.quota.view",
    ]);
  });

  it("ALL_PERMISSIONS holds exactly the listed permissions", () => {
    expect(ALL_PERMISSIONS.size).toBe(DRIVE_PERMISSIONS.length);
    for (const p of DRIVE_PERMISSIONS) expect(ALL_PERMISSIONS.has(p)).toBe(true);
  });
});

describe("DEFAULT_ROLES", () => {
  it("viewer is view, download and quota.view", () => {
    expect(new Set(DEFAULT_ROLES.viewer)).toEqual(
      new Set(["drive.view", "drive.download", "drive.quota.view"]),
    );
  });

  it("editor is viewer plus the write actions, and not purge, public link or permissions", () => {
    const editor = resolvePermissions([DEFAULT_ROLES.editor]);
    for (const p of DEFAULT_ROLES.viewer) expect(editor.has(p)).toBe(true);
    for (const p of [
      "drive.upload",
      "drive.folder.create",
      "drive.rename",
      "drive.move",
      "drive.tag",
      "drive.trash",
      "drive.restore",
      "drive.copy_out",
    ] as const) {
      expect(editor.has(p)).toBe(true);
    }
    expect(editor.has("drive.purge")).toBe(false);
    expect(editor.has("drive.public_link")).toBe(false);
    expect(editor.has("drive.permissions.manage")).toBe(false);
    expect(editor.size).toBe(11);
  });

  it("manager and owner hold every permission", () => {
    expect(new Set(DEFAULT_ROLES.manager)).toEqual(ALL_PERMISSIONS);
    expect(new Set(DEFAULT_ROLES.owner)).toEqual(ALL_PERMISSIONS);
  });
});

describe("resolvePermissions", () => {
  it("is the union of the bundles", () => {
    const set = resolvePermissions([["drive.view"], ["drive.purge"]]);
    expect(set).toEqual(new Set(["drive.view", "drive.purge"]));
  });

  it("is empty for no roles", () => {
    expect(resolvePermissions([]).size).toBe(0);
  });

  it("returns a fresh set each call", () => {
    const a = resolvePermissions([DEFAULT_ROLES.viewer]);
    a.add("drive.purge");
    expect(resolvePermissions([DEFAULT_ROLES.viewer]).has("drive.purge")).toBe(false);
  });
});

describe("can", () => {
  it("checks one permission against a set", () => {
    const set = resolvePermissions([DEFAULT_ROLES.viewer]);
    expect(can(set, "drive.view")).toBe(true);
    expect(can(set, "drive.upload")).toBe(false);
  });
});
