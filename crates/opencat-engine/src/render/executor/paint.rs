use opencat_core::canvas::paint::{
    BlendMode, BlurStyle, ColorFilterSpec, FillSpec, FilterChainSpec, FilterInput, FilterPrimKind,
    ImageFilterSpec, LightSpec, MaskFilterSpec, PaintSpec, PaintStyle, PathEffectSpec, ShaderSpec,
    StrokeCap, StrokeJoin, TileMode, TransferFn,
};
use skia_safe::image::BitDepth;
use skia_safe::{
    BlendMode as SkBlendMode, BlurStyle as SkBlurStyle, Color, ColorChannel,
    ColorFilter, FilterMode, Image, ImageFilter, MaskFilter, Matrix,
    MipmapMode, Paint, PaintStyle as SkPaintStyle, PathEffect, PictureRecorder, SamplingOptions,
    Shader, TileMode as SkTileMode, color_filters, gradient, image_filters, scalar, shaders,
    surfaces,
};

thread_local! {
    static FILTER_IMAGES: std::cell::RefCell<Option<std::collections::HashMap<u32, Image>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn set_filter_images(images: std::collections::HashMap<u32, Image>) {
    FILTER_IMAGES.with(|c| *c.borrow_mut() = Some(images));
}

pub(crate) fn clear_filter_images() {
    FILTER_IMAGES.with(|c| *c.borrow_mut() = None);
}

fn filter_image(subtree: u32) -> Option<Image> {
    FILTER_IMAGES.with(|c| c.borrow().as_ref()?.get(&subtree).cloned())
}

pub fn paint_from_spec(spec: &PaintSpec) -> Paint {
    let mut paint = Paint::default();
    paint.set_anti_alias(spec.anti_alias);
    paint.set_blend_mode(convert_blend_mode(spec.blend_mode));

    match spec.style {
        PaintStyle::Fill => {
            paint.set_style(SkPaintStyle::Fill);
            apply_fill(&mut paint, &spec.fill);
        }
        PaintStyle::Stroke => {
            paint.set_style(SkPaintStyle::Stroke);
            if let Some(ref stroke) = spec.stroke {
                paint.set_stroke_width(stroke.width);
                paint.set_stroke_cap(convert_stroke_cap(stroke.cap));
                paint.set_stroke_join(convert_stroke_join(stroke.join));
                paint.set_stroke_miter(stroke.miter_limit);
            }
            apply_fill(&mut paint, &spec.fill);
        }
    }

    if let Some(ref filter) = spec.image_filter {
        if let Some(imf) = build_skia_image_filter(filter) {
            paint.set_image_filter(Some(imf));
        }
    }
    if let Some(ref filter) = spec.color_filter {
        if let Some(cf) = build_color_filter(filter) {
            paint.set_color_filter(Some(cf));
        }
    }
    if let Some(ref mask) = spec.mask_filter {
        if let Some(mf) = build_mask_filter(mask) {
            paint.set_mask_filter(Some(mf));
        }
    }
    if let Some(ref effect) = spec.path_effect {
        if let Some(pe) = build_path_effect(effect) {
            paint.set_path_effect(Some(pe));
        }
    }

    paint
}

fn apply_fill(paint: &mut Paint, fill: &FillSpec) {
    match fill {
        FillSpec::Solid(color) => {
            paint.set_shader(None);
            paint.set_color(float4_to_color(*color));
        }
        FillSpec::Shader(shader_spec) => {
            if let Some(shader) = build_skia_shader(shader_spec) {
                paint.set_shader(shader);
            }
        }
    }
}

fn float4_to_color(c: [f32; 4]) -> Color {
    Color::from_argb(
        (c[3].clamp(0.0, 1.0) * 255.0) as u8,
        (c[0].clamp(0.0, 1.0) * 255.0) as u8,
        (c[1].clamp(0.0, 1.0) * 255.0) as u8,
        (c[2].clamp(0.0, 1.0) * 255.0) as u8,
    )
}

fn float4_to_color4f(c: [f32; 4]) -> skia_safe::Color4f {
    skia_safe::Color4f::new(
        c[0].clamp(0.0, 1.0),
        c[1].clamp(0.0, 1.0),
        c[2].clamp(0.0, 1.0),
        c[3].clamp(0.0, 1.0),
    )
}


pub(crate) fn convert_blend_mode(m: BlendMode) -> SkBlendMode {
    match m {
        BlendMode::Clear => SkBlendMode::Clear,
        BlendMode::Src => SkBlendMode::Src,
        BlendMode::Dst => SkBlendMode::Dst,
        BlendMode::SrcOver => SkBlendMode::SrcOver,
        BlendMode::DstOver => SkBlendMode::DstOver,
        BlendMode::SrcIn => SkBlendMode::SrcIn,
        BlendMode::DstIn => SkBlendMode::DstIn,
        BlendMode::SrcOut => SkBlendMode::SrcOut,
        BlendMode::DstOut => SkBlendMode::DstOut,
        BlendMode::SrcATop => SkBlendMode::SrcATop,
        BlendMode::DstATop => SkBlendMode::DstATop,
        BlendMode::Xor => SkBlendMode::Xor,
        BlendMode::Plus => SkBlendMode::Plus,
        BlendMode::Modulate => SkBlendMode::Modulate,
        BlendMode::Screen => SkBlendMode::Screen,
        BlendMode::Overlay => SkBlendMode::Overlay,
        BlendMode::Darken => SkBlendMode::Darken,
        BlendMode::Lighten => SkBlendMode::Lighten,
        BlendMode::ColorDodge => SkBlendMode::ColorDodge,
        BlendMode::ColorBurn => SkBlendMode::ColorBurn,
        BlendMode::HardLight => SkBlendMode::HardLight,
        BlendMode::SoftLight => SkBlendMode::SoftLight,
        BlendMode::Difference => SkBlendMode::Difference,
        BlendMode::Exclusion => SkBlendMode::Exclusion,
        BlendMode::Multiply => SkBlendMode::Multiply,
        BlendMode::Hue => SkBlendMode::Hue,
        BlendMode::Saturation => SkBlendMode::Saturation,
        BlendMode::Color => SkBlendMode::Color,
        BlendMode::Luminosity => SkBlendMode::Luminosity,
    }
}


fn convert_stroke_cap(c: StrokeCap) -> skia_safe::paint::Cap {
    match c {
        StrokeCap::Butt => skia_safe::paint::Cap::Butt,
        StrokeCap::Round => skia_safe::paint::Cap::Round,
        StrokeCap::Square => skia_safe::paint::Cap::Square,
    }
}

fn convert_stroke_join(j: StrokeJoin) -> skia_safe::paint::Join {
    match j {
        StrokeJoin::Miter => skia_safe::paint::Join::Miter,
        StrokeJoin::Round => skia_safe::paint::Join::Round,
        StrokeJoin::Bevel => skia_safe::paint::Join::Bevel,
    }
}


fn convert_tile_mode(t: TileMode) -> SkTileMode {
    match t {
        TileMode::Clamp => SkTileMode::Clamp,
        TileMode::Repeat => SkTileMode::Repeat,
        TileMode::Mirror => SkTileMode::Mirror,
        TileMode::Decal => SkTileMode::Decal,
    }
}


fn convert_blur_style(s: BlurStyle) -> SkBlurStyle {
    match s {
        BlurStyle::Normal => SkBlurStyle::Normal,
        BlurStyle::Inner => SkBlurStyle::Inner,
        BlurStyle::Solid => SkBlurStyle::Solid,
        BlurStyle::Outer => SkBlurStyle::Outer,
    }
}


pub(crate) fn build_gradient<'a>(
    colors4f: &'a [skia_safe::Color4f],
    positions: &'a [scalar],
    tile_mode: SkTileMode,
    interpolate_premul: bool,
) -> gradient::Gradient<'a> {
    let grad_colors = gradient::Colors::new(colors4f, Some(positions), tile_mode, None);
    let grad_interp = if interpolate_premul {
        gradient::Interpolation {
            in_premul: gradient::interpolation::InPremul::Yes,
            color_space: gradient::interpolation::ColorSpace::Destination,
            hue_method: gradient::interpolation::HueMethod::Shorter,
        }
    } else {
        gradient::Interpolation::default()
    };
    gradient::Gradient::new(grad_colors, grad_interp)
}

