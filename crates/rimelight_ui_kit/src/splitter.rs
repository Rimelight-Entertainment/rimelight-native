//! Plain-Rust rules of the Splitter. The Slint Splitter places its panels and grips from the numbers this module returns:
//! the sizes of the panels in px (`normalize`), the offsets and percentages of them, the result of a drag or a key press
//! on the grip between two panels (`pair_sizes`), and the collapse and expand of a panel (`toggle_sizes`). It is a port of
//! the web RLSplitter maths (`normalizeSizesToTotal`, `applyPairDelta`, `toggleCollapse`, the keyboard extents), so both
//! platforms give the same sizes for the same panels.
//!
//! Sizes are strings on the markup side: `"240px"`, `"50%"`, or an empty string for "no size" (an equal share of what is
//! left). A panel's `max` of `"0"`, or empty, means no maximum. The `SplitterModel` global of
//! `rimelight_ui/ui/components/splitter.slint` is wired to these by [`crate::wire_ui!`], which every app and the gallery
//! expand. Indices are `i32` because the markup passes `int`; an index outside the panels does nothing.

/// The rules of one panel, as the markup gives them. Lengths are the strings of the spec (`lengthOrPercent`).
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub min: String,
    pub max: String,
    pub resizable: bool,
    pub collapsible: bool,
    pub collapsible_min: String,
    pub collapsed: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            min: String::new(),
            max: String::new(),
            resizable: true,
            collapsible: false,
            collapsible_min: String::new(),
            collapsed: false,
        }
    }
}

/// Pads `given` with default panels up to `count`, or cuts it down to `count`. The markup passes one rule per panel.
pub fn pad(mut given: Vec<Panel>, count: usize) -> Vec<Panel> {
    given.resize_with(count, Panel::default);
    given
}

/// A length string resolved against the container's length: `"240px"`, `"240"` (px), or `"50%"`. `None` for an empty or
/// unreadable string, so the caller can apply its default.
pub fn parse_len(text: &str, total: f32) -> Option<f32> {
    let trimmed = text.trim();
    if let Some(percent) = trimmed.strip_suffix('%') {
        return percent
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v / 100.0 * total);
    }
    let px = trimmed.strip_suffix("px").unwrap_or(trimmed).trim();
    px.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// The limits of one panel in px. `min` and `max` are the limits the panel keeps; a collapsed panel has both equal to
/// `collapsible_min`. `raw_min` and `raw_max` are the limits of the expanded panel. `collapsible_min` is 0 for a panel
/// that cannot collapse.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bound {
    min: f32,
    max: f32,
    raw_min: f32,
    raw_max: f32,
    collapsible: bool,
    collapsible_min: f32,
    resizable: bool,
}

fn bound(panel: &Panel, total: f32) -> Bound {
    let collapsible = panel.collapsible;
    let collapsible_min = if collapsible {
        parse_len(&panel.collapsible_min, total)
            .unwrap_or(0.0)
            .min(total)
            .max(0.0)
    } else {
        0.0
    };
    let raw_min = parse_len(&panel.min, total)
        .unwrap_or(0.0)
        .min(total)
        .max(0.0);
    // 0 (or no value) is "no maximum" on the spec, so the panel may take the whole container.
    let max_px = match parse_len(&panel.max, total) {
        Some(v) if v > 0.0 => v,
        _ => total,
    };
    let raw_max = raw_min.max(max_px.min(total));
    let collapsed = collapsible && panel.collapsed;
    let (min, max) = if collapsed {
        (collapsible_min, collapsible_min)
    } else {
        (raw_min, raw_max)
    };
    Bound {
        min,
        max,
        raw_min,
        raw_max,
        collapsible,
        collapsible_min,
        resizable: panel.resizable,
    }
}

