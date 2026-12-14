//! Legal display breaks and measured line layout. The caller keeps the complete source string.
use crate::core::{measure_text, DEFAULT_FONT_SIZE, MIN_FONT_SIZE};
use std::collections::BTreeSet;

fn cjk(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}' | '\u{ac00}'..='\u{d7a3}' | '\u{20000}'..='\u{3134f}')
}

fn follows_number(value: &str, at: usize) -> bool {
    let before = value[..at].trim_end();
    if !before.ends_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let unit = value[at..]
        .split(|c: char| !c.is_alphabetic() && c != '%' && c != '°')
        .next()
        .unwrap_or("");
    matches!(
        unit,
        "Ω" | "kΩ"
            | "MΩ"
            | "V"
            | "mV"
            | "A"
            | "mA"
            | "μA"
            | "nF"
            | "µF"
            | "μF"
            | "uF"
            | "pF"
            | "F"
            | "MHz"
            | "kHz"
            | "Hz"
            | "mm"
            | "cm"
            | "ms"
            | "%"
            | "°C"
    )
}

/// Offsets are UTF-8 byte boundaries internally. User break selections are Unicode character offsets.
fn boundaries(value: &str, manual: &[usize], part: bool) -> Vec<usize> {
    let mut points = BTreeSet::new();
    let mut prev = None;
    for (i, (byte, c)) in value.char_indices().enumerate() {
        if byte != 0
            && (manual.contains(&i)
                || (!part
                    && prev.is_some_and(|p: char| {
                        !c.is_whitespace()
                            && !"，。！？：；、）】》”.!?,;:%".contains(c)
                            && !"（【《“(".contains(p)
                            && (p.is_whitespace() && !follows_number(value, byte)
                                || cjk(p)
                                || cjk(c))
                    })))
        {
            points.insert(byte);
        }
        prev = Some(c);
    }
    points.insert(value.len());
    points.into_iter().collect()
}

pub(crate) struct TextPlan<'a> {
    pub lines: Vec<&'a str>,
    pub size: u32,
    pub gap: u32,
    pub height: u32,
}

/// Find complete lines at a specified size. Each line contains a contiguous range of the original.
pub(crate) fn wrap<'a>(
    value: &'a str,
    width: u32,
    size: u32,
    font: Option<&str>,
    manual: &[usize],
    part: bool,
) -> Result<Option<TextPlan<'a>>, String> {
    let mut lines = Vec::new();
    let mut height = 0;
    let gap = (size / 7).max(1);
    let mut char_base = 0;
    for raw in value.split('\n') {
        let leading = raw.chars().take_while(|c| c.is_whitespace()).count();
        let paragraph = raw.trim();
        let count = paragraph.chars().count();
        let local: Vec<_> = manual
            .iter()
            .filter_map(|&n| {
                n.checked_sub(char_base + leading)
                    .filter(|&n| n > 0 && n < count)
            })
            .collect();
        char_base += raw.chars().count() + 1;
        if paragraph.is_empty() {
            if !lines.is_empty() {
                height += gap;
            }
            height += size;
            lines.push(raw.strip_suffix('\r').unwrap_or(raw));
            continue;
        }
        let ends = boundaries(paragraph, &local, part);
        let measure = |s: &str| measure_text(s.trim(), size, font);
        let mut spans = vec![0];
        let mut idx = 0;
        while idx < ends.len() {
            let start = *spans.last().unwrap();
            if measure(&paragraph[start..])?.0 <= width {
                spans.push(paragraph.len());
                break;
            }
            // The first legal segment must fit; squeezing the font is a caller decision.
            if measure(&paragraph[start..ends[idx]])?.0 > width {
                return Ok(None);
            }
            let mut lo = idx;
            let mut hi = ends.len() - 1;
            while lo < hi {
                let mid = lo + (hi - lo).div_ceil(2);
                if measure(&paragraph[start..ends[mid]])?.0 <= width {
                    lo = mid
                } else {
                    hi = mid - 1
                }
            }
            spans.push(ends[lo]);
            idx = lo + 1;
        }
        // Redistribute the last two lines, avoiding an orphan word in the last line.
        if spans.len() >= 3 {
            let n = spans.len();
            let (start, middle, end) = (spans[n - 3], spans[n - 2], spans[n - 1]);
            let mut best = measure(&paragraph[start..middle])?
                .0
                .abs_diff(measure(&paragraph[middle..end])?.0);
            for &at in ends.iter().rev().filter(|&&p| p > start && p < middle) {
                let rhs = measure(&paragraph[at..end])?.0;
                if rhs > width {
                    break;
                }
                let cost = measure(&paragraph[start..at])?.0.abs_diff(rhs);
                if cost < best {
                    spans[n - 2] = at;
                    best = cost
                }
            }
        }
        for pair in spans.windows(2) {
            let line = paragraph[pair[0]..pair[1]].trim();
            if !line.is_empty() {
                if !lines.is_empty() {
                    height += gap
                }
                height += measure(line)?.1;
                lines.push(line);
            }
        }
    }
    Ok(Some(TextPlan {
        lines,
        size,
        gap,
        height,
    }))
}

