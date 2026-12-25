//! Shared curve validation for the editable XFL importer.
pub use anicraft_doc::CustomEase;
use anicraft_doc::{MAX_EASE_POINTS, MAX_EASE_Y};
use anicraft_geom::Vec2;

pub const MAX_CUSTOM_EASE_COORDINATES: usize = 3 * (MAX_EASE_POINTS - 1) + 1;

/// Read absolute cubic coordinates in the XFL `3n + 1` layout.
pub fn custom_ease(points: &[[f32; 2]]) -> Option<CustomEase> {
    if points.len() < 4
        || points.len() > MAX_CUSTOM_EASE_COORDINATES
        || points.len() % 3 != 1
        || points.first() != Some(&[0., 0.])
        || points.last() != Some(&[1., 1.])
        || points
            .iter()
            .any(|&[x, y]| !(0. ..=1.).contains(&x) || !(-MAX_EASE_Y..=MAX_EASE_Y).contains(&y))
        || points
            .windows(4)
            .step_by(3)
            .any(|p| p[0][0] >= p[3][0] || p[1..3].iter().any(|q| q[0] < p[0][0] || q[0] > p[3][0]))
    {
        return None;
    }
    let points: Vec<_> = points.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
    CustomEase::from_flat(&points)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xfl_piecewise_ease_preserves_overshoot_and_rejects_bad_controls() {
        let mut points = [
            [0., 0.],
            [0.1, 0.],
            [0.4, 1.2],
            [0.5, 1.2],
            [0.6, 1.2],
            [0.9, 1.],
            [1., 1.],
        ];
        let ease = custom_ease(&points).unwrap();
        assert!((ease.apply(0.5) - 1.2).abs() < 1e-4);
        points[4][0] = 0.2;
        assert!(custom_ease(&points).is_none());
        assert!(custom_ease(&points[..6]).is_none());
    }
}