fn to_color4f(colors: &[[f32; 4]]) -> Vec<skia_safe::Color4f> {
    colors
        .iter()
        .map(|c| skia_safe::Color4f::from(float4_to_color(*c)))
        .collect()
}

fn build_skia_shader(spec: &ShaderSpec) -> Option<Shader> {
    match spec {
        ShaderSpec::LinearGradient {
            from,
            to,
            stops,
            colors,
            tile_mode,
            local_matrix,
            interpolate_premul,
        } => {
            let matrix = local_matrix.as_ref().map(skia_matrix_from_row_major);
            let colors4f = to_color4f(colors);
            let grad = build_gradient(
                &colors4f,
                stops.as_slice(),
                convert_tile_mode(*tile_mode),
                *interpolate_premul,
            );
            gradient::shaders::linear_gradient(
                ((from[0], from[1]), (to[0], to[1])),
                &grad,
                matrix.as_ref(),
            )
        }
        ShaderSpec::RadialGradient {
            center,
            radius,
            stops,
            colors,
            tile_mode,
            local_matrix,
            interpolate_premul,
            focal,
        } => {
            let matrix = local_matrix.as_ref().map(skia_matrix_from_row_major);
            let colors4f = to_color4f(colors);
            let grad = build_gradient(
                &colors4f,
                stops.as_slice(),
                convert_tile_mode(*tile_mode),
                *interpolate_premul,
            );
            if let Some([fx, fy, fr]) = focal {
                return gradient::shaders::two_point_conical_gradient(
                    ((*fx, *fy), *fr),
                    ((center[0], center[1]), *radius),
                    &grad,
                    matrix.as_ref(),
                );
            }
            gradient::shaders::radial_gradient(
                ((center[0], center[1]), *radius),
                &grad,
                matrix.as_ref(),
            )
        }
        ShaderSpec::SweepGradient {
            center,
            start_angle_deg,
            end_angle_deg,
            stops,
            colors,
            tile_mode,
            interpolate_premul,
        } => {
            let colors4f = to_color4f(colors);
            let grad = build_gradient(
                &colors4f,
                stops.as_slice(),
                convert_tile_mode(*tile_mode),
                *interpolate_premul,
            );
            gradient::shaders::sweep_gradient(
                (center[0], center[1]),
                (*start_angle_deg, *end_angle_deg),
                &grad,
                None,
            )
        }
        ShaderSpec::Turbulence {
            base_frequency,
            num_octaves,
            seed,
            tile,
            origin,
        } => {
            let noise = shaders::fractal_noise(
                (base_frequency[0], base_frequency[1]),
                *num_octaves as usize,
                *seed as scalar,
                None,
            )?;
            let Some([tw, th]) = tile.map(|t| [t[0].round() as i32, t[1].round() as i32]) else {
                return None;
            };
            if tw <= 0 || th <= 0 {
                return None;
            }
            let mut tile_surface = surfaces::raster_n32_premul((tw, th))?;
            let mut fill = Paint::default();
            fill.set_shader(noise);
            fill.set_color_filter(color_filters::linear_to_srgb_gamma());
            tile_surface.canvas().draw_paint(&fill);
            let image = tile_surface.image_snapshot();
            let matrix = Matrix::translate((origin[0], origin[1]));
            image.to_shader(
                (SkTileMode::Repeat, SkTileMode::Repeat),
                SamplingOptions::new(FilterMode::Nearest, MipmapMode::None),
                &matrix,
            )
        }
    }
}

