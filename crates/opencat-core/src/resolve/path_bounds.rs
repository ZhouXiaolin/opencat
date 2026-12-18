
use anyhow::{Result, anyhow};

use kurbo::Shape;

pub const EMPTY_PATH_VIEW_BOX: [f32; 4] = [0.0, 0.0, 100.0, 100.0];

pub fn compute_view_box(path_data: &[String]) -> Result<[f32; 4]> {
    let mut min_x = f64::MAX;
    let mut min_y = f64::MAX;
    let mut max_x = f64::MIN;
    let mut max_y = f64::MIN;
    let mut has_geometry = false;

    for data in path_data {
        if data.trim().is_empty() {
            continue;
        }
        let path =
            kurbo::BezPath::from_svg(data).map_err(|e| anyhow!("invalid SVG path: {}", e))?;
        let bbox = path.bounding_box();
        if !bbox.x0.is_finite()
            || !bbox.y0.is_finite()
            || !bbox.x1.is_finite()
            || !bbox.y1.is_finite()
        {
            continue;
        }
        min_x = min_x.min(bbox.x0);
        min_y = min_y.min(bbox.y0);
        max_x = max_x.max(bbox.x1);
        max_y = max_y.max(bbox.y1);
        has_geometry = true;
    }

    if !has_geometry {
        return Ok(EMPTY_PATH_VIEW_BOX);
    }

    Ok([
        min_x as f32,
        min_y as f32,
        (max_x - min_x) as f32,
        (max_y - min_y) as f32,
    ])
}
