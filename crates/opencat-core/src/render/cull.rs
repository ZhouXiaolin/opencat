
use crate::ir::draw_frame::DrawOpFrame;
use crate::ir::draw_op::{DrawOp, Rect4};
use crate::ir::draw_types::{PathOp, RuntimeEffectChildRef};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PatternCullStats {
    pub patterns_seen: u32,
    pub patterns_culled: u32,
    pub batches_culled: u32,
    pub rects_cropped: u32,
    pub ovals_total: u64,
    pub ovals_removed: u64,
    pub skip_multi_ref: u32,
    pub skip_replay_range: u32,
    pub skip_backdrop_prefix: u32,
    pub skip_source_filter: u32,
    pub skip_window: u32,
    pub skip_guard: u32,
    pub skip_filter_layer: u32,
    pub skip_bad_batch: u32,
}

pub fn cull_pattern_tiles(frame: &mut DrawOpFrame, viewport: (i32, i32)) -> PatternCullStats {
    if crate::env::is("OC_PATTERN_CULL", "0") {
        return PatternCullStats::default();
    }
    cull_frame_inner(frame, viewport)
}

fn cull_frame_inner(frame: &mut DrawOpFrame, viewport: (i32, i32)) -> PatternCullStats {
    let mut stats = PatternCullStats::default();
    let (vw, vh) = (viewport.0 as f32, viewport.1 as f32);
    if !vw.is_finite() || !vh.is_finite() || vw <= 0.0 || vh <= 0.0 {
        return stats;
    }
    if !frame.ops.iter().any(|op| {
        matches!(
            op,
            DrawOp::FillPattern {
                rasterize_at: Some(_),
                ..
            }
        )
    }) {
        return stats;
    }

    let mut refs = vec![0u32; frame.subtrees.len()];
    for op in &frame.ops {
        bump_ref(op, &mut refs);
    }
    for ops in &frame.subtrees {
        for op in ops {
            bump_ref(op, &mut refs);
        }
    }
    for child in &frame.children {
        if let RuntimeEffectChildRef::SubtreePicture(id) = child
            && let Some(c) = refs.get_mut(id.0 as usize)
        {
            *c += 1;
        }
    }
    for spec in &frame.paints {
        if let Some(f) = spec.image_filter.as_ref() {
            bump_filter_image_refs(f, &mut refs);
        }
    }

    let mut covered = vec![false; frame.ops.len()];
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    collect_ops_ranges(&frame.ops, frame, &mut ranges);
    for ops in &frame.subtrees {
        collect_ops_ranges(ops, frame, &mut ranges);
    }
    for (start, len) in ranges {
        let s = start as usize;
        let e = s.saturating_add(len as usize);
        if e <= covered.len() {
            covered[s..e].fill(true);
        }
    }

    let mut blocked = vec![false; frame.ops.len()];
    let mut seen = false;
    for i in (0..frame.ops.len()).rev() {
        blocked[i] = seen;
        if let DrawOp::SaveBackdropLayer { paint, .. } = &frame.ops[i]
            && backdrop_filter_present(paint, frame)
        {
            seen = true;
        }
    }

    let frame_skip_range = frame
        .ops
        .iter()
        .any(|op| matches!(op, DrawOp::ReplayRange { .. }));

    let mut cur = MainState {
        ctm: M33::identity(),
        spatial: false,
    };
    let mut stack: Vec<MainState> = Vec::new();
    for (i, op) in frame.ops.iter().enumerate() {
        match op {
            DrawOp::FillPattern {
                subtree,
                tile,
                pattern_transform,
                rasterize_at: Some(rasterize_at),
                ..
            } => {
                stats.patterns_seen += 1;
                if frame_skip_range || covered[i] {
                    stats.skip_replay_range += 1;
                } else if refs.get(subtree.0 as usize) != Some(&1) {
                    stats.skip_multi_ref += 1;
                } else if blocked[i] {
                    stats.skip_backdrop_prefix += 1;
                } else if cur.spatial {
                    stats.skip_source_filter += 1;
                } else if let Some(win) =
                    pattern_window(&cur.ctm, pattern_transform, tile, rasterize_at, vw, vh)
                {
                    if let Some(ops) = frame.subtrees.get(subtree.0 as usize) {
                        if subtree_guard_ok(frame, ops, 0).is_err() {
                            stats.skip_guard += 1;
                        } else {
                            let base = M33::scale(
                                rasterize_at[0] / tile.width,
                                rasterize_at[1] / tile.height,
                            );
                            if let Some(new_ops) = cull_walk(frame, ops, base, win, &mut stats) {
                                frame.subtrees[subtree.0 as usize] = new_ops;
                                stats.patterns_culled += 1;
                            }
                        }
                    } else {
                        stats.skip_multi_ref += 1;
                    }
                } else {
                    stats.skip_window += 1;
                }
            }
            other => advance_state(&mut cur, &mut stack, other, frame),
        }
    }
    stats
}