fn skia_matrix_from_row_major(m: &[f32; 9]) -> skia_safe::Matrix {
    skia_safe::Matrix::new_all(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8])
}


pub(crate) fn build_skia_image_filter(spec: &ImageFilterSpec) -> Option<ImageFilter> {
    match spec {
        ImageFilterSpec::Blur {
            sigma_x,
            sigma_y,
            crop_rect,
            decal,
        } => {
            let crop = crop_rect.as_ref().map(|r| {
                skia_safe::Rect::from_xywh(
                    r.x0 as f32,
                    r.y0 as f32,
                    r.width() as f32,
                    r.height() as f32,
                )
            });
            let tile = if *decal {
                SkTileMode::Decal
            } else {
                SkTileMode::Clamp
            };
            image_filters::blur(
                (*sigma_x, *sigma_y),
                tile,
                None,
                crop.map(image_filters::CropRect::from),
            )
        }
        ImageFilterSpec::DropShadow {
            dx,
            dy,
            sigma_x,
            sigma_y,
            color,
            keep_content,
        } => {
            let c = float4_to_color(*color);
            if *keep_content {
                image_filters::drop_shadow(
                    (*dx, *dy),
                    (*sigma_x, *sigma_y),
                    c,
                    None::<skia_safe::ColorSpace>,
                    None::<ImageFilter>,
                    None::<image_filters::CropRect>,
                )
            } else {
                image_filters::drop_shadow_only(
                    (*dx, *dy),
                    (*sigma_x, *sigma_y),
                    c,
                    None::<skia_safe::ColorSpace>,
                    None::<ImageFilter>,
                    None::<image_filters::CropRect>,
                )
            }
        }
        ImageFilterSpec::ColorFilter(cf) => {
            if let Some(skia_cf) = build_color_filter(cf) {
                image_filters::color_filter(
                    skia_cf,
                    None::<ImageFilter>,
                    None::<image_filters::CropRect>,
                )
            } else {
                None
            }
        }
        ImageFilterSpec::Compose(outer, inner) => {
            let out = build_skia_image_filter(outer)?;
            let inn = build_skia_image_filter(inner)?;
            image_filters::compose(out, inn)
        }
        ImageFilterSpec::Chain(chains) => build_filter_chains(chains),
    }
}


