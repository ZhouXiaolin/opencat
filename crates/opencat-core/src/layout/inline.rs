
use std::ops::Range;

use hashbrown::HashMap;
use unicode_linebreak::BreakOpportunity;

use crate::style::{ComputedTextStyle, TextAlign, VerticalAlign};
use crate::text::{LineMeasure, compute_line_x_shift, measure_line_at};

const FIT_EPSILON: f32 = 0.5;

const OBJECT_CHAR: char = '\u{FFFC}';

pub(crate) enum InlineItem<'a> {
    Text {
        text: &'a str,
        style: &'a ComputedTextStyle,
        nowrap: bool,
    },
    Atomic {
        width: f32,
        height: f32,
        baseline: f32,
        align: VerticalAlign,
    },
    Skip,
}

pub(crate) struct Fragment {
    pub range: Range<usize>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
}

pub(crate) enum Placement {
    Text(Vec<Fragment>),
    Atomic {
        x: f32,
        y: f32,
    },
    Skip,
}

pub(crate) struct InlineLayout {
    pub placements: Vec<Placement>,
    pub height: f32,
    pub last_baseline: f32,
}

struct Part {
    item: usize,
    range: Range<usize>,
}

struct Segment {
    parts: Vec<Part>,
    width: f32,
    trimmed: f32,
    forced: bool,
}

struct Measurer<'a, 'b> {
    items: &'b [InlineItem<'a>],
    font_db: &'b fontdb::Database,
    cache: HashMap<(usize, usize, usize), LineMeasure>,
}

impl Measurer<'_, '_> {
    fn text(&mut self, item: usize, range: Range<usize>) -> LineMeasure {
        let items = self.items;
        let InlineItem::Text { text, style, .. } = &items[item] else {
            unreachable!("text measure on non-text item");
        };
        let font_db = self.font_db;
        *self
            .cache
            .entry((item, range.start, range.end))
            .or_insert_with(|| {
                measure_line_at(
                    text.as_ptr() as usize,
                    range.start,
                    range.end,
                    &text[range],
                    style,
                    font_db,
                )
            })
    }

    fn trimmed_width(&mut self, item: usize, range: Range<usize>) -> f32 {
        let items = self.items;
        let InlineItem::Text { text, .. } = &items[item] else {
            return self.part_width(item, range);
        };
        let trimmed =
            text[range.clone()].trim_end_matches(|c: char| c.is_whitespace() && c != '\u{a0}');
        if trimmed.len() == range.end - range.start {
            return self.text(item, range).width;
        }
        if trimmed.is_empty() {
            return 0.0;
        }
        self.text(item, range.start..range.start + trimmed.len())
            .width
    }

    fn part_width(&mut self, item: usize, range: Range<usize>) -> f32 {
        let items = self.items;
        match &items[item] {
            InlineItem::Text { .. } => self.text(item, range).width,
            InlineItem::Atomic { width, .. } => *width,
            InlineItem::Skip => 0.0,
        }
    }

    fn leading_ws(&mut self, item: usize, range: Range<usize>) -> (usize, f32) {
        let items = self.items;
        let InlineItem::Text { text, .. } = &items[item] else {
            return (0, 0.0);
        };
        let mut end = range.start;
        while end < range.end {
            let ch = text[end..].chars().next().expect("char boundary");
            if ch.is_whitespace() && ch != '\u{a0}' {
                end += ch.len_utf8();
            } else {
                break;
            }
        }
        if end == range.start {
            return (0, 0.0);
        }
        let w = self.text(item, range.start..end).width;
        (end - range.start, w)
    }
}

