use super::*;
impl Studio {
    pub(super) fn synth(&mut self, batch: bool) -> Result<()> {
        self.doc.convert()?;
        self.doc.save()?;
        let path = self.doc.path.clone();
        let root = self.doc.root().to_owned();
        let before = self.doc.scene().clone();
        let i = (!batch).then_some(self.doc.block);
        let actors = self.doc.p["actors"].clone();
        let narrator = self.doc.p["narrator"].clone();
        let endpoint = self.endpoint.clone();
        let voice = self.voice;
        self.job_as(TaskKind::Speech, move || {
            Ok(Finished::Edit(media::synthesize(
                (&path, &root),
                before,
                i,
                endpoint,
                voice,
                &actors,
                &narrator,
            )?))
        });
        Ok(())
    }
    pub(super) fn export(&mut self) -> Result<()> {
        self.doc.save()?;
        if let Some(dest) = rfd::FileDialog::new()
            .add_filter("MP4", &["mp4"])
            .set_file_name("动画.mp4")
            .save_file()
        {
            let p = self.doc.p.clone();
            let i = self.doc.ep;
            let root = self.doc.root().to_owned();
            let progress = self.progress.clone();
            self.job_as(TaskKind::Export, move || {
                media::export(&root, &p, &p["episodes"][i], &dest, progress)?;
                Ok(Finished::Video(dest))
            });
        }
        Ok(())
    }
    pub(super) fn playback(&mut self) -> Result<()> {
        if self.playing.is_some() {
            self.stop();
            return Ok(());
        }
        self.setup = false;
        if self.time >= length(self.doc.scene()) - 0.1 {
            self.time = 0.;
        }
        let ep = &self.doc.p["episodes"][self.doc.ep];
        let offset = arr(ep, "scenes")
            .iter()
            .take(self.doc.sc)
            .map(length)
            .sum::<f32>()
            + self.time;
        match Mix::episode(self.doc.root(), &self.doc.p, ep)
            .and_then(|m| m.play(offset, self.player.speed, self.player.audio_gain.clone()))
        {
            Ok(stream) => self.audio = stream,
            Err(e) => self.status = format!("静音预览 · {e}"),
        }
        self.playing = Some((Instant::now(), offset));
        Ok(())
    }
    pub(super) fn tick(&mut self, ui: &Ui) -> Result<()> {
        if let Some((start, offset)) = self.playing {
            let mut t = start.elapsed().as_secs_f32() * 1000. * self.player.speed + offset;
            let list = arr(&self.doc.p["episodes"][self.doc.ep], "scenes");
            let mut i = 0;
            while i + 1 < list.len() && t >= length(&list[i]) {
                t -= length(&list[i]);
                i += 1;
            }
            if i != self.doc.sc {
                self.doc.select(self.doc.ep, i);
            }
            let end = length(self.doc.scene());
            self.time = t.min(end);
            if t >= end {
                self.stop();
                if self.player.looping {
                    self.doc.select(self.doc.ep, 0);
                    self.time = 0.;
                    self.playback()?;
                }
            }
            ui.ctx().request_repaint();
        }
        if let Some(rx) = &self.worker {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
            match rx.try_recv() {
                Ok(r) => {
                    self.finish_task();
                    match r? {
                        Finished::Import(batch) => {
                            self.importing = Some(import::Dialog::new(batch, self.source));
                            self.status = "请确认导入的素材".into();
                        }
                        Finished::Edit(changes) => {
                            self.doc.accepted(&changes)?;
                            self.status = format!("已更新 {} 个场景，可以撤销", changes.len());
                            self.render_key.clear();
                        }
                        Finished::Shared(p) => self.status = format!("已打包 {}", p.display()),
                        Finished::Preview(plan, delta) => self.confirm_share(plan, delta),
                        Finished::Video(p) => self.status = format!("已导出 {}", p.display()),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.finish_task();
                    self.status = "后台任务异常结束".into();
                }
                _ => {}
            }
        }
        Ok(())
    }
}