/// The px size of every panel. A panel with a size in `value` keeps it (clamped to its limits); a panel without one
/// shares what is left equally. The sizes are then moved, up to five passes, until they add up to `total`.
pub fn sizes(value: &[String], rules: &[Panel], total: f32) -> Vec<f32> {
    let count = rules.len();
    if count == 0 {
        return Vec::new();
    }
    let bounds: Vec<Bound> = rules.iter().map(|p| bound(p, total)).collect();
    let parsed: Vec<Option<f32>> = (0..count)
        .map(|i| {
            if bounds[i].collapsible && rules[i].collapsed {
                return Some(bounds[i].collapsible_min);
            }
            value.get(i).and_then(|v| parse_len(v, total))
        })
        .collect();

    let known_sum: f32 = parsed.iter().flatten().sum();
    let unknown = parsed.iter().filter(|p| p.is_none()).count();
    let default_each = if unknown > 0 {
        ((total - known_sum) / unknown as f32).max(0.0)
    } else {
        total / count as f32
    };

    let mut out: Vec<f32> = (0..count)
        .map(|i| {
            let initial = parsed[i].unwrap_or(default_each);
            initial.max(bounds[i].min).min(bounds[i].max)
        })
        .collect();

    for pass in 0..5 {
        let diff = total - out.iter().sum::<f32>();
        if diff.abs() <= 0.05 {
            break;
        }
        let mut adjustable: Vec<usize> = Vec::new();
        for i in 0..count {
            let b = bounds[i];
            if !b.resizable && pass < 3 {
                continue;
            }
            if (diff > 0.0 && out[i] < b.max - 0.05) || (diff < 0.0 && out[i] > b.min + 0.05) {
                adjustable.push(i);
            }
        }
        if adjustable.is_empty() {
            if pass < 3 {
                continue;
            }
            break;
        }
        let share = diff / adjustable.len() as f32;
        for i in adjustable {
            out[i] = (out[i] + share).max(bounds[i].min).min(bounds[i].max);
        }
    }

    let final_sum: f32 = out.iter().sum();
    if final_sum > 0.0 && (final_sum - total).abs() > 0.5 {
        let scale = total / final_sum;
        for s in out.iter_mut() {
            *s *= scale;
        }
    }
    out
}

/// The start of each panel in px: `offsets[i]` is the sum of the sizes before panel `i`.
pub fn offsets(sizes: &[f32]) -> Vec<f32> {
    let mut at = 0.0;
    sizes
        .iter()
        .map(|s| {
            let start = at;
            at += s;
            start
        })
        .collect()
}

/// Each panel's share of the container, in percent.
pub fn percentages(sizes: &[f32], total: f32) -> Vec<f32> {
    let count = sizes.len().max(1) as f32;
    sizes
        .iter()
        .map(|s| {
            if total > 0.0 {
                s / total * 100.0
            } else {
                100.0 / count
            }
        })
        .collect()
}

/// The sizes as percent strings (`"37.5000%"`). The markup stores these as `value` after a drag, so the panels keep their
/// shares when the container is resized, as the web does without a controlled `value`.
pub fn percent_values(sizes: &[f32], total: f32) -> Vec<String> {
    percentages(sizes, total)
        .into_iter()
        .map(|p| format!("{p:.4}%"))
        .collect()
}

/// The sizes rounded to whole px, the value of the `update-value` event.
pub fn rounded(sizes: &[f32]) -> Vec<f32> {
    sizes.iter().map(|s| s.round()).collect()
}

/// The collapsed flag of each panel (only a collapsible panel can be collapsed).
pub fn collapsed(rules: &[Panel]) -> Vec<bool> {
    rules.iter().map(|p| p.collapsible && p.collapsed).collect()
}

/// The grip indices: one grip between each pair of neighbouring panels, so `count - 1` of them.
pub fn boundaries(count: i32) -> Vec<i32> {
    (0..(count - 1).max(0)).collect()
}

/// Whether the grip between panels `index` and `index + 1` can be used: both panels must be resizable.
pub fn enabled(rules: &[Panel], index: i32) -> bool {
    let Some(i) = valid(index, rules.len()) else {
        return false;
    };
    rules[i].resizable && rules.get(i + 1).is_some_and(|p| p.resizable)
}

/// The step of one arrow key press in px: the `keyboard-delta` string against the container (10% by default on the spec).
pub fn key_step(delta: &str, total: f32) -> f32 {
    parse_len(delta, total).unwrap_or(total * 0.1)
}

fn valid(index: i32, len: usize) -> Option<usize> {
    let i = usize::try_from(index).ok()?;
    (i < len).then_some(i)
}

