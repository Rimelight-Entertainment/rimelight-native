/**
 * Pure iCalendar (RFC 5545) helpers: parse an invite, build an RSVP reply, build a new invite.
 * No I/O and no dependencies. Nothing here fetches a URL or changes state.
 */

import type { Address } from "../types.ts";

/** Largest ICS text parseInvite accepts, in UTF-8 bytes. Larger input returns null. */
export const MAX_ICS_BYTES = 256 * 1024;
/** Attendees kept from an invite and accepted when building one. */
export const MAX_ATTENDEES = 200;

export type CalendarErrorCode = "invalid_address" | "missing_organizer" | "invalid_input";

export class CalendarError extends Error {
  constructor(readonly code: CalendarErrorCode) {
    super(code);
  }
}

export type RsvpStatus = "ACCEPTED" | "TENTATIVE" | "DECLINED";

/**
 * A date-time from an invite.
 * - utc: a UTC instant, as an ISO string.
 * - tzid: an IANA zone that Intl resolved. `utc` is the instant, `local` is the wall-clock text.
 * - unresolved_tzid: a zone Intl cannot resolve (for example a Windows name). Only the local text
 *   and the TZID are kept. No UTC time is guessed.
 * - floating: no zone. `local` is the wall-clock text.
 * - date: an all-day date, YYYY-MM-DD.
 */
export type InviteTime =
  | { kind: "utc"; utc: string }
  | { kind: "tzid"; tzid: string; utc: string; local: string }
  | { kind: "unresolved_tzid"; tzid: string; local: string }
  | { kind: "floating"; local: string }
  | { kind: "date"; date: string };

export interface InviteAttendee {
  address: string;
  name?: string | undefined;
  partstat?: string | undefined;
  rsvp?: boolean | undefined;
}

export interface ParsedInvite {
  method?: string | undefined;
  uid: string;
  sequence: number;
  /** Raw RECURRENCE-ID value text, or "" when absent. Used to match RSVPs to one occurrence. */
  recurrenceKey: string;
  recurrenceId?: InviteTime | undefined;
  rrule?: string | undefined;
  summary?: string | undefined;
  location?: string | undefined;
  description?: string | undefined;
  organizer?: { address: string; name?: string | undefined } | undefined;
  attendees: InviteAttendee[];
  attendeesTruncated: boolean;
  start?: InviteTime | undefined;
  end?: InviteTime | undefined;
  duration?: string | undefined;
  /**
   * The original DTSTART, DTEND, DURATION and RECURRENCE-ID lines, unfolded. buildReply copies
   * them into the reply so the reply refers to the same occurrence.
   */
  dateLines: string[];
}

/* ------------------------------------------------------------------ parsing */

interface Line {
  name: string;
  params: Record<string, string>;
  value: string;
  raw: string;
}

const encoder = new TextEncoder();

function byteLength(s: string): number {
  return encoder.encode(s).length;
}

/** Joins continuation lines (starting with a space or tab) onto the line above. */
function unfold(text: string): string[] {
  const out: string[] = [];
  for (const raw of text.split(/\r?\n/)) {
    if (out.length > 0 && (raw.startsWith(" ") || raw.startsWith("\t"))) {
      out[out.length - 1] += raw.slice(1);
    } else if (raw.length > 0) {
      out.push(raw);
    }
  }
  return out;
}

/** Splits on `sep` outside double quotes. */
function splitQuoted(s: string, sep: string): string[] {
  const parts: string[] = [];
  let current = "";
  let quoted = false;
  for (const ch of s) {
    if (ch === '"') quoted = !quoted;
    if (ch === sep && !quoted) {
      parts.push(current);
      current = "";
    } else {
      current += ch;
    }
  }
  parts.push(current);
  return parts;
}

function unquote(s: string): string {
  return s.length >= 2 && s.startsWith('"') && s.endsWith('"') ? s.slice(1, -1) : s;
}

function parseLine(raw: string): Line | null {
  let colon = -1;
  let quoted = false;
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i];
    if (ch === '"') quoted = !quoted;
    else if (ch === ":" && !quoted) {
      colon = i;
      break;
    }
  }
  if (colon < 0) return null;
  const [head = "", ...rest] = splitQuoted(raw.slice(0, colon), ";");
  const name = head.trim().toUpperCase();
  if (!name) return null;
  const params: Record<string, string> = {};
  for (const p of rest) {
    const eq = p.indexOf("=");
    if (eq > 0) params[p.slice(0, eq).trim().toUpperCase()] = unquote(p.slice(eq + 1));
  }
  return { name, params, value: raw.slice(colon + 1), raw };
}

