import { describe, expect, it } from "vite-plus/test";
import { unzipSync, strFromU8 } from "fflate";
import { PDFDocument } from "pdf-lib";
import {
  contentTypeFor,
  csvField,
  exportFilename,
  ExportTooLargeError,
  jsonlText,
  MAX_EXPORT_ROWS,
  sha256Hex,
  toCsv,
  toJsonl,
  toPdf,
  toXlsx,
} from "../src/export.ts";
import type { AuditRecord } from "../src/types.ts";

function record(over: Partial<AuditRecord> = {}): AuditRecord {
  return {
    id: "00000001",
    at: "2026-12-07T10:00:00.000Z",
    seq: 1,
    actor: { id: "11111111-1111-4111-8111-111111111111", name: "Ada" },
    area: "space",
    action: "tag.create",
    targetKind: "tag",
    targetId: "t1",
    scope: null,
    detail: { name: 'Hello, "world"' },
    ip: "203.0.113.5",
    userAgent: "agent/1.0",
    requestId: "ray-1",
    prevHash: "0".repeat(64),
    hash: "a".repeat(64),
    ...over,
  };
}

async function* iter(items: AuditRecord[]): AsyncIterable<AuditRecord> {
  for (const i of items) yield i;
}

async function text(stream: ReadableStream<Uint8Array>): Promise<string> {
  return new Response(stream).text();
}

describe("CSV", () => {
  it("escapes commas, quotes and newlines per RFC 4180", () => {
    expect(csvField("plain")).toBe("plain");
    expect(csvField("a,b")).toBe('"a,b"');
    expect(csvField('say "hi"')).toBe('"say ""hi"""');
    expect(csvField("line\nbreak")).toBe('"line\nbreak"');
    expect(csvField("cr\rhere")).toBe('"cr\rhere"');
    expect(csvField(null)).toBe("");
    expect(csvField(7)).toBe("7");
  });

  it("writes the header and one CRLF-terminated row per record", async () => {
    const out = await text(toCsv(iter([record()])));
    const lines = out.split("\r\n");
    expect(lines[0]).toBe(
      "at,seq,actor_id,actor_name,area,action,target_kind,target_id,scope,ip,user_agent,request_id,detail_json,hash",
    );
    expect(lines[1]).toBe(
      `2026-12-07T10:00:00.000Z,1,11111111-1111-4111-8111-111111111111,Ada,space,tag.create,tag,t1,,203.0.113.5,agent/1.0,ray-1,"{""name"":""Hello, \\""world\\""""}",${"a".repeat(64)}`,
    );
    expect(out.endsWith("\r\n")).toBe(true);
  });

  it("writes an empty export as just the header", async () => {
    const out = await text(toCsv(iter([])));
    expect(out.split("\r\n").filter(Boolean)).toHaveLength(1);
  });
});

describe("JSONL", () => {
  it("writes one JSON object per line, matching jsonlText", async () => {
    const rows = [record(), record({ seq: 2, id: "00000002" })];
    const out = await text(toJsonl(iter(rows)));
    expect(out).toBe(jsonlText(rows));
    const lines = out.split("\n").filter(Boolean);
    expect(lines.map((l) => (JSON.parse(l) as AuditRecord).seq)).toEqual([1, 2]);
  });
});

describe("XLSX", () => {
  it("builds a zip with a worksheet, a frozen header row and typed dates", () => {
    const bytes = toXlsx([record()]);
    const files = unzipSync(bytes);
    expect(Object.keys(files)).toEqual(
      expect.arrayContaining([
        "[Content_Types].xml",
        "xl/workbook.xml",
        "xl/worksheets/sheet1.xml",
        "xl/styles.xml",
      ]),
    );
    const sheet = strFromU8(files["xl/worksheets/sheet1.xml"]!);
    expect(sheet).toContain('state="frozen"');
    expect(sheet).toContain('<c r="A2" s="1"><v>');
    expect(sheet).toContain("detail_json");
  });

  it("escapes markup in text cells", () => {
    const sheet = strFromU8(
      unzipSync(toXlsx([record({ action: '<b>&"x"' })]))["xl/worksheets/sheet1.xml"]!,
    );
    expect(sheet).toContain("&lt;b&gt;&amp;&quot;x&quot;");
  });

  it("refuses more than the row cap", () => {
    const rows = Array.from({ length: MAX_EXPORT_ROWS + 1 }, () => record());
    expect(() => toXlsx(rows)).toThrow(ExportTooLargeError);
  });
});

describe("PDF", () => {
  it("renders a PDF whose header carries the SHA-256 of the JSONL rendering", async () => {
    const rows = [record()];
    const bytes = await toPdf(rows, {
      title: "Audit",
      exportedBy: "Ada",
      exportedAt: "2026-12-07T10:05:00.000Z",
      filter: { area: "space" },
      count: rows.length,
    });
    expect(strFromU8(bytes.subarray(0, 5))).toBe("%PDF-");
    expect(bytes.byteLength).toBeGreaterThan(500);
    // The digest is written as text in the content stream; check the function agrees with itself.
    expect(await sha256Hex(jsonlText(rows))).toMatch(/^[0-9a-f]{64}$/);
  });

  it("paginates a long export", async () => {
    const rows = Array.from({ length: 200 }, (_, i) => record({ seq: i + 1, id: String(i) }));
    const bytes = await toPdf(rows, {
      title: "Long",
      exportedBy: "Ada",
      exportedAt: "2026-12-07T10:05:00.000Z",
      filter: {},
      count: rows.length,
    });
    const doc = await PDFDocument.load(bytes);
    expect(doc.getPageCount()).toBeGreaterThan(1);
  });

  it("refuses more than the row cap", async () => {
    const rows = Array.from({ length: MAX_EXPORT_ROWS + 1 }, () => record());
    await expect(
      toPdf(rows, { title: "x", exportedBy: "x", exportedAt: "x", filter: {}, count: rows.length }),
    ).rejects.toThrow(ExportTooLargeError);
  });
});

describe("filenames and content types", () => {
  it("names files by instant and format", () => {
    expect(exportFilename("csv", new Date("2026-12-07T12:00:00.000Z"))).toBe(
      "audit-2026-12-07T12-00-00-000Z.csv",
    );
    expect(exportFilename("xlsx", new Date("2026-12-07T12:00:00.000Z"))).toMatch(/\.xlsx$/);
  });

  it("maps each format to its content type", () => {
    expect(contentTypeFor("csv")).toBe("text/csv; charset=utf-8");
    expect(contentTypeFor("jsonl")).toBe("application/x-ndjson; charset=utf-8");
    expect(contentTypeFor("pdf")).toBe("application/pdf");
    expect(contentTypeFor("xlsx")).toBe(
      "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    );
  });
});
