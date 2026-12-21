use super::*;
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Aff(pub f32, pub f32, pub f32, pub f32, pub f32, pub f32);
impl Aff {
    pub fn xy(self, x: f32, y: f32) -> [f32; 2] {
        [
            self.0 * x + self.1 * y + self.2,
            self.3 * x + self.4 * y + self.5,
        ]
    }
    pub(crate) fn mul(self, b: Aff) -> Self {
        let [x, y] = self.xy(b.2, b.5);
        Self(
            self.0 * b.0 + self.1 * b.3,
            self.0 * b.1 + self.1 * b.4,
            x,
            self.3 * b.0 + self.4 * b.3,
            self.3 * b.1 + self.4 * b.4,
            y,
        )
    }
    pub fn inv(self) -> Self {
        let det = self.0 * self.4 - self.1 * self.3;
        if det.abs() < 1e-14 {
            return Self(0., 0., 9., 0., 0., 9.);
        }
        Self(
            self.4 / det,
            -self.1 / det,
            (self.1 * self.5 - self.4 * self.2) / det,
            -self.3 / det,
            self.0 / det,
            (self.3 * self.2 - self.0 * self.5) / det,
        )
    }
    pub fn camera(v: &V) -> Self {
        let z = n(v, "zoom", 1.).max(0.001);
        let sx = z / n(v, "width", 1456.).max(1.);
        let sy = z / n(v, "height", 819.).max(1.);
        Self(
            sx,
            0.,
            0.5 - n(v, "x", 3360.) * sx,
            0.,
            sy,
            0.5 - n(v, "y", 1400.) * sy,
        )
    }
    pub(crate) fn apply_to(self, o: &mut V) {
        // QR decomposition with a signed first axis and explicit off-diagonal.
        let sx = self.0.hypot(self.3);
        let mirror = self.0 * self.4 - self.1 * self.3 < 0.;
        let sign = if mirror { -1. } else { 1. };
        let angle = if sx > 1e-7 {
            (self.3 * sign).atan2(self.0 * sign)
        } else {
            (-self.1).atan2(self.4)
        };
        let (si, co) = angle.sin_cos();
        let sy = self.4 * co - self.1 * si;
        let shear = self.1 * co + self.4 * si;
        if shear.abs() > 1e-6 {
            o["aaShearX"] = json!(shear);
        } else {
            o.as_object_mut().unwrap().remove("aaShearX");
        }
        let ox = n(o, "transformOriginX", 0.);
        let oy = n(o, "transformOriginY", 0.);
        let [x, y] = self.xy(ox, oy);
        o["x"] = json!(x - sign * ox);
        o["y"] = json!(y - oy);
        o["rotation"] = json!(angle);
        o["scaleX"] = json!(sx);
        o["scaleY"] = json!(sy);
        o["flipX"] = json!(mirror);
    }
    pub(crate) fn local(o: &V) -> Self {
        let (si, co) = n(o, "rotation", 0.).sin_cos();
        let sx = n(o, "scaleX", 1.) * if o["flipX"] == true { -1. } else { 1. };
        let sy = n(o, "scaleY", 1.);
        let ox = n(&o["_pivot"], "x", n(o, "transformOriginX", 0.));
        let oy = n(&o["_pivot"], "y", n(o, "transformOriginY", 0.));
        let sign = if o["_baseFlip"].as_bool().unwrap_or(o["flipX"] == true) {
            -1.
        } else {
            1.
        };
        let shear = n(o, "aaShearX", 0.);
        let c = co * shear - si * sy;
        let d = si * shear + co * sy;
        Self(
            co * sx,
            c,
            n(o, "x", 0.) + sign * ox - ox * co * sx - oy * c,
            si * sx,
            d,
            n(o, "y", 0.) + oy - ox * si * sx - oy * d,
        )
    }
    pub fn move_pivot(o: &mut V, x: f32, y: f32) {
        let m = Self::local(o);
        let [px, py] = m.xy(x, y);
        o["transformOriginX"] = json!(x);
        o["transformOriginY"] = json!(y);
        o["x"] = json!(if o["flipX"] == true { px + x } else { px - x });
        o["y"] = json!(py - y);
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Hit {
    pub id: String,
    pub transform: Aff,
    pub parent: Aff,
    #[serde(skip)]
    pub(super) alpha: Option<AlphaMap>,
    #[serde(skip)]
    pub(super) clips: Vec<Vec<(Aff, bool, Option<AlphaMap>)>>,
}
// Cache one bit per texel rather than retaining the RGBA source or reading GPU pixels on clicks.
#[derive(Clone)]
pub(super) struct AlphaMap {
    width: u32,
    height: u32,
    bits: std::sync::Arc<[u64]>,
}
impl AlphaMap {
    pub(super) fn from_image(image: &RgbaImage) -> Option<Self> {
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 || !image.pixels().any(|p| p[3] == 0) {
            return None;
        }
        let mut bits = vec![0u64; (width as usize * height as usize).div_ceil(64)];
        for (i, p) in image.pixels().enumerate() {
            if p[3] > 0 {
                bits[i / 64] |= 1u64 << (i % 64);
            }
        }
        Some(Self {
            width,
            height,
            bits: bits.into(),
        })
    }
    fn contains(&self, [x, y]: [f32; 2]) -> bool {
        let x = (((x + 0.5) * self.width as f32) as u32).min(self.width - 1);
        let y = (((y + 0.5) * self.height as f32) as u32).min(self.height - 1);
        let i = (y * self.width + x) as usize;
        self.bits[i / 64] & (1u64 << (i % 64)) != 0
    }
}
impl Hit {
    pub fn covers(&self, x: f32, y: f32) -> bool {
        let point = self.transform.inv().xy(x, y);
        point.iter().all(|v| v.abs() <= 0.5)
            && self.alpha.as_ref().is_none_or(|m| m.contains(point))
            && self.clips.iter().all(|group| {
                group.iter().any(|(inv, ellipse, map)| {
                    let p = inv.xy(x, y);
                    p.iter().all(|v| v.abs() <= 0.5)
                        && (!ellipse || p[0] * p[0] + p[1] * p[1] <= 0.25)
                        && map.as_ref().is_none_or(|m| m.contains(p))
                })
            })
    }
}
#[test]
fn pick_skips_transparent_pixels_and_intersects_mask_groups() {
    let t = Aff(1., 0., 0., 0., 1., 0.);
    let mut image = RgbaImage::new(2, 1);
    image.put_pixel(1, 0, Rgba([255; 4]));
    let h = Hit {
        id: "a".into(),
        parent: t,
        transform: t,
        alpha: AlphaMap::from_image(&image),
        clips: vec![vec![(t, true, None)], vec![(t, false, None)]],
    };
    assert!(!h.covers(-0.1, 0.));
    assert!(h.covers(0.2, 0.));
    assert!(!h.covers(0.45, 0.45));
}