pub(crate) fn max_line_width(items: &[InlineItem<'_>], font_db: &fontdb::Database) -> f32 {
    let mut m = Measurer {
        items,
        font_db,
        cache: HashMap::default(),
    };
    let segments = segments(items, &mut m);
    let mut max = 0.0f32;
    let mut cur = 0.0f32;
    let mut first_seg = usize::MAX;
    let mut tail_drop = 0.0f32;
    for (index, seg) in segments.iter().enumerate() {
        if first_seg == usize::MAX {
            first_seg = index;
        }
        cur += seg.width;
        tail_drop = seg.width - seg.trimmed;
        if seg.forced {
            let lead = leading_ws_run(&segments[first_seg].parts, &mut m).3;
            max = max.max((cur - lead - tail_drop).max(0.0));
            cur = 0.0;
            first_seg = usize::MAX;
            tail_drop = 0.0;
        }
    }
    if first_seg != usize::MAX {
        let lead = leading_ws_run(&segments[first_seg].parts, &mut m).3;
        max = max.max((cur - lead - tail_drop).max(0.0));
    }
    max
}

fn leading_ws_run(parts: &[Part], m: &mut Measurer<'_, '_>) -> (usize, usize, f32, f32) {
    let mut skip = 0usize;
    let mut partial_bytes = 0usize;
    let mut partial_w = 0.0f32;
    let mut total_w = 0.0f32;
    for (index, part) in parts.iter().enumerate() {
        if !matches!(m.items[part.item], InlineItem::Text { .. }) {
            break;
        }
        let (b, w) = m.leading_ws(part.item, part.range.clone());
        if b == part.range.len() {
            skip = index + 1;
            total_w += w;
        } else if b > 0 {
            partial_bytes = b;
            partial_w = w;
            total_w += w;
            break;
        } else {
            break;
        }
    }
    (skip, partial_bytes, partial_w, total_w)
}

pub(crate) fn layout_inline(
    items: &[InlineItem<'_>],
    wrap_width: f32,
    align_width: f32,
    strut: &ComputedTextStyle,
    text_align: TextAlign,
    font_db: &fontdb::Database,
) -> InlineLayout {
    let mut m = Measurer {
        items,
        font_db,
        cache: HashMap::default(),
    };
    let segments = segments(items, &mut m);
    let lines = fill_lines(&segments, wrap_width);
    let strut_m = measure_line_at("x".as_ptr() as usize, 0, 1, "x", strut, font_db);
    let mut placements: Vec<Placement> = items
        .iter()
        .map(|item| match item {
            InlineItem::Text { .. } => Placement::Text(Vec::new()),
            InlineItem::Atomic { .. } => Placement::Atomic { x: 0.0, y: 0.0 },
            InlineItem::Skip => Placement::Skip,
        })
        .collect();

    let mut y = 0.0f32;
    let mut last_baseline = strut_m.baseline;
    for line in &lines {
        let mut parts: Vec<Part> = Vec::new();
        for part in line.iter().flat_map(|&seg| segments[seg].parts.iter()) {
            match parts.last_mut() {
                Some(last) if last.item == part.item && last.range.end == part.range.start => {
                    last.range.end = part.range.end;
                }
                _ => parts.push(Part {
                    item: part.item,
                    range: part.range.clone(),
                }),
            }
        }
        let (skip_parts, lead_bytes, lead_w, _) = leading_ws_run(&parts, &mut m);
        let mut xs = Vec::with_capacity(parts.len());
        let mut cursor = 0.0f32;
        for (index, part) in parts.iter().enumerate() {
            xs.push(cursor);
            if index < skip_parts {
                continue;
            }
            let w = m.part_width(part.item, part.range.clone());
            cursor += if index == skip_parts { w - lead_w } else { w };
        }
        let line_w = match parts.last() {
            Some(last) => {
                (cursor - m.part_width(last.item, last.range.clone())
                    + m.trimmed_width(last.item, last.range.clone()))
                    .max(0.0)
            }
            None => 0.0,
        };
        let shift = compute_line_x_shift(line_w, align_width, text_align);

        let mut above = strut_m.baseline;
        let mut below = strut_m.line_height - strut_m.baseline;
        let mut edge_aligned_max = 0.0f32;
        for part in &parts {
            match &items[part.item] {
                InlineItem::Text { text, .. } => {
                    if &text[part.range.clone()] == "\n" {
                        continue;
                    }
                    let lm = m.text(part.item, part.range.clone());
                    above = above.max(lm.baseline);
                    below = below.max(lm.line_height - lm.baseline);
                }
                InlineItem::Atomic {
                    height,
                    baseline,
                    align,
                    ..
                } => match atomic_extent(*height, *baseline, *align, strut) {
                    Some((a, b)) => {
                        above = above.max(a);
                        below = below.max(b);
                    }
                    None => edge_aligned_max = edge_aligned_max.max(*height),
                },
                InlineItem::Skip => {}
            }
        }
        let line_h = (above + below).max(edge_aligned_max);
        let baseline_y = y + above;
        for (index, (part, x)) in parts.iter().zip(xs).enumerate() {
            if index < skip_parts {
                continue;
            }
            let x = x + shift;
            match (&items[part.item], &mut placements[part.item]) {
                (InlineItem::Text { .. }, Placement::Text(frags)) => {
                    let range = if index == skip_parts && lead_bytes > 0 {
                        (part.range.start + lead_bytes)..part.range.end
                    } else {
                        part.range.clone()
                    };
                    if range.is_empty() {
                        continue;
                    }
                    let lm = m.text(part.item, range.clone());
                    frags.push(Fragment {
                        range,
                        x,
                        y: baseline_y - lm.baseline,
                        width: lm.width,
                        height: lm.line_height,
                        baseline: lm.baseline,
                    });
                }
                (
                    InlineItem::Atomic {
                        height,
                        baseline,
                        align,
                        ..
                    },
                    Placement::Atomic { x: px, y: py },
                ) => {
                    *px = x;
                    *py = match align {
                        VerticalAlign::Top => y,
                        VerticalAlign::Bottom => y + line_h - *height,
                        _ => match atomic_extent(*height, *baseline, *align, strut) {
                            Some((a, _)) => baseline_y - a,
                            None => y,
                        },
                    };
                }
                _ => {}
            }
        }
        last_baseline = baseline_y;
        y += line_h;
    }

    InlineLayout {
        placements,
        height: y,
        last_baseline,
    }
}

fn atomic_extent(
    height: f32,
    baseline: f32,
    align: VerticalAlign,
    strut: &ComputedTextStyle,
) -> Option<(f32, f32)> {
    let above = match align {
        VerticalAlign::Top | VerticalAlign::Bottom => return None,
        VerticalAlign::Baseline => baseline,
        VerticalAlign::Middle => height * 0.5 + strut.text_px * 0.25,
        VerticalAlign::TextTop => strut.text_px * 0.8,
        VerticalAlign::TextBottom => height - strut.text_px * 0.2,
        VerticalAlign::Shift(px) => baseline + px,
    };
    Some((above, height - above))
}

fn segments(items: &[InlineItem<'_>], m: &mut Measurer<'_, '_>) -> Vec<Segment> {
    let mut joined = String::new();
    let mut spans: Vec<(usize, Range<usize>)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let start = joined.len();
        match item {
            InlineItem::Text { text, .. } => joined.push_str(text),
            InlineItem::Atomic { .. } => joined.push(OBJECT_CHAR),
            InlineItem::Skip => continue,
        }
        spans.push((index, start..joined.len()));
    }
    let span_at = |pos: usize| {
        spans
            .iter()
            .position(|(_, r)| r.start <= pos && pos < r.end)
    };

    let mut out = Vec::new();
    let mut prev = 0usize;
    for (pos, kind) in unicode_linebreak::linebreaks(&joined) {
        let forced = kind == BreakOpportunity::Mandatory && pos < joined.len();
        if !forced
            && pos > 0
            && pos < joined.len()
            && let (Some(before), Some(after)) = (span_at(pos - 1), span_at(pos))
            && [before, after]
                .into_iter()
                .any(|span| matches!(items[spans[span].0], InlineItem::Text { nowrap: true, .. }))
        {
            continue;
        }
        let mut seg_end = pos;
        if forced && pos > 0 && joined.as_bytes().get(pos - 1) == Some(&b'\n') {
            seg_end = pos - 1;
        }
        let mut parts = Vec::new();
        for (index, span) in &spans {
            let start = span.start.max(prev);
            let end = span.end.min(seg_end);
            if start >= end {
                continue;
            }
            let range = match items[*index] {
                InlineItem::Text { .. } => start - span.start..end - span.start,
                _ => 0..0,
            };
            parts.push(Part {
                item: *index,
                range,
            });
        }
        prev = pos;
        if parts.is_empty() && !forced {
            continue;
        }
        let width: f32 = parts
            .iter()
            .map(|p| m.part_width(p.item, p.range.clone()))
            .sum();
        let trimmed = match parts.last() {
            Some(last) => width - m.part_width(last.item, last.range.clone())
                + m.trimmed_width(last.item, last.range.clone()),
            None => 0.0,
        };
        out.push(Segment {
            parts,
            width,
            trimmed,
            forced,
        });
    }
    out
}

fn fill_lines(segments: &[Segment], wrap_width: f32) -> Vec<Vec<usize>> {
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut used = 0.0f32;
    for (index, seg) in segments.iter().enumerate() {
        if !current.is_empty() && used + seg.trimmed > wrap_width + FIT_EPSILON {
            lines.push(std::mem::take(&mut current));
            used = 0.0;
        }
        current.push(index);
        used += seg.width;
        if seg.forced {
            lines.push(std::mem::take(&mut current));
            used = 0.0;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}
