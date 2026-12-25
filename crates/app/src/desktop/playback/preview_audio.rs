use super::*;
use media::{AudioProgress, PreparedAudio};
use std::sync::{Mutex, atomic::AtomicBool};

pub(super) struct Pending {
    path: PathBuf,
    episode: usize,
    scene: usize,
    time: f32,
    region: Option<(f32, f32)>,
    prompt: bool,
    progress: Arc<Mutex<AudioProgress>>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<PreparedAudio>>,
    ready: Option<Result<PreparedAudio>>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Studio {
    pub(super) fn prepare_audio(&mut self, region: Option<(f32, f32)>, prompt: bool) -> Result<()> {
        let project = self.doc.p.clone();
        let root = self.doc.root().to_owned();
        let episode = self.doc.ep;
        let progress = Arc::new(Mutex::new(AudioProgress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (state, flag) = (progress.clone(), cancel.clone());
        std::thread::Builder::new()
            .name("preview-audio".into())
            .spawn(move || {
                let result =
                    Mix::prepare_preview(&root, &project, &project["episodes"][episode], |p| {
                        ensure!(!flag.load(Ordering::Acquire), "已取消音频准备");
                        *state.lock().unwrap() = p;
                        Ok(())
                    });
                let _ = tx.send(result);
            })?;
        self.scrub.preparing = Some(Pending {
            path: self.doc.path.clone(),
            episode,
            scene: self.doc.sc,
            time: self.time,
            region,
            prompt,
            progress,
            cancel,
            rx,
            ready: None,
        });
        self.status = "正在准备预览音频…".into();
        Ok(())
    }

    pub(super) fn tick_preview_audio(&mut self, ui: &Ui) {
        let region = self.region();
        let Some(pending) = &mut self.scrub.preparing else {
            return;
        };
        if pending.path != self.doc.path
            || pending.episode != self.doc.ep
            || pending.scene != self.doc.sc
            || pending.time != self.time
            || pending.region != region
            || self.setup
            || self.playing.is_some()
        {
            self.stop();
            return;
        }
        if pending.ready.is_none() {
            ui.ctx().request_repaint_after(Duration::from_millis(60));
            pending.ready = match pending.rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(anyhow::anyhow!("音频准备任务异常结束")))
                }
            };
        }
        if pending
            .ready
            .as_ref()
            .is_some_and(|r| !pending.prompt || r.as_ref().is_ok_and(|a| a.issues.is_empty()))
        {
            self.start_prepared_audio();
            ui.ctx().request_repaint();
        }
    }

    fn start_prepared_audio(&mut self) {
        let Some(mut pending) = self.scrub.preparing.take() else {
            return;
        };
        let Some(result) = pending.ready.take() else {
            return;
        };
        let Some(sequence) = &self.scrub.sequence else {
            return;
        };
        let scenes = arr(&self.doc.p["episodes"][self.doc.ep], "scenes");
        if !sequence.matches(scenes, self.doc.sc) {
            self.stop_changed_preview();
            return;
        }
        let base = sequence.start(self.doc.sc);
        let offset = base + self.time;
        let bounds = pending
            .region
            .map(|(a, b)| (base + a, base + b))
            .or_else(|| self.repeat_episode().then(|| (0., sequence.total())));
        self.audio = None;
        self.status = match result {
            Ok(prepared) => match prepared.mix.play(
                offset,
                self.player.speed,
                self.player.audio_gain.clone(),
                bounds,
            ) {
                Ok(stream) => {
                    self.audio = stream;
                    if prepared.issues.is_empty() {
                        "正在预览".into()
                    } else {
                        format!("正在预览 · {} 段缺少可用配音", prepared.issues.len())
                    }
                }
                Err(err) => format!("静音预览 · {err:#}"),
            },
            Err(err) => format!("静音预览 · {err:#}"),
        };
        self.playing = Some((Instant::now(), offset));
    }

    pub(super) fn preview_audio_dialog(&mut self, ui: &Ui) -> bool {
        let Some(pending) = &self.scrub.preparing else {
            return false;
        };
        if !pending.prompt {
            return false;
        }
        let mut cancel = false;
        let mut play = false;
        let modal = e::Modal::new(e::Id::unique("preview-audio-prepare")).show(ui.ctx(), |ui| {
            ui.set_width(390.);
            ui.heading("准备预览音频");
            match pending.ready.as_ref() {
                None => {
                    let p = *pending.progress.lock().unwrap();
                    if let Some(scene) = p.scene {
                        ui.label(format!("正在读取场景 {} 的音频", scene + 1));
                    } else {
                        ui.label("正在检查配音与混音…");
                    }
                    ui.add(
                        e::ProgressBar::new(if p.total == 0 {
                            0.
                        } else {
                            p.done as f32 / p.total as f32
                        })
                        .text(format!("{} / {} 项", p.done, p.total)),
                    );
                }
                Some(Ok(prepared)) => {
                    ui.label(format!(
                        "{} 段没有可用配音。可播放已准备好的声音，或返回合成/修复配音。",
                        prepared.issues.len()
                    ));
                    e::ScrollArea::vertical().max_height(180.).show(ui, |ui| {
                        for issue in &prepared.issues {
                            ui.label(format!(
                                "场景 {} · 第 {} 段：{}",
                                issue.scene + 1,
                                issue.block + 1,
                                issue.reason
                            ));
                        }
                    });
                }
                Some(Err(err)) => {
                    ui.colored_label(C::LIGHT_RED, format!("音频准备失败：{err:#}"));
                }
            }
            ui.horizontal(|ui| {
                if let Some(result) = &pending.ready {
                    play = ui
                        .button(if result.is_ok() {
                            "继续预览"
                        } else {
                            "静音预览"
                        })
                        .clicked();
                }
                cancel = ui.button("取消").clicked();
            });
        });
        if play {
            self.start_prepared_audio();
        } else if cancel || modal.should_close() {
            self.stop();
            self.status = "已取消预览准备".into();
        }
        true
    }
}