#[derive(Clone, Copy)]
struct MainState {
    ctm: M33,
    spatial: bool,
}

fn advance_state(
    cur: &mut MainState,
    stack: &mut Vec<MainState>,
    op: &DrawOp,
    frame: &DrawOpFrame,
) {
    match op {
        DrawOp::Save => stack.push(*cur),
        DrawOp::SaveLayer {
            paint, backdrop, ..
        } => {
            stack.push(*cur);
            let spatial = !*backdrop
                && match paint {
                    None => false,
                    Some(pid) => match frame.paints.get(pid.0 as usize) {
                        None => true,
                        Some(spec) => spec
                            .image_filter
                            .as_ref()
                            .is_some_and(|f| !image_filter_is_pixel_local(f)),
                    },
                };
            cur.spatial = cur.spatial || spatial;
        }
        DrawOp::SaveBackdropLayer { .. } => stack.push(*cur),
        DrawOp::Restore => {
            if let Some(s) = stack.pop() {
                *cur = s;
            }
        }
        DrawOp::RestoreToCount { count } => {
            let target = ((*count).max(1) - 1) as usize;
            if stack.len() > target {
                *cur = stack[target];
                stack.truncate(target);
            }
        }
        DrawOp::Translate { x, y } => cur.ctm = cur.ctm.concat(&M33::translate(*x, *y)),
        DrawOp::Scale { x, y } => cur.ctm = cur.ctm.concat(&M33::scale(*x, *y)),
        DrawOp::Rotate { degrees, cx, cy } => {
            cur.ctm = cur.ctm.concat(&M33::rotate_about(*degrees, *cx, *cy));
        }
        DrawOp::Skew { sx, sy } => cur.ctm = cur.ctm.concat(&M33::skew(*sx, *sy)),
        DrawOp::Concat { matrix } => cur.ctm = cur.ctm.concat(&M33::from_wire(matrix)),
        DrawOp::SetMatrix44 { m } => {
            cur.ctm = M33::from_wire(&[
                m[0], m[1], m[3], m[4], m[5], m[7], m[12], m[13], m[15],
            ]);
        }
        _ => {}
    }
}

fn bump_ref(op: &DrawOp, refs: &mut [u32]) {
    let id = match op {
        DrawOp::FillPattern { subtree, .. }
        | DrawOp::StrokePattern { subtree, .. }
        | DrawOp::MaskClip { subtree, .. }
        | DrawOp::ReplaySubtreePicture { subtree, .. } => subtree.0,
        _ => return,
    };
    if let Some(c) = refs.get_mut(id as usize) {
        *c += 1;
    }
}

fn bump_filter_image_refs(filter: &crate::canvas::paint::ImageFilterSpec, refs: &mut [u32]) {
    use crate::canvas::paint::{FilterPrimKind, ImageFilterSpec};
    match filter {
        ImageFilterSpec::Chain(chains) => {
            for chain in chains {
                for p in &chain.primitives {
                    if let FilterPrimKind::Image { subtree } = &p.kind
                        && let Some(c) = refs.get_mut(*subtree as usize)
                    {
                        *c += 1;
                    }
                }
            }
        }
        ImageFilterSpec::Compose(a, b) => {
            bump_filter_image_refs(a, refs);
            bump_filter_image_refs(b, refs);
        }
        _ => {}
    }
}

fn collect_ops_ranges(ops: &[DrawOp], frame: &DrawOpFrame, out: &mut Vec<(u32, u32)>) {
    for op in ops {
        match op {
            DrawOp::ReplayRange { range } => out.push((range.start_op, range.op_len)),
            DrawOp::RuntimeEffect { children, .. } => {
                let s = children.start as usize;
                let e = s
                    .saturating_add(children.len as usize)
                    .min(frame.children.len());
                for child in frame.children.get(s..e).into_iter().flatten() {
                    if let RuntimeEffectChildRef::Picture(range) = child {
                        out.push((range.start_op, range.op_len));
                    }
                }
            }
            _ => {}
        }
    }
}