const SOURCE_ALPHA_MATRIX: [f32; 20] = [
    0.0, 0.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0, 0.0,
];

fn build_filter_chain(chain: &FilterChainSpec) -> Option<ImageFilter> {
    build_filter_prim(chain, chain.output as usize, true)
}

fn build_filter_chains(chains: &[FilterChainSpec]) -> Option<ImageFilter> {
    let mut iter = chains.iter().rev();
    let mut acc = build_filter_chain(iter.next()?)?;
    for chain in iter {
        acc = image_filters::compose(acc, build_filter_chain(chain)?)?;
    }
    Some(acc)
}

fn build_filter_input(
    chain: &FilterChainSpec,
    input: &FilterInput,
    want_srgb: bool,
) -> Option<ImageFilter> {
    let source_crop = || -> Option<ImageFilter> {
        chain.source_crop.map(|r| {
            image_filters::crop(
                skia_safe::Rect::new(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32),
                SkTileMode::Decal,
                None::<ImageFilter>,
            )
        })?
    };
    match input {
        FilterInput::SourceGraphic => {
            let f = source_crop();
            if want_srgb {
                f
            } else {
                image_filters::color_filter(
                    color_filters::srgb_to_linear_gamma(),
                    f,
                    None::<image_filters::CropRect>,
                )
            }
        }
        FilterInput::SourceAlpha => {
            let f = image_filters::color_filter(
                color_filters::matrix_row_major(&SOURCE_ALPHA_MATRIX, None),
                source_crop(),
                None::<image_filters::CropRect>,
            )
            .unwrap();
            if want_srgb {
                Some(f)
            } else {
                image_filters::color_filter(
                    color_filters::srgb_to_linear_gamma(),
                    f,
                    None::<image_filters::CropRect>,
                )
            }
        }
        FilterInput::Prim(i) => build_filter_prim(chain, *i as usize, want_srgb),
    }
}

