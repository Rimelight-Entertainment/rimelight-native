//! Plain-Rust rules of the Calendar (spec packages/design/spec/components/Calendar.json). The Slint Calendar draws the cells;
//! this module decides their flags (today, selected, in range, disabled, unavailable, in the month shown), the week numbers,
//! which ranges may be picked, the multiple-selection list, the headings and the weekday labels. Dates are keys of
//! `date_input` (`yyyymmdd`, 0 for none) inside, and ISO text (`YYYY-MM-DD`) at the markup boundary.
//!
//! The labels are English. The `locale` prop is accepted by the markup but has no effect here: the kit has no locale data.

use crate::date_input::{self as d, GRID_CELLS};

/// The view a grid draws: a month of days (0), a year of months (1) or a decade of years (2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Day,
    Month,
    Year,
}

impl View {
    pub fn from_index(index: i32) -> View {
        match index {
            1 => View::Month,
            2 => View::Year,
            _ => View::Day,
        }
    }
}

/// What one cell is drawn with. The app's generated `CalendarGridDay` is built from it in `wire_ui!`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellFlags {
    pub key: i32,
    pub in_month: bool,
    pub today: bool,
    pub selected: bool,
    pub disabled: bool,
    pub unavailable: bool,
}

/// The limits and marks of a calendar, as keys (0 for none).
pub struct Limits<'a> {
    pub today: i32,
    pub min: i32,
    pub max: i32,
    pub disabled: &'a [i32],
    pub unavailable: &'a [i32],
}

/// A span of days (one day, a month or a year) is blocked when it lies wholly outside `min`..`max`, or its first day is
/// in the disabled list.
fn span_blocked(first: i32, last: i32, limits: &Limits) -> bool {
    (limits.min > 0 && last < limits.min)
        || (limits.max > 0 && first > limits.max)
        || limits.disabled.contains(&first)
}

fn span_unavailable(first: i32, limits: &Limits) -> bool {
    limits.unavailable.contains(&first)
}

fn days_of(key: i32) -> i64 {
    let (year, month, day) = d::ymd_of_key(key);
    d::days_from_civil(year, month, day)
}

/// The key of the first day of the week that holds `key`, for a week that starts on `week_start` (0 Sunday to 6).
fn week_start_key(key: i32, week_start: i32) -> i32 {
    let offset = (d::weekday(key) - week_start).rem_euclid(7);
    d::shift_days(key, -offset)
}

/// The key of the first day of week 1 of `year`: the week that holds January 4.
fn first_week_start(year: i64, week_start: i32) -> i32 {
    week_start_key(d::key_of_ymd(year, 1, 4), week_start)
}

/// The number of week rows the month of `view` needs (4 to 6).
pub fn rows_in_month(view: i32, week_start: i32) -> i32 {
    let first = d::first_of_month(view);
    if first <= 0 {
        return 6;
    }
    let (year, month, _) = d::ymd_of_key(first);
    let offset = (d::weekday(first) - week_start).rem_euclid(7);
    let length = d::days_in_month(year, month) as i32;
    (offset + length + 6) / 7
}

/// The ISO-8601 style week number of `key`, with weeks starting on `week_start`: week 1 holds January 4. 0 for no date.
pub fn week_number(key: i32, week_start: i32) -> i32 {
    if key <= 0 {
        return 0;
    }
    let (year, _, _) = d::ymd_of_key(key);
    let this_start = week_start_key(key, week_start);
    let mut first = first_week_start(year, week_start);
    if this_start < first {
        first = first_week_start(year - 1, week_start);
    } else if this_start >= first_week_start(year + 1, week_start) {
        first = first_week_start(year + 1, week_start);
    }
    ((days_of(this_start) - days_of(first)) / 7 + 1) as i32
}

