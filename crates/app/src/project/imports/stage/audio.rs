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

// A window maps consecutive local frames to consecutive scene frames. Split
// only at symbol loop boundaries, never scan the whole scene per sound.
#[derive(Clone, Copy)]
pub(super) struct Window {
    scene: u32,
    local: u32,
    len: u32,
}
pub(super) fn windows(clock: &[V], frames: u32, budget: &mut usize) -> Result<Vec<Window>> {
    let mut runs = vec![Window {
        scene: 0,
        local: 0,
        len: frames,
    }];
    for c in clock {
        let begin = n(c, "beginFrame", 0.) as u32;
        let end = n(c, "endFrame", frames as f32) as u32;
        let count = (n(c, "count", 1.) as u32).max(1);
        let first = (n(c, "first", 0.) as u32).min(count - 1);
        let mut next = Vec::new();
        for run in runs {
            let mut at = begin.max(run.local);
            let stop = end.min(run.local + run.len);
            while at < stop {
                let t = at - begin + first;
                let (local, len) = match st(c, "mode") {
                    "single frame" | "singleFrame" => break,
                    "play once" | "playOnce" if t >= count => break,
                    _ => (t % count, (stop - at).min(count - t % count)),
                };
                *budget = budget.checked_sub(1).context("嵌套声音时间轴展开超限")?;
                next.push(Window {
                    scene: run.scene + (at - run.local),
                    local,
                    len,
                });
                at += len;
            }
        }
        runs = next;
    }
    Ok(runs)
}
impl Builder<'_> {
    pub(super) fn sound_frame(
        &mut self,
        frame: Node,
        runs: &[Window],
        tracks: &mut BTreeMap<String, Vec<V>>,
    ) -> Result<()> {
        let Some(name) = frame.attribute("soundName").filter(|n| !n.is_empty()) else {
            return Ok(());
        };
        let sync = frame.attribute("soundSync").unwrap_or("event");
        if !matches!(sync, "event" | "start" | "stop" | "stream") {
            self.warn("未知音频同步方式已跳过");
            return Ok(());
        }
        let at = num(frame, "index", 0.) as u32;
        let end = at + num(frame, "duration", 1.).max(1.) as u32;
        let repeat = if frame.attribute("soundLoopMode") == Some("loop") {
            0
        } else {
            num(frame, "soundLoop", 1.).clamp(1., 65535.) as u32
        };
        let mut cue =
            json!({"sync":sync,"plays":repeat,"inMs":num(frame,"inPoint44",0.).max(0.)/44.1});
        if frame.has_attribute("outPoint44") {
            cue["outMs"] = json!(num(frame, "outPoint44", 0.).max(0.) / 44.1);
        }
        let mut envelope = BTreeMap::new();
        for p in frame
            .descendants()
            .filter(|p| p.has_tag_name("SoundEnvelopePoint"))
        {
            self.spend(1)?;
            let mark = num(p, "mark44", num(p, "mark", 0.)) as u32;
            let gain = |k| num(p, k, 32768.).clamp(0., 32768.) / 32768.;
            envelope.insert(
                mark,
                json!([mark as f64 / 44.1, gain("level0"), gain("level1")]),
            );
        }
        let cost = envelope.len() + 1;
        if !envelope.is_empty() {
            cue["envelope"] = V::Array(envelope.into_values().collect());
        }
        let ms = |f: u32| f as f32 * 1000. / self.stage.fps;
        for run in runs {
            let first = run.local.max(at);
            let until = (run.local + run.len).min(end);
            if first >= until || (first != at && sync != "stream") {
                continue;
            }
            self.budget = self
                .budget
                .checked_sub(cost)
                .context("声音关键帧或包络展开超限")?;
            let mut event = cue.clone();
            event["startMs"] = json!(ms(run.scene + first - run.local));
            event["endMs"] = json!(ms(run.scene + until - run.local));
            if first > at {
                event["skipMs"] = json!(ms(first - at));
            }
            tracks
                .entry(animate::library_key(name).into_owned())
                .or_default()
                .push(event);
        }
        Ok(())
    }
}

pub(in crate::project::imports) fn attach(
    root: Node,
    stages: &mut [Stage],
    mut fetch: impl FnMut(&str) -> Result<Option<Vec<u8>>>,
) -> Result<()> {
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
    for stage in stages {
        let mut slots = HashMap::<String, usize>::new();
        let mut missing = 0;
        let pending = stage
            .scene
            .as_object_mut()
            .unwrap()
            .remove("_xflSounds")
            .unwrap_or_default();
        for track in pending.as_array().into_iter().flatten() {
            let name = st(track, "name");
            if !cache.contains_key(name) {
                let source = match items.get(name) {
                    Some(&item) => resource(item, &mut fetch)?,
                    None => None,
                };
                if let Some(pic) = &source {
                    bytes += pic.bytes.len();
                    ensure!(bytes <= 256 * MB, "音频总量超限");
                }
                cache.insert(name.to_owned(), source);
            }
            let Some(pic) = &cache[name] else {
                missing += arr(track, "cues").len();
                continue;
            };
            let slot = *slots.entry(name.to_owned()).or_insert_with(|| {
                stage.sounds.push(pic.clone());
                stage.sounds.len() - 1
            });
            let mut o = object("audio", track["label"].as_str().unwrap_or(name), 0., 0.);
            o["aaStageSound"] = json!(slot);
            o["aaSoundName"] = json!(name);
            o["aaXflLayer"] = track["layer"].clone();
            o["playbackState"] = json!("stop");
            o["aaAnimateCues"] = track["cues"].clone();
            let setup = &mut stage.scene["setup"];
            ensure!(arr(setup, "objects").len() < 8192, "场景音轨及对象数超限");
            push(setup, "renderChain", o["id"].clone());
            push(setup, "objects", o);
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
