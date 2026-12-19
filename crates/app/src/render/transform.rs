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
}
