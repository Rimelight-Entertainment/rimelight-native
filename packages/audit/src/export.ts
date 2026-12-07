import { PDFDocument, StandardFonts, rgb, type PDFFont, type PDFPage } from "pdf-lib";
import { zipSync, strToU8 } from "fflate";
import type { AuditQuery, AuditRecord, ExportFormat } from "./types.ts";

/** Largest result that xlsx and pdf exports will build in memory. Larger requests get a 413 from the API. */
export const MAX_EXPORT_ROWS = 50_000;

export const EXPORT_FORMATS: readonly ExportFormat[] = ["csv", "jsonl", "xlsx", "pdf"];

export function isExportFormat(value: string): value is ExportFormat {
  return (EXPORT_FORMATS as readonly string[]).includes(value);
}

export class ExportTooLargeError extends Error {
  constructor(public readonly rows: number) {
    super(`exports of more than ${MAX_EXPORT_ROWS} rows are not supported (matched ${rows}).`);
    this.name = "ExportTooLargeError";
  }
}

const COLUMNS = [
  "at",
  "seq",
  "actor_id",
  "actor_name",
  "area",
  "action",
  "target_kind",
  "target_id",
  "scope",
  "ip",
  "user_agent",
  "request_id",
  "detail_json",
  "hash",
] as const;

/** The cell values of one record, in COLUMNS order. */
function rowOf(r: AuditRecord): (string | number | null)[] {
  return [
    r.at,
    r.seq,
    r.actor?.id ?? null,
    r.actor?.name ?? null,
    r.area,
    r.action,
    r.targetKind,
    r.targetId,
    r.scope,
    r.ip,
    r.userAgent,
    r.requestId,
    JSON.stringify(r.detail),
    r.hash,
  ];
}

/** RFC 4180 field: quoted when it holds a comma, quote, CR or LF; embedded quotes doubled. */
export function csvField(value: string | number | null): string {
  if (value === null) return "";
  const s = String(value);
  return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
}

export function csvLine(values: (string | number | null)[]): string {
  return values.map(csvField).join(",") + "\r\n";
}

function streamFrom(lines: AsyncIterable<string>): ReadableStream<Uint8Array> {
  const encoder = new TextEncoder();
  const it = lines[Symbol.asyncIterator]();
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      const next = await it.next();
      if (next.done) controller.close();
      else controller.enqueue(encoder.encode(next.value));
    },
    async cancel() {
      await it.return?.(undefined);
    },
  });
}

/** CSV of the records as a byte stream: a header row, then one RFC 4180 row per record (CRLF terminated). */
export function toCsv(records: AsyncIterable<AuditRecord>): ReadableStream<Uint8Array> {
  return streamFrom(
    (async function* () {
      yield csvLine([...COLUMNS]);
      for await (const r of records) yield csvLine(rowOf(r));
    })(),
  );
}

/** One JSON object per line, the full record. */
export function jsonlLine(r: AuditRecord): string {
  return JSON.stringify(r) + "\n";
}

export function toJsonl(records: AsyncIterable<AuditRecord>): ReadableStream<Uint8Array> {
  return streamFrom(
    (async function* () {
      for await (const r of records) yield jsonlLine(r);
    })(),
  );
}

/** The JSONL rendering of a record list, exactly as toJsonl writes it. */
export function jsonlText(records: readonly AuditRecord[]): string {
  return records.map(jsonlLine).join("");
}

const EXCEL_CELL_LIMIT = 32_000;

