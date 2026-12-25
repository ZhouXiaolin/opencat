use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use crate::ir::draw_frame::DrawOpFrame;
use crate::ir::draw_op::{DrawOp, Rect4};
use crate::ir::draw_types::{
    BytesRangeId, DrawOpRange, ImageRef, RuntimeEffectChildRef, SubtreeId,
};
use crate::ir::generated_image::{GeneratedImageId, GeneratedImageTable};
use crate::ir::media_plan::{FrameEncodedImage, FrameGeneratedImage, FrameMediaPlan};

struct MediaCollector {
    images: Vec<ImageRef>,
    video_frames: Vec<ImageRef>,
    generated_ids: Vec<GeneratedImageId>,
    encoded_ids: Vec<BytesRangeId>,
    encoded_sizes: HashMap<BytesRangeId, (u32, u32)>,
    lottie_bundles: Vec<String>,
    seen_images: HashSet<ImageRef>,
    seen_generated: HashSet<GeneratedImageId>,
    seen_encoded: HashSet<BytesRangeId>,
    seen_lottie: HashSet<String>,
    visited_ranges: HashSet<DrawOpRange>,
    visited_subtrees: HashSet<SubtreeId>,
    scale_stack: Vec<(f32, f32)>,
    current_scale: (f32, f32),
    draw_sizes: HashMap<ImageRef, (u32, u32)>,
}

impl MediaCollector {
    fn new() -> Self {
        Self {
            images: Vec::new(),
            video_frames: Vec::new(),
            generated_ids: Vec::new(),
            encoded_ids: Vec::new(),
            encoded_sizes: HashMap::new(),
            lottie_bundles: Vec::new(),
            seen_images: HashSet::new(),
            seen_generated: HashSet::new(),
            seen_encoded: HashSet::new(),
            seen_lottie: HashSet::new(),
            visited_ranges: HashSet::new(),
            visited_subtrees: HashSet::new(),
            scale_stack: Vec::new(),
            current_scale: (1.0, 1.0),
            draw_sizes: HashMap::new(),
        }
    }

    fn push_image(&mut self, image: &ImageRef) {
        match image {
            ImageRef::Static { .. } => {
                if self.seen_images.insert(image.clone()) {
                    self.images.push(image.clone());
                }
            }
            ImageRef::VideoFrame { .. } => {
                if self.seen_images.insert(image.clone()) {
                    self.video_frames.push(image.clone());
                }
            }
            ImageRef::Generated { id } => {
                if self.seen_generated.insert(*id) {
                    self.generated_ids.push(*id);
                }
            }
            ImageRef::Encoded { data } => {
                if self.seen_encoded.insert(*data) {
                    self.encoded_ids.push(*data);
                }
            }
        }
    }

    fn note_draw_size(&mut self, image: &ImageRef, dst: &Rect4) {
        if matches!(image, ImageRef::Generated { .. }) {
            return;
        }
        let (sx, sy) = self.current_scale;
        let w = (dst.width * sx).ceil().max(1.0) as u32;
        let h = (dst.height * sy).ceil().max(1.0) as u32;
        match self.draw_sizes.get_mut(image) {
            Some(entry) => {
                entry.0 = entry.0.max(w);
                entry.1 = entry.1.max(h);
            }
            None => {
                self.draw_sizes.insert(image.clone(), (w, h));
            }
        }
    }

    fn apply_transform_op(&mut self, op: &DrawOp) {
        match op {
            DrawOp::Save | DrawOp::SaveLayer { .. } | DrawOp::SaveBackdropLayer { .. } => {
                let current = self.current_scale;
                self.scale_stack.push(current);
            }
            DrawOp::Restore => {
                if let Some(restored) = self.scale_stack.pop() {
                    self.current_scale = restored;
                }
            }
            DrawOp::RestoreToCount { count } => {
                let target = (*count).max(1) as usize;
                if self.scale_stack.len() > target {
                    self.scale_stack.truncate(target);
                    self.current_scale = self.scale_stack.last().copied().unwrap_or((1.0, 1.0));
                }
            }
            DrawOp::Scale { x, y } => {
                let (sx, sy) = self.current_scale;
                self.current_scale = (sx * *x, sy * *y);
            }
            DrawOp::Concat { matrix } => {
                let det = (matrix[0] * matrix[4] - matrix[1] * matrix[3]).abs().sqrt();
                let (sx, sy) = self.current_scale;
                self.current_scale = (sx * det, sy * det);
            }
            DrawOp::SetMatrix44 { m } => {
                let det = (m[0] * m[5] - m[1] * m[4]).abs().sqrt();
                self.current_scale = (det, det);
            }
            _ => {}
        }
    }

