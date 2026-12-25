use super::*;
use roxmltree::Document as Xml;

#[test]
fn classic_xfl_eases_sample_each_property_and_preserve_endpoints() -> Result<()> {
    let doc = Xml::parse(
        r#"<DOMDocument><timelines><DOMTimeline><layers><DOMLayer><frames>
      <DOMFrame duration="4" tweenType="motion" hasCustomEase="true" useSingleEaseCurve="false">
        <tweens>
          <CustomEase target="position"><Point/><Point x="0.1"/><Point x="0.4" y="1.2"/><Point x="0.5" y="1.2"/><Point x="0.6" y="1.2"/><Point x="0.9" y="1"/><Point x="1" y="1"/></CustomEase>
          <CustomEase target="scale"><Point/><Point x="0.2"/><Point x="0.4"/><Point x="1" y="1"/></CustomEase>
        </tweens>
        <elements><DOMRectangleObject name="box" objectWidth="10" objectHeight="10"/></elements>
      </DOMFrame>
      <DOMFrame index="4"><elements><DOMRectangleObject name="box" objectWidth="10" objectHeight="10">
        <matrix><Matrix a="2" d="2" tx="100"/></matrix>
      </DOMRectangleObject></elements></DOMFrame>
    </frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#,
    )?;
    let scenes = build(&doc, &[], &HashMap::new(), 20.)?;
    let scene = &scenes[0].scene;
    let obj = arr(&scene["setup"], "objects")
        .iter()
        .find(|o| o["name"] == "box")
        .unwrap();
    let keys = arr(&obj["animations"]["xfl"]["tracks"][0], "keyframes");
    assert_eq!(keys.len(), 5);
    let end_x = n(&keys[4], "x", 0.);
    assert!(end_x > 99.);
    assert!((n(&keys[2], "x", 0.) - 1.2 * end_x).abs() < 0.01);
    assert!(n(&keys[2], "scaleX", 1.) < 1.4);
    assert!((n(&keys[4], "scaleX", 1.) - 2.).abs() < 0.001);
    assert!(scenes[0].notes.iter().any(|n| n.contains("按源帧采样")));
    Ok(())
}

#[test]
fn xfl_bone_pose_brush_and_complex_filter_have_explicit_fallbacks() -> Result<()> {
    let doc = Xml::parse(
        r##"<DOMDocument><timelines><DOMTimeline><layers><DOMLayer layerType="pose"><frames>
      <DOMFrame duration="4" tweenType="motion"><elements><DOMShape name="rig" blendMode="hardlight">
        <strokes><StrokeStyle index="1"><ArtBrushStroke weight="4" brushName="Ink"><fill><SolidColor color="#333333"/></fill><PressurePoint pressure="0.8"/></ArtBrushStroke></StrokeStyle></strokes>
        <edges><Edge strokeStyle="1" edges="!0 0|200 0"/></edges>
        <filters><GradientGlowFilter blurX="6" blurY="4" type="inner" quality="2"><GradientEntry color="#FFFFFF" alpha="0" ratio="0"/><GradientEntry color="#457B9D" alpha="0.5" ratio="0.5"/></GradientGlowFilter><BevelFilter/></filters>
      </DOMShape></elements></DOMFrame>
      <DOMFrame index="4"><elements><DOMShape name="rig" blendMode="hardlight">
        <strokes><StrokeStyle index="1"><SolidStroke weight="4"><fill><SolidColor color="#333333"/></fill></SolidStroke></StrokeStyle></strokes>
        <edges><Edge strokeStyle="1" edges="!0 0|200 0"/></edges>
      </DOMShape></elements></DOMFrame>
    </frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"##,
    )?;
    let scenes = build(&doc, &[], &HashMap::new(), 20.)?;
    let scene = &scenes[0];
    let obj = arr(&scene.scene["setup"], "objects")
        .iter()
        .find(|o| o["name"] == "rig")
        .unwrap();
    assert_eq!(obj["blendMode"], "hardLight");
    let style = &obj["aaVector"]["frames"][0]["styles"][0];
    assert_eq!(style["brush"], "SolidStroke");
    assert_eq!(style["brushSource"]["brushName"], "Ink");
    let tracks = arr(&obj["animations"]["xfl"], "tracks");
    assert_eq!(tracks[0]["keyframes"][0]["aaHold"], true);
    assert_eq!(tracks[1]["effectParams"]["color"], "#457B9D");
    for term in [
        "骨骼层",
        "艺术笔刷",
        "压力",
        "渐变发光",
        "斜角",
        "起始滤镜栈",
    ] {
        assert!(scene.notes.iter().any(|n| n.contains(term)), "{term}");
    }
    Ok(())
}

