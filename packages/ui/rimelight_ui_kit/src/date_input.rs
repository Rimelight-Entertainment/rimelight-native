//! Plain-Rust rules of the InputDate and InputTime fields and of the calendar grid they open: ISO dates and times read
//! and written as integer keys, the civil-day arithmetic, and the 42 cells of a month grid.
//!
//! A date key is `yyyymmdd` (0 when there is no date). A time key is `hhmm` (-1 when there is no time). Slint compares
//! keys with its integer operators, so the markup never splits a string; `year_of`, `month_of` and `day_of` read the parts
//! of a key. The language is English: the weekday and month names are passed in by the markup.
//!
//! The local date is the UTC date here: the kit has no time zone database. An app that needs the local day sets it
//! through the `today-key` callback of `InputDateModel` (see `ui_wire.rs`).

/// What one cell of the month grid is drawn with. The app's generated `CalendarGridDay` is built from it in `wire_ui!`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarCell {
    pub day: i32,
    pub in_month: bool,
    pub today: bool,
    pub selected: bool,
    pub in_range: bool,
}

/// Number of cells in a month grid: six weeks of seven days.
pub const GRID_CELLS: i32 = 42;

pub fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days from 1970-01-01 to a civil date (proleptic Gregorian). Howard Hinnant's `days_from_civil`.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day count from 1970-01-01. The inverse of [`days_from_civil`].
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

/// The key of a civil date (`yyyymmdd`).
pub fn key_of_ymd(year: i64, month: i64, day: i64) -> i32 {
    (year * 10_000 + month * 100 + day) as i32
}

/// The parts of a date key: year, month and day. A key of 0 gives 0, 0, 0.
pub fn ymd_of_key(key: i32) -> (i64, i64, i64) {
    if key <= 0 {
        return (0, 0, 0);
    }
    let key = key as i64;
    (key / 10_000, (key / 100) % 100, key % 100)
}

/// Reads `YYYY-MM-DD`. Anything else, and a date that does not exist (2026-02-30), is 0.
pub fn parse_date_key(text: &str) -> i32 {
    let text = text.trim();
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return 0;
    }
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && digits(5..7) && digits(8..10)) {
        return 0;
    }
    let year: i64 = text[0..4].parse().unwrap_or(0);
    let month: i64 = text[5..7].parse().unwrap_or(0);
    let day: i64 = text[8..10].parse().unwrap_or(0);
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return 0;
    }
    key_of_ymd(year, month, day)
}

/// The text of a date key (`YYYY-MM-DD`), or an empty text for 0.
pub fn date_text(key: i32) -> String {
    if key <= 0 {
        return String::new();
    }
    let (year, month, day) = ymd_of_key(key);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Today's date key in UTC.
pub fn today_key() -> i32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    key_of_ymd(year, month, day)
}

pub fn year_of(key: i32) -> i32 {
    ymd_of_key(key).0 as i32
}

pub fn month_of(key: i32) -> i32 {
    ymd_of_key(key).1 as i32
}

pub fn day_of(key: i32) -> i32 {
    ymd_of_key(key).2 as i32
}

/// The key of the first day of the month of `key`. 0 stays 0.
pub fn first_of_month(key: i32) -> i32 {
    if key <= 0 {
        return 0;
    }
    let (year, month, _) = ymd_of_key(key);
    key_of_ymd(year, month, 1)
}

/// The key `delta` months from the month of `key`, on its first day.
pub fn step_month(key: i32, delta: i32) -> i32 {
    let (year, month, _) = ymd_of_key(if key <= 0 { today_key() } else { key });
    let index = year * 12 + (month - 1) + delta as i64;
    let year = index.div_euclid(12);
    let month = index.rem_euclid(12) + 1;
    key_of_ymd(year, month, 1)
}

/// The key `days` days after `key` (before it when negative). 0 stays 0.
pub fn shift_days(key: i32, days: i32) -> i32 {
    if key <= 0 {
        return 0;
    }
    let (year, month, day) = ymd_of_key(key);
    let (y, m, d) = civil_from_days(days_from_civil(year, month, day) + days as i64);
    key_of_ymd(y, m, d)
}

/// The weekday of a date key, 0 for Sunday through 6 for Saturday. 0 for an empty key.
pub fn weekday(key: i32) -> i32 {
    if key <= 0 {
        return 0;
    }
    let (year, month, day) = ymd_of_key(key);
    // 1970-01-01 was a Thursday (4).
    ((days_from_civil(year, month, day) + 4).rem_euclid(7)) as i32
}

/// The key of the first cell of the grid for the month of `view`: the first of the month moved back to `week_start`.
fn grid_start(view: i32, week_start: i32) -> i32 {
    let first = first_of_month(view);
    let offset = (weekday(first) - week_start).rem_euclid(7);
    shift_days(first, -offset)
}

/// The date key of cell `index` (0 to 41) of the month grid of `view`, which starts on `week_start` (0 Sunday to 6).
pub fn cell_key(view: i32, week_start: i32, index: i32) -> i32 {
    shift_days(grid_start(view, week_start), index)
}

