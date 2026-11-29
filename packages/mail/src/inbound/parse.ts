import PostalMime, { type Email, type Header } from "postal-mime";
import {
  type Address,
  MAX_ADDRESS_CHARS,
  MAX_HEADER_CHARS,
  MAX_MESSAGE_ID_LENGTH,
  MAX_PLACEHOLDER_ADDRESSES,
  MAX_PLACEHOLDER_REFERENCES,
  MAX_SUBJECT_LENGTH,
} from "../types.ts";
import { trustedAuthResults } from "./auth.ts";

/** Header fields read cheaply from message.headers, before any parsing. Every value is bounded. */
export interface DeliveryHead {
  /** The Message-ID as sent, or "" when there is none. */
  messageId: string;
  inReplyTo?: string | undefined;
  references: string[];
  from: Address;
  to: Address[];
  cc: Address[];
  subject: string;
  /** The Date header in epoch ms, or undefined when missing or invalid. */
  date?: number | undefined;
  /** The Authentication-Results value, only when its authserv-id is the trusted one. Otherwise null. */
  authResults: string | null;
  /** The raw From, To, Subject and Date values, bounded. Used only to build a key for messages with no Message-ID. */
  identity: string;
}

const ENCODED_WORD = /=\?([^?\s]+)\?([BbQq])\?([^?\s]*)\?=/g;

function decodeQuoted(text: string): Uint8Array {
  const bytes: number[] = [];
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]!;
    if (ch === "_") bytes.push(0x20);
    else if (ch === "=" && /^[0-9a-f]{2}$/i.test(text.slice(i + 1, i + 3))) {
      bytes.push(Number.parseInt(text.slice(i + 1, i + 3), 16));
      i += 2;
    } else bytes.push(ch.charCodeAt(0) & 0xff);
  }
  return Uint8Array.from(bytes);
}

/**
 * Decodes RFC 2047 encoded words in a header value. Whitespace between adjacent encoded words is dropped.
 * A word whose charset is unknown, or whose base64 is malformed, is left as it is. Output is capped.
 */
export function decodeWords(value: string): string {
  const joined = value.slice(0, MAX_HEADER_CHARS).replace(/(=\?[^?\s]+\?[BbQq]\?[^?\s]*\?=)\s+(?==\?)/g, "$1");
  return joined
    .replace(ENCODED_WORD, (word, charset: string, kind: string, text: string) => {
      try {
        const bytes =
          kind === "B" || kind === "b"
            ? Uint8Array.from(atob(text), (c) => c.charCodeAt(0))
            : decodeQuoted(text);
        return new TextDecoder(charset, { fatal: false }).decode(bytes);
      } catch {
        return word;
      }
    })
    .trim()
    .slice(0, MAX_SUBJECT_LENGTH);
}

/** One address from a From-style value: `Name <addr>` or a bare address. Null when there is none. */
function addressOf(value: string): Address | null {
  const named = /^\s*"?([^"<]*?)"?\s*<([^<>\s]{1,320})>/.exec(value);
  if (named) {
    const name = decodeWords(named[1] ?? "");
    return { name: name || undefined, address: (named[2] ?? "").slice(0, MAX_ADDRESS_CHARS) };
  }
  const bare = /[^\s<>",;]+@[^\s<>",;]+/.exec(value);
  return bare ? { address: bare[0].slice(0, MAX_ADDRESS_CHARS) } : null;
}

/** Every address in a To or Cc value, up to MAX_PLACEHOLDER_ADDRESSES. Group names are not kept. */
function addressListOf(value: string): Address[] {
  const out: Address[] = [];
  const pattern = /"((?:[^"\\]|\\.)*)"\s*<([^<>\s]+)>|([^\s<>",;]+)\s*<([^<>\s]+)>|<([^<>\s]+)>|([^\s<>",;]+@[^\s<>",;]+)/g;
  for (const match of value.slice(0, MAX_HEADER_CHARS).matchAll(pattern)) {
    if (out.length >= MAX_PLACEHOLDER_ADDRESSES) break;
    const name = match[1] ?? match[3];
    const address = match[2] ?? match[4] ?? match[5] ?? match[6] ?? "";
    if (!address) continue;
    const decoded = name ? decodeWords(name) : "";
    out.push({ name: decoded || undefined, address: address.slice(0, MAX_ADDRESS_CHARS) });
  }
  return out;
}

/**
 * Reads the placeholder fields from a message's headers. This is the only header work done before the
 * mail is accepted, so every value is cut to a bounded length first. Authentication-Results is read as
 * one string, so the trusted part is cut at the first ", " (the first header in the combined value).
 * Cutting there can only drop results, which then read as "none"; it never adds trust.
 */
