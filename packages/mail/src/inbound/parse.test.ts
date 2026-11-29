import { describe, expect, it } from "vite-plus/test";
import { makeSnippet, parseMime } from "./parse.ts";

function toBuffer(text: string): ArrayBuffer {
  const bytes = new TextEncoder().encode(text);
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

const PLAIN = [
  "From: Ada Lovelace <ada@example.org>",
  "To: Bob <bob@example.com>, carol@example.com",
  "Cc: dave@example.net",
  "Reply-To: ada-replies@example.org",
  "Subject: Hello there",
  "Message-ID: <abc123@example.org>",
  "In-Reply-To: <parent@example.com>",
  "References: <root@example.com> <parent@example.com>",
  "Date: Mon, 02 Mar 2026 10:00:00 +0000",
  "Content-Type: text/plain; charset=utf-8",
  "",
  "Just a plain body.",
].join("\r\n");

const MULTIPART_ATTACHMENT = [
  "From: sender@example.org",
  "To: bob@example.com",
  "Subject: With attachment",
  "Message-ID: <multi@example.org>",
  "Date: Tue, 03 Mar 2026 09:30:00 +0000",
  'Content-Type: multipart/mixed; boundary="BOUNDARY"',
  "",
  "--BOUNDARY",
  "Content-Type: text/plain; charset=utf-8",
  "",
  "See attached.",
  "--BOUNDARY",
  'Content-Type: text/plain; name="note.txt"',
  'Content-Disposition: attachment; filename="note.txt"',
  "Content-Transfer-Encoding: base64",
  "",
  "aGVsbG8=",
  "--BOUNDARY--",
  "",
].join("\r\n");

const CALENDAR = [
  "From: organizer@example.org",
  "To: bob@example.com",
  "Subject: Invitation",
  "Message-ID: <cal@example.org>",
  "Date: Wed, 04 Mar 2026 14:00:00 +0000",
  'Content-Type: multipart/alternative; boundary="ALT"',
  "",
  "--ALT",
  "Content-Type: text/plain; charset=utf-8",
  "",
  "You are invited.",
  "--ALT",
  'Content-Type: text/calendar; charset=utf-8; method=REQUEST',
  "",
  "BEGIN:VCALENDAR",
  "VERSION:2.0",
  "BEGIN:VEVENT",
  "SUMMARY:Standup",
  "END:VEVENT",
  "END:VCALENDAR",
  "--ALT--",
  "",
].join("\r\n");

describe("parseMime", () => {
  it("parses headers, addresses, and body of a plain message", async () => {
    const parsed = await parseMime(toBuffer(PLAIN));
    expect(parsed.from).toEqual({ name: "Ada Lovelace", address: "ada@example.org" });
    expect(parsed.to).toEqual([
      { name: "Bob", address: "bob@example.com" },
      { address: "carol@example.com" },
    ]);
    expect(parsed.cc).toEqual([{ address: "dave@example.net" }]);
    expect(parsed.replyTo).toEqual([{ address: "ada-replies@example.org" }]);
    expect(parsed.subject).toBe("Hello there");
    expect(parsed.messageId).toBe("<abc123@example.org>");
    expect(parsed.inReplyTo).toBe("<parent@example.com>");
    expect(parsed.references).toEqual(["<root@example.com>", "<parent@example.com>"]);
    expect(parsed.date).toBe(Date.parse("Mon, 02 Mar 2026 10:00:00 +0000"));
    expect(parsed.text?.trim()).toBe("Just a plain body.");
    expect(parsed.attachments).toEqual([]);
    expect(parsed.calendar).toBe(false);
    expect(parsed.headers.some((h) => h.key === "subject")).toBe(true);
  });

  it("extracts attachments with their content bytes", async () => {
    const parsed = await parseMime(toBuffer(MULTIPART_ATTACHMENT));
    expect(parsed.text?.trim()).toBe("See attached.");
    expect(parsed.attachments).toHaveLength(1);
    const att = parsed.attachments[0];
    if (!att) throw new Error("expected an attachment");
    expect(att.filename).toBe("note.txt");
    expect(att.mimeType).toBe("text/plain");
    expect(att.size).toBe(5);
    expect(new TextDecoder().decode(att.content)).toBe("hello");
    expect(parsed.calendar).toBe(false);
  });

  it("flags messages carrying a text/calendar part", async () => {
    const parsed = await parseMime(toBuffer(CALENDAR));
    expect(parsed.calendar).toBe(true);
    expect(parsed.text?.trim()).toBe("You are invited.");
  });

  it("falls back to the parse time when the date header is missing", async () => {
    const noDate = PLAIN.replace(/^Date:.*\r\n/m, "");
    const before = Date.now();
    const parsed = await parseMime(toBuffer(noDate));
    expect(parsed.date).toBeGreaterThanOrEqual(before);
    expect(parsed.date).toBeLessThanOrEqual(Date.now());
  });
});

describe("makeSnippet", () => {
  it("uses the plain text and collapses whitespace", () => {
    expect(makeSnippet("Hello\n\n   world", "<p>ignored</p>")).toBe("Hello world");
  });

  it("strips tags from html when there is no text part", () => {
    expect(makeSnippet(undefined, "<style>p{}</style><p>Hi <b>there</b></p>")).toBe("Hi there");
  });

  it("truncates to 160 characters", () => {
    expect(makeSnippet("a".repeat(500), undefined)).toHaveLength(160);
  });
});
