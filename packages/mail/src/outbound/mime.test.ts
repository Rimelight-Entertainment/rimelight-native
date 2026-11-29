import { test, expect } from "vite-plus/test";
import { buildMime, trimReferences, type BuildMimeInput } from "./mime.ts";

const base: BuildMimeInput = {
  from: { name: "Ada", address: "ada@example.com" },
  to: [{ address: "bob@example.org" }],
  cc: [],
  bcc: [{ address: "secret@example.net" }],
  subject: "Hello",
  htmlBody: "<p>Hi</p>",
  textBody: "Hi",
  references: [],
  attachments: [],
  domain: "example.com",
};

function decodeB64(b64: string): Uint8Array {
  const bin = atob(b64.replace(/\r\n/g, ""));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}

test("uses CRLF line endings throughout", () => {
  const { raw } = buildMime({ ...base, attachments: [{ filename: "a.txt", mimeType: "text/plain", content: new Uint8Array([1, 2, 3]) }] });
  expect(raw).toContain("\r\n");
  expect(raw).not.toMatch(/(^|[^\r])\n/);
});

test("never writes a Bcc header", () => {
  const { raw } = buildMime(base);
  expect(raw).not.toMatch(/^Bcc:/im);
  expect(raw).not.toContain("secret@example.net");
});

test("encodes a non-ASCII subject as RFC 2047 UTF-8 base64", () => {
  const subject = "Café ☕ résumé";
  const { raw } = buildMime({ ...base, subject });
  const header = raw.match(/^Subject: (.*)$/m)?.[1] ?? "";
  expect(header).toContain("=?UTF-8?B?");
  const words = [...header.matchAll(/=\?UTF-8\?B\?([A-Za-z0-9+/=]+)\?=/g)].map((m) => m[1]!);
  const decoded = words
    .map((w) => new TextDecoder().decode(decodeB64(w)))
    .join("");
  expect(decoded).toBe(subject);
});

test("wraps the attachment in multipart/mixed with base64 at 76 columns", () => {
  const content = new Uint8Array(200).map((_, i) => i);
  const { raw } = buildMime({
    ...base,
    attachments: [{ filename: "data.bin", mimeType: "application/octet-stream", content }],
  });

  const mixed = raw.match(/Content-Type: multipart\/mixed; boundary="([^"]+)"/);
  expect(mixed).not.toBeNull();
  const boundary = mixed![1]!;

  // Two top-level parts (alternative + attachment) plus the closing delimiter.
  expect(raw.split(`--${boundary}\r\n`).length - 1).toBe(2);
  expect(raw.endsWith(`--${boundary}--\r\n`)).toBe(true);

  const attachment = raw.match(
    /Content-Disposition: attachment; filename="data\.bin"\r\n\r\n([\s\S]*?)\r\n--/,
  );
  expect(attachment).not.toBeNull();
  const lines = attachment![1]!.split("\r\n");
  for (const line of lines) expect(line.length).toBeLessThanOrEqual(76);
  expect(Array.from(decodeB64(attachment![1]!))).toEqual(Array.from(content));
});

test("marks an attachment with contentId as inline with a Content-ID", () => {
  const { raw } = buildMime({
    ...base,
    attachments: [
      { filename: "logo.png", mimeType: "image/png", content: new Uint8Array([1]), contentId: "logo@example.com" },
    ],
  });
  expect(raw).toContain("Content-Disposition: inline; filename=\"logo.png\"");
  expect(raw).toContain("Content-ID: <logo@example.com>");
});

test("adds a text/calendar part inside the alternative section when calendar is set", () => {
  const { raw } = buildMime({
    ...base,
    calendar: { method: "REQUEST", ics: "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n" },
  });
  expect(raw).toContain("Content-Type: text/calendar; method=REQUEST; charset=UTF-8");
  const alt = raw.match(/Content-Type: multipart\/alternative; boundary="([^"]+)"/);
  expect(alt).not.toBeNull();
  const altStart = raw.indexOf(`--${alt![1]}\r\n`);
  const calIndex = raw.indexOf("Content-Type: text/calendar");
  const altEnd = raw.indexOf(`--${alt![1]}--`);
  expect(calIndex).toBeGreaterThan(altStart);
  expect(calIndex).toBeLessThan(altEnd);
});

test("omits the calendar part when calendar is not set", () => {
  const { raw } = buildMime(base);
  expect(raw).not.toContain("text/calendar");
});

test("sets In-Reply-To and References when given", () => {
  const { raw } = buildMime({
    ...base,
    inReplyTo: "<parent@example.org>",
    references: ["<root@example.org>", "<parent@example.org>"],
  });
  expect(raw).toContain("In-Reply-To: <parent@example.org>\r\n");
  expect(raw).toContain("References: <root@example.org> <parent@example.org>\r\n");
});

test("returns a Message-ID in <uuid@domain> form that appears in the headers", () => {
  const { raw, messageId } = buildMime(base);
  expect(messageId).toMatch(/^<[0-9a-f-]{36}@example\.com>$/);
  expect(raw).toContain(`Message-ID: ${messageId}\r\n`);
  expect(raw).toMatch(/^Date: .+\r\n/m);
  expect(raw).toContain("MIME-Version: 1.0\r\n");
});

test("trimReferences keeps the first and the most recent entries of a long chain", () => {
  const refs = Array.from({ length: 200 }, (_, i) => `<ref-${i}-${"x".repeat(20)}@example.org>`);
  const kept = trimReferences(refs);
  expect(kept[0]).toBe(refs[0]);
  expect(kept[kept.length - 1]).toBe(refs[refs.length - 1]);
  expect(kept.join(" ").length).toBeLessThanOrEqual(900);
});

test("trimReferences leaves a short chain alone", () => {
  expect(trimReferences(["<a@x>", "<b@x>"])).toEqual(["<a@x>", "<b@x>"]);
});
