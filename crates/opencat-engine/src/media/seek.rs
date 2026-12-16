//! Native decoder seek and lane-selection policy.

use crate::media::VideoPreviewQuality;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecoderCursor {
    pub has_frame: bool,
    pub current_pts_secs: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecoderLaneSelection {
    Reuse(usize),
    OpenNew,
}

pub fn seek_threshold_secs(quality: VideoPreviewQuality) -> f64 {
    match quality {
        VideoPreviewQuality::Scrubbing => 0.12,
        VideoPreviewQuality::Realtime => 0.35,
        VideoPreviewQuality::Exact => 1.5,
    }
}

pub fn nearest_keyframe_before(keyframes: &[u64], target_us: u64) -> u64 {
    if keyframes.is_empty() {
        return target_us;
    }
    let index = keyframes.partition_point(|&us| us <= target_us.saturating_add(1));
    keyframes[index.saturating_sub(1)]
}

pub fn select_decoder_lane(
    cursors: &[DecoderCursor],
    target_secs: f64,
    quality: VideoPreviewQuality,
    max_lanes_per_asset: usize,
) -> DecoderLaneSelection {
    if cursors.is_empty() {
        return DecoderLaneSelection::OpenNew;
    }
    if let Some((index, _)) = cursors.iter().enumerate().find(|(_, cursor)| {
        cursor.has_frame && (cursor.current_pts_secs - target_secs).abs() < 1e-6
    }) {
        return DecoderLaneSelection::Reuse(index);
    }
    if let Some((index, _)) = cursors
        .iter()
        .enumerate()
        .find(|(_, cursor)| !cursor.has_frame)
    {
        return DecoderLaneSelection::Reuse(index);
    }

    let threshold_secs = seek_threshold_secs(quality);
    if let Some((index, _)) = cursors
        .iter()
        .enumerate()
        .filter(|(_, cursor)| {
            cursor.has_frame
                && target_secs + 1e-6 >= cursor.current_pts_secs
                && target_secs - cursor.current_pts_secs <= threshold_secs
        })
        .min_by(|(_, left), (_, right)| {
            (target_secs - left.current_pts_secs)
                .partial_cmp(&(target_secs - right.current_pts_secs))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    {
        return DecoderLaneSelection::Reuse(index);
    }
    if cursors.len() < max_lanes_per_asset.max(1) {
        return DecoderLaneSelection::OpenNew;
    }
    let index = cursors
        .iter()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            (left.current_pts_secs - target_secs)
                .abs()
                .partial_cmp(&(right.current_pts_secs - target_secs).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| index)
        .unwrap_or(0);
    DecoderLaneSelection::Reuse(index)
}