export function readDeliveryHead(headers: Headers): DeliveryHead {
  const text = (name: string) => (headers.get(name) ?? "").slice(0, MAX_HEADER_CHARS).trim();
  const messageId = text("message-id").slice(0, MAX_MESSAGE_ID_LENGTH);
  const inReplyTo = text("in-reply-to").slice(0, MAX_ADDRESS_CHARS) || undefined;
  const references = text("references")
    .split(/\s+/)
    .filter(Boolean)
    .slice(-MAX_PLACEHOLDER_REFERENCES)
    .map((r) => r.slice(0, MAX_ADDRESS_CHARS));
  const fromRaw = text("from");
  const dateRaw = text("date").slice(0, 200);
  const parsedDate = dateRaw ? Date.parse(dateRaw) : Number.NaN;
  const arRaw = (headers.get("authentication-results") ?? "").slice(0, 4096);
  const firstAr = arRaw.split(", ")[0] ?? "";
  const authResults = arRaw === "" ? null : trustedAuthResults([{ key: "authentication-results", value: firstAr }]);
  const subjectRaw = text("subject");
  const toRaw = text("to");
  return {
    messageId,
    inReplyTo,
    references,
    from: addressOf(fromRaw) ?? { address: "" },
    to: addressListOf(toRaw),
    cc: addressListOf(text("cc")),
    subject: decodeWords(subjectRaw),
    date: Number.isNaN(parsedDate) ? undefined : parsedDate,
    authResults,
    identity: [fromRaw, toRaw, subjectRaw, dateRaw].join("\n").slice(0, 4 * MAX_HEADER_CHARS),
  };
}

type PostalAddress = NonNullable<Email["from"]>;

export interface ParsedAttachment {
  filename: string;
  mimeType: string;
  contentId?: string | undefined;
  size: number;
  content: ArrayBuffer;
}

export interface ParsedMail {
  headers: Header[];
  from: Address;
  to: Address[];
  cc: Address[];
  bcc: Address[];
  replyTo?: Address[] | undefined;
  subject: string;
  text?: string | undefined;
  html?: string | undefined;
  attachments: ParsedAttachment[];
  messageId: string;
  inReplyTo?: string | undefined;
  references: string[];
  /** Sent date in epoch milliseconds, or the parse time when the header is missing or invalid. */
  date: number;
  calendar: boolean;
}

/** Flattens postal-mime addresses (groups expand to their members) into plain addresses. */
function toAddresses(list: PostalAddress[] | undefined): Address[] {
  const out: Address[] = [];
  for (const entry of list ?? []) {
    if (entry.group) {
      for (const member of entry.group) {
        out.push({ name: member.name || undefined, address: member.address });
      }
    } else if (entry.address) {
      out.push({ name: entry.name || undefined, address: entry.address });
    }
  }
  return out;
}

function toBuffer(content: ArrayBuffer | Uint8Array | string): ArrayBuffer {
  if (content instanceof ArrayBuffer) return content;
  if (typeof content === "string") return new TextEncoder().encode(content).buffer as ArrayBuffer;
  return content.buffer.slice(content.byteOffset, content.byteOffset + content.byteLength) as ArrayBuffer;
}

/** Parses a raw RFC 5322 message with postal-mime into the fields the inbound handler stores. */
export async function parseMime(raw: ArrayBuffer): Promise<ParsedMail> {
  const email = await new PostalMime().parse(raw);

  const attachments: ParsedAttachment[] = (email.attachments ?? []).map((att) => {
    const content = toBuffer(att.content);
    return {
      filename: att.filename ?? "attachment",
      mimeType: att.mimeType,
      contentId: att.contentId,
      size: content.byteLength,
      content,
    };
  });

  const from = email.from;
  const parsedDate = email.date ? Date.parse(email.date) : Number.NaN;

  return {
    headers: email.headers,
    from: from?.group ? { address: "" } : { name: from?.name || undefined, address: from?.address ?? "" },
    to: toAddresses(email.to),
    cc: toAddresses(email.cc),
    bcc: toAddresses(email.bcc),
    replyTo: email.replyTo ? toAddresses(email.replyTo) : undefined,
    subject: email.subject ?? "",
    text: email.text,
    html: email.html,
    attachments,
    messageId: email.messageId ?? "",
    inReplyTo: email.inReplyTo,
    references: (email.references ?? "").split(/\s+/).filter(Boolean),
    date: Number.isNaN(parsedDate) ? Date.now() : parsedDate,
    calendar: attachments.some((att) => att.mimeType.toLowerCase() === "text/calendar"),
  };
}

function stripHtml(html: string): string {
  return html
    .replace(/<(style|script)[\s\S]*?<\/\1>/gi, " ")
    .replace(/<[^>]*>/g, " ");
}

/** Builds a 160-character plain-text snippet, falling back to the HTML body with tags removed. */
export function makeSnippet(text: string | undefined, html: string | undefined): string {
  const source = text && text.trim() ? text : stripHtml(html ?? "");
  return source.replace(/\s+/g, " ").trim().slice(0, 160);
}
