import { and, eq, gte, isNotNull, isNull, lte } from "drizzle-orm";
import { drizzle } from "drizzle-orm/d1";
import { financialBill, financialBudget, fasting, habits, notifications, todo, userSettings } from "../db/schema";
import {
  type BillingCycle,

  clock,
  daysUntilDue,
  dueDateAfter,
  habitsOpenToday,
  isoDay,
  localDay,
  money,
} from "./notifications.logic";
import { toSettingsJson } from "#lib/user-settings.logic";

/** Habits are reported from this local hour on. */
const EVENING_HOUR = 20;
/** A fasting window counts as ending when its end time falls within this many minutes before now. */
const FAST_END_LOOKBACK_MS = 30 * 60 * 1000;
/** Bills are reported this many days before they fall due, counting today. */
const BILL_LOOKAHEAD_DAYS = 3;

export type NotificationRow = {
  id: string;
  userId: string;
  kind: "bill" | "budget" | "todo" | "habit" | "fasting";
  title: string;
  body: string;
  route: string | null;
  dedupeKey: string;
  createdAt: Date;
};

export type ProducerResult = { inserted: number; error?: string };

/**
 * Creates the notifications that are due at `now`, for the owner `userId`. "Today" and the evening hour are read in the
 * owner's time zone from `user_settings` (UTC when unset).
 *
 * Every producer runs on each cron tick. A notification is only inserted when its dedupe key is new, so a tick that
 * repeats an event (or a retry after a failure) adds nothing. Each producer runs on its own: one failing does not stop
 * the others.
 */
export async function runNotificationProducers(
  d1: D1Database,
  userId: string,
  now: Date = new Date(),
): Promise<ProducerResult> {
  const db = drizzle(d1);
  const [settings] = await db
    .select()
    .from(userSettings)
    .where(eq(userSettings.userId, userId))
    .limit(1);
  const prefs = toSettingsJson(settings);
  const timeZone = prefs.timezone;
  const today = localDay(now, timeZone);
  const todayIso = isoDay(today);
  const errors: string[] = [];
  let inserted = 0;

  const insert = async (rows: NotificationRow[]) => {
    for (const row of rows) {
      const result = await db
        .insert(notifications)
        .values(row)
        .onConflictDoNothing()
        .returning({ id: notifications.id });
      inserted += result.length;
    }
  };

  // A kind whose preference is off is skipped before its query runs.
  const run = async (name: string, enabled: boolean, job: () => Promise<NotificationRow[]>) => {
    if (!enabled) return;
    try {
      await insert(await job());
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      console.error(`[Notifications] ${name} failed:`, message);
      errors.push(`${name}: ${message}`);
    }
  };

  const row = (
    kind: NotificationRow["kind"],
    dedupeKey: string,
    title: string,
    body: string,
    route: string,
  ): NotificationRow => ({
    id: crypto.randomUUID(),
    userId,
    kind,
    title,
    body,
    route,
    dedupeKey,
    createdAt: now,
  });

  await run("bills", prefs.notifyDigest, async () => {
    const bills = await db
      .select()
      .from(financialBill)
      .where(
        and(
          eq(financialBill.userId, userId),
          eq(financialBill.isActive, true),
          isNull(financialBill.deletedAt),
          isNotNull(financialBill.renewalDate),
        ),
      );
    const rows: NotificationRow[] = [];
    for (const bill of bills) {
      const cycle = (bill.billingCycle ?? "monthly") as BillingCycle;
      const ahead = daysUntilDue(bill.renewalDate, cycle, today);
      if (ahead === null || ahead > BILL_LOOKAHEAD_DAYS) continue;
      const dueIso = dueDateAfter(today, ahead);
      const when = ahead === 0 ? "today" : ahead === 1 ? "tomorrow" : `in ${ahead} days`;
      rows.push(
        row(
          "bill",
          `bill:${bill.id}:${dueIso}`,
          `${bill.name} is due ${when}`,
          money(bill.cost, bill.currency),
          "/finances/bills",
        ),
      );
    }
    return rows;
  });

  await run("budgets", prefs.notifyDigest, async () => {
    const budgets = await db
      .select()
      .from(financialBudget)
      .where(and(eq(financialBudget.userId, userId), isNull(financialBudget.deletedAt)));
    return budgets
      .filter((b) => b.spent > b.monthlyLimit)
      .map((b) =>
        row(
          "budget",
          `budget:${b.id}:${today.year}-${today.month}`,
          `${b.category} budget exceeded`,
          `Spent ${money(b.spent, b.currency)} of ${money(b.monthlyLimit, b.currency)} this month`,
          "/finances",
        ),
      );
  });

  await run("todos", prefs.notifyTasks, async () => {
    const todos = await db
      .select()
      .from(todo)
      .where(and(eq(todo.userId, userId), eq(todo.isCompleted, false), isNull(todo.deletedAt), isNotNull(todo.dueDate)));
    return todos
      .filter((t) => t.dueDate && isoDay(localDay(t.dueDate, timeZone)) === todayIso)
      .map((t) => row("todo", `todo:${t.id}:${todayIso}`, `Due today: ${t.title}`, t.category, "/todos"));
  });

  await run("habits", prefs.notifyTasks, async () => {
    if (today.hour < EVENING_HOUR) return [];
    const [record] = await db.select().from(habits).where(eq(habits.userId, userId)).limit(1);
    const open = habitsOpenToday(record?.data, today.year, todayIso);
    if (open.length === 0) return [];
    const names = open.map((h) => h.name);
    const shown = names.slice(0, 5).join(", ");
    const more = names.length > 5 ? ` and ${names.length - 5} more` : "";
    return [
      row(
        "habit",
        `habits:${todayIso}`,
        `${open.length} ${open.length === 1 ? "habit" : "habits"} not done today`,
        `${shown}${more}`,
        "/habits",
      ),
    ];
  });

  await run("fasting", prefs.notifyDigest, async () => {
    const nowMs = now.getTime();
    const ended = await db
      .select()
      .from(fasting)
      .where(
        and(
          eq(fasting.userId, userId),
          eq(fasting.isActive, true),
          isNull(fasting.deletedAt),
          lte(fasting.endTime, now),
          gte(fasting.endTime, new Date(nowMs - FAST_END_LOOKBACK_MS)),
        ),
      );
    return ended.map((f) =>
      row(
        "fasting",
        `fasting:${f.id}:${f.endTime.getTime()}`,
        "Fasting window ended",
        `Your fast that started at ${clock(localDay(f.startTime, timeZone))} is complete`,
        "/health/fasting",
      ),
    );
  });

  return errors.length > 0 ? { inserted, error: errors.join("; ") } : { inserted };
}
