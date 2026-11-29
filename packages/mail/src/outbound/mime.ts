import type { Address } from "../types.ts";
import { MAX_REFERENCES_LENGTH } from "../types.ts";

export interface MimeAttachment {
  filename: string;
  mimeType: string;
  content: Uint8Array;
  contentId?: string | undefined;
}

export interface BuildMimeInput {
  from: Address;
  to: Address[];
  cc: Address[];
  bcc: Address[];
  subject: string;
  htmlBody: string;
  textBody: string;
  inReplyTo?: string | undefined;
  references: string[];
  attachments: MimeAttachment[];
  calendar?: { method: "REQUEST" | "REPLY" | "CANCEL"; ics: string } | undefined;
  domain: string;
  /** Message-ID to use. A new one in the domain is made when this is absent. */
  messageId?: string | undefined;
}

const CRLF = "\r\n";
const ENCODER = new TextEncoder();

function toBase64(bytes: Uint8Array): string {
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(binary);
}

/** Base64 body wrapped at 76 characters with CRLF. */
function base64Block(bytes: Uint8Array): string {
  const b64 = toBase64(bytes);
  const lines: string[] = [];
  for (let i = 0; i < b64.length; i += 76) lines.push(b64.slice(i, i + 76));
  return lines.join(CRLF);
}

function isPrintableAscii(s: string): boolean {
  return /^[\x20-\x7e]*$/.test(s);
}

/** Strip CR/LF so caller-supplied text cannot inject headers. */
function singleLine(s: string): string {
  return s.replace(/[\r\n]+/g, " ").trim();
}

/** RFC 2047 encoded-word(s), UTF-8 base64. Each word stays under 75 characters. */
function encodeWords(text: string): string {
  const chunks: string[] = [];
  let chunk = "";
  let chunkBytes = 0;
  for (const ch of text) {
    const n = ENCODER.encode(ch).length;
    if (chunkBytes + n > 45) {
      chunks.push(chunk);
      chunk = "";
      chunkBytes = 0;
    }
    chunk += ch;
    chunkBytes += n;
  }
  if (chunk) chunks.push(chunk);
  return chunks.map((c) => `=?UTF-8?B?${toBase64(ENCODER.encode(c))}?=`).join(" ");
}

function encodeHeaderText(text: string): string {
  const clean = singleLine(text);
  return isPrintableAscii(clean) ? clean : encodeWords(clean);
}

function formatAddress(a: Address): string {
  const address = singleLine(a.address);
  if (!a.name || !singleLine(a.name)) return `<${address}>`;
  const name = singleLine(a.name);
  const display = isPrintableAscii(name)
    ? `"${name.replace(/[\\"]/g, (m) => `\\${m}`)}"`
    : encodeWords(name);
  return `${display} <${address}>`;
}

function formatAddressList(list: Address[]): string {
  return list.map(formatAddress).join(", ");
}

function angle(id: string): string {
  const clean = singleLine(id);
  return clean.startsWith("<") ? clean : `<${clean}>`;
}

/** Produces `name="value"` or RFC 2231 `name*=UTF-8''value` for non-ASCII values. */
function paramValue(name: string, value: string): string {
  const clean = singleLine(value);
  if (isPrintableAscii(clean)) {
    return `${name}="${clean.replace(/[\\"]/g, (m) => `\\${m}`)}"`;
  }
  const encoded = encodeURIComponent(clean).replace(
    /[!'()*]/g,
    (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`,
  );
  return `${name}*=UTF-8''${encoded}`;
}

function entity(headers: string[], body: string): string {
  return [...headers, "", body].join(CRLF);
}

function multipart(boundary: string, entities: string[]): string {
  return (
    entities.map((e) => `--${boundary}${CRLF}${e}${CRLF}`).join("") + `--${boundary}--`
  );
}

function randomBoundary(): string {
  return `rm-${crypto.randomUUID().replace(/-/g, "")}`;
}

/**
 * Keeps the first References entry and the most recent ones within MAX_REFERENCES_LENGTH characters.
 * The oldest entries after the first are dropped first. Long chains do not break the header limit.
 */
export function trimReferences(refs: string[]): string[] {
  const kept = [...refs];
  const length = (list: string[]) => list.join(" ").length;
  while (length(kept) > MAX_REFERENCES_LENGTH && kept.length > 2) kept.splice(1, 1);
  return length(kept) > MAX_REFERENCES_LENGTH ? kept.slice(-1) : kept;
}

export function buildMime(input: BuildMimeInput): { raw: string; messageId: string } {
  const messageId = input.messageId ?? `<${crypto.randomUUID()}@${singleLine(input.domain)}>`;
  const mixedBoundary = randomBoundary();
  const altBoundary = randomBoundary();

  const alternativeParts: string[] = [
    entity(
      ["Content-Type: text/plain; charset=UTF-8", "Content-Transfer-Encoding: base64"],
      base64Block(ENCODER.encode(input.textBody)),
    ),
    entity(
      ["Content-Type: text/html; charset=UTF-8", "Content-Transfer-Encoding: base64"],
      base64Block(ENCODER.encode(input.htmlBody)),
    ),
  ];

  if (input.calendar) {
    alternativeParts.push(
      entity(
        [
          `Content-Type: text/calendar; method=${input.calendar.method}; charset=UTF-8`,
          "Content-Transfer-Encoding: base64",
        ],
        base64Block(ENCODER.encode(input.calendar.ics)),
      ),
    );
  }

  const bodyParts: string[] = [
    entity(
      [`Content-Type: multipart/alternative; boundary="${altBoundary}"`],
      multipart(altBoundary, alternativeParts),
    ),
  ];

  for (const a of input.attachments) {
    const inline = a.contentId !== undefined && a.contentId !== "";
    const headers = [
      `Content-Type: ${singleLine(a.mimeType)}; ${paramValue("name", a.filename)}`,
      "Content-Transfer-Encoding: base64",
      `Content-Disposition: ${inline ? "inline" : "attachment"}; ${paramValue("filename", a.filename)}`,
    ];
    if (inline) {
      headers.push(`Content-ID: <${singleLine(a.contentId!).replace(/^<|>$/g, "")}>`);
    }
    bodyParts.push(entity(headers, base64Block(a.content)));
  }

  const headers: string[] = [
    `From: ${formatAddress(input.from)}`,
  ];
  if (input.to.length > 0) headers.push(`To: ${formatAddressList(input.to)}`);
  if (input.cc.length > 0) headers.push(`Cc: ${formatAddressList(input.cc)}`);
  headers.push(
    `Subject: ${encodeHeaderText(input.subject)}`,
    `Date: ${new Date().toUTCString()}`,
    `Message-ID: ${messageId}`,
  );
  if (input.inReplyTo) headers.push(`In-Reply-To: ${angle(input.inReplyTo)}`);
  if (input.references.length > 0) {
    headers.push(`References: ${trimReferences(input.references.map(angle)).join(" ")}`);
  }
  headers.push(
    "MIME-Version: 1.0",
    `Content-Type: multipart/mixed; boundary="${mixedBoundary}"`,
  );

  const raw = [...headers, "", multipart(mixedBoundary, bodyParts)].join(CRLF) + CRLF;
  return { raw, messageId };
}
