import { describe, expect, it } from "vite-plus/test";
import {
  buildReply,
  buildRequest,
  CalendarError,
  MAX_ATTENDEES,
  MAX_ICS_BYTES,
  parseInvite,
} from "./index.ts";

const crlf = (lines: string[]) => lines.join("\r\n") + "\r\n";

const INVITE = crlf([
  "BEGIN:VCALENDAR",
  "VERSION:2.0",
  "METHOD:REQUEST",
  "BEGIN:VEVENT",
  "UID:series-42@org.example",
  "SEQUENCE:3",
  "RECURRENCE-ID:20260302T090000Z",
  "DTSTART:20260302T090000Z",
  "DTEND:20260302T100000Z",
  "RRULE:FREQ=WEEKLY;BYDAY=MO",
  "SUMMARY:Planning\\, round two\\; notes\\nline two",
  "LOCATION:Room 4",
  "DESCRIPTION:Bring the\\\\ draft",
  "ORGANIZER;CN=Olivia Org:mailto:org@example.org",
  "ATTENDEE;CN=Me;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:me@example.test",
  "ATTENDEE;CN=\"Other, Person\":mailto:other@example.org",
  "END:VEVENT",
  "END:VCALENDAR",
]);

describe("parseInvite", () => {
  it("parses the core properties, escapes and attendees", () => {
    const invite = parseInvite(INVITE);
    expect(invite).not.toBeNull();
    expect(invite!.method).toBe("REQUEST");
    expect(invite!.uid).toBe("series-42@org.example");
    expect(invite!.sequence).toBe(3);
    expect(invite!.recurrenceKey).toBe("20260302T090000Z");
    expect(invite!.rrule).toBe("FREQ=WEEKLY;BYDAY=MO");
    expect(invite!.summary).toBe("Planning, round two; notes\nline two");
    expect(invite!.location).toBe("Room 4");
    expect(invite!.description).toBe("Bring the\\ draft");
    expect(invite!.organizer).toEqual({ address: "org@example.org", name: "Olivia Org" });
    expect(invite!.attendees).toEqual([
      { address: "me@example.test", name: "Me", partstat: "NEEDS-ACTION", rsvp: true },
      { address: "other@example.org", name: "Other, Person", partstat: undefined, rsvp: undefined },
    ]);
    expect(invite!.attendeesTruncated).toBe(false);
  });

  it("unfolds continuation lines", () => {
    const folded = crlf([
      "BEGIN:VCALENDAR",
      "BEGIN:VEVENT",
      "UID:fold@x",
      "SUMMARY:A long summary that is ",
      " continued here",
      "END:VEVENT",
      "END:VCALENDAR",
    ]);
    expect(parseInvite(folded)!.summary).toBe("A long summary that is continued here");
  });

  it("resolves a TZID across daylight saving: EDT and EST give different offsets", () => {
    const ics = crlf([
      "BEGIN:VCALENDAR",
      "BEGIN:VEVENT",
      "UID:dst@x",
      "DTSTART;TZID=America/New_York:20260308T033000",
      "DTEND;TZID=America/New_York:20260308T040000",
      "END:VEVENT",
      "END:VCALENDAR",
    ]);
    const invite = parseInvite(ics)!;
    expect(invite.start).toEqual({
      kind: "tzid",
      tzid: "America/New_York",
      local: "2026-03-08T03:30:00",
      utc: "2026-03-08T07:30:00.000Z",
    });
    const winter = parseInvite(ics.replace("20260308T033000", "20260301T120000"))!;
    expect(winter.start).toMatchObject({ kind: "tzid", utc: "2026-03-01T17:00:00.000Z" });
  });

  it("keeps all-day dates as dates", () => {
    const ics = crlf([
      "BEGIN:VCALENDAR",
      "BEGIN:VEVENT",
      "UID:allday@x",
      "DTSTART;VALUE=DATE:20260310",
      "DTEND;VALUE=DATE:20260311",
      "END:VEVENT",
      "END:VCALENDAR",
    ]);
    const invite = parseInvite(ics)!;
    expect(invite.start).toEqual({ kind: "date", date: "2026-03-10" });
    expect(invite.end).toEqual({ kind: "date", date: "2026-03-11" });
  });

  it("never guesses a UTC time for an unknown TZID", () => {
    const ics = crlf([
      "BEGIN:VCALENDAR",
      "BEGIN:VEVENT",
      "UID:windows@x",
      "DTSTART;TZID=W. Europe Standard Time:20260601T090000",
      "END:VEVENT",
      "END:VCALENDAR",
    ]);
    const start = parseInvite(ics)!.start;
    expect(start).toEqual({ kind: "unresolved_tzid", tzid: "W. Europe Standard Time", local: "2026-06-01T09:00:00" });
    expect(start).not.toHaveProperty("utc");
  });

  it("applies DURATION to a UTC start when DTEND is absent", () => {
    const ics = crlf([
      "BEGIN:VCALENDAR",
      "BEGIN:VEVENT",
      "UID:dur@x",
      "DTSTART:20260601T090000Z",
      "DURATION:PT1H30M",
      "END:VEVENT",
      "END:VCALENDAR",
    ]);
    expect(parseInvite(ics)!.end).toEqual({ kind: "utc", utc: "2026-06-01T10:30:00.000Z" });
  });

  it("returns null for malformed or oversized input instead of throwing", () => {
    expect(parseInvite("not an ics file")).toBeNull();
    expect(parseInvite(crlf(["BEGIN:VCALENDAR", "BEGIN:VEVENT", "SUMMARY:no uid", "END:VEVENT", "END:VCALENDAR"]))).toBeNull();
    expect(parseInvite("BEGIN:VCALENDAR\r\n" + "X:" + "a".repeat(MAX_ICS_BYTES))).toBeNull();
  });

  it("caps the number of attendees", () => {
    const lines = ["BEGIN:VCALENDAR", "BEGIN:VEVENT", "UID:many@x"];
    for (let i = 0; i < MAX_ATTENDEES + 50; i++) lines.push(`ATTENDEE:mailto:p${i}@example.org`);
    lines.push("END:VEVENT", "END:VCALENDAR");
    const invite = parseInvite(crlf(lines))!;
    expect(invite.attendees).toHaveLength(MAX_ATTENDEES);
    expect(invite.attendeesTruncated).toBe(true);
  });
});

