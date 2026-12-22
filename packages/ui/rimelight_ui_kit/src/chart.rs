//! Plain-Rust rules of the Chart. The Slint Chart draws what it is given; this module decides the top of a value range when
//! none is set, the start and span of a donut slice, and how a data point's hex colour reads. The `ChartModel` global of
//! `rimelight_ui/ui/components/chart.slint` is wired to these by [`crate::wire_ui!`], which every app and the gallery expand.

/// The top of a value range when the caller leaves `y-max` at 0: the largest value. An empty list, or one with no value
/// above 0, gives 1 (the web scales an empty chart to 1).
pub fn value_max(values: &[f32]) -> f32 {
    let max = values.iter().copied().fold(f32::MIN, f32::max);
    if max.is_finite() && max > 0.0 {
        max
    } else {
        1.0
    }
}

/// The start and span of slice `index` of a donut, as fractions of the whole circle (0 to 1, clockwise from the top). The
/// whole is the sum of the non-negative values; a sum of 0 divides by 1, as the web does. An index past the end gives a
/// span of 0.
pub fn donut_arc(values: &[f32], index: usize) -> (f32, f32) {
    let total: f32 = values.iter().map(|v| v.max(0.0)).sum();
    let total = if total > 0.0 { total } else { 1.0 };
    let before: f32 = values.iter().take(index).map(|v| v.max(0.0)).sum();
    let span = values.get(index).copied().unwrap_or(0.0).max(0.0) / total;
    (before / total, span)
}

/// The RGBA bytes of a hex colour: `#rgb`, `#rrggbb` or `#rrggbbaa`. Anything else, including an empty string, gives `None`
/// so the caller takes its fallback colour.
pub fn parse_hex(s: &str) -> Option<[u8; 4]> {
    let hex = s.trim().strip_prefix('#')?;
    let digits = hex
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<Vec<u8>>>()?;
    let pair = |i: usize| digits[i] * 16 + digits[i + 1];
    match digits.len() {
        3 => Some([digits[0] * 17, digits[1] * 17, digits[2] * 17, 255]),
        6 => Some([pair(0), pair(2), pair(4), 255]),
        8 => Some([pair(0), pair(2), pair(4), pair(6)]),
        _ => None,
    }
}