    fn push_lottie(&mut self, bundle_id: &str) {
        if self.seen_lottie.insert(bundle_id.to_owned()) {
            self.lottie_bundles.push(bundle_id.to_owned());
        }
    }
}

pub fn build_media_plan(
    frame: &DrawOpFrame,
    generated_table: &GeneratedImageTable,
    video_color_matrices: &std::collections::BTreeMap<String, crate::media::VideoColorMatrix>,
) -> FrameMediaPlan {
    let mut collector = MediaCollector::new();
    collect_ops(frame, &frame.ops, &mut collector);

    let mut generated_images = Vec::with_capacity(collector.generated_ids.len());
    for id in collector.generated_ids {
        let entry = generated_table.get(&id).unwrap_or_else(|| {
            panic!(
                "DrawOp references GeneratedImageId {id:?} missing from table; \
                 core must insert RGBA before emitting ImageRef::Generated"
            )
        });
        generated_images.push(FrameGeneratedImage {
            id,
            width: entry.width,
            height: entry.height,
            rgba: Arc::clone(&entry.rgba),
            gpu: None,
        });
    }

    let mut encoded_images = Vec::with_capacity(collector.encoded_ids.len());
    for data in collector.encoded_ids {
        let Some(range) = frame.byte_ranges.get(data.0 as usize) else {
            panic!(
                "DrawOp references BytesRangeId {data:?} missing from the frame byte table; \
                 core must intern bytes before emitting ImageRef::Encoded"
            )
        };
        let Some(bytes) = frame
            .bytes
            .get(range.start as usize..(range.start + range.len) as usize)
        else {
            panic!("BytesRangeId {data:?} range out of bounds in the frame byte table")
        };
        let (width, height) = collector
            .encoded_sizes
            .get(&data)
            .copied()
            .unwrap_or((0, 0));
        encoded_images.push(FrameEncodedImage {
            data,
            width,
            height,
            bytes: Arc::from(bytes),
        });
    }

    let video_color_matrices: std::collections::BTreeMap<String, crate::media::VideoColorMatrix> =
        collector
            .video_frames
            .iter()
            .filter_map(|r| match r {
                ImageRef::VideoFrame { asset_id, .. } => video_color_matrices
                    .get(asset_id)
                    .map(|m| (asset_id.clone(), *m)),
                _ => None,
            })
            .collect();

    FrameMediaPlan {
        images: collector.images,
        video_frames: collector.video_frames,
        generated_images,
        encoded_images,
        lottie_bundles: collector.lottie_bundles,
        runtime_effects: frame.effects.clone(),
        video_color_matrices,
        image_draw_sizes: collector.draw_sizes,
    }
}

fn collect_ops(frame: &DrawOpFrame, ops: &[DrawOp], collector: &mut MediaCollector) {
    for op in ops {
        if let Some(pid) = op_paint(op) {
            collect_paint_filter(frame, pid, collector);
        }
        match op {
            DrawOp::Image { image, .. } => {
                collector.push_image(image);
            }
            DrawOp::ImageRect {
                image, src, dst, ..
            } => {
                collector.push_image(image);
                if let ImageRef::Encoded { data } = image {
                    collector
                        .encoded_sizes
                        .entry(*data)
                        .or_insert((dst.width as u32, dst.height as u32));
                }
                if !(src.is_some() && matches!(image, ImageRef::VideoFrame { .. })) {
                    collector.note_draw_size(image, dst);
                }
            }
            DrawOp::LottieRect { bundle_id, .. } => {
                collector.push_lottie(bundle_id);
            }
            DrawOp::RuntimeEffect { children, .. } => {
                collect_child_range(frame, *children, collector);
            }
            DrawOp::ReplayRange { range } => {
                collect_range(frame, *range, collector);
            }
            DrawOp::ReplaySubtreePicture { subtree, .. } => {
                collect_subtree(frame, *subtree, collector);
            }
            DrawOp::FillPattern { subtree, .. } => {
                collect_subtree(frame, *subtree, collector);
            }
            DrawOp::StrokePattern { subtree, .. } => {
                collect_subtree(frame, *subtree, collector);
            }
            DrawOp::MaskClip { subtree, .. } => {
                collect_subtree(frame, *subtree, collector);
            }
            _ => collector.apply_transform_op(op),
        }
    }
}

