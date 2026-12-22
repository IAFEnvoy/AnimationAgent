//! Sound library resources stay in memory until selected stages are committed.
use super::*;

fn format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 44 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE" {
        Some("wav")
    } else if bytes.len() > 10
        && (bytes.starts_with(b"ID3") || (bytes[0] == 255 && bytes[1] & 0xe0 == 0xe0))
    {
        Some("mp3")
    } else {
        None
    }
}

// Some XFL bin entries are headerless signed little-endian PCM. Never infer
// sample layout from an opaque DAT: require explicit metadata and exact size.
fn pcm(item: Node, bytes: &[u8]) -> Option<Vec<u8>> {
    let spec = item.attribute("format")?.to_ascii_lowercase();
    let token = spec.split_whitespace().next()?;
    let rate: u32 = match token {
        "44khz" | "44.1khz" => 44100,
        "22khz" | "22.05khz" => 22050,
        "11khz" | "11.025khz" => 11025,
        other => other.trim_end_matches("hz").parse().ok()?,
    };
    let channels = if spec.contains("stereo") {
        2u32
    } else if spec.contains("mono") {
        1
    } else {
        return None;
    };
    let frames: usize = item.attribute("sampleCount")?.parse().ok()?;
    if !spec.replace([' ', '-'], "").contains("16bit")
        || !(8000..=192000).contains(&rate)
        || frames == 0
        || frames.checked_mul(channels as usize * 2)? != bytes.len()
    {
        return None;
    }
    let len = u32::try_from(bytes.len()).ok()?;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    for v in [
        16,
        1 | channels << 16,
        rate,
        rate * channels * 2,
        (16 << 16) | channels * 2,
    ] {
        wav.extend(v.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    wav.extend(bytes);
    Some(wav)
}

fn resource(
    item: Node,
    fetch: &mut impl FnMut(&str) -> Result<Option<Vec<u8>>>,
) -> Result<Option<Pic>> {
    let href = item.attribute("href").or_else(|| item.attribute("name"));
    for (dir, file) in [("LIBRARY", href), ("bin", item.attribute("soundDataHRef"))] {
        let Some(file) = file.filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(mut bytes) = fetch(&format!("{dir}/{file}"))? else {
            continue;
        };
        if dir == "bin"
            && !bytes.starts_with(b"RIFF")
            && !bytes.starts_with(b"ID3")
            && let Some(wav) = pcm(item, &bytes)
        {
            bytes = wav;
        }
        if let Some(ext) = format(&bytes) {
            return Ok(Some(Arc::new(Picture {
                bytes,
                ext,
                size: [0, 0],
            })));
        }
    }
    Ok(None)
}

pub(in crate::project::imports) fn attach(
    root: Node,
    stages: &mut [Stage],
    mut fetch: impl FnMut(&str) -> Result<Option<Vec<u8>>>,
) -> Result<()> {
    let Some(timelines) = child(root, "timelines") else {
        return Ok(());
    };
    let mut items = HashMap::new();
    for item in root
        .descendants()
        .filter(|n| n.has_tag_name("DOMSoundItem"))
    {
        if let Some(name) = item.attribute("name") {
            ensure!(
                items.len() < LIMIT
                    && items
                        .insert(animate::library_key(name).into_owned(), item)
                        .is_none(),
                "音频库过大或有重名条目"
            );
        }
    }
    let mut cache = HashMap::<String, Option<Pic>>::new();
    let mut bytes = 0;
    for (stage, timeline) in stages.iter_mut().zip(
        timelines
            .children()
            .filter(|n| n.has_tag_name("DOMTimeline")),
    ) {
        let mut slots = HashMap::<String, usize>::new();
        let mut missing = 0;
        for (layer_index, layer) in child(timeline, "layers")
            .into_iter()
            .flat_map(|l| l.children())
            .filter(|l| l.has_tag_name("DOMLayer"))
            .enumerate()
        {
            if layer.attribute("layerType") == Some("guide") {
                continue;
            }
            let mut tracks = BTreeMap::<usize, V>::new();
            for frame in child(layer, "frames")
                .into_iter()
                .flat_map(|f| f.children())
                .filter(|f| f.has_tag_name("DOMFrame"))
            {
                let Some(name) = frame.attribute("soundName").filter(|s| !s.is_empty()) else {
                    continue;
                };
                let sync = frame.attribute("soundSync").unwrap_or("event");
                if !matches!(sync, "event" | "start" | "stop" | "stream") {
                    stage.notes.insert("未知音频同步方式已跳过".into());
                    continue;
                }
                let key = animate::library_key(name);
                if !cache.contains_key(key.as_ref()) {
                    let source = match items.get(key.as_ref()) {
                        Some(&item) => resource(item, &mut fetch)?,
                        None => None,
                    };
                    if let Some(pic) = &source {
                        bytes += pic.bytes.len();
                        ensure!(bytes <= 256 * MB, "音频总量超限");
                    }
                    cache.insert(key.to_string(), source);
                }
                let Some(pic) = &cache[key.as_ref()] else {
                    missing += 1;
                    continue;
                };
                let slot = *slots.entry(key.into_owned()).or_insert_with(|| {
                    stage.sounds.push(pic.clone());
                    stage.sounds.len() - 1
                });
                let track = tracks.entry(slot).or_insert_with(|| {
                    let mut o = object("audio", layer.attribute("name").unwrap_or(name), 0., 0.);
                    o["aaStageSound"] = json!(slot);
                    o["aaSoundName"] = json!(animate::library_key(name));
                    o["aaXflLayer"] = json!(layer_index);
                    o["playbackState"] = json!("stop");
                    o
                });
                let at = num(frame, "index", 0.).max(0.).floor();
                let end = at + num(frame, "duration", 1.).max(1.).floor();
                let repeat = if frame.attribute("soundLoopMode") == Some("loop") {
                    0
                } else {
                    num(frame, "soundLoop", 1.).clamp(1., 65535.) as u32
                };
                let mut cue = json!({"sync":sync,"startMs":at*1000./stage.fps,"endMs":end*1000./stage.fps,
                    "plays":repeat,"inMs":num(frame,"inPoint44",0.).max(0.)/44.1});
                if frame.has_attribute("outPoint44") {
                    cue["outMs"] = json!(num(frame, "outPoint44", 0.).max(0.) / 44.1);
                }
                if frame
                    .descendants()
                    .any(|n| n.has_tag_name("SoundEnvelopePoint"))
                {
                    stage.notes.insert("音频包络暂按原音量播放".into());
                }
                push(track, "aaAnimateCues", cue);
            }
            for (_, track) in tracks {
                let setup = &mut stage.scene["setup"];
                ensure!(arr(setup, "objects").len() < LIMIT, "场景音轨及对象数超限");
                push(setup, "renderChain", track["id"].clone());
                push(setup, "objects", track);
            }
        }
        if missing > 0 {
            if slots.is_empty() {
                stage.notes.insert("音轨未导入".into());
            }
            stage
                .notes
                .insert(format!("音频缺失或格式不支持，跳过 {missing} 个声音关键帧"));
        }
    }
    Ok(())
}

pub(super) fn prepare(selected: &[&Stage], scenes: &mut [V], d: &Document) -> Result<Vec<V>> {
    let mut sounds = Vec::<V>::new();
    let mut ids = HashMap::new();
    for (stage, scene) in selected.iter().zip(scenes) {
        for obj in scene["setup"]["objects"]
            .as_array_mut()
            .context("场景对象缺失")?
        {
            let Some(slot) = obj
                .as_object_mut()
                .context("场景对象无效")?
                .remove("aaStageSound")
            else {
                continue;
            };
            let source = stage
                .sounds
                .get(slot.as_u64().context("音频索引异常")? as usize)
                .context("缺少音频资源")?;
            let id = match ids.entry(Arc::as_ptr(source)) {
                std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    let ext = format(&source.bytes).context("音频格式无效")?;
                    let url = crate::media::write_asset(&d.asset_path(), &source.bytes, ext)?;
                    let id = uid();
                    sounds.push(json!({"id":id,"name":obj["aaSoundName"],"type":"sfx","url":url}));
                    slot.insert(id)
                }
            };
            obj["refId"] = json!(id);
        }
    }
    Ok(sounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xfl_sound_cache_roundtrips_through_import_bridge_and_project() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("source");
        fs::create_dir_all(src.join("bin"))?;
        let samples = [8192i16; 800]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect::<Vec<_>>();
        fs::write(src.join("bin/tone.dat"), &samples)?;
        fs::write(
            src.join("DOMDocument.xml"),
            r#"<DOMDocument frameRate="20"><media>
          <DOMSoundItem name="s/tone" soundDataHRef="tone.dat" sampleCount="800" format="8000 16bit Mono"/>
          </media><timelines>
          <DOMTimeline name="one"><layers><DOMLayer name="music"><frames>
           <DOMFrame index="1" duration="1" soundName="s\tone"/>
           <DOMFrame index="2" duration="1" soundName="s/tone" soundSync="start"/>
           <DOMFrame index="3" duration="1" soundName="s/tone" soundSync="stop"/>
           <DOMFrame index="4" duration="3" soundName="s/tone" soundSync="stream" soundLoop="2" inPoint44="441" outPoint44="2205"/>
          </frames></DOMLayer></layers></DOMTimeline>
          <DOMTimeline name="two"><layers><DOMLayer><frames>
           <DOMFrame index="0" duration="5" soundName="s/tone" soundLoopMode="loop"/>
          </frames></DOMLayer></layers></DOMTimeline>
          </timelines></DOMDocument>"#,
        )?;
        let batch = Batch::load(vec![src], false)?;
        assert_eq!(batch.stages.len(), 2);
        assert!(Arc::ptr_eq(
            &batch.stages[0].sounds[0],
            &batch.stages[1].sounds[0]
        ));
        assert!(batch.items.is_empty());
        let path = tmp.path().join("test.aaproj");
        crate::editor::create(&path)?;
        let mut d = Document::open(&path)?;
        let start = arr(&d.p["episodes"][d.ep], "scenes").len();
        let ep = d.ep;
        assert_eq!(batch.commit_stages(&mut d, true)?, 2);
        d.save()?;
        drop(d);
        let d = Document::open(&path)?;
        let sounds = arr(&d.p["assets"], "sounds");
        assert_eq!(sounds.len(), 1);
        let bytes = fs::read(d.root().join(st(&sounds[0], "url")))?;
        assert_eq!(&bytes[44..], samples.as_slice());
        let scenes = &arr(&d.p["episodes"][ep], "scenes")[start..];
        let tracks = scenes
            .iter()
            .flat_map(|s| arr(&s["setup"], "objects"))
            .filter(|o| o["type"] == "audio")
            .collect::<Vec<_>>();
        assert_eq!(tracks.len(), 2);
        assert!(
            tracks
                .iter()
                .all(|o| o["refId"] == sounds[0]["id"] && o.get("aaStageSound").is_none())
        );
        let cues = arr(tracks[0], "aaAnimateCues");
        assert_eq!(
            cues.iter().map(|c| st(c, "sync")).collect::<Vec<_>>(),
            ["event", "start", "stop", "stream"]
        );
        assert_eq!(n(&cues[0], "startMs", 0.), 50.);
        assert_eq!(n(&cues[3], "endMs", 0.), 350.);
        assert!((n(&cues[3], "inMs", 0.) - 10.).abs() < 0.001);
        assert!((n(&cues[3], "outMs", 0.) - 50.).abs() < 0.001);
        assert_eq!(cues[3]["plays"], 2);
        assert_eq!(tracks[1]["aaAnimateCues"][0]["plays"], 0);
        crate::media::Mix::episode(d.root(), &d.p, &json!({"scenes":scenes}))?;
        Ok(())
    }

    #[test]
    fn fla_embedded_wav_ignores_guide_and_unselected_scene() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let xml = r#"<DOMDocument><media><DOMSoundItem name="a" href="a.wav"/></media><timelines>
            <DOMTimeline><layers><DOMLayer><frames><DOMFrame soundName="a"/></frames></DOMLayer></layers></DOMTimeline>
            <DOMTimeline><layers><DOMLayer layerType="guide"><frames><DOMFrame soundName="a"/></frames></DOMLayer>
            <DOMLayer><frames><DOMFrame soundName="a" soundSync="unknown"/></frames></DOMLayer></layers></DOMTimeline>
            </timelines></DOMDocument>"#;
        let desc = roxmltree::Document::parse(
            r#"<DOMSoundItem format="8000 16bit Stereo" sampleCount="2"/>"#,
        )?;
        assert!(pcm(desc.root_element(), &[0; 4]).is_none());
        let wav = pcm(desc.root_element(), &[0; 8]).unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in [
            ("DOMDocument.xml", xml.as_bytes()),
            ("LIBRARY/a.wav", wav.as_slice()),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())?;
            zip.write_all(bytes)?;
        }
        let mut batch = Batch::default();
        batch.fla(&zip.finish()?.into_inner())?;
        assert_eq!(batch.stages[0].sounds[0].bytes, wav);
        assert!(batch.stages[1].sounds.is_empty());
        assert!(batch.stages[1].notes.contains("未知音频同步方式已跳过"));
        batch.stages[0].selected = false;
        let path = tmp.path().join("empty.aaproj");
        crate::editor::create(&path)?;
        let mut d = Document::open(&path)?;
        assert_eq!(batch.commit_stages(&mut d, false)?, 1);
        assert!(arr(&d.p["assets"], "sounds").is_empty());
        Ok(())
    }
}