fn backdrop_filter_present(
    paint: &Option<crate::ir::draw_types::PaintId>,
    frame: &DrawOpFrame,
) -> bool {
    match paint {
        None => false,
        Some(pid) => frame
            .paints
            .get(pid.0 as usize)
            .is_none_or(|spec| spec.image_filter.is_some()),
    }
}

fn image_filter_is_pixel_local(filter: &crate::canvas::paint::ImageFilterSpec) -> bool {
    use crate::canvas::paint::ImageFilterSpec as I;
    match filter {
        I::ColorFilter(_) => true,
        I::Compose(a, b) => image_filter_is_pixel_local(a) && image_filter_is_pixel_local(b),
        _ => false,
    }
}

fn subtree_guard_ok(frame: &DrawOpFrame, ops: &[DrawOp], depth: u8) -> Result<(), &'static str> {
    if depth > 8 {
        return Err("too-deep");
    }
    for op in ops {
        match op {
            DrawOp::SaveLayer { backdrop: true, .. } | DrawOp::SaveBackdropLayer { .. } => {
                return Err("backdrop");
            }
            DrawOp::RuntimeEffect { .. } => return Err("runtime-effect"),
            DrawOp::DrawSubtreePicture { .. } | DrawOp::ReplaySubtreePicture { .. } => {
                return Err("subtree-picture");
            }
            DrawOp::ReplayRange { .. } => return Err("replay-range"),
            DrawOp::MaskClip { subtree, .. } => {
                let Some(mask_ops) = frame.subtrees.get(subtree.0 as usize) else {
                    return Err("bad-subtree");
                };
                subtree_guard_ok(frame, mask_ops, depth + 1)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn pattern_window(
    ctm: &M33,
    pt: &[f32; 6],
    tile: &Rect4,
    rasterize_at: &[f32; 2],
    vw: f32,
    vh: f32,
) -> Option<Rect> {
    if !ctm.is_finite() || !ctm.is_affine() {
        return None;
    }
    let sx = rasterize_at[0] / tile.width;
    let sy = rasterize_at[1] / tile.height;
    if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
        return None;
    }
    let tile_w = tile.width * sx;
    let tile_h = tile.height * sy;
    if !tile_w.is_finite() || !tile_h.is_finite() || tile_w <= 0.0 || tile_h <= 0.0 {
        return None;
    }
    let pt_m = M33::from_affine(pt);
    if !pt_m.is_finite() || !pt_m.is_affine() {
        return None;
    }
    let shader_lm = pt_m
        .concat(&M33::translate(tile.x, tile.y))
        .concat(&M33::scale(1.0 / sx, 1.0 / sy));
    let d2t = ctm.concat(&shader_lm).invert()?;
    if !d2t.is_finite() {
        return None;
    }
    let (wl, wt, wr, wb) = d2t.map_rect(0.0, 0.0, vw, vh);
    if !wl.is_finite() || !wt.is_finite() || !wr.is_finite() || !wb.is_finite() {
        return None;
    }
    if wl >= wr || wt >= wb {
        return None;
    }
    let fp = (d2t.m[0].abs() + d2t.m[1].abs()).max(d2t.m[3].abs() + d2t.m[4].abs());
    let margin = 2.0 + fp;
    let win = Rect {
        x0: (wl - margin).floor(),
        y0: (wt - margin).floor(),
        x1: (wr + margin).ceil(),
        y1: (wb + margin).ceil(),
    };
    if win.x1 <= win.x0 || win.y1 <= win.y0 {
        return None;
    }
    if win.x0 < 0.0 || win.y0 < 0.0 || win.x1 > tile_w || win.y1 > tile_h {
        return None;
    }
    Some(win)
}

fn cull_walk(
    frame: &DrawOpFrame,
    ops: &[DrawOp],
    base: M33,
    win: Rect,
    stats: &mut PatternCullStats,
) -> Option<Vec<DrawOp>> {
    let mut cur = MainState {
        ctm: base,
        spatial: false,
    };
    let mut stack = Vec::new();
    let mut out = None;
    let mut i = 0usize;
    while i < ops.len() {
        let op = &ops[i];
        if let DrawOp::FillOvalBatch { count, .. } = op {
            if cur.spatial {
                stats.skip_filter_layer += 1;
            } else {
                match cull_batch(&cur.ctm, op, win) {
                    BatchCull::Replaced(filtered) => {
                        stats.ovals_total += *count as u64;
                        if let DrawOp::FillOvalBatch { count: kept, .. } = &filtered {
                            stats.batches_culled += 1;
                            stats.ovals_removed += (*count - *kept) as u64;
                        }
                        out.get_or_insert_with(|| ops[..i].to_vec())
                            .push(filtered);
                        i += 1;
                        continue;
                    }
                    BatchCull::Untouched => stats.ovals_total += *count as u64,
                    BatchCull::BadData => stats.skip_bad_batch += 1,
                }
            }
        } else if let DrawOp::BeginPath = op
            && !cur.spatial
            && let (
                Some(DrawOp::Path(PathOp::AddRect { x, y, width, height })),
                Some(DrawOp::FillPath),
            ) = (ops.get(i + 1), ops.get(i + 2))
            && !stroke_before_next_begin(ops, i + 3)
        {
            if let Some((nx, ny, nw, nh)) =
                crop_rect_to_window(&cur.ctm, *x, *y, *width, *height, win)
            {
                stats.rects_cropped += 1;
                out.get_or_insert_with(|| ops[..i].to_vec());
                if let Some(v) = out.as_mut() {
                    v.push(DrawOp::BeginPath);
                    v.push(DrawOp::Path(PathOp::AddRect {
                        x: nx,
                        y: ny,
                        width: nw,
                        height: nh,
                    }));
                    v.push(DrawOp::FillPath);
                }
                i += 3;
                continue;
            }
            advance_state(&mut cur, &mut stack, op, frame);
        } else {
            advance_state(&mut cur, &mut stack, op, frame);
        }
        push_clone(&mut out, op);
        i += 1;
    }
    out
}

fn stroke_before_next_begin(ops: &[DrawOp], from: usize) -> bool {
    ops[from.min(ops.len())..]
        .iter()
        .take_while(|op| !matches!(op, DrawOp::BeginPath))
        .any(|op| matches!(op, DrawOp::StrokePath))
}

fn crop_rect_to_window(
    ctm: &M33,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    win: Rect,
) -> Option<(f32, f32, f32, f32)> {
    if !ctm.is_finite() || !ctm.is_affine() {
        return None;
    }
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !(x + width).is_finite()
        || !(y + height).is_finite()
    {
        return None;
    }
    let inv = ctm.invert()?;
    let halo = win.outset(2.0);
    let (pl, pt, pr, pb) = inv.map_rect(halo.x0, halo.y0, halo.x1, halo.y1);
    if !pl.is_finite()
        || !pt.is_finite()
        || !pr.is_finite()
        || !pb.is_finite()
        || pl >= pr
        || pt >= pb
    {
        return None;
    }
    let ix0 = x.max(pl);
    let iy0 = y.max(pt);
    let ix1 = (x + width).min(pr);
    let iy1 = (y + height).min(pb);
    if ix0 == x && iy0 == y && ix1 == x + width && iy1 == y + height {
        return None;
    }
    Some((
        ix0,
        iy0,
        (ix1 - ix0).max(0.0),
        (iy1 - iy0).max(0.0),
    ))
}

fn push_clone(out: &mut Option<Vec<DrawOp>>, op: &DrawOp) {
    if let Some(v) = out.as_mut() {
        v.push(op.clone());
    }
}

enum BatchCull {
    Untouched,
    Replaced(DrawOp),
    BadData,
}

fn cull_batch(ctm: &M33, op: &DrawOp, win: Rect) -> BatchCull {
    let DrawOp::FillOvalBatch {
        rects,
        colors,
        count,
    } = op
    else {
        return BatchCull::Untouched;
    };
    let n = *count as usize;
    if rects.len() < n.saturating_mul(4) || colors.len() < n.saturating_mul(4) {
        return BatchCull::BadData;
    }
    if !ctm.is_finite() || !ctm.is_affine() {
        return BatchCull::BadData;
    }
    let Some(inv) = ctm.invert() else {
        return BatchCull::BadData;
    };
    let halo = win.outset(2.0);
    let (pl, pt, pr, pb) = inv.map_rect(halo.x0, halo.y0, halo.x1, halo.y1);
    if !pl.is_finite()
        || !pt.is_finite()
        || !pr.is_finite()
        || !pb.is_finite()
        || pl >= pr
        || pt >= pb
    {
        return BatchCull::BadData;
    }
    let keeps = |i: usize| -> bool {
        let o = i * 4;
        let (x, y, w, h) = (rects[o], rects[o + 1], rects[o + 2], rects[o + 3]);
        !x.is_finite()
            || !y.is_finite()
            || !w.is_finite()
            || !h.is_finite()
            || w <= 0.0
            || h <= 0.0
            || !(x + w).is_finite()
            || !(y + h).is_finite()
            || (x < pr && x + w > pl && y < pb && y + h > pt)
    };
    let mut kept = 0usize;
    for i in 0..n {
        if keeps(i) {
            kept += 1;
        }
    }
    if kept == n {
        return BatchCull::Untouched;
    }
    let mut out_rects = Vec::with_capacity(kept * 4);
    let mut out_colors = Vec::with_capacity(kept * 4);
    for i in 0..n {
        if keeps(i) {
            let o = i * 4;
            out_rects.extend_from_slice(&rects[o..o + 4]);
            out_colors.extend_from_slice(&colors[o..o + 4]);
        }
    }
    BatchCull::Replaced(DrawOp::FillOvalBatch {
        rects: out_rects.into(),
        colors: out_colors.into(),
        count: kept as u32,
    })
}


#[derive(Clone, Copy, Debug, PartialEq)]
struct M33 {
    m: [f32; 9],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl Rect {
    fn outset(self, d: f32) -> Rect {
        Rect {
            x0: self.x0 - d,
            y0: self.y0 - d,
            x1: self.x1 + d,
            y1: self.y1 + d,
        }
    }
}

impl M33 {
    fn identity() -> M33 {
        M33 {
            m: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        }
    }

    fn from_wire(w: &[f32; 9]) -> M33 {
        M33 {
            m: [w[0], w[3], w[6], w[1], w[4], w[7], w[2], w[5], w[8]],
        }
    }

    fn from_affine(a: &[f32; 6]) -> M33 {
        M33 {
            m: [a[0], a[2], a[4], a[1], a[3], a[5], 0.0, 0.0, 1.0],
        }
    }

    fn translate(x: f32, y: f32) -> M33 {
        M33 {
            m: [1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0],
        }
    }

    fn scale(x: f32, y: f32) -> M33 {
        M33 {
            m: [x, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 1.0],
        }
    }

    fn skew(sx: f32, sy: f32) -> M33 {
        M33 {
            m: [1.0, sx, 0.0, sy, 1.0, 0.0, 0.0, 0.0, 1.0],
        }
    }

    fn rotate(degrees: f32) -> M33 {
        let rad = degrees.to_radians();
        let (s, c) = rad.sin_cos();
        M33 {
            m: [c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0],
        }
    }

    fn rotate_about(degrees: f32, cx: f32, cy: f32) -> M33 {
        M33::translate(cx, cy)
            .concat(&M33::rotate(degrees))
            .concat(&M33::translate(-cx, -cy))
    }

    fn concat(&self, b: &M33) -> M33 {
        let a = &self.m;
        let c = &b.m;
        let mut o = [0.0f32; 9];
        for r in 0..3 {
            for k in 0..3 {
                o[r * 3 + k] = a[r * 3] * c[k] + a[r * 3 + 1] * c[3 + k] + a[r * 3 + 2] * c[6 + k];
            }
        }
        M33 { m: o }
    }

    fn is_finite(&self) -> bool {
        self.m.iter().all(|v| v.is_finite())
    }

    fn is_affine(&self) -> bool {
        self.m[6] == 0.0 && self.m[7] == 0.0 && self.m[8] == 1.0
    }

    fn invert(&self) -> Option<M33> {
        let [a, b, tx, c, d, ty, ..] = self.m;
        let det = a * d - b * c;
        if !det.is_finite() || det == 0.0 {
            return None;
        }
        let inv = M33 {
            m: [
                d / det,
                -b / det,
                (b * ty - tx * d) / det,
                -c / det,
                a / det,
                (tx * c - a * ty) / det,
                0.0,
                0.0,
                1.0,
            ],
        };
        if inv.is_finite() { Some(inv) } else { None }
    }

    fn map_point(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.m[0] * x + self.m[1] * y + self.m[2],
            self.m[3] * x + self.m[4] * y + self.m[5],
        )
    }

    fn map_rect(&self, l: f32, t: f32, r: f32, b: f32) -> (f32, f32, f32, f32) {
        let (x0, y0) = self.map_point(l, t);
        let (x1, y1) = self.map_point(r, t);
        let (x2, y2) = self.map_point(l, b);
        let (x3, y3) = self.map_point(r, b);
        (
            x0.min(x1).min(x2).min(x3),
            y0.min(y1).min(y2).min(y3),
            x0.max(x1).max(x2).max(x3),
            y0.max(y1).max(y2).max(y3),
        )
    }
}
