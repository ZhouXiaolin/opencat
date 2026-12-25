
pub fn convex_hull(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    if pts.len() <= 2 {
        return pts;
    }
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    pts.dedup();
    if pts.len() <= 2 {
        return pts;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| -> f64 {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };
    let build = |seq: &[[f64; 2]]| -> Vec<[f64; 2]> {
        let mut h: Vec<[f64; 2]> = Vec::with_capacity(seq.len());
        for &p in seq {
            while h.len() >= 2 && cross(h[h.len() - 2], h[h.len() - 1], p) <= 0.0 {
                h.pop();
            }
            h.push(p);
        }
        h
    };
    let mut lower = build(&pts);
    let mut rev = pts.clone();
    rev.reverse();
    let mut upper = build(&rev);
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

pub fn min_area_rect(points: &[[f64; 2]]) -> Option<(f64, f64, f64)> {
    if points.is_empty() {
        return None;
    }
    let hull = convex_hull(points.to_vec());
    if hull.len() <= 2 {
        let minx = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
        let maxx = points
            .iter()
            .map(|p| p[0])
            .fold(f64::NEG_INFINITY, f64::max);
        let miny = points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        let maxy = points
            .iter()
            .map(|p| p[1])
            .fold(f64::NEG_INFINITY, f64::max);
        return Some((0.0, maxx - minx, maxy - miny));
    }
    let n = hull.len();
    let mut best: Option<(f64, f64, f64, f64)> = None; // (area, angle, w, h)
    for i in 0..n {
        let a = hull[i];
        let b = hull[(i + 1) % n];
        let edge = [b[0] - a[0], b[1] - a[1]];
        let len = (edge[0] * edge[0] + edge[1] * edge[1]).sqrt();
        if len < 1e-12 {
            continue;
        }
        let ux = [edge[0] / len, edge[1] / len];
        let uy = [-ux[1], ux[0]];
        let (mut min_u, mut max_u, mut min_v, mut max_v) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for p in &hull {
            let du = p[0] * ux[0] + p[1] * ux[1];
            let dv = p[0] * uy[0] + p[1] * uy[1];
            min_u = min_u.min(du);
            max_u = max_u.max(du);
            min_v = min_v.min(dv);
            max_v = max_v.max(dv);
        }
        let (w, h) = (max_u - min_u, max_v - min_v);
        let area = w * h;
        if best.is_none_or(|(a0, _, _, _)| area < a0) {
            best = Some((area, ux[1].atan2(ux[0]), w, h));
        }
    }
    let (_, angle, w, h) = best?;
    Some((angle, w, h))
}

pub fn camera_basis(eye: [f64; 3], target: [f64; 3]) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let norm = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l < 1e-12 {
            [0.0, 0.0, 0.0]
        } else {
            [v[0] / l, v[1] / l, v[2] / l]
        }
    };
    let mut forward = norm(sub(target, eye));
    if forward == [0.0, 0.0, 0.0] {
        forward = [0.0, 0.0, -1.0];
    }
    let right = norm(cross(forward, [0.0, 1.0, 0.0]));
    let up = cross(right, forward);
    (forward, right, up)
}


#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f32; 16]);

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]);

    pub fn mul(&self, rhs: &Mat4) -> Mat4 {
        let mut out = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += self.0[k * 4 + row] * rhs.0[col * 4 + k];
                }
                out[col * 4 + row] = sum;
            }
        }
        Mat4(out)
    }

    pub fn translate(x: f32, y: f32, z: f32) -> Mat4 {
        let mut m = Mat4::IDENTITY.0;
        m[12] = x;
        m[13] = y;
        m[14] = z;
        Mat4(m)
    }

    pub fn rotate_x_deg(deg: f32) -> Mat4 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut m = Mat4::IDENTITY.0;
        m[5] = c;
        m[6] = s;
        m[9] = -s;
        m[10] = c;
        Mat4(m)
    }

    pub fn rotate_y_deg(deg: f32) -> Mat4 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut m = Mat4::IDENTITY.0;
        m[0] = c;
        m[2] = -s;
        m[8] = s;
        m[10] = c;
        Mat4(m)
    }

    pub fn rotate_z_deg(deg: f32) -> Mat4 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut m = Mat4::IDENTITY.0;
        m[0] = c;
        m[1] = s;
        m[4] = -s;
        m[5] = c;
        Mat4(m)
    }

    pub fn scale(sx: f32, sy: f32) -> Mat4 {
        let mut m = Mat4::IDENTITY.0;
        m[0] = sx;
        m[5] = sy;
        Mat4(m)
    }

    pub fn skew(ax_deg: f32, ay_deg: f32) -> Mat4 {
        let mut m = Mat4::IDENTITY.0;
        m[4] = ax_deg.to_radians().tan();
        m[1] = ay_deg.to_radians().tan();
        Mat4(m)
    }

    pub fn perspective(d: f32) -> Mat4 {
        if d <= 0.0 {
            return Mat4::IDENTITY;
        }
        let mut m = Mat4::IDENTITY.0;
        m[11] = -1.0 / d;
        Mat4(m)
    }

    pub fn to_homography3(&self) -> [f32; 9] {
        let m = &self.0;
        [m[0], m[1], m[3], m[4], m[5], m[7], m[12], m[13], m[15]]
    }

    pub fn rotate3(rotation_x: f32, rotation_y: f32, perspective: f32) -> Mat4 {
        let k = if perspective > 0.0 {
            1.0 / perspective
        } else {
            0.0
        };
        let mut m = Mat4::rotate_y_deg(rotation_y)
            .mul(&Mat4::rotate_x_deg(rotation_x))
            .0;
        m[3] = -m[2] * k;
        m[7] = -m[6] * k;
        m[11] = -m[10] * k;
        Mat4(m)
    }

    pub fn is_3d(&self) -> bool {
        let m = &self.0;
        m[2] != 0.0
            || m[6] != 0.0
            || m[7] != 0.0
            || m[8] != 0.0
            || m[9] != 0.0
            || m[10] != 1.0
            || m[11] != 0.0
            || m[14] != 0.0
    }

    pub fn flatten_depth(&self) -> Mat4 {
        let mut m = self.0;
        m[2] = 0.0;
        m[6] = 0.0;
        m[14] = 0.0;
        Mat4(m)
    }

    pub fn z_at(&self, x: f32, y: f32) -> f32 {
        let m = &self.0;
        m[2] * x + m[6] * y + m[14]
    }
}

pub fn mul3(a: [f32; 9], b: [f32; 9]) -> [f32; 9] {
    let mut out = [0.0f32; 9];
    for col in 0..3 {
        for row in 0..3 {
            let mut sum = 0.0;
            for k in 0..3 {
                sum += a[k * 3 + row] * b[col * 3 + k];
            }
            out[col * 3 + row] = sum;
        }
    }
    out
}

pub fn invert3(m: [f32; 9]) -> Option<[f32; 9]> {
    let (a, b, c) = (m[0], m[3], m[6]);
    let (d, e, f) = (m[1], m[4], m[7]);
    let (g, h, i) = (m[2], m[5], m[8]);
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        (e * i - f * h) * inv,
        (f * g - d * i) * inv,
        (d * h - e * g) * inv,
        (c * h - b * i) * inv,
        (a * i - c * g) * inv,
        (b * g - a * h) * inv,
        (b * f - c * e) * inv,
        (c * d - a * f) * inv,
        (a * e - b * d) * inv,
    ])
}
