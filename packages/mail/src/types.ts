export type InboxId = string;

export interface Address {
  name?: string | undefined;
  address: string;
}

export type SystemFolder = "inbox" | "sent" | "drafts" | "scheduled" | "archive" | "spam" | "trash";

export interface AuthVerdict {
  spf: "pass" | "fail" | "softfail" | "neutral" | "none";
  dkim: "pass" | "fail" | "none";
  dmarc: "pass" | "fail" | "none";
}

export interface AttachmentMeta {
  id: string;
  filename: string;
  mimeType: string;
  size: number;
  contentId?: string | undefined;
  r2Key: string;
}

export interface StoredMessage {
  id: string;
  inboxId: InboxId;
  threadId: string;
  messageId: string;
  inReplyTo?: string | undefined;
  references: string[];
  from: Address;
  to: Address[];
  cc: Address[];
  bcc: Address[];
  replyTo?: Address[] | undefined;
  subject: string;
  snippet: string;
  textBody?: string | undefined;
  htmlBody?: string | undefined;
  date: number;
  receivedAt: number;
  folder: SystemFolder;
  labels: string[];
  read: boolean;
  starred: boolean;
  attachments: AttachmentMeta[];
  rawR2Key: string;
  auth?: AuthVerdict | undefined;
  spamReason?: string | undefined;
  calendar?: boolean | undefined;
  /** Lower-cased envelope recipients this inbound message was delivered to. Unset for sent mail. */
  deliveredTo?: string[] | undefined;
  /**
   * Inbound mail is stored from its headers first ("pending"), then its bodies and attachments are
   * parsed in a later run. "failed" means parsing used up its attempts; the headers still show and the
   * raw .eml can be downloaded. Unset once parsed, and always unset for sent mail.
   */
  processing?: "pending" | "failed" | undefined;
}

export interface ThreadSummary {
  threadId: string;
  subject: string;
  participants: Address[];
  lastDate: number;
  count: number;
  unread: number;
  snippet: string;
  folder: SystemFolder;
  labels: string[];
}

export interface Draft {
  id: string;
  inboxId: InboxId;
  from: Address;
  to: Address[];
  cc: Address[];
  bcc: Address[];
  subject: string;
  htmlBody: string;
  textBody: string;
  inReplyTo?: string | undefined;
  references: string[];
  attachments: AttachmentMeta[];
  scheduledAt?: number | undefined;
  updatedAt: number;
  /** Set when a send attempt failed. Cleared when a later attempt delivers the whole message. */
  sendError?: string | undefined;
}

export interface Signature {
  html: string;
  text: string;
}

export interface MailEnv {
  MAIL_BLOB: R2Bucket;
  INBOX: DurableObjectNamespace;
  MAIL_EVENTS?: DurableObjectNamespace | undefined;
  EMAIL?: SendEmail | undefined;
  SENDING_ENABLED?: string | undefined;
  /**
   * Set to "1" only in the test configuration. Enables the test-only fault injection on InboxDO.
   * Production configuration never sets it, so the hooks refuse to run there.
   */
  MAIL_TEST_HOOKS?: string | undefined;
}

/** Each app implements this to map recipients to inboxes and to authorize. */
export interface MailHost {
  /** Resolve an envelope recipient to zero or more inbox ids (aliases may fan out). Return [] to reject. */
  resolveRecipient(address: string): Promise<InboxId[]>;
  /** Addresses an inbox may send as. */
  sendAsAddresses(inboxId: InboxId): Promise<Address[]>;
  /** Optional. When present, decides whether an inbox may send as an address, instead of the sendAsAddresses list. */
  allowsSendAs?(inboxId: InboxId, address: string): Promise<boolean>;
  /**
   * Optional. User keys that should hear about an inbox: the "message" notification and the "changed"
   * event after a message is parsed. Read once, when the message arrives, and stored with it.
   */
  watchers?(inboxId: InboxId): Promise<string[]>;
  /**
   * Called once per new message, after its placeholder is stored, for push/notifications. Never for spam.
   * A throw is logged and does not affect acceptance.
   */
  onStored?(inboxId: InboxId, message: StoredMessage): Promise<void>;
}