/// The result of moving the grip between panels `i` and `i + 1` by a distance, as the web `applyPairDelta` computes it.
/// `collapsed_a` and `collapsed_b` are the new collapsed state of the two panels: the markup emits `collapse` or `expand`
/// when one differs from the panel's current state.
struct Pair {
    sizes: Vec<f32>,
    collapsed_a: bool,
    collapsed_b: bool,
}

fn pair(
    base: &[f32],
    rules: &[Panel],
    total: f32,
    index: i32,
    delta: f32,
    symmetric: bool,
) -> Option<Pair> {
    let i = valid(index, rules.len())?;
    let (pa, pb) = (&rules[i], rules.get(i + 1)?);
    if base.len() < i + 2 || !pa.resizable || !pb.resizable {
        return None;
    }
    let ba = bound(pa, total);
    let bb = bound(pb, total);
    let raw_min_a = ba.raw_min;
    let raw_max_a = ba.raw_max;
    let collapsible_min_a = if ba.collapsible {
        ba.collapsible_min
    } else {
        ba.raw_min
    };
    let raw_min_b = bb.raw_min;
    let raw_max_b = bb.raw_max;
    let collapsible_min_b = if bb.collapsible {
        bb.collapsible_min
    } else {
        bb.raw_min
    };

    let start_a = base[i];
    let start_b = base[i + 1];
    let pair_total = start_a + start_b;
    let mut next = base.to_vec();
    let current_a = pa.collapsible && pa.collapsed;
    let current_b = pb.collapsible && pb.collapsed;

    // Symmetric (Alt): the panel before the grip gives up or takes the same amount as the pair. The collapse state does
    // not change in this mode.
    if symmetric && i > 0 && rules[i - 1].resizable {
        let pp = bound(&rules[i - 1], total);
        let start_prev = base[i - 1];
        let trio = start_prev + start_a + start_b;
        let desired_center = (start_a + delta * 2.0).max(raw_min_a).min(raw_max_a);
        let actual = (desired_center - start_a) / 2.0;
        let next_prev = (start_prev - actual).max(pp.raw_min).min(pp.raw_max);
        let next_b = (start_b - actual).max(raw_min_b).min(raw_max_b);
        next[i - 1] = next_prev;
        next[i] = trio - next_prev - next_b;
        next[i + 1] = next_b;
        return Some(Pair {
            sizes: next,
            collapsed_a: current_a,
            collapsed_b: current_b,
        });
    }

    let mut desired_a = start_a + delta;
    let mut desired_b = pair_total - desired_a;
    let mut collapse_a = current_a;
    let mut collapse_b = current_b;

    if pa.collapsible && desired_a < raw_min_a {
        let threshold = (raw_min_a + collapsible_min_a) / 2.0;
        if desired_a <= threshold {
            desired_a = collapsible_min_a;
            collapse_a = true;
        } else {
            desired_a = raw_min_a;
            collapse_a = false;
        }
        desired_b = pair_total - desired_a;
    } else if pa.collapsible && desired_a >= raw_min_a {
        collapse_a = false;
    }

    if pb.collapsible && desired_b < raw_min_b {
        let threshold = (raw_min_b + collapsible_min_b) / 2.0;
        if desired_b <= threshold {
            desired_b = collapsible_min_b;
            collapse_b = true;
        } else {
            desired_b = raw_min_b;
            collapse_b = false;
        }
        desired_a = pair_total - desired_b;
    } else if pb.collapsible && desired_b >= raw_min_b {
        collapse_b = false;
    }

    let (eff_min_a, eff_max_a) = if collapse_a {
        (collapsible_min_a, collapsible_min_a)
    } else {
        (raw_min_a, raw_max_a)
    };
    let (eff_min_b, eff_max_b) = if collapse_b {
        (collapsible_min_b, collapsible_min_b)
    } else {
        (raw_min_b, raw_max_b)
    };
    let min_allowed_a = eff_min_a.max(pair_total - eff_max_b);
    let max_allowed_a = eff_max_a.min(pair_total - eff_min_b);
    let clamped_a = desired_a.max(min_allowed_a).min(max_allowed_a);
    next[i] = clamped_a;
    next[i + 1] = pair_total - clamped_a;

    Some(Pair {
        sizes: next,
        collapsed_a: collapse_a,
        collapsed_b: collapse_b,
    })
}