/** Reverses TEXT escaping: \n, \, \; and \\ . */
function unescapeText(v: string): string {
  let out = "";
  for (let i = 0; i < v.length; i++) {
    const ch = v[i];
    if (ch === "\\" && i + 1 < v.length) {
      const next = v[++i];
      out += next === "n" || next === "N" ? "\n" : next;
    } else {
      out += ch;
    }
  }
  return out;
}

const ADDRESS = /^[^\s@<>";:,]+@[^\s@<>";:,]+$/;

function mailtoAddress(value: string): string | undefined {
  const address = value.trim().replace(/^mailto:/i, "").trim();
  return ADDRESS.test(address) ? address : undefined;
}

function isoFromMs(ms: number): string {
  return new Date(ms).toISOString();
}

/** The UTC offset of a zone at an instant, in ms, or null when Intl cannot resolve the zone. */
function offsetMs(tz: string, instantMs: number): number | null {
  let fmt: Intl.DateTimeFormat;
  try {
    fmt = new Intl.DateTimeFormat("en-US", {
      timeZone: tz,
      hourCycle: "h23",
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  } catch {
    return null;
  }
  const whole = Math.floor(instantMs / 1000) * 1000;
  const parts = fmt.formatToParts(new Date(whole));
  const num = (type: string): number => Number(parts.find((p) => p.type === type)?.value);
  const wall = Date.UTC(num("year"), num("month") - 1, num("day"), num("hour") % 24, num("minute"), num("second"));
  return wall - whole;
}

/** Converts wall-clock milliseconds (as if UTC) in a zone to the real UTC instant. Null when unresolvable. */
function zonedToUtc(wallMs: number, tz: string): number | null {
  const first = offsetMs(tz, wallMs);
  if (first === null) return null;
  let utc = wallMs - first;
  const second = offsetMs(tz, utc);
  if (second === null) return null;
  // The first guess used the offset in effect at the wall time as if it were UTC. Recheck at the
  // candidate instant, so a daylight-saving switch between the two is handled.
  if (second !== first) utc = wallMs - second;
  return utc;
}

function parseDateTime(value: string, params: Record<string, string>): InviteTime | undefined {
  if (params["VALUE"] === "DATE" || /^\d{8}$/.test(value)) {
    const m = /^(\d{4})(\d{2})(\d{2})$/.exec(value);
    if (!m) return undefined;
    return { kind: "date", date: `${m[1]}-${m[2]}-${m[3]}` };
  }
  const m = /^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})(Z?)$/.exec(value);
  if (!m) return undefined;
  const nums = [m[1], m[2], m[3], m[4], m[5], m[6]].map(Number) as [number, number, number, number, number, number];
  const [year, month, day, hour, minute, second] = nums;
  if (month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 || minute > 59 || second > 60) return undefined;
  const wallMs = Date.UTC(year, month - 1, day, hour, minute, second);
  const local = `${m[1]}-${m[2]}-${m[3]}T${m[4]}:${m[5]}:${m[6]}`;
  if (m[7] === "Z") return { kind: "utc", utc: isoFromMs(wallMs) };
  const tzid = params["TZID"];
  if (tzid) {
    const utcMs = zonedToUtc(wallMs, tzid);
    if (utcMs === null) return { kind: "unresolved_tzid", tzid, local };
    return { kind: "tzid", tzid, local, utc: isoFromMs(utcMs) };
  }
  return { kind: "floating", local };
}

const DURATION = /^([+-])?P(?:(\d+)W)?(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:(\d+)S)?)?$/;

/** Length of an ICS duration in ms (weeks and days are 24-hour days), or undefined. */
function durationMs(value: string): number | undefined {
  const m = DURATION.exec(value.trim());
  if (!m) return undefined;
  const n = (i: number) => Number(m[i] ?? 0);
  const total = ((n(2) * 7 + n(3)) * 24 + n(4)) * 3600_000 + n(5) * 60_000 + n(6) * 1000;
  return m[1] === "-" ? -total : total;
}

/** Applies a duration to a start time. Only kinds with an unambiguous instant or date get an end. */
function addDuration(start: InviteTime, ms: number): InviteTime | undefined {
  switch (start.kind) {
    case "utc":
    case "tzid":
      return { kind: "utc", utc: isoFromMs(Date.parse(start.utc) + ms) };
    case "date": {
      const days = Math.round(ms / (24 * 3600_000));
      const d = new Date(`${start.date}T00:00:00Z`);
      d.setUTCDate(d.getUTCDate() + days);
      return { kind: "date", date: d.toISOString().slice(0, 10) };
    }
    case "floating":
      return { kind: "floating", local: isoFromMs(Date.parse(`${start.local}Z`) + ms).slice(0, 19) };
    case "unresolved_tzid":
      return undefined;
  }
}

