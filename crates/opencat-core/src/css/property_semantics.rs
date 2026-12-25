
use crate::style::Transform;

#[derive(Clone, Copy)]
enum ArgVal {
    Px(f32),
    Pct(f32),
    Deg(f32),
}

fn parse_arg(part: &str) -> Option<ArgVal> {
    let s = part.trim();
    let (bare, val) = if let Some(p) = s.strip_suffix('%') {
        (s, p.parse::<f32>().ok().map(ArgVal::Pct))
    } else if let Some(p) = s.strip_suffix("deg") {
        (s, p.parse::<f32>().ok().map(ArgVal::Deg))
    } else if let Some(p) = s.strip_suffix("px") {
        (s, p.parse::<f32>().ok().map(ArgVal::Px))
    } else {
        (s, s.parse::<f32>().ok().map(ArgVal::Px))
    };
    let _ = bare;
    val
}

fn translate_component(v: Option<ArgVal>) -> (Option<f32>, Option<f32>) {
    match v {
        Some(ArgVal::Px(px)) => (Some(px), None),
        Some(ArgVal::Pct(pct)) => (None, Some(pct)),
        _ => (None, None),
    }
}

fn parse_matrix_values(raw: &str, is_3d: bool) -> Option<[f32; 16]> {
    let parts: Vec<&str> = raw.split(',').map(|p| p.trim()).collect();
    let want = if is_3d { 16 } else { 6 };
    if parts.len() != want {
        return None;
    }
    let mut v = [0.0f32; 16];
    for (i, part) in parts.iter().enumerate().take(want) {
        let value: f32 = part.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        v[i] = value;
    }
    if !is_3d {
        v = [
            v[0], v[1], 0.0, 0.0, v[2], v[3], 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, v[4], v[5], 0.0, 1.0,
        ];
    }
    Some(v)
}