/// The 42 cells of the month of `view` (day view), or the 12 months of its year (month view), or the 12 years of its decade
/// (year view). `selected` lists the keys picked; `from` and `to` are the two ends of a range (0 for none), and the days
/// between them, both included, count as selected.
pub fn cells(
    view: View,
    shown: i32,
    week_start: i32,
    selected: &[i32],
    from: i32,
    to: i32,
    limits: &Limits,
) -> Vec<CellFlags> {
    let (low, high) = match (from > 0, to > 0) {
        (true, true) => (from.min(to), from.max(to)),
        (true, false) => (from, from),
        (false, true) => (to, to),
        (false, false) => (0, 0),
    };
    let in_range = |k: i32| low > 0 && k >= low && k <= high;
    let mut out = Vec::new();
    match view {
        View::Day => {
            let month = d::first_of_month(shown);
            let (year, month_number, _) = d::ymd_of_key(month);
            for index in 0..GRID_CELLS {
                let key = d::cell_key(month, week_start, index);
                let (key_year, key_month, _) = d::ymd_of_key(key);
                out.push(CellFlags {
                    key,
                    in_month: key_year == year && key_month == month_number,
                    today: key == limits.today,
                    selected: selected.contains(&key) || in_range(key),
                    disabled: span_blocked(key, key, limits),
                    unavailable: span_unavailable(key, limits),
                });
            }
        }
        View::Month => {
            let year = d::year_of(shown) as i64;
            let (today_year, today_month, _) = d::ymd_of_key(limits.today);
            for month in 1..=12i64 {
                let first = d::key_of_ymd(year, month, 1);
                let last = d::key_of_ymd(year, month, d::days_in_month(year, month));
                out.push(CellFlags {
                    key: first,
                    in_month: true,
                    today: limits.today > 0 && today_year == year && today_month == month,
                    selected: selected.iter().any(|&k| k > 0 && k / 100 == first / 100),
                    disabled: span_blocked(first, last, limits),
                    unavailable: span_unavailable(first, limits),
                });
            }
        }
        View::Year => {
            let start = d::year_of(shown).div_euclid(10) * 10;
            for year in start..start + 12 {
                let first = d::key_of_ymd(year as i64, 1, 1);
                let last = d::key_of_ymd(year as i64, 12, 31);
                let (today_year, _, _) = if limits.today > 0 {
                    d::ymd_of_key(limits.today)
                } else {
                    (0, 0, 0)
                };
                out.push(CellFlags {
                    key: first,
                    in_month: true,
                    today: today_year == year as i64,
                    selected: selected.iter().any(|&k| k > 0 && k / 10000 == year),
                    disabled: span_blocked(first, last, limits),
                    unavailable: span_unavailable(first, limits),
                });
            }
        }
    }
    out
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The heading of a view: "December 2026" for the day view, "2026" for the month view, "2020 - 2031" for the year view.
pub fn heading(view: i32, shown: i32) -> String {
    let (year, month, _) = d::ymd_of_key(if shown > 0 { shown } else { d::today_key() });
    match View::from_index(view) {
        View::Day => format!("{} {}", MONTHS[(month - 1) as usize], year),
        View::Month => year.to_string(),
        View::Year => {
            let start = year.div_euclid(10) * 10;
            format!("{} - {}", start, start + 11)
        }
    }
}

/// The text of one cell: the day of the month, the short month name, or the year.
pub fn cell_label(view: i32, key: i32) -> String {
    if key <= 0 {
        return String::new();
    }
    let (year, month, day) = d::ymd_of_key(key);
    match View::from_index(view) {
        View::Day => day.to_string(),
        View::Month => MONTHS[(month - 1) as usize][..3].to_string(),
        View::Year => year.to_string(),
    }
}

/// The key of cell `index` of the grid of `view` shown from `shown`: a day of the grid (the index runs over the months
/// shown, 42 cells each), a month of the year, or a year of the decade.
pub fn key_at(view: i32, shown: i32, week_start: i32, index: i32) -> i32 {
    let (year, _, _) = d::ymd_of_key(if shown > 0 { shown } else { d::today_key() });
    match View::from_index(view) {
        View::Day => {
            let month = d::step_month(shown, index.div_euclid(GRID_CELLS));
            d::cell_key(month, week_start, index.rem_euclid(GRID_CELLS))
        }
        View::Month => d::key_of_ymd(year, index.rem_euclid(12) as i64 + 1, 1),
        View::Year => d::key_of_ymd(year.div_euclid(10) * 10 + index.rem_euclid(12) as i64, 1, 1),
    }
}

/// A weekday label, by its index 0 (Sunday) to 6 (Saturday) and its format: 0 narrow, 1 short, 2 long.
pub fn weekday_label(index: i32, format: i32) -> String {
    const LONG: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let name = LONG[index.rem_euclid(7) as usize];
    match format {
        2 => name.to_string(),
        1 => name[..3].to_string(),
        _ => name[..1].to_string(),
    }
}

/// Whether the range `start`..`end` (keys, in either order) may be picked: it must not be longer than `max_days` (0 for no
/// limit), and when `allow_non_contiguous` is off it must not cross an unavailable day. A missing end is always allowed.
pub fn range_allowed(
    start: i32,
    end: i32,
    max_days: i32,
    allow_non_contiguous: bool,
    unavailable: &[i32],
) -> bool {
    if start <= 0 || end <= 0 {
        return true;
    }
    let (low, high) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    if max_days > 0 && days_of(high) - days_of(low) + 1 > max_days as i64 {
        return false;
    }
    if !allow_non_contiguous {
        let mut key = low;
        while key <= high {
            if unavailable.contains(&key) {
                return false;
            }
            key = d::shift_days(key, 1);
        }
    }
    true
}

/// The keys of a list of ISO dates. Text that is not a date is left out.
pub fn keys(dates: &[String]) -> Vec<i32> {
    dates
        .iter()
        .map(|text| d::parse_date_key(text))
        .filter(|&k| k > 0)
        .collect()
}

/// The list with `date` added when it is missing, and taken out when it is there (the multiple selection).
pub fn toggle(dates: &[String], date: &str) -> Vec<String> {
    if dates.iter().any(|v| v == date) {
        dates
            .iter()
            .filter(|v| v.as_str() != date)
            .cloned()
            .collect()
    } else {
        let mut out = dates.to_vec();
        out.push(date.to_string());
        out
    }
}

/// The text of a Slint `[string]` model.
pub fn texts(model: &::slint::ModelRc<::slint::SharedString>) -> Vec<String> {
    use ::slint::Model;
    model.iter().map(|text| text.to_string()).collect()
}

/// The values of a Slint `[int]` model.
pub fn ints(model: &::slint::ModelRc<i32>) -> Vec<i32> {
    use ::slint::Model;
    model.iter().collect()
}

/// The cell index of `key` in the day grid of `shown`, or -1 when it is not on that grid.
pub fn index_of(shown: i32, week_start: i32, key: i32) -> i32 {
    d::index_of(d::first_of_month(shown), week_start, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Limits<'static> {
        Limits {
            today: 0,
            min: 0,
            max: 0,
            disabled: &[],
            unavailable: &[],
        }
    }

    #[test]
    fn week_numbers_follow_iso_rules() {
        // 2026-01-01 is a Thursday. With Monday weeks, week 1 starts on Monday 2025-12-29.
        assert_eq!(week_number(20260101, 1), 1);
        assert_eq!(week_number(20251229, 1), 1);
        assert_eq!(week_number(20261221, 1), 52);
    }

    #[test]
    fn ranges_respect_the_maximum_and_unavailable_days() {
        assert!(range_allowed(20261201, 20261205, 0, true, &[]));
        assert!(!range_allowed(20261201, 20261205, 3, true, &[]));
        assert!(!range_allowed(20261201, 20261205, 0, false, &[20261203]));
        assert!(range_allowed(20261201, 20261205, 0, true, &[20261203]));
    }

    #[test]
    fn toggle_adds_and_removes() {
        let once = toggle(&[], "2026-12-01");
        assert_eq!(once, vec!["2026-12-01".to_string()]);
        assert!(toggle(&once, "2026-12-01").is_empty());
    }

    #[test]
    fn day_view_marks_month_and_today() {
        let limits = Limits {
            today: 20261221,
            ..none()
        };
        let grid = cells(View::Day, 20261201, 0, &[20261221], 0, 0, &limits);
        assert_eq!(grid.len(), 42);
        assert_eq!(grid.iter().filter(|c| c.in_month).count(), 31);
        assert_eq!(grid.iter().filter(|c| c.today).count(), 1);
        assert_eq!(grid.iter().filter(|c| c.selected).count(), 1);
    }

    #[test]
    fn headings_and_labels() {
        assert_eq!(heading(0, 20261201), "December 2026");
        assert_eq!(heading(1, 20261201), "2026");
        assert_eq!(heading(2, 20261201), "2020 - 2031");
        assert_eq!(weekday_label(1, 0), "M");
        assert_eq!(weekday_label(1, 1), "Mon");
        assert_eq!(weekday_label(1, 2), "Monday");
    }
}
