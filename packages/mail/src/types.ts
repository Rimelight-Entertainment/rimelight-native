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
  /**
   * The user key that last saved the draft through the API. Scheduled sends record it as the actor, since the
   * scheduler has no user of its own. Null only for drafts saved before this field existed.
   */
  authorId: string | null;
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
   * event after a change.
   */
  watchers?(inboxId: InboxId): Promise<string[]>;
  /**
   * Called once per new message, after it is stored, for push/notifications. Never for spam.
   * A throw is logged and does not affect acceptance.
   */
  onStored?(inboxId: InboxId, message: StoredMessage): Promise<void>;
  /**
   * Records one audit event for a mail action: a mutation through the API, a send outcome, or an inbound
   * delivery. Never pass bodies or attachment contents in `detail`. A throw is logged and does not fail the action.
   */
  audit(e: MailAuditEvent): Promise<void>;
}

export type MailAuditTargetKind =
  | "message"
  | "draft"
  | "inbox"
  | "label"
  | "contact"
  | "blocklist"
  | "attachment"
  | "invite";

/** One audit event for a mail action. `inboxId` is "" when no inbox applies (a rejected inbound message). */
export interface MailAuditEvent {
  inboxId: string;
  /** The user who acted, or null for system actions (scheduled sends, inbound mail). */
  actorId: string | null;
  action: string;
  targetKind: MailAuditTargetKind;
  targetId: string;
  detail?: Record<string, unknown>;
  ip?: string | null;
  userAgent?: string | null;
  requestId?: string | null;
}

/** Rate-limited sends wait this long before the first retry; each further limit doubles it, up to the max. */
export const RATE_LIMIT_BASE_BACKOFF_MS = 60_000;
export const RATE_LIMIT_MAX_BACKOFF_MS = 30 * 60_000;
/** A draft rate-limited for longer than this from its first limit is given up. */
export const RATE_LIMIT_MAX_AGE_MS = 24 * 60 * 60_000;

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