fn tile_input_region(
    chain: &FilterChainSpec,
    input: &FilterInput,
) -> Option<opencat_core::canvas::Rect> {
    match input {
        FilterInput::Prim(i) => {
            let ip = chain.primitives.get(*i as usize)?;
            match &ip.kind {
                FilterPrimKind::Offset { input, .. } => tile_input_region(chain, input),
                _ => ip.crop,
            }
        }
        _ => chain.source_crop,
    }
}

fn clamped_crop(
    chain: &FilterChainSpec,
    p: &opencat_core::canvas::paint::FilterPrimSpec,
) -> Option<opencat_core::canvas::Rect> {
    let mut c = p.crop?;
    if let Some(rc) = chain.source_crop {
        c.x0 = c.x0.max(rc.x0);
        c.y0 = c.y0.max(rc.y0);
        c.x1 = c.x1.min(rc.x1);
        c.y1 = c.y1.min(rc.y1);
    }
    if c.x1 <= c.x0 || c.y1 <= c.y0 {
        return None;
    }
    Some(c)
}

fn chain_crop_rect(
    chain: &FilterChainSpec,
    p: &opencat_core::canvas::paint::FilterPrimSpec,
) -> Option<image_filters::CropRect> {
    let c = clamped_crop(chain, p);
    let rect = c
        .map(|c| skia_safe::Rect::new(c.x0 as f32, c.y0 as f32, c.x1 as f32, c.y1 as f32))
        .unwrap_or_else(|| skia_safe::Rect::new(0.0, 0.0, 0.0, 0.0));
    Some(image_filters::CropRect::from(rect))
}

