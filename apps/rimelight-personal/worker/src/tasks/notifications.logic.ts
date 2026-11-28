// Pure rules for the notification producers. No database or bindings here, so the tests can run them directly.

export type LocalDay = { year: number; month: number; day: number; hour: number; minute: number };

/** The wall-clock day and hour of `instant` in the IANA time zone `timeZone`. Throws on an unknown zone. */
export function localDay(instant: Date, timeZone: string): LocalDay {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).formatToParts(instant);
  const get = (type: string) => Number(parts.find((p) => p.type === type)?.value);
  return {
    year: get("year"),
    month: get("month"),
    day: get("day"),
    hour: get("hour"),
    minute: get("minute"),
  };
}

/** `YYYY-MM-DD` for a local day. */
export function isoDay(d: { year: number; month: number; day: number }): string {
  return `${d.year}-${pad(d.month)}-${pad(d.day)}`;
}

function pad(n: number): string {
  return String(n).padStart(2, "0");
}

/** Days from 1970-01-01 to the given civil date (UTC arithmetic, no time zone involved). */
function dayNumber(year: number, month: number, day: number): number {
  return Math.floor(Date.UTC(year, month - 1, day) / 86_400_000);
}

function fromDayNumber(n: number): { year: number; month: number; day: number } {
  const d = new Date(n * 86_400_000);
  return { year: d.getUTCFullYear(), month: d.getUTCMonth() + 1, day: d.getUTCDate() };
}

/** Parses a `YYYY-MM-DD` string. Returns null for anything else. */
export function parseIsoDay(value: string | null | undefined): { year: number; month: number; day: number } | null {
  if (!value) return null;
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(value);
  if (!m) return null;
  const year = Number(m[1]);
  const month = Number(m[2]);
  const day = Number(m[3]);
  const check = fromDayNumber(dayNumber(year, month, day));
  if (check.year !== year || check.month !== month || check.day !== day) return null;
  return { year, month, day };
}

export type BillingCycle = "weekly" | "monthly" | "yearly";

/**
 * Days from `today` until the bill next falls due, for a bill whose `renewalDate` anchors its cycle. Returns 0 for
 * today. Null when the anchor date is not a valid `YYYY-MM-DD`.
 *
 * Monthly bills keep the anchor's day of month, clamped to the month's length (the 31st becomes the 28th or 30th in
 * shorter months). Yearly bills keep the anchor's month and day, with Feb 29 falling on Feb 28 in other years.
 */
export function daysUntilDue(
  renewalDate: string | null | undefined,
  cycle: BillingCycle,
  today: { year: number; month: number; day: number },
): number | null {
  const anchor = parseIsoDay(renewalDate);
  if (!anchor) return null;
  const todayNum = dayNumber(today.year, today.month, today.day);

  if (cycle === "weekly") {
    const anchorNum = dayNumber(anchor.year, anchor.month, anchor.day);
    const diff = (anchorNum - todayNum) % 7;
    return diff < 0 ? diff + 7 : diff;
  }

  const nextOccurrence = (year: number, month: number): number => {
    const lastDay = new Date(Date.UTC(year, month, 0)).getUTCDate();
    const day = Math.min(anchor.day, lastDay);
    return dayNumber(year, month, day);
  };

  if (cycle === "monthly") {
    const thisMonth = nextOccurrence(today.year, today.month);
    if (thisMonth >= todayNum) return thisMonth - todayNum;
    const next = today.month === 12 ? { year: today.year + 1, month: 1 } : { year: today.year, month: today.month + 1 };
    return nextOccurrence(next.year, next.month) - todayNum;
  }

  // yearly: the anchor's month and day in this year, or next year when already passed.
  const yearOccurrence = (year: number): number => {
    const lastDay = new Date(Date.UTC(year, anchor.month, 0)).getUTCDate();
    return dayNumber(year, anchor.month, Math.min(anchor.day, lastDay));
  };
  const thisYear = yearOccurrence(today.year);
  if (thisYear >= todayNum) return thisYear - todayNum;
  return yearOccurrence(today.year + 1) - todayNum;
}

/** The `YYYY-MM-DD` due date a bill is on, `daysAhead` days from `today`. */
export function dueDateAfter(today: { year: number; month: number; day: number }, daysAhead: number): string {
  return isoDay(fromDayNumber(dayNumber(today.year, today.month, today.day) + daysAhead));
}

export type HabitTrackerShape = {
  years?: { year: number; categories?: { name: string; habits?: { id: string; name: string; completedDates?: string[] }[] }[] }[];
};

/** Habits in the current year that are not marked done on `todayIso`. Returns their ids and names. */
export function habitsOpenToday(
  data: HabitTrackerShape | null | undefined,
  year: number,
  todayIso: string,
): { id: string; name: string }[] {
  const open: { id: string; name: string }[] = [];
  for (const y of data?.years ?? []) {
    if (y.year !== year) continue;
    for (const category of y.categories ?? []) {
      for (const habit of category.habits ?? []) {
        if (!(habit.completedDates ?? []).includes(todayIso)) {
          open.push({ id: habit.id, name: habit.name });
        }
      }
    }
  }
  return open;
}

/** Formats a local clock time as `HH:MM`. */
export function clock(d: LocalDay): string {
  return `${pad(d.hour)}:${pad(d.minute)}`;
}

/** Money as the app shows it elsewhere: the amount with two decimals and the currency code. */
export function money(amount: number, currency: string): string {
  return `${amount.toFixed(2)} ${currency}`;
}

/** Whether `value` names a time zone the runtime knows. Throws nothing. */
export function isValidTimeZone(value: unknown): value is string {
  if (typeof value !== "string" || !value.trim()) return false;
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: value });
    return true;
  } catch {
    return false;
  }
}

/** The zone used when the owner has not set one. */
export const DEFAULT_TIME_ZONE = "UTC";