#[test]
fn nested_events_follow_symbol_lifetime_and_stream_phase() -> Result<()> {
    let doc = Xml::parse(
        r#"<DOMDocument><media><DOMSoundItem name="tone" soundDataHRef="tone.dat" sampleCount="800" format="8000 16bit Mono"/></media><timelines><DOMTimeline><layers><DOMLayer><frames>
 <DOMFrame index="2" duration="7"><elements><DOMSymbolInstance libraryItemName="s"/></elements></DOMFrame>
 <DOMFrame index="9" duration="4"><elements><DOMSymbolInstance libraryItemName="s" firstFrame="2" loop="play once"/></elements></DOMFrame>
 <DOMFrame index="13" duration="4"><elements><DOMSymbolInstance libraryItemName="s" firstFrame="1" loop="single frame"/></elements></DOMFrame>
 </frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#,
    )?;
    let lib = [Xml::parse(
        r#"<DOMSymbolItem name="s"><DOMTimeline><layers><DOMLayer><frames>
 <DOMFrame index="1" duration="2" soundName="tone" soundSync="stream"><soundEnvelope>
 <SoundEnvelopePoint mark44="441" level0="0"/><SoundEnvelopePoint mark44="0" level1="0"/><SoundEnvelopePoint mark44="441" level0="16384"/>
 </soundEnvelope></DOMFrame></frames></DOMLayer><DOMLayer><frames><DOMFrame index="1" soundName="tone"/></frames></DOMLayer></layers></DOMTimeline></DOMSymbolItem>"#,
    )?];
    let mut stages = build(&doc, &lib, &HashMap::new(), 20.)?;
    audio::attach(doc.root_element(), &mut stages, |path| {
        Ok((path == "bin/tone.dat").then(|| vec![0; 1600]))
    })?;
    let s = &stages[0];
    assert_eq!(s.sounds.len(), 1);
    assert!(s.scene.get("_xflSounds").is_none());
    let mut events = vec![];
    let mut streams = vec![];
    for cue in arr(&s.scene["setup"], "objects")
        .iter()
        .flat_map(|o| arr(o, "aaAnimateCues"))
    {
        let at = n(cue, "startMs", 0.);
        if cue["sync"] == "event" {
            events.push(at);
        } else {
            streams.push((at, n(cue, "endMs", 0.), n(cue, "skipMs", 0.)));
            assert_eq!(cue["envelope"], json!([[0., 1., 0.], [10., 0.5, 1.]]));
        }
    }
    assert_eq!(events, vec![150., 300.]);
    assert_eq!(
        streams,
        vec![(150., 250., 0.), (300., 400., 0.), (450., 500., 50.)]
    );
    Ok(())
}