fn build_filter_prim(chain: &FilterChainSpec, idx: usize, out_srgb: bool) -> Option<ImageFilter> {
    let p = chain.primitives.get(idx)?;
    let crop = chain_crop_rect(chain, p);
    let input_of =
        |i: &FilterInput| -> Option<ImageFilter> { build_filter_input(chain, i, p.srgb) };
    let mut native_srgb = p.srgb;
    let inner: Option<ImageFilter> = match &p.kind {
        FilterPrimKind::Blend { mode, in1, in2 } => image_filters::blend(
            convert_blend_mode(*mode),
            input_of(in2),
            input_of(in1),
            crop,
        ),
        FilterPrimKind::ColorMatrix { row_major, input } => {
            image_filters::color_filter(
                color_filters::matrix_row_major(row_major, None),
                input_of(input),
                crop,
            )
        }
        FilterPrimKind::ComponentTransfer { fns, input } => {
            let conv = |f: &TransferFn| -> Option<[u8; 256]> {
                match f {
                    TransferFn::Identity => None,
                    other => Some(transfer_table(other)),
                }
            };
            let cf = color_filters::table_argb(
                conv(&fns[3]).as_ref(),
                conv(&fns[0]).as_ref(),
                conv(&fns[1]).as_ref(),
                conv(&fns[2]).as_ref(),
            )?;
            image_filters::color_filter(cf, input_of(input), crop)
        }
        FilterPrimKind::Composite { op, k, in1, in2 } => {
            let bg = input_of(in2);
            let fg = input_of(in1);
            match op {
                0 => image_filters::blend(SkBlendMode::SrcOver, bg, fg, crop),
                1 => image_filters::blend(SkBlendMode::SrcIn, bg, fg, crop),
                2 => image_filters::blend(SkBlendMode::SrcOut, bg, fg, crop),
                3 => image_filters::blend(SkBlendMode::SrcATop, bg, fg, crop),
                4 => image_filters::blend(SkBlendMode::Xor, bg, fg, crop),
                5 => image_filters::blend(SkBlendMode::Plus, bg, fg, crop),
                6 => image_filters::arithmetic(k[0], k[1], k[2], k[3], true, bg, fg, crop),
                _ => return None,
            }
        }
        FilterPrimKind::ConvolveMatrix {
            order,
            kernel,
            divisor,
            bias,
            target,
            kernel_unit_length: _,
            edge,
            preserve_alpha,
            input,
        } => {
            let tile = match edge {
                1 => SkTileMode::Clamp,
                2 => SkTileMode::Repeat,
                _ => SkTileMode::Decal,
            };
            image_filters::matrix_convolution(
                (order.0 as i32, order.1 as i32),
                kernel,
                1.0 / divisor,
                *bias * 255.0,
                (target.0, target.1),
                tile,
                !*preserve_alpha,
                input_of(input),
                crop,
            )
        }
        FilterPrimKind::DiffuseLighting {
            surface_scale,
            diffuse_constant,
            lighting_color,
            light,
            input,
        } => {
            let c = float4_to_color(*lighting_color);
            match light {
                LightSpec::Distant { azimuth, elevation } => image_filters::distant_lit_diffuse(
                    light_direction(*azimuth, *elevation),
                    c,
                    *surface_scale,
                    *diffuse_constant,
                    input_of(input),
                    crop,
                ),
                LightSpec::Point { x, y, z } => image_filters::point_lit_diffuse(
                    (*x, *y, *z),
                    c,
                    *surface_scale,
                    *diffuse_constant,
                    input_of(input),
                    crop,
                ),
                LightSpec::Spot {
                    x,
                    y,
                    z,
                    points_at_x,
                    points_at_y,
                    points_at_z,
                    specular_exponent,
                    limiting_cone_angle,
                } => {
                    image_filters::spot_lit_diffuse(
                        (*x, *y, *z),
                        (*points_at_x, *points_at_y, *points_at_z),
                        *specular_exponent,
                        *limiting_cone_angle,
                        c,
                        *surface_scale,
                        *diffuse_constant,
                        input_of(input),
                        crop,
                    )
                }
            }
        }
        FilterPrimKind::DisplacementMap {
            x_channel,
            y_channel,
            scale,
            input,
            in2,
        } => image_filters::displacement_map(
            (channel_selector(*x_channel), channel_selector(*y_channel)),
            *scale,
            input_of(in2),
            input_of(input),
            crop,
        ),
        FilterPrimKind::DropShadow {
            dx,
            dy,
            sigma_x,
            sigma_y,
            color,
            input,
        } => image_filters::drop_shadow(
            (*dx, *dy),
            (*sigma_x, *sigma_y),
            float4_to_color4f(*color),
            None::<skia_safe::ColorSpace>,
            input_of(input),
            crop,
        ),
        FilterPrimKind::Flood { color } => {
            native_srgb = true;
            image_filters::shader(shaders::color(float4_to_color(*color)), crop)
        }
        FilterPrimKind::GaussianBlur {
            sigma_x,
            sigma_y,
            input,
        } => image_filters::blur(
            (*sigma_x, *sigma_y),
            SkTileMode::Decal,
            input_of(input),
            crop,
        ),
        FilterPrimKind::Merge { inputs } => image_filters::merge(
            inputs.iter().map(|i| build_filter_input(chain, i, p.srgb)),
            crop,
        ),
        FilterPrimKind::Morphology {
            erode,
            radius_x,
            radius_y,
            input,
        } => {
            let f = if *erode {
                image_filters::erode((*radius_x, *radius_y), input_of(input), crop)
            } else {
                image_filters::dilate((*radius_x, *radius_y), input_of(input), crop)
            };
            f
        }
        FilterPrimKind::Offset { dx, dy, input } => {
            image_filters::offset((*dx, *dy), input_of(input), crop)
        }
        FilterPrimKind::SpecularLighting {
            surface_scale,
            specular_constant,
            specular_exponent,
            lighting_color,
            light,
            input,
        } => {
            let c = float4_to_color(*lighting_color);
            match light {
                LightSpec::Distant { azimuth, elevation } => image_filters::distant_lit_specular(
                    light_direction(*azimuth, *elevation),
                    c,
                    *surface_scale,
                    *specular_constant,
                    *specular_exponent,
                    input_of(input),
                    crop,
                ),
                LightSpec::Point { x, y, z } => image_filters::point_lit_specular(
                    (*x, *y, *z),
                    c,
                    *surface_scale,
                    *specular_constant,
                    *specular_exponent,
                    input_of(input),
                    crop,
                ),
                LightSpec::Spot {
                    x,
                    y,
                    z,
                    points_at_x,
                    points_at_y,
                    points_at_z,
                    specular_exponent: spot_exponent,
                    limiting_cone_angle,
                } => {
                    image_filters::spot_lit_specular(
                        (*x, *y, *z),
                        (*points_at_x, *points_at_y, *points_at_z),
                        *spot_exponent,
                        *limiting_cone_angle,
                        c,
                        *surface_scale,
                        *specular_constant,
                        *specular_exponent,
                        input_of(input),
                        crop,
                    )
                }
            }
        }
        FilterPrimKind::Tile { input } => {
            let src = tile_input_region(chain, input)?;
            let region = chain.source_crop?;
            let touches = src.x0 < region.x1
                && region.x0 < src.x1
                && src.y0 < region.y1
                && region.y0 < src.y1;
            if !touches {
                return Some(image_filters::crop(
                    skia_safe::Rect::new(0.0, 0.0, 0.0, 0.0),
                    SkTileMode::Decal,
                    None::<ImageFilter>,
                )?);
            }
            let w = ((src.x1 - src.x0).ceil() as i32).max(1);
            let h = ((src.y1 - src.y0).ceil() as i32).max(1);
            let mut recorder = PictureRecorder::new();
            {
                let cull = skia_safe::Rect::new(
                    src.x0 as f32,
                    src.y0 as f32,
                    src.x1 as f32,
                    src.y1 as f32,
                );
                let c = recorder.begin_recording(cull, false);
                let mut paint = Paint::default();
                paint.set_image_filter(input_of(input));
                c.draw_paint(&paint);
            }
            let picture = recorder.finish_recording_as_picture(None)?;
            let img = skia_safe::images::deferred_from_picture(
                picture,
                (w, h),
                Some(&Matrix::translate((-(src.x0 as f32), -(src.y0 as f32)))),
                None::<&Paint>,
                BitDepth::U8,
                Some(skia_safe::ColorSpace::new_srgb()),
                None,
            )?;
            let matrix = Matrix::translate((src.x0 as f32, src.y0 as f32));
            let shader = img.to_shader(
                (SkTileMode::Repeat, SkTileMode::Repeat),
                SamplingOptions::new(FilterMode::Nearest, MipmapMode::None),
                Some(&matrix),
            )?;
            image_filters::shader(shader, crop)
        }
        FilterPrimKind::Image { subtree } => {
            let region = chain.source_crop?;
            let img = filter_image(*subtree)?;
            native_srgb = true;
            let dst = skia_safe::Rect::from_xywh(
                region.x0 as f32,
                region.y0 as f32,
                (region.x1 - region.x0) as f32,
                (region.y1 - region.y0) as f32,
            );
            let f = image_filters::image(
                img,
                None::<&skia_safe::Rect>,
                Some(&dst),
                Some(SamplingOptions::new(FilterMode::Nearest, MipmapMode::None)),
            )?;
            match p.crop {
                Some(r) => image_filters::crop(
                    skia_safe::Rect::new(r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32),
                    SkTileMode::Decal,
                    f,
                ),
                None => Some(f),
            }
        }
        FilterPrimKind::Turbulence {
            fractal,
            base_frequency,
            num_octaves,
            seed,
            stitch,
        } => {
            let region = chain.source_crop?;
            let (mut fx, mut fy) = (base_frequency[0] as f64, base_frequency[1] as f64);
            if *stitch {
                if fx != 0.0 {
                    let w = region.width();
                    let lo = (w * fx).floor() / w;
                    let hi = (w * fx).ceil() / w;
                    fx = if fx / lo < hi / fx { lo } else { hi };
                }
                if fy != 0.0 {
                    let h = region.height();
                    let lo = (h * fy).floor() / h;
                    let hi = (h * fy).ceil() / h;
                    fy = if fy / lo < hi / fy { lo } else { hi };
                }
            }
            let sh = if *fractal {
                shaders::fractal_noise(
                    (fx as scalar, fy as scalar),
                    *num_octaves as usize,
                    *seed,
                    None,
                )
            } else {
                shaders::turbulence(
                    (fx as scalar, fy as scalar),
                    *num_octaves as usize,
                    *seed,
                    None,
                )
            }?;
            image_filters::shader(sh, crop)
        }
    };
    let inner = inner?;
    if native_srgb == out_srgb {
        Some(inner)
    } else if out_srgb {
        image_filters::color_filter(color_filters::linear_to_srgb_gamma(), inner, crop)
    } else {
        image_filters::color_filter(color_filters::srgb_to_linear_gamma(), inner, crop)
    }
}

