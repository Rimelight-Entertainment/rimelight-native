import { describe, expect, it } from "vite-plus/test";
import { daysUntilDue, dueDateAfter, habitsOpenToday, localDay, parseIsoDay } from "./notifications.logic";

const day = (year: number, month: number, d: number) => ({ year, month, day: d });

describe("daysUntilDue", () => {
  it("counts a monthly bill from today to its day of month", () => {
    expect(daysUntilDue("2026-01-10", "monthly", day(2026, 11, 8))).toBe(2);
    expect(daysUntilDue("2026-01-10", "monthly", day(2026, 11, 10))).toBe(0);
  });

  it("rolls a monthly bill into next month once its day has passed", () => {
    expect(daysUntilDue("2026-01-02", "monthly", day(2026, 11, 30))).toBe(2);
    expect(daysUntilDue("2026-01-02", "monthly", day(2026, 12, 31))).toBe(2);
  });

  it("clamps the 31st to the end of a shorter month", () => {
    expect(daysUntilDue("2026-01-31", "monthly", day(2026, 2, 27))).toBe(1);
  });

  it("counts a yearly bill from its month and day", () => {
    expect(daysUntilDue("2020-03-05", "yearly", day(2026, 3, 3))).toBe(2);
    expect(daysUntilDue("2020-03-05", "yearly", day(2026, 3, 6))).toBe(364);
  });

  it("counts a weekly bill to the next matching weekday", () => {
    // 2026-11-02 is a Monday; 2026-11-04 is a Wednesday.
    expect(daysUntilDue("2026-11-02", "weekly", day(2026, 11, 4))).toBe(5);
    expect(daysUntilDue("2026-11-02", "weekly", day(2026, 11, 2))).toBe(0);
  });

  it("returns null for an invalid anchor date", () => {
    expect(daysUntilDue("2026-02-30", "monthly", day(2026, 11, 1))).toBeNull();
    expect(daysUntilDue(null, "monthly", day(2026, 11, 1))).toBeNull();
  });
});

describe("dueDateAfter and parseIsoDay", () => {
  it("adds days across a month boundary", () => {
    expect(dueDateAfter(day(2026, 11, 29), 3)).toBe("2026-12-02");
  });

  it("parses only real calendar dates", () => {
    expect(parseIsoDay("2024-02-29")).toEqual(day(2024, 2, 29));
    expect(parseIsoDay("2025-02-29")).toBeNull();
    expect(parseIsoDay("nope")).toBeNull();
  });
});

describe("localDay", () => {
  it("reads the wall-clock day in the given zone", () => {
    // 23:30 UTC on Nov 28 is already Nov 29 in Tokyo (UTC+9).
    const instant = new Date("2026-11-28T23:30:00Z");
    expect(localDay(instant, "Asia/Tokyo")).toMatchObject({ year: 2026, month: 11, day: 29, hour: 8 });
    expect(localDay(instant, "UTC")).toMatchObject({ day: 28, hour: 23 });
  });
});

describe("habitsOpenToday", () => {
  const data = {
    years: [
      {
        year: 2026,
        categories: [
          {
            name: "Health",
            habits: [
              { id: "a", name: "Walk", completedDates: ["2026-11-28"] },
              { id: "b", name: "Read", completedDates: ["2026-11-27"] },
            ],
          },
        ],
      },
      { year: 2025, categories: [{ name: "Old", habits: [{ id: "c", name: "Stale", completedDates: [] }] }] },
    ],
  };

  it("lists current-year habits not marked done on the day", () => {
    expect(habitsOpenToday(data, 2026, "2026-11-28")).toEqual([{ id: "b", name: "Read" }]);
  });

  it("handles missing data", () => {
    expect(habitsOpenToday(null, 2026, "2026-11-28")).toEqual([]);
  });
});
