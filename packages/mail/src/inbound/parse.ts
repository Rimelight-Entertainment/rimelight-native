import PostalMime, { type Email, type Header } from "postal-mime";
import type { Address } from "../types.ts";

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