fn light_direction(azimuth: f32, elevation: f32) -> (scalar, scalar, scalar) {
    let (az, el) = (azimuth.to_radians(), elevation.to_radians());
    (az.cos() * el.cos(), az.sin() * el.cos(), el.sin())
}

fn channel_selector(c: u8) -> ColorChannel {
    match c {
        0 => ColorChannel::R,
        1 => ColorChannel::G,
        2 => ColorChannel::B,
        _ => ColorChannel::A,
    }
}

fn transfer_table(f: &TransferFn) -> [u8; 256] {
    let mut t = [0u8; 256];
    for (i, out) in t.iter_mut().enumerate() {
        let x = i as f32 / 255.0;
        let v = match f {
            TransferFn::Identity => x,
            TransferFn::Table(v) => {
                if v.len() < 2 {
                    v.first().copied().unwrap_or(x)
                } else {
                    let k = (x * (v.len() - 1) as f32).floor() as usize;
                    let k = k.min(v.len() - 2);
                    let frac = x * (v.len() - 1) as f32 - k as f32;
                    v[k] + (v[k + 1] - v[k]) * frac
                }
            }
            TransferFn::Discrete(v) => {
                if v.is_empty() {
                    x
                } else {
                    let k = (x * v.len() as f32).floor() as usize;
                    v[k.min(v.len() - 1)]
                }
            }
            TransferFn::Linear { slope, intercept } => slope * x + intercept,
            TransferFn::Gamma {
                amplitude,
                exponent,
                offset,
            } => amplitude * x.powf(*exponent) + offset,
        };
        *out = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    t
}


fn build_color_filter(spec: &ColorFilterSpec) -> Option<ColorFilter> {
    match spec {
        ColorFilterSpec::Matrix(matrix) => Some(color_filters::matrix_row_major(matrix, None)),
        ColorFilterSpec::BlendColor { color, mode } => {
            color_filters::blend(float4_to_color(*color), convert_blend_mode(*mode))
        }
        ColorFilterSpec::LinearToSrgbGamma => Some(color_filters::linear_to_srgb_gamma()),
        ColorFilterSpec::SrgbToLinearGamma => Some(color_filters::srgb_to_linear_gamma()),
    }
}


fn build_mask_filter(spec: &MaskFilterSpec) -> Option<MaskFilter> {
    match spec {
        MaskFilterSpec::Blur {
            sigma,
            style,
            respect_ctm,
        } => MaskFilter::blur(convert_blur_style(*style), *sigma, *respect_ctm),
    }
}


fn build_path_effect(spec: &PathEffectSpec) -> Option<PathEffect> {
    match spec {
        PathEffectSpec::Dash { intervals, phase } => PathEffect::dash(intervals, *phase),
    }
}