describe("buildRequest", () => {
  const base = {
    start: new Date("2026-06-01T09:00:00Z"),
    end: new Date("2026-06-01T10:00:00Z"),
    organizer: { address: "org@example.org", name: "Olivia" },
    attendees: [{ address: "me@example.test" }],
    uid: "req-1@example.org",
    now: new Date("2026-05-01T00:00:00Z"),
  };

  it("builds a UTC REQUEST that parses back", () => {
    const ics = buildRequest({ ...base, summary: "Review", location: "Lab", description: "Line one\nTwo" });
    expect(ics).toContain("METHOD:REQUEST\r\n");
    expect(ics).toContain("DTSTART:20260601T090000Z\r\n");
    expect(ics.endsWith("\r\n")).toBe(true);
    const parsed = parseInvite(ics)!;
    expect(parsed.uid).toBe("req-1@example.org");
    expect(parsed.summary).toBe("Review");
    expect(parsed.description).toBe("Line one\nTwo");
    expect(parsed.attendees.map((a) => a.address)).toEqual(["me@example.test"]);
  });

  it("neutralises property injection in text values", () => {
    const ics = buildRequest({
      ...base,
      summary: "Hi\r\nATTENDEE;RSVP=TRUE:mailto:evil@example.org\r\nEND:VEVENT",
    });
    const attendeeLines = ics.split("\r\n").filter((l) => l.startsWith("ATTENDEE"));
    expect(attendeeLines).toHaveLength(1);
    expect(parseInvite(ics)!.attendees.map((a) => a.address)).toEqual(["me@example.test"]);
  });

  it("refuses an address that would inject a line", () => {
    expect(() =>
      buildRequest({ ...base, summary: "x", attendees: [{ address: "a@example.org\r\nATTENDEE:mailto:evil@x.org" }] }),
    ).toThrow(CalendarError);
  });

  it("folds emoji lines at 75 octets without splitting a character", () => {
    const summary = "\u{1F389}".repeat(60) + " party";
    const ics = buildRequest({ ...base, summary });
    for (const line of ics.split("\r\n")) {
      expect(new TextEncoder().encode(line).length).toBeLessThanOrEqual(75);
    }
    expect(parseInvite(ics)!.summary).toBe(summary);
  });

  it("refuses an end before the start", () => {
    expect(() => buildRequest({ ...base, summary: "x", end: new Date("2026-05-31T00:00:00Z") })).toThrow(CalendarError);
  });
});

describe("buildReply", () => {
  it("keeps UID, SEQUENCE, RECURRENCE-ID and the original date lines", () => {
    const invite = parseInvite(INVITE)!;
    const reply = buildReply(invite, "me@example.test", "ACCEPTED", new Date("2026-05-01T00:00:00Z"));
    expect(reply).toContain("METHOD:REPLY\r\n");
    expect(reply).toContain("UID:series-42@org.example\r\n");
    expect(reply).toContain("SEQUENCE:3\r\n");
    expect(reply).toContain("RECURRENCE-ID:20260302T090000Z\r\n");
    expect(reply).toContain("DTSTART:20260302T090000Z\r\n");
    expect(reply).toContain("ATTENDEE;PARTSTAT=ACCEPTED;RSVP=FALSE:mailto:me@example.test\r\n");
    expect(reply).toContain('ORGANIZER;CN="Olivia Org":mailto:org@example.org\r\n');
    expect(reply).not.toContain("SUMMARY");
    expect(reply).not.toContain("other@example.org");
  });

  it("keeps a daylight-saving TZID date line exactly as received", () => {
    const ics = crlf([
      "BEGIN:VCALENDAR",
      "BEGIN:VEVENT",
      "UID:dst-reply@x",
      "ORGANIZER:mailto:org@example.org",
      "DTSTART;TZID=America/New_York:20260308T033000",
      "END:VEVENT",
      "END:VCALENDAR",
    ]);
    const reply = buildReply(parseInvite(ics)!, "me@example.test", "TENTATIVE");
    expect(reply).toContain("DTSTART;TZID=America/New_York:20260308T033000\r\n");
    expect(reply).toContain("PARTSTAT=TENTATIVE");
  });

  it("refuses an invite with no organizer", () => {
    const ics = crlf(["BEGIN:VCALENDAR", "BEGIN:VEVENT", "UID:no-org@x", "END:VEVENT", "END:VCALENDAR"]);
    let thrown: unknown;
    try {
      buildReply(parseInvite(ics)!, "me@example.test", "DECLINED");
    } catch (err) {
      thrown = err;
    }
    expect(thrown).toBeInstanceOf(CalendarError);
    expect((thrown as CalendarError).code).toBe("missing_organizer");
  });
});
