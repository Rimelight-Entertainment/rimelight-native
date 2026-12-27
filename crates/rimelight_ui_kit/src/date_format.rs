//! Plain-Rust date formatting for the Date component. The web Date formats with `Intl.DateTimeFormat`; this module covers
//! the options a caller can set (weekday, year, month, day, hour, minute) for the `en-US` pattern, with no time zone data.
//! Other locales fall back to `en-US`. A date with a time keeps its written wall-clock time: nothing is converted.

const MONTHS_LONG: [&str; 12] = [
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
const WEEKDAYS_LONG: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The options of one format call, as the Slint side passes them. An empty string means the option is not set.
#[derive(Clone, Debug, Default)]
pub struct DateOptions {
    pub weekday: String,
    pub year: String,
    pub month: String,
    pub day: String,
    pub hour: String,
    pub minute: String,
}

/// A calendar date and optional time, read from an ISO 8601 string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// Parses `YYYY-MM-DD` with an optional `THH:MM` (or `THH:MM:SS`) and an optional zone suffix, which is ignored. `None` when
/// the text is not a valid date.
pub fn parse_iso(text: &str) -> Option<Parsed> {
    let text = text.trim();
    let (date_part, time_part) = match text.split_once(['T', ' ']) {
        Some((d, t)) => (d, Some(t)),
        None => (text, None),
    };
    let mut fields = date_part.split('-');
    let year: i32 = fields.next()?.parse().ok()?;
    let month: u32 = fields.next()?.parse().ok()?;
    let day: u32 = fields.next()?.parse().ok()?;
    if fields.next().is_some()
        || !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
    {
        return None;
    }
    let (hour, minute) = match time_part {
        None => (0, 0),
        Some(time) => {
            let clock = time.split(['Z', '+', '-', '.']).next().unwrap_or("");
            let mut parts = clock.split(':');
            let hour: u32 = parts.next()?.parse().ok()?;
            let minute: u32 = parts.next().unwrap_or("0").parse().ok()?;
            if hour > 23 || minute > 59 {
                return None;
            }
            (hour, minute)
        }
    };
    Some(Parsed {
        year,
        month,
        day,
        hour,
        minute,
    })
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The weekday index (0 = Sunday) of a date, from the proleptic Gregorian calendar (Sakamoto's method).
pub fn weekday_index(year: i32, month: u32, day: u32) -> usize {
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let w = (y + y / 4 - y / 100 + y / 400 + OFFSETS[(month - 1) as usize] + day as i32) % 7;
    w.rem_euclid(7) as usize
}

fn text_month(month: u32, style: &str) -> String {
    let name = MONTHS_LONG[(month - 1) as usize];
    match style {
        "long" => name.to_string(),
        "narrow" => name[..1].to_string(),
        _ => name[..3].to_string(),
    }
}

fn text_weekday(index: usize, style: &str) -> String {
    let name = WEEKDAYS_LONG[index];
    match style {
        "long" => name.to_string(),
        "narrow" => name[..1].to_string(),
        _ => name[..3].to_string(),
    }
}

fn two_digit(value: u32, style: &str) -> String {
    if style == "2-digit" {
        format!("{value:02}")
    } else {
        value.to_string()
    }
}

fn is_textual(style: &str) -> bool {
    matches!(style, "long" | "short" | "narrow")
}

/// Formats a parsed date with the options, in the `en-US` pattern. With no option set it reads like `Intl` with
/// `{ year: "numeric", month: "short", day: "numeric" }`.
pub fn format(date: Parsed, options: &DateOptions) -> String {
    let none = [
        &options.weekday,
        &options.year,
        &options.month,
        &options.day,
        &options.hour,
        &options.minute,
    ]
    .iter()
    .all(|s| s.is_empty());
    let (year_style, month_style, day_style) = if none {
        ("numeric", "short", "numeric")
    } else {
        (
            options.year.as_str(),
            options.month.as_str(),
            options.day.as_str(),
        )
    };
    let weekday = text_weekday(
        weekday_index(date.year, date.month, date.day),
        options.weekday.as_str(),
    );

    let year = (!year_style.is_empty()).then(|| two_digit(date.year.unsigned_abs(), year_style));
    let day = (!day_style.is_empty()).then(|| two_digit(date.day, day_style));
    let month_text = (!month_style.is_empty()).then(|| {
        if is_textual(month_style) {
            text_month(date.month, month_style)
        } else {
            two_digit(date.month, month_style)
        }
    });

    let date_text = match month_text {
        Some(month) if is_textual(month_style) => {
            // "Dec 21, 2026", "December 2026", "Dec 21", "Dec".
            let mut out = month;
            if let Some(d) = day {
                out = format!("{out} {d}");
            }
            if let Some(y) = year {
                out = if day_set(&out) {
                    format!("{out}, {y}")
                } else {
                    format!("{out} {y}")
                };
            }
            out
        }
        Some(month) => {
            // Numeric month: "12/21/2026", "12/21", "12/2026".
            let parts: Vec<String> = [Some(month), day, year].into_iter().flatten().collect();
            parts.join("/")
        }
        None => {
            let parts: Vec<String> = [day, year].into_iter().flatten().collect();
            parts.join(" ")
        }
    };

    let weekday_shown = !options.weekday.is_empty();
    let mut out = match (weekday_shown, date_text.is_empty()) {
        (true, false) => format!("{weekday}, {date_text}"),
        (true, true) => weekday,
        (false, _) => date_text,
    };

    if !options.hour.is_empty() || !options.minute.is_empty() {
        let (h12, suffix) = match date.hour {
            0 => (12, "AM"),
            1..=11 => (date.hour, "AM"),
            12 => (12, "PM"),
            _ => (date.hour - 12, "PM"),
        };
        let hour = if options.hour == "2-digit" {
            format!("{h12:02}")
        } else {
            h12.to_string()
        };
        let time = if options.minute.is_empty() {
            format!("{hour} {suffix}")
        } else {
            format!("{hour}:{:02} {suffix}", date.minute)
        };
        out = if out.is_empty() {
            time
        } else {
            format!("{out}, {time}")
        };
    }
    out
}

/// True when the text already has a day in it (the `Dec 21` shape), so a year follows with a comma.
fn day_set(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_digit())
}

/// Parses `text` and formats it. An empty string when the text is not a valid date (the web shows nothing for an invalid
/// date).
pub fn format_text(text: &str, options: &DateOptions) -> String {
    parse_iso(text)
        .map(|d| format(d, options))
        .unwrap_or_default()
}
