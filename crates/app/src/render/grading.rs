use super::*;

// Scene shader mode 13 uses the existing fx and rgb instance attributes.
pub(super) fn params(o: &V) -> Option<(Vec4, Vec4)> {
    let grade = &o["aaColorGrade"];
    let key = &o["aaChromaKey"];
    if !grade.is_object() && !key.is_object() {
        return None;
    }
    let neutral = [0., 1., 1., 0.];
    let adjustments = if grade["enabled"] == false {
        neutral
    } else {
        [
            n(grade, "brightness", 0.).clamp(-1., 1.),
            n(grade, "contrast", 1.).clamp(0., 2.),
            n(grade, "saturation", 1.).clamp(0., 2.),
            n(grade, "temperature", 0.).clamp(-0.5, 0.5),
        ]
    };
    let sign = match st(key, "screen") {
        "green" => 1.,
        "blue" => -1.,
        _ => 0.,
    };
    if sign == 0. && adjustments == neutral {
        return None;
    }
    Some((
        [
            13.,
            sign * n(key, "threshold", 0.25).clamp(0.001, 1.),
            n(key, "softness", 0.1).clamp(0.001, 1.),
            n(key, "spill", 0.5).clamp(0., 1.),
        ],
        adjustments,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_bypass_and_bounds() {
        assert!(params(&json!({})).is_none());
        assert!(params(&json!({"aaColorGrade":{"enabled":false,"brightness":1},"aaChromaKey":{"screen":"off"}})).is_none());
        let (fx, grade) = params(&json!({"aaColorGrade":{"contrast":3,"saturation":-1},"aaChromaKey":{"screen":"blue","threshold":0,"softness":0,"spill":2}})).unwrap();
        assert_eq!(fx, [13., -0.001, 0.001, 1.]);
        assert_eq!(grade, [0., 2., 0., 0.]);
    }

    #[test]
    fn shared_image_key_before_monochrome_and_reset() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut gpu = Renderer::headless(64, 32)?;
        for (screen, color) in [("green", [0, 255, 0, 255]), ("blue", [0, 0, 255, 255])] {
            let url = format!("{screen}.png");
            RgbaImage::from_pixel(8, 8, Rgba(color)).save(root.join(&url))?;
            let mut scene = json!({"setup":{"camera":{"x":32,"y":16,"width":64,"height":32},"objects":[
                {"id":"base","type":"prop","x":32,"y":16,"width":64,"height":32,"color":"#ff0000"},
                {"id":"a","type":"prop","x":16,"y":16,"width":32,"height":32,"zIndex":1,"url":url},
                {"id":"b","type":"prop","x":48,"y":16,"width":32,"height":32,"zIndex":2,"url":url,"aaColorGrade":{"saturation":0},"aaChromaKey":{"screen":screen}}
            ]}});
            let mut draw = |s: &V, export: bool| -> Result<Vec<u8>> {
                if export {
                    gpu.draw_scene(root, &V::Null, s, 0., false);
                } else {
                    gpu.draw(root, &V::Null, &evaluate(root, &V::Null, s, 0., false));
                }
                gpu.pixels()
            };
            let pixels = draw(&scene, false)?;
            assert_eq!(pixels, draw(&scene, true)?);
            let left = (16 * 64 + 16) * 4;
            let right = left + 32 * 4;
            assert_eq!(&pixels[left..left + 3], &color[..3]);
            assert_eq!(&pixels[right..right + 3], &[255, 0, 0]);
            scene["setup"]["objects"][2]["aaChromaKey"] = V::Null;
            let gray = draw(&scene, false)?;
            assert_eq!(gray, draw(&scene, true)?);
            let expected = if screen == "green" { 150 } else { 29 };
            assert!(gray[right].abs_diff(expected) <= 1);
            assert_eq!(gray[right], gray[right + 1]);
            assert_eq!(gray[right], gray[right + 2]);
            scene["setup"]["objects"][2]["aaColorGrade"] = V::Null;
            assert_eq!(&draw(&scene, false)?[right..right + 3], &color[..3]);
        }
        Ok(())
    }
}