/// The cell index of `key` in the month grid of `view`, or -1 when `key` is not on that grid.
pub fn index_of(view: i32, week_start: i32, key: i32) -> i32 {
    if key <= 0 {
        return -1;
    }
    let start = days_from_civil_key(grid_start(view, week_start));
    let diff = days_from_civil_key(key) - start;
    if (0..GRID_CELLS as i64).contains(&diff) {
        diff as i32
    } else {
        -1
    }
}

fn days_from_civil_key(key: i32) -> i64 {
    let (year, month, day) = ymd_of_key(key);
    days_from_civil(year, month, day)
}

/// The 42 cells of the month grid of `view`. `selected` and `today` are date keys (0 for none). `from` and `to` are the
/// two ends of a range (0 for none): the cells between them, both included, are in range.
pub fn cells(
    view: i32,
    week_start: i32,
    selected: i32,
    today: i32,
    from: i32,
    to: i32,
) -> Vec<CalendarCell> {
    let view_month = month_of(view);
    let (low, high) = match (from > 0, to > 0) {
        (true, true) => (from.min(to), from.max(to)),
        (true, false) => (from, from),
        (false, true) => (to, to),
        (false, false) => (0, 0),
    };
    (0..GRID_CELLS)
        .map(|index| {
            let key = cell_key(view, week_start, index);
            CalendarCell {
                day: day_of(key),
                in_month: month_of(key) == view_month,
                today: key == today,
                selected: key == selected,
                in_range: low > 0 && key >= low && key <= high,
            }
        })
        .collect()
}

/// Reads `HH:MM` (24 hours, one or two hour digits) as an `hhmm` key. Anything else is -1.
pub fn parse_time_key(text: &str) -> i32 {
    let text = text.trim();
    let Some((hour, minute)) = text.split_once(':') else {
        return -1;
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(hour) || hour.len() > 2 || minute.len() != 2 || !all_digits(minute) {
        return -1;
    }
    let hour: i32 = hour.parse().unwrap_or(-1);
    let minute: i32 = minute.parse().unwrap_or(-1);
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return -1;
    }
    hour * 100 + minute
}

/// The text of a time key (`HH:MM`), or an empty text for a negative key.
pub fn time_text(key: i32) -> String {
    if key < 0 {
        return String::new();
    }
    format!("{:02}:{:02}", key / 100, key % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_days_round_trip() {
        for (y, m, d) in [(1970, 1, 1), (2000, 2, 29), (2026, 12, 21), (1969, 12, 31)] {
            assert_eq!(civil_from_days(days_from_civil(y, m, d)), (y, m, d));
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }

    #[test]
    fn dates_parse_strictly() {
        assert_eq!(parse_date_key("2026-12-21"), 20261221);
        assert_eq!(parse_date_key(" 2024-02-29 "), 20240229);
        assert_eq!(parse_date_key("2026-02-29"), 0);
        assert_eq!(parse_date_key("2026-13-01"), 0);
        assert_eq!(parse_date_key("2026/12/21"), 0);
        assert_eq!(parse_date_key(""), 0);
    }

    #[test]
    fn dates_format_with_padding() {
        assert_eq!(date_text(20260105), "2026-01-05");
        assert_eq!(date_text(0), "");
    }

    #[test]
    fn weekday_and_shift() {
        assert_eq!(weekday(20261221), 1); // a Monday
        assert_eq!(shift_days(20261231, 1), 20270101);
        assert_eq!(shift_days(20270101, -1), 20261231);
        assert_eq!(step_month(20261221, 2), 20270201);
        assert_eq!(step_month(20260115, -1), 20251201);
    }

    #[test]
    fn grid_starts_on_the_week_start_and_has_42_cells() {
        // December 2026 starts on a Tuesday; with a Sunday start the grid begins on Sunday 29 November.
        assert_eq!(cell_key(20261201, 0, 0), 20261129);
        assert_eq!(cell_key(20261201, 1, 0), 20261130);
        assert_eq!(index_of(20261201, 0, 20261201), 2);
        assert_eq!(index_of(20261201, 0, 20270101), 33);
        assert_eq!(index_of(20261201, 0, 20270115), -1);
        let grid = cells(20261201, 0, 20261221, 0, 0, 0);
        assert_eq!(grid.len(), 42);
        assert!(grid.iter().filter(|c| c.selected).count() == 1);
        assert!(grid.iter().filter(|c| c.in_month).count() == 31);
    }

    #[test]
    fn range_cells_fill_between_the_ends() {
        let grid = cells(20261201, 0, 0, 0, 20261205, 20261203);
        let in_range: Vec<i32> = grid.iter().filter(|c| c.in_range).map(|c| c.day).collect();
        assert_eq!(in_range, vec![3, 4, 5]);
    }

    #[test]
    fn times_parse_and_format() {
        assert_eq!(parse_time_key("09:30"), 930);
        assert_eq!(parse_time_key("9:05"), 905);
        assert_eq!(parse_time_key("24:00"), -1);
        assert_eq!(parse_time_key("12:60"), -1);
        assert_eq!(parse_time_key("1230"), -1);
        assert_eq!(time_text(930), "09:30");
        assert_eq!(time_text(-1), "");
    }
}