/**
 * Parses the first VEVENT of an iCalendar text. Returns null for malformed input, input over
 * MAX_ICS_BYTES, or a calendar with no event UID. Attendees beyond MAX_ATTENDEES are dropped and
 * attendeesTruncated is set. Never throws.
 */
export function parseInvite(ics: string): ParsedInvite | null {
  try {
    if (typeof ics !== "string" || byteLength(ics) > MAX_ICS_BYTES) return null;
    const lines = unfold(ics).map(parseLine).filter((l): l is Line => l !== null);

    let calendarSeen = false;
    let method: string | undefined;
    let inEvent = false;
    let eventDone = false;
    const event: Line[] = [];
    for (const line of lines) {
      if (line.name === "BEGIN" && line.value.toUpperCase() === "VCALENDAR") calendarSeen = true;
      else if (line.name === "BEGIN" && line.value.toUpperCase() === "VEVENT" && !eventDone) inEvent = true;
      else if (line.name === "END" && line.value.toUpperCase() === "VEVENT" && inEvent) {
        inEvent = false;
        eventDone = true;
      } else if (line.name === "METHOD" && !inEvent && !eventDone) method = line.value.trim().toUpperCase();
      else if (inEvent) event.push(line);
    }
    if (!calendarSeen || event.length === 0) return null;

    const first = (name: string): Line | undefined => event.find((l) => l.name === name);
    const text = (name: string): string | undefined => {
      const l = first(name);
      return l === undefined ? undefined : unescapeText(l.value);
    };

    const uid = text("UID")?.trim();
    if (!uid) return null;

    const sequenceText = first("SEQUENCE")?.value.trim() ?? "";
    const sequence = /^\d+$/.test(sequenceText) ? Number(sequenceText) : 0;

    const dateLines: string[] = [];
    const parseNamed = (name: string): InviteTime | undefined => {
      const l = first(name);
      if (!l) return undefined;
      dateLines.push(l.raw);
      return parseDateTime(l.value.trim(), l.params);
    };

    const recurrenceLine = first("RECURRENCE-ID");
    const recurrenceId = parseNamed("RECURRENCE-ID");
    const start = parseNamed("DTSTART");
    const endParsed = parseNamed("DTEND");
    const durationLine = first("DURATION");
    const duration = durationLine?.value.trim();
    if (durationLine) dateLines.push(durationLine.raw);

    let end = endParsed;
    if (!end && start && duration) {
      const ms = durationMs(duration);
      if (ms !== undefined) end = addDuration(start, ms);
    }

    const organizerLine = first("ORGANIZER");
    const organizerAddress = organizerLine ? mailtoAddress(organizerLine.value) : undefined;
    const organizer =
      organizerLine && organizerAddress
        ? { address: organizerAddress, name: organizerLine.params["CN"] || undefined }
        : undefined;

    const attendees: InviteAttendee[] = [];
    let attendeesTruncated = false;
    for (const l of event) {
      if (l.name !== "ATTENDEE") continue;
      const address = mailtoAddress(l.value);
      if (!address) continue;
      if (attendees.length >= MAX_ATTENDEES) {
        attendeesTruncated = true;
        break;
      }
      const rsvpParam = l.params["RSVP"];
      attendees.push({
        address,
        name: l.params["CN"] || undefined,
        partstat: l.params["PARTSTAT"]?.toUpperCase() || undefined,
        rsvp: rsvpParam === undefined ? undefined : rsvpParam.toUpperCase() === "TRUE",
      });
    }

    const rrule = text("RRULE");
    return {
      method,
      uid,
      sequence,
      recurrenceKey: recurrenceLine ? recurrenceLine.value.trim() : "",
      recurrenceId,
      rrule,
      summary: text("SUMMARY"),
      location: text("LOCATION"),
      description: text("DESCRIPTION"),
      organizer,
      attendees,
      attendeesTruncated,
      start,
      end,
      duration,
      dateLines,
    };
  } catch {
    return null;
  }
}

/* ---------------------------------------------------------------- building */

/** Escapes a TEXT value so it cannot end a property or add one. */
function escapeText(v: string): string {
  return v.replace(/\\/g, "\\\\").replace(/;/g, "\\;").replace(/,/g, "\\,").replace(/\r\n|\r|\n/g, "\\n");
}

