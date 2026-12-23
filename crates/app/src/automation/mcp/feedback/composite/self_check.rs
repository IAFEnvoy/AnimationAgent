use super::*;

pub(super) fn inspect(image: &RgbaImage, grid: &Grid, times: &[f64], args: &V) -> V {
    let mut samples = vec![];
    let mut warnings = vec![];
    let mut distinct = std::collections::HashSet::new();
    for (i, time) in times.iter().enumerate() {
        let (x, y) = grid.origin(i);
        let mut visible = 0u64;
        let mut low = [255u8; 4];
        let mut high = [0u8; 4];
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        use std::hash::{Hash, Hasher};
        for row in image.rows().skip(y as usize).take(grid.tile_h as usize) {
            for pixel in row.skip(x as usize).take(grid.tile_w as usize) {
                pixel.0.hash(&mut hash);
                if pixel[3] > 0 {
                    visible += 1;
                }
                for c in 0..4 {
                    low[c] = low[c].min(pixel[c]);
                    high[c] = high[c].max(pixel[c]);
                }
            }
        }
        let key = hash.finish();
        distinct.insert(key);
        if visible == 0 || low == high {
            warnings.push(json!({"code":if visible==0 {"transparent_frame"}else{"flat_frame"},"time_ms":time}));
        }
        samples.push(json!({"time_ms":time,"visible_pixels":visible,"rgba_min":low,"rgba_max":high,"fingerprint":format!("{key:016x}")}));
    }
    if distinct.len() == 1 && times.iter().any(|t| *t != times[0]) {
        warnings.push(json!({"code":"identical_samples","message":"不同时间的抽帧完全相同，请确认是否为静止镜头"}));
    }
    json!({"scene":args["scene"],"revision":args["revision"],"mode":args["mode"],"rendered":true,"heuristic":true,
        "width":grid.tile_w,"height":grid.tile_h,"samples":samples,"warnings":warnings,"needs_review":!warnings.is_empty()})
}

#[test]
fn production_self_check_excludes_gutters_and_detects_flat_frames() {
    let grid = Grid {
        cols: 2,
        width: 8,
        height: 2,
        tile_w: 2,
        tile_h: 2,
    };
    let mut image = RgbaImage::from_pixel(8, 2, Rgba([20, 30, 40, 255]));
    image.put_pixel(3, 1, Rgba([255, 0, 0, 0]));
    let r = inspect(&image, &grid, &[0., 100.], &V::Null);
    assert_eq!(r["warnings"][2]["code"], "identical_samples");
    assert_eq!(r["samples"][1]["visible_pixels"], 4);
    image.put_pixel(6, 0, Rgba([255, 0, 0, 255]));
    let r = inspect(&image, &grid, &[0., 100.], &V::Null);
    assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
    assert!(r.get("frame_image").is_none());
}