/// The sizes after the grip between `index` and `index + 1` moved by `delta` px from `base`. `symmetric` is the Alt
/// drag, which moves the panel before the grip as well. A grip that cannot move returns `base`.
pub fn pair_sizes(
    base: &[f32],
    rules: &[Panel],
    total: f32,
    index: i32,
    delta: f32,
    symmetric: bool,
) -> Vec<f32> {
    pair(base, rules, total, index, delta, symmetric)
        .map(|p| p.sizes)
        .unwrap_or_else(|| base.to_vec())
}

/// The collapsed state of the two panels after that move, as `[first, second]`.
pub fn pair_collapsed(
    base: &[f32],
    rules: &[Panel],
    total: f32,
    index: i32,
    delta: f32,
) -> Vec<bool> {
    match pair(base, rules, total, index, delta, false) {
        Some(p) => vec![p.collapsed_a, p.collapsed_b],
        None => {
            let i = valid(index, rules.len());
            let current = |k: Option<usize>| {
                k.map(|k| rules[k].collapsible && rules[k].collapsed)
                    .unwrap_or(false)
            };
            vec![current(i), current(i.map(|k| k + 1))]
        }
    }
}

/// The size of the first panel of the pair at the far end of a key press: its smallest (`to_min`) or largest size, as
/// Home and End and Shift + arrow move it.
pub fn pair_extent(base: &[f32], rules: &[Panel], total: f32, index: i32, to_min: bool) -> f32 {
    let Some(i) = valid(index, rules.len()) else {
        return 0.0;
    };
    let Some(pb) = rules.get(i + 1) else {
        return 0.0;
    };
    if base.len() < i + 2 {
        return 0.0;
    }
    let ba = bound(&rules[i], total);
    let bb = bound(pb, total);
    let pair_total = base[i] + base[i + 1];
    let min_a = if ba.collapsible {
        ba.collapsible_min
    } else {
        ba.raw_min
    };
    let min_b = if bb.collapsible {
        bb.collapsible_min
    } else {
        bb.raw_min
    };
    if to_min {
        min_a.max(pair_total - bb.raw_max)
    } else {
        ba.raw_max.min(pair_total - min_b)
    }
}

/// The panel a grip's collapse action works on: the panel before the grip if it can collapse, else the one after it.
/// `-1` when neither can.
pub fn toggle_target(rules: &[Panel], index: i32) -> i32 {
    let Some(i) = valid(index, rules.len()) else {
        return -1;
    };
    if rules[i].collapsible {
        i as i32
    } else if rules.get(i + 1).is_some_and(|p| p.collapsible) {
        (i + 1) as i32
    } else {
        -1
    }
}

/// The share of the container a collapsing panel had, for its expand to restore. `-1` when it was already at its
/// collapsed size (then nothing is remembered).
pub fn toggle_ratio(base: &[f32], rules: &[Panel], total: f32, target: i32) -> f32 {
    let Some(t) = valid(target, rules.len()) else {
        return -1.0;
    };
    let Some(&size) = base.get(t) else {
        return -1.0;
    };
    let collapsible_min = bound(&rules[t], total).collapsible_min;
    if total > 0.0 && size > collapsible_min {
        size / total
    } else {
        -1.0
    }
}

/// The sizes after the collapse action of the grip `index`. A collapsed panel goes to its collapsed size and its
/// neighbour takes the room. An expanded one goes back to `saved` (a share of the container, `-1` for none) or to a
/// quarter of the container, within its limits.
pub fn toggle_sizes(base: &[f32], rules: &[Panel], total: f32, index: i32, saved: f32) -> Vec<f32> {
    let target = toggle_target(rules, index);
    let Some(t) = valid(target, rules.len()) else {
        return base.to_vec();
    };
    // The neighbour is the other panel of the grip: the one after the grip when the target is the panel before it.
    let neighbor: i32 = if target == index { index + 1 } else { index };
    let Some(n) = valid(neighbor, rules.len()) else {
        return base.to_vec();
    };
    if base.len() <= t.max(n) {
        return base.to_vec();
    }
    let bt = bound(&rules[t], total);
    let bn = bound(&rules[n], total);
    let pair_total = base[t] + base[n];
    let currently_collapsed = rules[t].collapsible && rules[t].collapsed;

    let mut next = base.to_vec();
    let next_target = if !currently_collapsed {
        bt.collapsible_min
    } else {
        let desired = if saved >= 0.0 {
            saved * total
        } else {
            bt.raw_min.max(total * 0.25)
        };
        let max_available = bt.raw_max.min(pair_total - bn.min);
        desired.min(max_available).max(bt.raw_min)
    };
    let next_neighbor = if !currently_collapsed {
        (pair_total - next_target).max(bn.min).min(bn.max)
    } else {
        (pair_total - next_target).max(bn.min)
    };
    next[t] = pair_total - next_neighbor;
    next[n] = next_neighbor;
    next
}

