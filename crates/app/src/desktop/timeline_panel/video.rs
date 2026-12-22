use super::*;
use crate::timeline::VideoClip;

pub(super) fn is_video(doc: &Document, i: usize) -> bool {
    let o = &doc.objs()[i];
    matches!(st(o, "type"), "prop" | "background" | "video") && asset(&doc.p, o)["type"] == "video"
}

pub(super) fn tracks(doc: &Document) -> Vec<usize> {
    (0..doc.objs().len())
        .filter(|&i| is_video(doc, i))
        .collect()
}

#[derive(Clone, Copy)]
enum Handle {
    Left,
    Body,
    Right,
}

fn edit(c: &mut VideoClip, handle: Handle, delta: f32, source_end: f32, total: f32) {
    let rate = c.playback_rate;
    let min_span = rate.max(1.).min(c.source_out_ms - c.source_in_ms);
    match handle {
        Handle::Body => c.start_ms = (c.start_ms + delta).clamp(0., total.min(86_400_000.)),
        Handle::Left => {
            let available = if c.reverse {
                source_end - c.source_out_ms
            } else {
                c.source_in_ms
            };
            let shift = (delta * rate).clamp(
                (-available).max(-c.start_ms * rate),
                (c.source_out_ms - c.source_in_ms - min_span).max(0.),
            );
            c.start_ms = (c.start_ms + shift / rate).max(0.);
            if c.reverse {
                c.source_out_ms = (c.source_out_ms - shift).min(source_end);
            } else {
                c.source_in_ms = (c.source_in_ms + shift).max(0.);
            }
        }
        Handle::Right if c.reverse => {
            c.source_in_ms = (c.source_in_ms - delta * rate)
                .min(c.source_out_ms - min_span)
                .max(0.);
        }
        Handle::Right => {
            c.source_out_ms = (c.source_out_ms + delta * rate)
                .max(c.source_in_ms + min_span)
                .min(source_end);
        }
    }
    c.fade_in_ms = c.fade_in_ms.min(c.duration_ms());
    c.fade_out_ms = c.fade_out_ms.min(c.duration_ms());
}

fn insert_after(owner: &mut V, field: &str, original: &str, key: &str) {
    if let Some(ids) = owner.get_mut(field).and_then(V::as_array_mut)
        && let Some(index) = ids.iter().position(|v| v == original)
    {
        ids.insert(index + 1, json!(key));
    }
}

impl Studio {
    pub(super) fn video_cut(&self, i: usize) -> Option<f32> {
        let o = &self.doc.objs()[i];
        let c = VideoClip::read(o, asset(&self.doc.p, o));
        let distance = (self.time - c.start_ms) * c.playback_rate;
        let cut = if c.reverse {
            c.source_out_ms - distance
        } else {
            c.source_in_ms + distance
        };
        let min = c.playback_rate.max(1.);
        (cut >= c.source_in_ms + min && cut <= c.source_out_ms - min).then_some(cut)
    }

    pub(super) fn split_video(&mut self, i: usize) -> Result<()> {
        self.stop();
        self.doc.save()?;
        if self.doc.selected() != Some(i) || !is_video(&self.doc, i) {
            return Ok(());
        }
        let Some(cut) = self.video_cut(i) else {
            return Ok(());
        };
        let o = &self.doc.objs()[i];
        let a = asset(&self.doc.p, o);
        let mut head = VideoClip::read(o, a);
        let mut tail = VideoClip::read(o, a);
        if head.reverse {
            head.source_in_ms = cut;
            tail.source_out_ms = cut;
        } else {
            head.source_out_ms = cut;
            tail.source_in_ms = cut;
        }
        head.end_mode = "hide".into();
        head.fade_out_ms = 0.;
        head.fade_in_ms = head.fade_in_ms.min(head.duration_ms());
        tail.start_ms = self.time;
        tail.fade_in_ms = 0.;
        tail.fade_out_ms = tail.fade_out_ms.min(tail.duration_ms());
        let original = st(o, "id").to_owned();
        let mut copy = o.clone();
        let key = uid();
        copy["id"] = json!(key);
        tail.write(&mut copy);
        let setup = &mut self.doc.scene_mut()["setup"];
        let objects = setup["objects"]
            .as_array_mut()
            .context("视频对象列表无效")?;
        objects[i]["aaVideoFadeOut"] = json!(0);
        copy["aaVideoFadeIn"] = json!(0);
        head.write(&mut objects[i]);
        objects.insert(i + 1, copy);
        for owner in objects {
            for field in ["childIds", "renderChain", "targetIds"] {
                insert_after(owner, field, &original, &key);
            }
        }
        insert_after(setup, "renderChain", &original, &key);
        self.doc.object = key;
        Ok(())
    }