/// Resolve substitutions before deciding whether the whole line uses native dots.
fn native_grid(
    value: &str,
    size: u32,
    chosen: Option<crate::bitmap_font::Family>,
) -> Result<bool, String> {
    use crate::bitmap_font::Family;
    if !Family::Wqy.exact(size) && !Family::Terminus.exact(size) {
        return Ok(false);
    }
    let mut has_bitmap = false;
    for c in value.chars().filter(|c| !c.is_whitespace()) {
        let family = chosen.unwrap_or_else(|| Family::preferred(c));
        if let Some((_, _, ppem)) = family.resolve(size, c)? {
            if size % ppem != 0 {
                return Ok(false);
            }
            has_bitmap = true;
        }
    }
    Ok(has_bitmap)
}

/// Prefer the largest native grid that fits, then use the usual measured size search.
/// The successful probe is returned so callers can reuse its actual line breaks.
pub(crate) fn fit_size<T>(
    value: &str,
    cap: u32,
    font: Option<&str>,
    mut probe: impl FnMut(u32) -> Result<Option<T>, String>,
) -> Result<Option<(u32, T)>, String> {
    let name = crate::raster::resolved_family(font);
    let chosen = crate::bitmap_font::Family::named(name);
    let cap = cap.max(MIN_FONT_SIZE);
    for (floor, ceiling) in [
        (DEFAULT_FONT_SIZE, cap),
        (MIN_FONT_SIZE, cap.min(DEFAULT_FONT_SIZE - 1)),
    ] {
        if name == crate::raster::LABEL_FONT || chosen.is_some() {
            for size in (floor..=ceiling).rev() {
                if native_grid(value, size, chosen)? {
                    if let Some(value) = probe(size)? {
                        return Ok(Some((size, value)));
                    }
                }
            }
        }
        let (mut lo, mut hi) = (floor, ceiling);
        let mut best = None;
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            if let Some(value) = probe(mid)? {
                best = Some((mid, value));
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        if best.is_some() {
            return Ok(best);
        }
    }
    Ok(None)
}

pub(crate) fn fit<'a>(
    value: &'a str,
    width: u32,
    height: u32,
    cap: u32,
    font: Option<&str>,
    manual: &[usize],
    part: bool,
) -> Result<Option<TextPlan<'a>>, String> {
    Ok(fit_size(value, cap, font, |size| {
        Ok(wrap(value, width, size, font, manual, part)?.filter(|p| p.height <= height))
    })?
    .map(|(_, plan)| plan))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_search_accounts_for_the_actual_scripts_on_the_label() {
        for (text, cap, expected) in [
            ("稳压", 15, 16),
            ("RP2354A", 15, 16),
            ("10 kΩ ±1%", 23, 22),
            ("稳压 3.3V", 23, 16),
            ("稳压 3.3V", 29, 28),
        ] {
            let plan = fit(text, 500, 48, cap, None, &[], false).unwrap().unwrap();
            assert_eq!(plan.size, expected, "{text}");
        }
        let fallback = fit("稳压", 500, 48, 22, Some("Terminus"), &[], false)
            .unwrap()
            .unwrap();
        assert_eq!(fallback.size, 16);
    }

    #[test]
    fn centered_part_prefers_native_pixels_and_can_fit_a_narrower_area() {
        let part = "RP2354A";
        let roomy = fit(part, 300, 100, 29, None, &[], true).unwrap().unwrap();
        assert_eq!((roomy.size, roomy.lines.as_slice()), (28, &[part][..]));

        let system = fit(part, 300, 100, 29, Some("sans-serif"), &[], true)
            .unwrap()
            .unwrap();
        assert_eq!(system.size, 29);

        let narrow = measure_text(part, 16, None).unwrap().0;
        assert!(fit(part, narrow - 1, 100, 29, None, &[], true)
            .unwrap()
            .is_none());
        let compact = fit(part, narrow, 100, 29, None, &[], true)
            .unwrap()
            .unwrap();
        assert_eq!(compact.size, 16);
        assert_eq!(compact.lines, [part]);
        assert!(measure_text(part, compact.size, None).unwrap().0 <= narrow);
    }

    #[test]
    fn word_wrap_retains_words_units_and_punctuation() {
        let opts = boundaries("I'll use 10 kΩ，好的。", &[], false);
        let text = "I'll use 10 kΩ，好的。";
        let chunks = std::iter::once(0)
            .chain(opts.iter().copied())
            .collect::<Vec<_>>();
        let chunks: Vec<_> = chunks.windows(2).map(|p| text[p[0]..p[1]].trim()).collect();
        assert!(
            chunks.contains(&"I'll") && chunks.contains(&"10 kΩ，") && chunks.contains(&"的。"),
            "{chunks:?}"
        );
        let plan = wrap(
            "Would it be okay if we played it by ear?",
            130,
            20,
            None,
            &[],
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            plan.lines.join(" "),
            "Would it be okay if we played it by ear?"
        );
        assert!(wrap("TEST123UNKNOWN", 50, 22, None, &[], false)
            .unwrap()
            .is_none());
        assert_eq!(boundaries("CW32L012C8U6", &[4, 8], true), [4, 8, 12]);
    }
}
