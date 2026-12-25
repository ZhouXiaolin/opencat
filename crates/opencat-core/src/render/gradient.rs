use crate::canvas::Rect;
use crate::canvas::paint::{ShaderSpec, TileMode};
use crate::style::{
    ArbitraryGradient, GradientDirection, GradientLength, GradientStop, RadialExtent, RadialShape,
    StopUnit,
};

use super::items::color_token_to_rgba;

const SQRT_2: f32 = std::f32::consts::SQRT_2;

#[derive(Clone, Copy, Debug)]
pub(crate) struct GradientBox {
    w: f32,
    h: f32,
    ox: f32,
    oy: f32,
}

impl GradientBox {
    pub(crate) fn from_rect(rect: &Rect) -> Self {
        GradientBox {
            w: rect.width() as f32,
            h: rect.height() as f32,
            ox: rect.x0 as f32,
            oy: rect.y0 as f32,
        }
    }

    pub(crate) fn with_size(rect: &Rect, size: [f32; 2]) -> Self {
        GradientBox {
            w: size[0],
            h: size[1],
            ox: rect.x0 as f32,
            oy: rect.y0 as f32,
        }
    }

    pub(crate) fn to_device(self, px: f32, py: f32) -> [f32; 2] {
        [self.ox + px, self.oy + py]
    }
}