    pub(super) fn video_track(
        &mut self,
        ui: &mut Ui,
        i: usize,
        lane: Rect,
        total: f32,
    ) -> Result<()> {
        let o = &self.doc.objs()[i];
        let key = st(o, "id").to_owned();
        let a = asset(&self.doc.p, o);
        let mut c = VideoClip::read(o, a);
        let source_end = n(a, "durationMs", c.source_out_ms).max(c.source_out_ms);
        let scale = lane.width() / total;
        let bounds = |clip: &VideoClip| {
            // Moving the last clip can extend the scene. Keep the start under the
            // pointer; the ruler rescales after release.
            let left =
                (lane.left() + clip.start_ms * scale).min(lane.right() - 9.0_f32.min(lane.width()));
            let width = (clip.duration_ms() * scale)
                .max(9.)
                .min(lane.right() - left);
            Rect::from_min_size(pos2(left, lane.top()), vec2(width, lane.height()))
        };
        let rect = bounds(&c);
        let id =
            ui.make_persistent_id(("video-clip", &self.doc.path, self.doc.ep, self.doc.sc, &key));
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let hit = |x: f32| {
            let edge = (rect.width() / 3.).min(7.);
            if x <= rect.left() + edge {
                Handle::Left
            } else if x >= rect.right() - edge {
                Handle::Right
            } else {
                Handle::Body
            }
        };
        if response.drag_started()
            && let Some(origin) = ui.input(|s| s.pointer.press_origin())
        {
            ui.data_mut(|d| d.insert_temp(id, (origin.x, hit(origin.x))));
        }
        // Preview from the original clip; only a release changes document history.
        let mut commit = false;
        if (response.dragged() || response.drag_stopped())
            && let Some((origin, handle)) = ui.data(|d| d.get_temp::<(f32, Handle)>(id))
            && let Some(pos) = ui.input(|s| s.pointer.latest_pos())
        {
            let delta = (pos.x - origin) / scale;
            let before = (c.start_ms, c.source_in_ms, c.source_out_ms);
            edit(&mut c, handle, delta, source_end, total);
            commit =
                response.drag_stopped() && before != (c.start_ms, c.source_in_ms, c.source_out_ms);
        }
        let selected = self.doc.object == key || response.clicked() || response.dragged();
        let rect = bounds(&c);
        let p = ui.painter();
        p.text(
            pos2(lane.left() - 53., lane.center().y),
            e::Align2::LEFT_CENTER,
            if o["aaVideoAudioOnly"] == true {
                "原声"
            } else {
                "视频"
            },
            e::FontId::proportional(13.),
            if selected { MINT } else { appearance::MUTED },
        );
        p.rect_filled(lane, 3., appearance::SURFACE);
        p.rect(
            rect,
            4.,
            C::from_rgb(34, 86, 99),
            Stroke::new(
                if selected { 2. } else { 1. },
                if selected {
                    MINT
                } else {
                    C::from_rgb(59, 130, 147)
                },
            ),
            e::StrokeKind::Inside,
        );
        for x in [rect.left() + 3., rect.right() - 3.] {
            p.vline(
                x,
                rect.top() + 6. ..=rect.bottom() - 6.,
                Stroke::new(2., C::WHITE),
            );
        }
        let name = if st(o, "name").is_empty() {
            st(a, "name")
        } else {
            st(o, "name")
        };
        if rect.width() > 30. && ui.is_rect_visible(rect) {
            let mut x = rect.left() + 9.;
            if rect.width() > 80.
                && let Some(tex) = poster(ui, self.doc.root(), st(a, "stillFrameCustomUrl"))
            {
                p.image(
                    tex.id(),
                    Rect::from_min_size(pos2(x, rect.top() + 3.), vec2(32., 19.)),
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    C::WHITE,
                );
                x += 37.;
            }
            p.with_clip_rect(rect.shrink2(vec2(8., 0.))).text(
                pos2(x, rect.center().y),
                e::Align2::LEFT_CENTER,
                format!(
                    "{name}  {}{:.2}s  {}×",
                    if c.reverse { "倒放 " } else { "" },
                    c.duration_ms() / 1000.,
                    c.playback_rate
                ),
                e::FontId::proportional(12.),
                C::WHITE,
            );
        }
        if c.audio_enabled && rect.width() > 12. && ui.is_rect_visible(lane) {
            let wave = Rect::from_min_size(rect.left_bottom(), vec2(rect.width(), 16.));
            p.rect_filled(wave, 2., appearance::SURFACE);
            waveform::paint_source(
                ui,
                wave,
                self.doc.root(),
                st(a, "url"),
                (c.source_out_ms - c.source_in_ms) / 1000.,
                c.source_in_ms / 1000.,
                c.reverse,
            );
        }
        let select = response.clicked() || response.drag_started();
        let cursor = match response.hover_pos().map(|pos| hit(pos.x)) {
            Some(Handle::Left | Handle::Right) => e::CursorIcon::ResizeHorizontal,
            _ => e::CursorIcon::Grab,
        };
        response.on_hover_cursor(cursor).on_hover_text(format!(
            "{name} · 场景 {:.0} ms · 素材 {:.0}–{:.0} ms\n拖动移动，拖动两端修剪",
            c.start_ms, c.source_in_ms, c.source_out_ms
        ));
        if select {
            self.stop();
            self.setup = false;
            self.doc.object = key.clone();
            self.workspace.request(PanelId::Properties);
        }
        if commit {
            self.doc.save()?;
            if let Some(o) = self.doc.scene_mut()["setup"]["objects"]
                .get_mut(i)
                .filter(|o| o["id"] == key)
            {
                c.write(o);
            }
        }
        Ok(())
    }
}

