
pub fn to_px(
    text: &str,
    font_px: f32,
    viewport: (f32, f32),
    query_container: Option<(f32, f32)>,
) -> Option<f32> {
    let text = text.trim();
    let (number, unit) = split_number_unit(text);
    let value = number.parse::<f32>().ok()?;
    let query = query_container.unwrap_or(viewport);
    Some(match unit {
        "" | "px" => value,
        "em" => value * font_px,
        "rem" => value * 16.0,
        "vw" => value * viewport.0 / 100.0,
        "vh" => value * viewport.1 / 100.0,
        "vmin" => value * viewport.0.min(viewport.1) / 100.0,
        "vmax" => value * viewport.0.max(viewport.1) / 100.0,
        "lvw" | "svw" | "dvw" => value * viewport.0 / 100.0,
        "lvh" | "svh" | "dvh" => value * viewport.1 / 100.0,
        "lvmin" | "svmin" | "dvmin" => value * viewport.0.min(viewport.1) / 100.0,
        "lvmax" | "svmax" | "dvmax" => value * viewport.0.max(viewport.1) / 100.0,
        "cqw" => value * query.0 / 100.0,
        "cqh" => value * query.1 / 100.0,
        "pt" => value * 96.0 / 72.0,
        "pc" => value * 16.0,
        "in" => value * 96.0,
        "cm" => value * 96.0 / 2.54,
        "mm" => value * 96.0 / 25.4,
        _ => return None,
    })
}

const UNIT_SUFFIXES: [&str; 27] = [
    "lvmin", "svmin", "dvmin", "lvmax", "svmax", "dvmax", "lvh", "svh", "dvh", "lvw", "svw",
    "dvw", "vmin", "vmax", "cqw", "cqh", "rem", "px", "em", "vw", "vh", "pt", "pc", "in", "cm",
    "mm", "",
];

fn split_number_unit(text: &str) -> (&str, &str) {
    for unit in UNIT_SUFFIXES {
        if !unit.is_empty() && text.len() > unit.len() && text.ends_with(unit) {
            return (&text[..text.len() - unit.len()], unit);
        }
    }
    let end = text
        .bytes()
        .position(|byte| !matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
        .unwrap_or(text.len());
    (&text[..end], &text[end..])
}