#[test]
fn tweened_origin_and_color_survive_seeking_and_rendering() -> Result<()> {
    let doc = Xml::parse(
        r##"<DOMDocument width="64" height="64"><timelines><DOMTimeline><layers><DOMLayer><frames>
 <DOMFrame duration="4" tweenType="motion"><elements><DOMRectangleObject name="box" objectWidth="64" objectHeight="64" radius="16"><transformationPoint><Point x="16" y="32"/></transformationPoint><color><Color tintMultiplier="1" tintColor="#ff0000"/></color></DOMRectangleObject></elements></DOMFrame>
 <DOMFrame index="4" duration="2"><elements><DOMRectangleObject name="box" objectWidth="64" objectHeight="64" radius="16"><transformationPoint><Point x="48" y="32"/></transformationPoint><color><Color tintMultiplier="1" tintColor="#0000ff"/></color><filters><AdjustColorFilter saturation="-100"/></filters></DOMRectangleObject></elements></DOMFrame>
 </frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"##,
    )?;
    let stages = build(&doc, &[], &HashMap::new(), 20.)?;
    let scene = &stages[0].scene;
    let root = std::path::Path::new(".");
    let mut gpu = crate::render::Renderer::headless(64, 64)?;
    for (ms, x, r, b) in [
        (0., -16., 255, 0),
        (100., 0., 128, 128),
        (200., 16., 0, 255),
        (0., -16., 255, 0),
    ] {
        let frame = crate::timeline::evaluate(root, &V::Null, scene, ms, false);
        let obj = frame.objects.iter().find(|o| o["name"] == "box").unwrap();
        assert!((n(&obj["_pivot"], "x", 999.) - x).abs() < 0.001);
        assert!((n(&obj["aaColorGrade"], "saturation", 1.) - (1. - ms / 200.)).abs() < 0.001);
        gpu.draw_scene(root, &V::Null, scene, ms, false);
        let pixels = gpu.pixels()?;
        let i = 4 * (32 * 64 + 32);
        assert!(
            (pixels[i] as i32 - r).abs() <= 1 && (pixels[i + 2] as i32 - b).abs() <= 1,
            "{ms}: {:?}",
            &pixels[i..i + 3]
        );
        assert_eq!(&pixels[..3], &[255, 255, 255]);
    }
    Ok(())
}

#[test]
fn compact_draws_keep_order_and_matrix_boundaries() -> Result<()> {
    let triangle = |color: &str| {
        format!(
            r#"<DOMShape><fills><FillStyle index="1"><SolidColor color="{color}"/></FillStyle></fills><edges><Edge fillStyle1="1" edges="!0 0|200 0|200 200|0 0"/></edges></DOMShape>"#
        )
    };
    let red = triangle("#ff0000");
    let green = triangle("#00ff00");
    let source = format!(
        r#"<DOMDocument><timelines><DOMTimeline><layers><DOMLayer><frames><DOMFrame index="0"><elements><DOMGroup><matrix><Matrix tx="25"/></matrix><members>{red}{green}</members></DOMGroup>{red}</elements></DOMFrame></frames></DOMLayer></layers></DOMTimeline></timelines></DOMDocument>"#
    );
    let doc = Xml::parse(&source)?;
    let scenes = lower(&doc, &[], &HashMap::new(), 24., true, None)?;
    let vectors = arr(&scenes[0].scene["setup"], "objects")
        .iter()
        .filter(|o| o["aaVector"].is_object())
        .collect::<Vec<_>>();
    assert_eq!(vectors.len(), 2);
    let styles = arr(&vectors[0]["aaVector"]["frames"][0], "styles");
    assert_eq!(styles.len(), 2);
    assert_eq!(styles[0]["color"], "#ff0000");
    assert_eq!(styles[1]["color"], "#00ff00");
    assert!((n(vectors[0], "x", 0.) - n(vectors[1], "x", 0.) - 25.).abs() < 0.001);
    Ok(())
}

#[test]
fn partial_window_keeps_tween_endpoints_and_playback_origin() -> Result<()> {
    let xml = Xml::parse(
        r#"<DOMTimeline><layers><DOMLayer><frames>
 <DOMFrame index="0" duration="5" tweenType="motion"><elements><DOMSymbolInstance libraryItemName="hero"/></elements></DOMFrame>
 <DOMFrame index="5" duration="5"><elements><DOMSymbolInstance libraryItemName="hero"/></elements></DOMFrame>
 <DOMFrame index="10"><elements><DOMSymbolInstance libraryItemName="unused"/></elements></DOMFrame>
 </frames></DOMLayer></layers></DOMTimeline>"#,
    )?;
    for window in [(2, 3), (5, 6), (9, 10)] {
        let selected = selected_elements(xml.root_element(), window.0, window.1)?;
        assert_eq!(selected.len(), 2);
        assert!(
            selected
                .iter()
                .all(|n| n.attribute("libraryItemName") == Some("hero"))
        );
    }
    assert_eq!(selected_elements(xml.root_element(), 10, 11)?.len(), 1);
    Ok(())
}