/** A parameter value: quotes and control characters removed, so it cannot end the parameter. */
function paramText(v: string): string {
  return v.replace(/["\r\n\t]/g, " ").replace(/[\x00-\x1f\x7f]/g, "").trim();
}

function assertAddress(address: string): string {
  if (!ADDRESS.test(address)) throw new CalendarError("invalid_address");
  return address;
}

/** Folds a content line at 75 octets. Splits only between code points, so UTF-8 is never broken. */
function fold(line: string): string {
  const chunks: string[] = [];
  let current = "";
  let bytes = 0;
  let limit = 75;
  for (const ch of line) {
    const n = byteLength(ch);
    if (bytes + n > limit) {
      chunks.push(current);
      current = "";
      bytes = 0;
      limit = 74; // a continuation line starts with a space, which takes the 75th octet
    }
    current += ch;
    bytes += n;
  }
  chunks.push(current);
  return chunks.join("\r\n ");
}

function utcStamp(d: Date): string {
  return d.toISOString().replace(/[-:]/g, "").replace(/\.\d{3}Z$/, "Z");
}

function personParam(prop: string, address: Address | { address: string; name?: string | undefined }): string {
  const name = address.name ? `;CN="${paramText(address.name)}"` : "";
  return `${prop}${name}:mailto:${address.address}`;
}

function finish(lines: string[]): string {
  return lines.map(fold).join("\r\n") + "\r\n";
}

/**
 * Builds an RSVP reply for an invite. Keeps UID, SEQUENCE, RECURRENCE-ID and the original date
 * properties. Throws CalendarError for an invalid attendee address or a missing organizer.
 */
export function buildReply(
  invite: ParsedInvite,
  attendee: string,
  status: RsvpStatus,
  now: Date = new Date(),
): string {
  assertAddress(attendee);
  if (!invite.organizer) throw new CalendarError("missing_organizer");
  assertAddress(invite.organizer.address);
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//Rimelight//Mail//EN",
    "METHOD:REPLY",
    "BEGIN:VEVENT",
    `UID:${escapeText(invite.uid)}`,
    `DTSTAMP:${utcStamp(now)}`,
    `SEQUENCE:${invite.sequence}`,
    ...invite.dateLines.filter((l) => !/[\r\n]/.test(l)),
    personParam("ORGANIZER", invite.organizer),
    `ATTENDEE;PARTSTAT=${status};RSVP=FALSE:mailto:${attendee}`,
    "END:VEVENT",
    "END:VCALENDAR",
  ];
  return finish(lines);
}

export interface BuildRequestInput {
  summary: string;
  start: Date;
  end: Date;
  location?: string | undefined;
  description?: string | undefined;
  organizer: Address;
  attendees: Address[];
  /** Defaults to a new random UID in the organizer's domain. */
  uid?: string | undefined;
  now?: Date | undefined;
}

/**
 * Builds a new REQUEST invite in UTC. Every value is TEXT-escaped, and addresses are checked, so no
 * value can add a property. Throws CalendarError for bad addresses, bad dates, or a bad attendee count.
 */
export function buildRequest(input: BuildRequestInput): string {
  if (Number.isNaN(input.start.getTime()) || Number.isNaN(input.end.getTime()) || input.end <= input.start) {
    throw new CalendarError("invalid_input");
  }
  if (input.attendees.length === 0 || input.attendees.length > MAX_ATTENDEES) {
    throw new CalendarError("invalid_input");
  }
  assertAddress(input.organizer.address);
  for (const a of input.attendees) assertAddress(a.address);
  const domain = input.organizer.address.slice(input.organizer.address.lastIndexOf("@") + 1);
  const uid = input.uid ?? `${crypto.randomUUID()}@${domain}`;
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "PRODID:-//Rimelight//Mail//EN",
    "METHOD:REQUEST",
    "BEGIN:VEVENT",
    `UID:${escapeText(uid)}`,
    `DTSTAMP:${utcStamp(input.now ?? new Date())}`,
    `DTSTART:${utcStamp(input.start)}`,
    `DTEND:${utcStamp(input.end)}`,
    "SEQUENCE:0",
    `SUMMARY:${escapeText(input.summary)}`,
  ];
  if (input.location) lines.push(`LOCATION:${escapeText(input.location)}`);
  if (input.description) lines.push(`DESCRIPTION:${escapeText(input.description)}`);
  lines.push(personParam("ORGANIZER", input.organizer));
  for (const a of input.attendees) {
    lines.push(
      `${personParam("ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE", a)}`,
    );
  }
  lines.push("END:VEVENT", "END:VCALENDAR");
  return finish(lines);
}