/** Parse attempts for an inbound message before it is marked "failed". */
export const MAX_PARSE_ATTEMPTS = 5;

/**
 * Wait after each parse attempt before the next, indexed by attempts so far. Attempt 1 starts at once;
 * after attempt 5 nothing waits, and the message is marked failed when next picked.
 */
export const PARSE_BACKOFF_MS: readonly number[] = [10_000, 60_000, 300_000, 900_000];

/** Longest Message-ID kept (RFC 5322 line limit). */
export const MAX_MESSAGE_ID_LENGTH = 998;
/** Header values longer than this are cut before anything reads them. */
export const MAX_HEADER_CHARS = 2048;
/** Longest single address kept on a placeholder. */
export const MAX_ADDRESS_CHARS = 320;
/** Addresses kept per header (To, Cc) on a placeholder. */
export const MAX_PLACEHOLDER_ADDRESSES = 50;
/** References kept on a placeholder: the most recent ones, which are the closest ancestors. */
export const MAX_PLACEHOLDER_REFERENCES = 20;

/** Rate-limited sends wait this long before the first retry; each further limit doubles it, up to the max. */
export const RATE_LIMIT_BASE_BACKOFF_MS = 60_000;
export const RATE_LIMIT_MAX_BACKOFF_MS = 30 * 60_000;
/** A draft rate-limited for longer than this from its first limit is given up. */
export const RATE_LIMIT_MAX_AGE_MS = 24 * 60 * 60_000;

/** The points of the inbound and parse path where a test can cut the run short. */
export type FaultPoint =
  | "after_raw_put"
  | "after_first_placeholder"
  | "after_attempt_saved"
  | "during_attachment_writes"
  | "before_final_tx"
  | "after_final_tx";

/** Thrown by a test fault hook. Production code never throws it, and it is never swallowed as a parse failure. */
export class InjectedCutoff extends Error {
  constructor(readonly point: FaultPoint) {
    super(`injected cutoff at ${point}`);
    this.name = "InjectedCutoff";
  }
}

/** Live event pushed to a user's open clients over MailEventsDO. */
export type MailEvent =
  | { type: "message"; inboxId: InboxId; threadId: string; messageId: string; subject: string; from: Address }
  | { type: "changed"; inboxId: InboxId };

export const SENDING_UNAVAILABLE = "sending_unavailable" as const;

/**
 * Largest raw message the send path accepts (headers, bodies and base64 attachments). The installed
 * workers types state no Email Sending limit, so this is a named local limit, not Cloudflare's.
 */
export const MAX_OUTBOUND_BYTES = 25 * 1024 * 1024;

/**
 * Limits from Cloudflare Email Sending (developers.cloudflare.com/email-service/platform/limits/), as
 * reported in the coordinator brief. Raw MIME is measured after base64 encoding.
 */
/** Recipients across To, Cc and Bcc, after de-duplication. Enforced even for single-recipient sends. */
export const MAX_RECIPIENTS = 50;
/** Subject length in characters. */
export const MAX_SUBJECT_LENGTH = 998;
/** Attachments per message. The raw EmailMessage form allows 32. */
export const MAX_ATTACHMENTS = 32;
/** Raw attachment bytes before base64 (about 37% overhead), so the encoded total stays under 25 MiB. */
export const MAX_ATTACHMENT_BYTES = 18 * 1024 * 1024;
/** Custom headers total, in bytes. The send path adds none, so this is checked against zero. */
export const MAX_CUSTOM_HEADER_BYTES = 16 * 1024;
/** References header length, in characters. Longer chains keep the first and the most recent entries. */
export const MAX_REFERENCES_LENGTH = 900;

/** Failed send attempts after which the scheduler stops retrying a draft. */
export const MAX_SEND_ATTEMPTS = 3;

/** How long a send attempt holds a draft. A holder that crashes frees the draft after this. */
export const SEND_LEASE_MS = 5 * 60_000;

/** Result of InboxDO.claimDraft. */
export type DraftClaim =
  | { ok: true; draft: Draft; token: string; delivered: string[]; messageId: string }
  | { ok: false; reason: "not_found" | "exhausted" | "busy" };
