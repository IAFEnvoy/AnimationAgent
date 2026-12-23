use super::timeline::*;
use serde_json::{Value as V, json};

#[test]
fn performance_long_project_seek_is_repeatable() {
    // Four hours, 14,400 blocks. Alternate forward/backward jumps across hour
    // boundaries, including the last frame, without touching disk or the GPU.
    let script: Vec<_> = (0..14400)
        .map(|i| {
            let mut block = json!({"type":"action","duration":1000,"actions":[]});
            if i % 60 == 0 {
                block["actions"] = json!([{"type":"camera_cut","params":{"x":i}}]);
            }
            block
        })
        .collect();
    let scene = json!({"setup":{"camera":{"x":0,"y":0},"objects":[{"id":"p","type":"prop","x":20,"y":30}]},"script":script});
    assert_eq!(length(&scene), 14400000.);
    let registry = crate::effects::snapshot();
    for second in [14399, 0, 3600, 3599, 10800, 61, 7200, 59, 14399, 3600, 0] {
        for offset in [0., 999.] {
            let ms = (second * 1000) as f32 + offset;
            let frame = evaluate_with(
                std::path::Path::new("."),
                &V::Null,
                &scene,
                ms,
                false,
                &registry,
            );
            assert_eq!(n(&frame.camera, "x", -1.), (second / 60 * 60) as f32);
            assert_eq!(frame.objects.len(), 1);
            assert_eq!(frame.objects[0]["id"], "p");
            assert_eq!(frame.time, ms);
        }
    }
    assert_eq!(scene["setup"]["camera"]["x"], 0);
}

#[test]
fn performance_long_video_random_seek_stays_inside_source_window() {
    // Six hours of source, sampled out of order at 30 fps. Zero decoding or fixtures.
    let mut object = json!({"videoClip":{"sourceInMs":3600000,"sourceOutMs":21600000,
        "startMs":120000,"playbackRate":1.5,"endMode":"loop"}});
    for reverse in [false, true] {
        object["videoClip"]["reverse"] = json!(reverse);
        let clip = VideoClip::read(&object, &V::Null);
        assert!(clip.source_time(119999.).is_none());
        let mut seed = 137u64;
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let frame = seed % 720_000;
            let t = (120000. + frame as f64 * 1000. / 30.) as f32;
            let value = clip.picture_time(&object, t).unwrap();
            assert!((clip.source_in_ms..clip.source_out_ms).contains(&value));
            let local = (t as f64 - 120000.).rem_euclid(12000000.) * 1.5;
            let expected = if reverse {
                21600000. - 1. - local
            } else {
                3600000. + local
            };
            assert!((value as f64 - expected).abs() <= 3.);
        }
    }
}