fn poster(ui: &Ui, root: &Path, url: &str) -> Option<e::TextureHandle> {
    if url.is_empty() {
        return None;
    }
    let id = ui.make_persistent_id(("video-poster", root, url));
    if let Some(tex) = ui.data(|d| d.get_temp::<Option<e::TextureHandle>>(id)) {
        return tex;
    }
    let texture = (|| {
        let path = crate::render::resolve(root, url).ok()?;
        let mut reader = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        let img = reader.decode().ok()?.thumbnail(96, 54).to_rgba8();
        let pixels = e::ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        );
        Some(
            ui.ctx()
                .load_texture(url, pixels, e::TextureOptions::LINEAR),
        )
    })();
    ui.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_trim_preserves_source_at_stationary_edge() {
        let o = json!({"videoClip":{"reverse":true,"startMs":500,"sourceInMs":200,"sourceOutMs":2200,"playbackRate":2}});
        let mut c = VideoClip::read(&o, &json!({"durationMs":3000}));
        edit(&mut c, Handle::Left, 100., 3000., 1500.);
        assert_eq!(
            (c.start_ms, c.source_out_ms, c.source_in_ms),
            (600., 2000., 200.)
        );
        edit(&mut c, Handle::Right, -100., 3000., 1500.);
        assert_eq!((c.source_in_ms, c.source_out_ms), (400., 2000.));
        edit(&mut c, Handle::Left, -5000., 3000., 1500.);
        assert_eq!((c.start_ms, c.source_out_ms), (100., 3000.));
        edit(&mut c, Handle::Right, 5000., 3000., 1500.);
        assert_eq!(c.source_in_ms, 0.);
    }

    #[test]
    fn rate_aware_trim_and_move() {
        let o = json!({"videoClip":{"startMs":500,"sourceInMs":200,"sourceOutMs":2200,"playbackRate":2}});
        let mut c = VideoClip::read(&o, &json!({"durationMs":3000}));
        edit(&mut c, Handle::Left, 100., 3000., 1500.);
        assert_eq!(
            (c.start_ms, c.source_in_ms, c.start_ms + c.duration_ms()),
            (600., 400., 1500.)
        );
        edit(&mut c, Handle::Body, 300., 3000., 1500.);
        assert_eq!(
            (c.start_ms, c.source_in_ms, c.source_out_ms),
            (900., 400., 2200.)
        );
        edit(&mut c, Handle::Right, 900., 3000., 1900.);
        assert_eq!(c.source_out_ms, 3000.);
        edit(&mut c, Handle::Left, -5000., 3000., 2200.);
        assert_eq!((c.start_ms, c.source_in_ms), (700., 0.));
        edit(&mut c, Handle::Right, -5000., 3000., 2200.);
        assert_eq!(c.duration_ms(), 1.);
    }
}

#[cfg(test)]
#[test]
fn video_insert_roundtrip_split_and_undo() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("插播测试.aaproj");
    crate::editor::create(&path)?;
    let mut app = Studio {
        doc: Document::open(&path)?,
        ..Default::default()
    };
    std::fs::write(
        tmp.path().join("tone.mp4"),
        include_bytes!("../../audio/fixtures/tone.mp4"),
    )?;
    let asset = json!({"id":"src","type":"video","name":"广告","durationMs":1000,"url":"tone.mp4"});
    push(&mut app.doc.p["assets"], "props", asset.clone());
    let mut clip = VideoClip::read(&V::Null, &asset);
    clip.audio_enabled = true;
    crate::desktop::assets::insert_video_scene(&mut app.doc, &asset, &clip)?;
    app.doc.save()?;
    app.time = 400.;
    app.split_video(0)?;
    app.doc.save()?;
    let mut reopened = Document::open(&path)?;
    reopened.select(0, 1);
    assert_eq!(length(reopened.scene()), 1000.);
    assert_eq!(reopened.objs().len(), 2);
    assert_eq!(reopened.objs()[1]["videoClip"]["sourceInMs"], 400.);
    assert_eq!(reopened.objs()[0]["videoClip"]["sourceOutMs"], 400.);
    app.doc.history(false)?;
    assert_eq!(
        app.doc.p["episodes"][0]["scenes"][1]["setup"]["objects"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    app.doc.select(0, 1);
    app.doc.scene_mut()["setup"]["objects"][0]["videoClip"]["reverse"] = json!(true);
    app.doc.object = st(&app.doc.objs()[0], "id").to_owned();
    app.time = 400.;
    app.split_video(0)?;
    let head = VideoClip::read(&app.doc.objs()[0], &asset);
    let tail = VideoClip::read(&app.doc.objs()[1], &asset);
    assert_eq!((head.source_in_ms, tail.source_out_ms), (600., 600.));
    assert_eq!(head.source_time(399.), Some(600.));
    assert_eq!(head.source_time(400.), None);
    assert_eq!(tail.source_time(400.), Some(599.));
    Ok(())
}