function xmlText(value: string): string {
  // XML 1.0 forbids most C0 control characters; drop them, escape the markup characters.
  let kept = "";
  for (const ch of value) {
    const code = ch.charCodeAt(0);
    if (code >= 0x20 || code === 0x09 || code === 0x0a || code === 0x0d) kept += ch;
  }
  return kept
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function columnLetter(index: number): string {
  return String.fromCharCode(65 + index); // A..N, enough for the fourteen columns
}

/** Excel serial date (days since 1899-12-30, UTC) for an ISO instant. */
function excelDate(iso: string): number {
  return Date.parse(iso) / 86_400_000 + 25_569;
}

function cellXml(
  ref: string,
  value: string | number | null,
  style: number,
  isDate: boolean,
): string {
  if (value === null || value === "") return `<c r="${ref}" s="${style}"/>`;
  if (typeof value === "number") return `<c r="${ref}" s="${style}"><v>${value}</v></c>`;
  if (isDate) return `<c r="${ref}" s="1"><v>${excelDate(value)}</v></c>`;
  const text = value.length > EXCEL_CELL_LIMIT ? value.slice(0, EXCEL_CELL_LIMIT) : value;
  return `<c r="${ref}" s="${style}" t="inlineStr"><is><t xml:space="preserve">${xmlText(text)}</t></is></c>`;
}

/**
 * A minimal SpreadsheetML workbook (one sheet), zipped with fflate. The header row is bold and frozen; the `at`
 * column is a typed date. Throws ExportTooLargeError above MAX_EXPORT_ROWS.
 */
export function toXlsx(records: readonly AuditRecord[]): Uint8Array {
  if (records.length > MAX_EXPORT_ROWS) throw new ExportTooLargeError(records.length);
  const rows: string[] = [];
  rows.push(
    `<row r="1">${COLUMNS.map((name, i) => cellXml(`${columnLetter(i)}1`, name, 2, false)).join("")}</row>`,
  );
  records.forEach((r, idx) => {
    const rowNo = idx + 2;
    const values = rowOf(r);
    const cells = values.map((v, i) => cellXml(`${columnLetter(i)}${rowNo}`, v, 0, i === 0));
    rows.push(`<row r="${rowNo}">${cells.join("")}</row>`);
  });
  const widths = [22, 8, 38, 20, 12, 28, 16, 38, 16, 16, 40, 24, 60, 68];
  const cols = widths
    .map((w, i) => `<col min="${i + 1}" max="${i + 1}" width="${w}" customWidth="1"/>`)
    .join("");

  const sheet =
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
    `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` +
    `<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>` +
    `<cols>${cols}</cols><sheetData>${rows.join("")}</sheetData></worksheet>`;

  const styles =
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
    `<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` +
    `<numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy-mm-dd hh:mm:ss"/></numFmts>` +
    `<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>` +
    `<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>` +
    `<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>` +
    `<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>` +
    `<cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>` +
    `<xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>` +
    `<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs>` +
    `</styleSheet>`;

  const workbook =
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
    `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">` +
    `<sheets><sheet name="Audit" sheetId="1" r:id="rId1"/></sheets></workbook>`;

  const workbookRels =
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
    `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` +
    `<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>` +
    `<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>` +
    `</Relationships>`;

  const rootRels =
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
    `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` +
    `<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>` +
    `</Relationships>`;

  const contentTypes =
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>` +
    `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">` +
    `<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>` +
    `<Default Extension="xml" ContentType="application/xml"/>` +
    `<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>` +
    `<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>` +
    `<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>` +
    `</Types>`;

  return zipSync({
    "[Content_Types].xml": strToU8(contentTypes),
    "_rels/.rels": strToU8(rootRels),
    "xl/workbook.xml": strToU8(workbook),
    "xl/_rels/workbook.xml.rels": strToU8(workbookRels),
    "xl/worksheets/sheet1.xml": strToU8(sheet),
    "xl/styles.xml": strToU8(styles),
  });
}

export type PdfMeta = {
  title: string;
  exportedBy: string;
  /** ISO 8601 instant of the export. */
  exportedAt: string;
  filter: Omit<AuditQuery, "cursor" | "limit">;
  count: number;
};

export async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Standard PDF fonts only cover WinAnsi; anything else becomes "?". */
function pdfSafe(value: string): string {
  return value.replace(/[^\x20-\x7e]/g, "?");
}

/** Shortens text with an ellipsis until it fits the width at the given font and size. */
function fit(font: PDFFont, value: string, size: number, maxWidth: number): string {
  let s = pdfSafe(value);
  if (font.widthOfTextAtSize(s, size) <= maxWidth) return s;
  while (s.length > 1 && font.widthOfTextAtSize(s + "...", size) > maxWidth) s = s.slice(0, -1);
  return s + "...";
}

function filterSummary(filter: PdfMeta["filter"]): string {
  const parts = Object.entries(filter)
    .filter(([, v]) => v !== undefined)
    .map(([k, v]) => `${k}=${typeof v === "string" ? v : JSON.stringify(v)}`);
  return parts.length > 0 ? parts.join("; ") : "none";
}

/**
 * A paginated landscape PDF: a header block (exporter, time, filters, record count and the SHA-256 of the JSONL
 * rendering of these records), then the table with a repeated header row, and "Page n of N" footers. Throws
 * ExportTooLargeError above MAX_EXPORT_ROWS.
 */
export async function toPdf(records: readonly AuditRecord[], meta: PdfMeta): Promise<Uint8Array> {
  if (records.length > MAX_EXPORT_ROWS) throw new ExportTooLargeError(records.length);

  const pdf = await PDFDocument.create();
  pdf.setTitle(pdfSafe(meta.title));
  pdf.setCreator("Rimelight Audit");
  const font = await pdf.embedFont(StandardFonts.Helvetica);
  const bold = await pdf.embedFont(StandardFonts.HelveticaBold);

  const PAGE_W = 792;
  const PAGE_H = 612;
  const MARGIN = 36;
  const ROW_H = 14;
  const FOOTER_Y = 18;
  const columns = [
    { title: "At", width: 130, value: (r: AuditRecord) => r.at },
    { title: "Seq", width: 40, value: (r: AuditRecord) => String(r.seq) },
    {
      title: "Actor",
      width: 120,
      value: (r: AuditRecord) => r.actor?.name ?? r.actor?.id ?? "system",
    },
    { title: "Area", width: 80, value: (r: AuditRecord) => r.area },
    { title: "Action", width: 150, value: (r: AuditRecord) => r.action },
    { title: "Target", width: 200, value: (r: AuditRecord) => `${r.targetKind}:${r.targetId}` },
  ];

  const pages: PDFPage[] = [];
  let page = pdf.addPage([PAGE_W, PAGE_H]);
  pages.push(page);
  let y = PAGE_H - MARGIN;

  const drawTableHeader = () => {
    let x = MARGIN;
    for (const col of columns) {
      page.drawText(pdfSafe(col.title), { x, y, size: 9, font: bold });
      x += col.width;
    }
    y -= ROW_H;
    page.drawLine({
      start: { x: MARGIN, y: y + 4 },
      end: { x: PAGE_W - MARGIN, y: y + 4 },
      thickness: 0.5,
      color: rgb(0.6, 0.6, 0.6),
    });
  };

  const newPage = () => {
    page = pdf.addPage([PAGE_W, PAGE_H]);
    pages.push(page);
    y = PAGE_H - MARGIN;
    drawTableHeader();
  };

  // Header block.
  page.drawText(pdfSafe(meta.title), { x: MARGIN, y, size: 16, font: bold });
  y -= 22;
  const digest = await sha256Hex(jsonlText(records));
  const lines = [
    `Exported by: ${meta.exportedBy}`,
    `Exported at: ${meta.exportedAt}`,
    `Filters: ${filterSummary(meta.filter)}`,
    `Records: ${meta.count}`,
    `SHA-256 of JSONL rendering: ${digest}`,
  ];
  for (const line of lines) {
    page.drawText(fit(font, line, 9, PAGE_W - 2 * MARGIN), { x: MARGIN, y, size: 9, font });
    y -= 12;
  }
  y -= 10;
  drawTableHeader();

  for (const r of records) {
    if (y < MARGIN + 20) newPage();
    let x = MARGIN;
    for (const col of columns) {
      page.drawText(fit(font, col.value(r), 8, col.width - 6), { x, y, size: 8, font });
      x += col.width;
    }
    y -= ROW_H;
  }

  const total = pages.length;
  pages.forEach((p, i) => {
    p.drawText(pdfSafe(`Page ${i + 1} of ${total}`), {
      x: PAGE_W - MARGIN - 70,
      y: FOOTER_Y,
      size: 8,
      font,
      color: rgb(0.4, 0.4, 0.4),
    });
  });

  return pdf.save();
}

const EXTENSIONS: Record<ExportFormat, string> = {
  csv: "csv",
  jsonl: "jsonl",
  xlsx: "xlsx",
  pdf: "pdf",
};

const CONTENT_TYPES: Record<ExportFormat, string> = {
  csv: "text/csv; charset=utf-8",
  jsonl: "application/x-ndjson; charset=utf-8",
  xlsx: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
  pdf: "application/pdf",
};

export function contentTypeFor(format: ExportFormat): string {
  return CONTENT_TYPES[format];
}

/** e.g. `audit-2026-12-07T12-00-00-000Z.csv` */
export function exportFilename(format: ExportFormat, at: Date): string {
  return `audit-${at.toISOString().replace(/[:.]/g, "-")}.${EXTENSIONS[format]}`;
}
