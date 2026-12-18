
use crate::frame_ctx::FrameCtx;
use crate::ir::asset_id::{AssetId, asset_id_for_audio};
use crate::parse::composition::{AudioAttachment, Composition};
use crate::parse::node::{Node, NodeKind};
use crate::parse::time::TimelineSegment;
use crate::time::{
    DurationMicros, DurationRange, FrameIndex, RationalFrameRate, TimestampMicros,
    frames_to_timestamp_micros, secs_to_micros,
};

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct AudioPlan {
    pub segments: Vec<AudioSegment>,
}

#[derive(Clone, Debug)]
pub struct AudioSegment {
    pub asset: AssetId,
    pub range: DurationRange,
    pub gain: Option<f64>,
}

impl PartialEq for AudioSegment {
    fn eq(&self, other: &Self) -> bool {
        self.asset == other.asset
            && self.range == other.range
            && self.gain.map(f64::to_bits) == other.gain.map(f64::to_bits)
    }
}

impl Eq for AudioSegment {}

impl std::hash::Hash for AudioSegment {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.asset.hash(state);
        self.range.hash(state);
        self.gain.map(f64::to_bits).hash(state);
    }
}

impl AudioSegment {
    pub fn start_micros(&self) -> TimestampMicros {
        self.range.start
    }

    pub fn end_micros(&self) -> TimestampMicros {
        self.range.end().unwrap_or(self.range.start)
    }

    pub fn duration_micros(&self) -> DurationMicros {
        self.range.duration.unwrap_or(DurationMicros::ZERO)
    }
}

pub fn collect_audio_plan(comp: &Composition) -> AudioPlan {
    let fps = comp.fps.max(1);
    let rate = RationalFrameRate::integer(fps);
    let total_range = composition_duration_range(comp, rate);
    let mut segments = Vec::new();

    for source in comp.audio_sources() {
        let Some(asset) = asset_id_for_audio(&source.source) else {
            continue;
        };

        let range = match &source.attach {
            AudioAttachment::Timeline => {
                apply_explicit_duration(TimestampMicros::ZERO, source.duration_secs, total_range)
            }
            AudioAttachment::Scene { scene_id } => match find_scene_timing(comp, scene_id) {
                Some((start_frame, scene_frames)) => {
                    let start = frames_to_timestamp_micros(FrameIndex(start_frame), rate);
                    let scene_end = frames_to_timestamp_micros(
                        FrameIndex(start_frame.saturating_add(scene_frames)),
                        rate,
                    );
                    let scene_range = DurationRange::with_duration(
                        start,
                        DurationMicros(scene_end.0.saturating_sub(start.0)),
                    );
                    apply_explicit_duration(start, source.duration_secs, scene_range)
                }
                None => {
                    apply_explicit_duration(
                        TimestampMicros::ZERO,
                        source.duration_secs,
                        total_range,
                    )
                }
            },
        };

        segments.push(AudioSegment {
            asset,
            range,
            gain: source.volume,
        });
    }

    AudioPlan { segments }
}

fn composition_duration_range(comp: &Composition, rate: RationalFrameRate) -> DurationRange {
    if comp.frames > 0 {
        let end = frames_to_timestamp_micros(FrameIndex(comp.frames), rate);
        DurationRange::with_duration(TimestampMicros::ZERO, DurationMicros(end.0))
    } else {
        DurationRange::with_duration(
            TimestampMicros::ZERO,
            DurationMicros(secs_to_micros(comp.duration.max(0.0))),
        )
    }
}

fn apply_explicit_duration(
    start: TimestampMicros,
    duration_secs: Option<f64>,
    fallback: DurationRange,
) -> DurationRange {
    match duration_secs {
        Some(secs) if secs.is_finite() && secs > 0.0 => {
            DurationRange::with_duration(start, DurationMicros(secs_to_micros(secs)))
        }
        _ => {
            if fallback.start == start {
                fallback
            } else if let Some(end) = fallback.end() {
                DurationRange::with_duration(start, DurationMicros(end.0.saturating_sub(start.0)))
            } else {
                DurationRange::from_start(start)
            }
        }
    }
}

fn find_scene_timing(comp: &Composition, scene_id: &str) -> Option<(u32, u32)> {
    let probe_ctx = FrameCtx {
        frame: 0,
        fps: comp.fps.max(1),
        width: comp.width,
        height: comp.height,
        frames: comp.frames,
    };
    let root = comp.root_node(&probe_ctx);
    find_scene_timing_in_node(&root, scene_id, &probe_ctx)
}

fn find_scene_timing_in_node(node: &Node, scene_id: &str, ctx: &FrameCtx) -> Option<(u32, u32)> {
    match node.kind() {
        NodeKind::Timeline(tl) => {
            if tl.style_ref().id == scene_id {
                return Some((0, tl.duration_in_frames(ctx)));
            }
            let bounds = tl.segment_frame_bounds(ctx);
            for (index, segment) in tl.segments().iter().enumerate() {
                if let TimelineSegment::Scene { scene, .. } = segment {
                    if scene.style_ref().id == scene_id {
                        let start = bounds[index];
                        return Some((start, bounds[index + 1].saturating_sub(start)));
                    }
                }
            }
            None
        }
        NodeKind::Div(div) => {
            for child in div.children_ref() {
                if let Some(result) = find_scene_timing_in_node(child, scene_id, ctx) {
                    return Some(result);
                }
            }
            None
        }
        NodeKind::Video(video) => {
            for child in video.children_ref() {
                if let Some(result) = find_scene_timing_in_node(child, scene_id, ctx) {
                    return Some(result);
                }
            }
            None
        }
        _ => None,
    }
}