/// `saved` with `ratio` stored at `index`, extended with `-1` (none) as needed. A negative `ratio` keeps what was there.
pub fn remember(saved: &[f32], index: i32, ratio: f32) -> Vec<f32> {
    let mut out = saved.to_vec();
    let Some(i) = usize::try_from(index).ok() else {
        return out;
    };
    if ratio < 0.0 {
        return out;
    }
    if out.len() <= i {
        out.resize(i + 1, -1.0);
    }
    out[i] = ratio;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(min: &str, max: &str) -> Panel {
        Panel {
            min: min.into(),
            max: max.into(),
            ..Panel::default()
        }
    }

    #[test]
    fn even_split_when_no_values() {
        let rules = pad(Vec::new(), 2);
        assert_eq!(sizes(&[], &rules, 400.0), vec![200.0, 200.0]);
    }

    #[test]
    fn px_value_kept_and_rest_shared() {
        let rules = pad(vec![panel("", "")], 3);
        let got = sizes(&["100px".into()], &rules, 400.0);
        assert_eq!(got.len(), 3);
        assert!((got.iter().sum::<f32>() - 400.0).abs() < 0.01);
        assert!((got[0] - 100.0).abs() < 0.01);
    }

    #[test]
    fn drag_stops_at_minimum() {
        let rules = pad(vec![panel("100px", ""), panel("100px", "")], 2);
        let base = sizes(&["200px".into(), "200px".into()], &rules, 400.0);
        let next = pair_sizes(&base, &rules, 400.0, 0, -500.0, false);
        assert!((next[0] - 100.0).abs() < 0.01);
        assert!((next[1] - 300.0).abs() < 0.01);
    }

    #[test]
    fn drag_stops_at_maximum() {
        let rules = pad(vec![panel("", "250px"), panel("", "")], 2);
        let base = sizes(&[], &rules, 400.0);
        let next = pair_sizes(&base, &rules, 400.0, 0, 500.0, false);
        assert!((next[0] - 250.0).abs() < 0.01);
    }

    #[test]
    fn collapse_then_expand_restores_saved_share() {
        let mut first = panel("100px", "");
        first.collapsible = true;
        first.collapsible_min = "40px".into();
        let rules = pad(vec![first, panel("", "")], 2);
        let base = sizes(&[], &rules, 400.0);
        assert_eq!(toggle_target(&rules, 0), 0);
        let saved = toggle_ratio(&base, &rules, 400.0, 0);
        assert!((saved - 0.5).abs() < 0.001);
        let collapsed_sizes = toggle_sizes(&base, &rules, 400.0, 0, -1.0);
        assert!((collapsed_sizes[0] - 40.0).abs() < 0.01);
        let mut collapsed_rules = rules.clone();
        collapsed_rules[0].collapsed = true;
        let back = toggle_sizes(&collapsed_sizes, &collapsed_rules, 400.0, 0, saved);
        assert!((back[0] - 200.0).abs() < 0.01);
    }

    #[test]
    fn boundaries_are_one_fewer_than_panels() {
        assert_eq!(boundaries(3), vec![0, 1]);
        assert_eq!(boundaries(1), Vec::<i32>::new());
    }

    #[test]
    fn parse_len_reads_px_and_percent() {
        assert_eq!(parse_len("240px", 1000.0), Some(240.0));
        assert_eq!(parse_len("50%", 400.0), Some(200.0));
        assert_eq!(parse_len("", 400.0), None);
    }
}