pub(crate) fn layer_tile_rect(fill: &crate::style::BackgroundFill, rect: Rect) -> Option<Rect> {
    let crate::style::BackgroundFill::ArbitraryGradient { gradient } = fill else {
        return None;
    };
    let (size, size_pct, position, position_px) = match gradient {
        ArbitraryGradient::LinearGradient {
            size,
            size_pct,
            position,
            position_px,
            ..
        } => (size, size_pct, position, position_px),
        ArbitraryGradient::RadialGradient {
            size,
            size_pct,
            position,
            position_px,
            ..
        } => (size, size_pct, position, position_px),
        _ => return None,
    };
    if position.is_none() && position_px.is_none() && size.is_none() && size_pct.is_none() {
        return None;
    }
    let pos = position.unwrap_or([0.0, 0.0]);
    let off = position_px.unwrap_or([0.0, 0.0]);
    let (bw, bh) = (rect.width() as f32, rect.height() as f32);
    let (w, h) = match (size_pct, size) {
        (Some([sx, sy]), Some([px, py])) => (bw * sx + px, bh * sy + py),
        (Some([sx, sy]), None) => (bw * sx, bh * sy),
        (None, Some([w, h])) => (*w, *h),
        _ => (bw, bh),
    };
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let x0 = rect.x0 + f64::from((bw - w) * pos[0] + off[0]);
    let y0 = rect.y0 + f64::from((bh - h) * pos[1] + off[1]);
    Some(Rect::new(x0, y0, x0 + f64::from(w), y0 + f64::from(h)))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RadialParams {
    pub(crate) center: [f32; 2],
    pub(crate) shape: RadialShape,
    pub(crate) radii: Option<[GradientLength; 2]>,
    pub(crate) extent: RadialExtent,
}

fn linear_endpoints(
    w: f32,
    h: f32,
    angle_deg: Option<f32>,
    direction: Option<GradientDirection>,
) -> ((f32, f32), (f32, f32)) {
    let cx = w / 2.0;
    let cy = h / 2.0;
    if let Some(angle) = angle_deg {
        let rad = angle.to_radians();
        let dx = rad.sin();
        let dy = -rad.cos();
        let len = dx.abs() * w + dy.abs() * h;
        (
            (cx - dx * len / 2.0, cy - dy * len / 2.0),
            (cx + dx * len / 2.0, cy + dy * len / 2.0),
        )
    } else {
        match direction.unwrap_or(GradientDirection::ToRight) {
            GradientDirection::ToRight => ((0.0, cy), (w, cy)),
            GradientDirection::ToLeft => ((w, cy), (0.0, cy)),
            GradientDirection::ToBottom => ((cx, 0.0), (cx, h)),
            GradientDirection::ToTop => ((cx, h), (cx, 0.0)),
            GradientDirection::ToBottomRight => ((0.0, 0.0), (w, h)),
        }
    }
}

fn stop_device_positions(stops: &[GradientStop], line_len: f32) -> Vec<f32> {
    stops
        .iter()
        .map(|s| match s.unit {
            StopUnit::Fraction => s.pos * line_len,
            StopUnit::Px => s.pos,
        })
        .collect()
}

pub(crate) fn build_linear_gradient(
    angle_deg: Option<f32>,
    direction: Option<GradientDirection>,
    stops: &[GradientStop],
    cycle: bool,
    tile_mode: TileMode,
    box_: GradientBox,
) -> ShaderSpec {
    let (from_box, to_box) = linear_endpoints(box_.w, box_.h, angle_deg, direction);
    let full_len = ((to_box.0 - from_box.0).powi(2) + (to_box.1 - from_box.1).powi(2)).sqrt();

    let dev = stop_device_positions(stops, full_len);

    let extent = if cycle {
        let period = dev.iter().cloned().fold(0.0_f32, f32::max);
        if period > 0.0 { period } else { full_len }
    } else {
        full_len
    };
    let positions: Vec<f32> = dev
        .iter()
        .map(|d| if extent > 0.0 { d / extent } else { 0.0 })
        .collect();

    let to_box = if cycle && full_len > 0.0 {
        let k = extent / full_len;
        (
            from_box.0 + (to_box.0 - from_box.0) * k,
            from_box.1 + (to_box.1 - from_box.1) * k,
        )
    } else {
        to_box
    };

    let colors = stops
        .iter()
        .map(|s| color_token_to_rgba(&s.color))
        .collect();

    ShaderSpec::LinearGradient {
        from: box_.to_device(from_box.0, from_box.1),
        to: box_.to_device(to_box.0, to_box.1),
        stops: positions,
        colors,
        tile_mode,
        local_matrix: None,
        interpolate_premul: true,
    }
}

fn farthest_corner(cx: f32, cy: f32, w: f32, h: f32) -> f32 {
    let d = |x: f32, y: f32| ((cx - x).powi(2) + (cy - y).powi(2)).sqrt();
    d(0.0, 0.0).max(d(w, 0.0)).max(d(0.0, h)).max(d(w, h))
}

fn closest_corner(cx: f32, cy: f32, w: f32, h: f32) -> f32 {
    let d = |x: f32, y: f32| ((cx - x).powi(2) + (cy - y).powi(2)).sqrt();
    d(0.0, 0.0).min(d(w, 0.0)).min(d(0.0, h)).min(d(w, h))
}

fn circle_percent_reference(w: f32, h: f32) -> f32 {
    (w * w + h * h).sqrt() / 2.0
}

fn resolve_radii(box_: GradientBox, cx: f32, cy: f32, params: &RadialParams) -> (f32, f32) {
    let w = box_.w;
    let h = box_.h;
    if let Some([a, b]) = params.radii {
        return match params.shape {
            RadialShape::Circle => {
                let r_ref = circle_percent_reference(w, h);
                (a.resolve(r_ref), b.resolve(r_ref))
            }
            RadialShape::Ellipse => (a.resolve(w), b.resolve(h)),
        };
    }

    let dcx = cx.max(w - cx);
    let dcy = cy.max(h - cy);
    let scx = cx.min(w - cx);
    let scy = cy.min(h - cy);
    match params.shape {
        RadialShape::Circle => {
            let r = match params.extent {
                RadialExtent::FarthestCorner => farthest_corner(cx, cy, w, h),
                RadialExtent::ClosestCorner => closest_corner(cx, cy, w, h),
                RadialExtent::FarthestSide => dcx.max(dcy),
                RadialExtent::ClosestSide => scx.min(scy),
            };
            (r, r)
        }
        RadialShape::Ellipse => match params.extent {
            RadialExtent::FarthestCorner => (dcx * SQRT_2, dcy * SQRT_2),
            RadialExtent::ClosestCorner => (scx * SQRT_2, scy * SQRT_2),
            RadialExtent::FarthestSide => (dcx, dcy),
            RadialExtent::ClosestSide => (scx, scy),
        },
    }
}

pub(crate) fn build_radial_gradient(
    box_: GradientBox,
    params: &RadialParams,
    stops: &[GradientStop],
    repeat: bool,
) -> ShaderSpec {
    let cx = params.center[0] * box_.w;
    let cy = params.center[1] * box_.h;
    let (rx, ry) = resolve_radii(box_, cx, cy, params);
    let ref_len = if rx > 0.0 { rx } else { ry };

    let dev = stop_device_positions(stops, ref_len);
    let tile_mode = if repeat {
        TileMode::Repeat
    } else {
        TileMode::Clamp
    };

    let extent = if repeat {
        let period = dev.iter().cloned().fold(0.0_f32, f32::max);
        if period > 0.0 { period } else { ref_len }
    } else {
        ref_len
    };
    let positions: Vec<f32> = dev
        .iter()
        .map(|d| if extent > 0.0 { d / extent } else { 0.0 })
        .collect();
    let colors = stops
        .iter()
        .map(|s| color_token_to_rgba(&s.color))
        .collect();

    let m = [rx, 0.0, box_.ox + cx, 0.0, ry, box_.oy + cy, 0.0, 0.0, 1.0];

    ShaderSpec::RadialGradient {
        center: [0.0, 0.0],
        radius: 1.0,
        stops: positions,
        colors,
        tile_mode,
        local_matrix: Some(m),
        interpolate_premul: true,
        focal: None,
    }
}

fn build_sweep_gradient(
    angle_deg: Option<f32>,
    center_ratio: [f32; 2],
    stops: &[GradientStop],
    repeat: bool,
    tile_mode: TileMode,
    box_: GradientBox,
) -> ShaderSpec {
    let start = angle_deg.unwrap_or(0.0) - 90.0;
    let dev = stop_device_positions(stops, 1.0);
    let extent = if repeat {
        let period = dev.iter().cloned().fold(0.0_f32, f32::max);
        if period > 0.0 { period } else { 1.0 }
    } else {
        1.0
    };
    let positions: Vec<f32> = dev
        .iter()
        .map(|d| if extent > 0.0 { d / extent } else { 0.0 })
        .collect();
    let colors = stops
        .iter()
        .map(|s| color_token_to_rgba(&s.color))
        .collect();
    ShaderSpec::SweepGradient {
        center: box_.to_device(center_ratio[0] * box_.w, center_ratio[1] * box_.h),
        start_angle_deg: start,
        end_angle_deg: start + 360.0 * extent,
        stops: positions,
        colors,
        tile_mode,
        interpolate_premul: true,
    }
}

pub(crate) fn arbitrary_gradient_to_shader_spec(
    gradient: &ArbitraryGradient,
    rect: Rect,
) -> ShaderSpec {
    match gradient {
        ArbitraryGradient::LinearGradient {
            angle_deg,
            direction,
            stops,
            size,
            repeat,
            size_pct,
            position,
            position_px,
            ..
        } => {
            let size = if position.is_some() || position_px.is_some() {
                None
            } else {
                match (size_pct, size) {
                    (Some([sx, sy]), _) => {
                        Some([rect.width() as f32 * sx, rect.height() as f32 * sy])
                    }
                    (None, Some(s)) => Some(*s),
                    _ => None,
                }
            };
            let box_ = match size {
                Some(s) => GradientBox::with_size(&rect, s),
                None => GradientBox::from_rect(&rect),
            };
            let tile_mode = if *repeat || size.is_some() {
                TileMode::Repeat
            } else {
                TileMode::Clamp
            };
            build_linear_gradient(*angle_deg, *direction, stops, *repeat, tile_mode, box_)
        }
        ArbitraryGradient::RadialGradient {
            center,
            stops,
            size,
            size_pct,
            repeat,
            shape,
            radii,
            extent,
            ..
        } => {
            let size = match (size_pct, size) {
                (Some([sx, sy]), _) => Some([rect.width() as f32 * sx, rect.height() as f32 * sy]),
                (None, Some(s)) => Some(*s),
                _ => None,
            };
            let box_ = match size {
                Some(s) => GradientBox::with_size(&rect, s),
                None => GradientBox::from_rect(&rect),
            };
            let params = RadialParams {
                center: *center,
                shape: *shape,
                radii: *radii,
                extent: *extent,
            };
            build_radial_gradient(box_, &params, stops, *repeat)
        }
        ArbitraryGradient::ConicGradient {
            angle_deg,
            center,
            stops,
            size,
            repeat,
        } => {
            let box_ = match size {
                Some(s) => GradientBox::with_size(&rect, *s),
                None => GradientBox::from_rect(&rect),
            };
            let tile_mode = if *repeat || size.is_some() {
                TileMode::Repeat
            } else {
                TileMode::Clamp
            };
            build_sweep_gradient(
                *angle_deg,
                center.unwrap_or([0.5, 0.5]),
                stops,
                *repeat,
                tile_mode,
                box_,
            )
        }
        ArbitraryGradient::Turbulence {
            base_frequency,
            num_octaves,
            seed,
            size,
        } => {
            let tile = size.unwrap_or([rect.width() as f32, rect.height() as f32]);
            ShaderSpec::Turbulence {
                base_frequency: [*base_frequency, *base_frequency],
                num_octaves: *num_octaves,
                seed: *seed,
                tile: Some(tile),
                origin: [rect.x0 as f32, rect.y0 as f32],
            }
        }
    }
}