fn collect_child_range(
    frame: &DrawOpFrame,
    children: crate::ir::draw_types::ChildRange,
    collector: &mut MediaCollector,
) {
    let start = children.start as usize;
    let end = start.saturating_add(children.len as usize);
    let Some(child_refs) = frame.children.get(start..end) else {
        return;
    };
    for child in child_refs {
        match child {
            RuntimeEffectChildRef::Image(image_ref) => {
                collector.push_image(image_ref);
            }
            RuntimeEffectChildRef::Picture(range) => {
                collect_range(frame, *range, collector);
            }
            RuntimeEffectChildRef::SubtreePicture(subtree) => {
                collect_subtree(frame, *subtree, collector);
            }
            RuntimeEffectChildRef::Shader(_) => {}
        }
    }
}

fn collect_range(frame: &DrawOpFrame, range: DrawOpRange, collector: &mut MediaCollector) {
    if !collector.visited_ranges.insert(range) {
        return;
    }
    let start = range.start_op as usize;
    let end = start.saturating_add(range.op_len as usize);
    let Some(ops) = frame.ops.get(start..end) else {
        return;
    };
    collect_ops(frame, ops, collector);
}

fn collect_subtree(frame: &DrawOpFrame, subtree: SubtreeId, collector: &mut MediaCollector) {
    if !collector.visited_subtrees.insert(subtree) {
        return;
    }
    let Some(ops) = frame.subtrees.get(subtree.0 as usize) else {
        return;
    };
    let saved_scale = collector.current_scale;
    let saved_stack = std::mem::take(&mut collector.scale_stack);
    collect_ops(frame, ops, collector);
    collector.scale_stack = saved_stack;
    collector.current_scale = saved_scale;
}

fn op_paint(op: &DrawOp) -> Option<crate::ir::draw_types::PaintId> {
    match op {
        DrawOp::SaveLayer { paint, .. } | DrawOp::SaveBackdropLayer { paint, .. } => *paint,
        DrawOp::Paint { paint, .. }
        | DrawOp::Rect { paint, .. }
        | DrawOp::RRect { paint, .. }
        | DrawOp::DRRect { paint, .. }
        | DrawOp::Oval { paint, .. }
        | DrawOp::Circle { paint, .. }
        | DrawOp::Arc { paint, .. }
        | DrawOp::Line { paint, .. }
        | DrawOp::Points { paint, .. }
        | DrawOp::DrawPath { paint, .. }
        | DrawOp::ImageRect {
            paint: Some(paint), ..
        } => Some(*paint),
        _ => None,
    }
}

fn collect_paint_filter(
    frame: &DrawOpFrame,
    pid: crate::ir::draw_types::PaintId,
    collector: &mut MediaCollector,
) {
    use crate::canvas::paint::{FilterPrimKind, ImageFilterSpec};
    let Some(spec) = frame
        .paints
        .get(pid.0 as usize)
        .and_then(|p| p.image_filter.as_ref())
    else {
        return;
    };
    let ImageFilterSpec::Chain(chains) = spec else {
        return;
    };
    for chain in chains {
        for p in &chain.primitives {
            if let FilterPrimKind::Image { subtree } = &p.kind {
                collect_subtree(frame, SubtreeId(*subtree), collector);
            }
        }
    }
}