pub fn parse_css_transform(text: &str) -> Vec<Transform> {
    let mut out = Vec::new();
    let mut rotate3: Option<usize> = None;
    let fold = text.contains("perspective(");
    let mut rest = text.trim();
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().to_ascii_lowercase();
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let args: Vec<ArgVal> = rest[open + 1..open + close]
            .split(',')
            .filter_map(parse_arg)
            .collect();
        let first = args.first().copied();
        let px_or = |v: Option<ArgVal>| -> f32 {
            match v {
                Some(ArgVal::Px(px)) => px,
                _ => 0.0,
            }
        };
        let deg_or = |v: Option<ArgVal>| -> f32 {
            match v {
                Some(ArgVal::Deg(d)) => d,
                Some(ArgVal::Px(px)) => px,
                _ => 0.0,
            }
        };
        match name.as_str() {
            "translate" => {
                let (x_px, x_pct) = translate_component(first);
                let (y_px, y_pct) = translate_component(args.get(1).copied());
                match (x_px, x_pct, y_px, y_pct) {
                    (Some(x), _, Some(y), _) => out.push(Transform::Translate { x, y }),
                    (Some(x), _, _, pct_y @ Some(_)) => {
                        out.push(Transform::TranslateX { value: x });
                        out.push(Transform::TranslateYPercent {
                            value: pct_y.unwrap(),
                        });
                    }
                    (_, pct_x @ Some(_), Some(y), _) => {
                        out.push(Transform::TranslateXPercent {
                            value: pct_x.unwrap(),
                        });
                        out.push(Transform::TranslateY { value: y });
                    }
                    (_, pct_x @ Some(_), _, pct_y @ Some(_)) => {
                        out.push(Transform::TranslateXPercent {
                            value: pct_x.unwrap(),
                        });
                        out.push(Transform::TranslateYPercent {
                            value: pct_y.unwrap(),
                        });
                    }
                    _ => {}
                }
            }
            "translate3d" => {
                let (x_px, x_pct) = translate_component(first);
                let (y_px, y_pct) = translate_component(args.get(1).copied());
                match (x_px, x_pct) {
                    (Some(x), _) => out.push(Transform::TranslateX { value: x }),
                    (_, Some(p)) => out.push(Transform::TranslateXPercent { value: p }),
                    _ => {}
                }
                match (y_px, y_pct) {
                    (Some(y), _) => out.push(Transform::TranslateY { value: y }),
                    (_, Some(p)) => out.push(Transform::TranslateYPercent { value: p }),
                    _ => {}
                }
                let z = px_or(args.get(2).copied());
                if z != 0.0 {
                    out.push(Transform::TranslateZ { value: z });
                }
            }
            "translatex" => match translate_component(first) {
                (Some(v), _) => out.push(Transform::TranslateX { value: v }),
                (_, Some(p)) => out.push(Transform::TranslateXPercent { value: p }),
                _ => {}
            },
            "translatey" => match translate_component(first) {
                (Some(v), _) => out.push(Transform::TranslateY { value: v }),
                (_, Some(p)) => out.push(Transform::TranslateYPercent { value: p }),
                _ => {}
            },
            "rotate" => out.push(Transform::RotateDeg {
                value: deg_or(first),
            }),
            "skew" => out.push(Transform::SkewDeg {
                x: deg_or(first),
                y: deg_or(args.get(1).copied()),
            }),
            "skewx" => out.push(Transform::SkewXDeg {
                value: deg_or(first),
            }),
            "skewy" => out.push(Transform::SkewYDeg {
                value: deg_or(first),
            }),
            "scale" => {
                let sx = px_or(first);
                match args.get(1) {
                    Some(_) => {
                        out.push(Transform::ScaleX { value: sx });
                        out.push(Transform::ScaleY {
                            value: px_or(args.get(1).copied()),
                        });
                    }
                    None => out.push(Transform::Scale { value: sx }),
                }
            }
            "scalex" => out.push(Transform::ScaleX {
                value: px_or(first),
            }),
            "scaley" => out.push(Transform::ScaleY {
                value: px_or(first),
            }),
            "perspective" => set_rotate3(&mut out, &mut rotate3, 2, px_or(first)),
            "rotatex" if fold => set_rotate3(&mut out, &mut rotate3, 0, deg_or(first)),
            "rotatey" if fold => set_rotate3(&mut out, &mut rotate3, 1, deg_or(first)),
            "rotatex" => out.push(Transform::RotateXDeg {
                value: deg_or(first),
            }),
            "rotatey" => out.push(Transform::RotateYDeg {
                value: deg_or(first),
            }),
            "rotatez" => out.push(Transform::RotateDeg {
                value: deg_or(first),
            }),
            "translatez" => out.push(Transform::TranslateZ {
                value: px_or(first),
            }),
            "matrix" | "matrix3d" => {
                if let Some(values) =
                    parse_matrix_values(&rest[open + 1..open + close], name == "matrix3d")
                {
                    out.push(Transform::Matrix3d { values });
                }
            }
            _ => {}
        }
        rest = &rest[open + close + 1..];
    }
    out
}

fn set_rotate3(out: &mut Vec<Transform>, slot: &mut Option<usize>, field: usize, value: f32) {
    let index = *slot.get_or_insert_with(|| {
        out.push(Transform::Rotate3 {
            rotation_x: 0.0,
            rotation_y: 0.0,
            perspective: 0.0,
        });
        out.len() - 1
    });
    if let Transform::Rotate3 {
        rotation_x,
        rotation_y,
        perspective,
    } = &mut out[index]
    {
        match field {
            0 => *rotation_x = value,
            1 => *rotation_y = value,
            _ => *perspective = value,
        }
    }
}

pub fn origin_px_to_fractions(value: &str, width: Option<f64>, height: Option<f64>) -> String {
    if width.is_none() && height.is_none() {
        return value.to_string();
    }
    let tokens: Vec<&str> = value.split_whitespace().collect();
    let y_first = matches!(tokens.first().copied(), Some("top" | "bottom"));
    tokens
        .iter()
        .enumerate()
        .map(|(i, token)| {
            let Some(bare) = token.strip_suffix("px") else {
                return (*token).to_string();
            };
            let Ok(px) = bare.trim().parse::<f64>() else {
                return (*token).to_string();
            };
            let is_y = match tokens.len() {
                1 => false,
                _ => {
                    if y_first {
                        i == 0
                    } else {
                        i == 1
                    }
                }
            };
            match if is_y { height } else { width } {
                Some(size) => format!("{}%", px / size * 100.0),
                None => (*token).to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
