use super::*;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{path::Path, sync::atomic::AtomicBool};

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
enum Purpose {
    Background,
    #[default]
    Shot,
    Effect,
}

impl Purpose {
    fn code(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Shot => "shot",
            Self::Effect => "effect",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Background => "背景",
            Self::Shot => "镜头",
            Self::Effect => "特效",
        }
    }

    fn asset_kind(self) -> (&'static str, &'static str) {
        match self {
            Self::Background => ("background", "backgrounds"),
            Self::Shot | Self::Effect => ("prop", "props"),
        }
    }
}

#[derive(Default)]
pub(super) struct Draft {
    service: String,
    prompt: String,
    purpose: Purpose,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Job {
    id: String,
    project: PathBuf,
    prompt: String,
    purpose: Purpose,
}

impl Job {
    fn new(project: PathBuf, prompt: String, purpose: Purpose) -> Self {
        Self {
            id: crate::editor::uid(),
            project: project.canonicalize().unwrap_or(project),
            prompt,
            purpose,
        }
    }

    pub(super) fn label(&self, service: &str) -> String {
        format!("生成视频 · {} · {service}", self.purpose.label())
    }

    pub(super) fn fresh(&mut self) {
        self.id = crate::editor::uid();
    }

    pub(super) fn same_run(&self, other: &Self) -> bool {
        self.id == other.id
    }

    fn dir(&self) -> Result<PathBuf> {
        ensure!(
            self.id.starts_with("aa_")
                && self
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
            "无效的视频任务标识"
        );
        Ok(
            PathBuf::from(std::env::var_os("LOCALAPPDATA").context("缺少用户目录")?)
                .join("AnimationAgent/AI/generated-video")
                .join(&self.id),
        )
    }

    fn imported(&self, doc: &Document) -> bool {
        let (_, library) = self.purpose.asset_kind();
        arr(&doc.p["assets"], library)
            .iter()
            .any(|asset| st(asset, "aaVideoJob") == self.id)
    }

    fn import(&self, path: &Path, doc: &mut Document) -> Result<()> {
        ensure!(self.project == doc.path, "请打开任务所属工程");
        if self.imported(doc) {
            return Ok(());
        }
        let batch = crate::project::imports::Batch::load(vec![path.to_owned()], false)?;
        let (kind, library) = self.purpose.asset_kind();
        review::apply(doc, |d| {
            ensure!(batch.commit(d, kind, false, 30.)? == 1, "视频导入结果异常");
            let asset = d.p["assets"][library]
                .as_array_mut()
                .and_then(|assets| assets.last_mut())
                .context("视频素材缺失")?;
            asset["name"] = json!(format!("AI 视频 · {}", self.purpose.label()));
            asset["aaSource"] = json!("AI 视频生成");
            asset["aaVideoJob"] = json!(self.id);
            Ok(())
        })
    }
}

pub(super) struct Running {
    pub(super) cancel: Arc<AtomicBool>,
    handle: JoinHandle<Result<PathBuf>>,
}

pub(super) fn form(
    ui: &mut Ui,
    draft: &mut Draft,
    profiles: &[Profile],
    doc: &Document,
) -> Option<(Job, Profile)> {
    ui.collapsing("生成视频素材", |ui| {
        if !profiles.iter().any(Profile::video) {
            ui.label("请先在设置的 API 服务中配置视频生成服务。");
            return None;
        }
        egui::ComboBox::from_id_salt("video-service")
            .selected_text(if draft.service.is_empty() {
                "选择视频服务"
            } else {
                &draft.service
            })
            .show_ui(ui, |ui| {
                for profile in profiles.iter().filter(|p| p.video()) {
                    ui.selectable_value(&mut draft.service, profile.name.clone(), &profile.name);
                }
            });
        ui.horizontal(|ui| {
            for purpose in [Purpose::Background, Purpose::Shot, Purpose::Effect] {
                ui.selectable_value(&mut draft.purpose, purpose, purpose.label());
            }
        });
        ui.add(
            egui::TextEdit::multiline(&mut draft.prompt)
                .hint_text("描述要生成的画面与动作")
                .char_limit(4000),
        );
        let profile = profiles
            .iter()
            .find(|p| p.video() && p.name == draft.service);
        let prompt = draft.prompt.trim();
        if ui
            .add_enabled(
                profile.is_some()
                    && !doc.path.as_os_str().is_empty()
                    && !doc.p.is_null()
                    && !prompt.is_empty(),
                egui::Button::new("视频生成加入队列"),
            )
            .clicked()
        {
            let work = (
                Job::new(doc.path.clone(), prompt.into(), draft.purpose),
                profile?.clone(),
            );
            draft.prompt.clear();
            return Some(work);
        }
        None
    })
    .body_returned
    .flatten()
}

pub(super) fn dispatch(center: &mut Center, job: Job, profile: Profile) -> Result<()> {
    ensure!(
        profile.video() && center.profiles.contains(&profile),
        "视频生成服务已变更"
    );
    let dir = job.dir()?;
    let what = if dir.join("task.dat").is_file() {
        "继续查询已有视频任务及下载成片".to_owned()
    } else {
        format!(
            "提交{}视频提示词（{} 字符）",
            job.purpose.label(),
            job.prompt.chars().count()
        )
    };
    ensure!(confirm_api(&profile, &what), "已取消外发");
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let handle = std::thread::Builder::new()
        .name("video-generation".into())
        .spawn(move || {
            crate::api::video::generate(&profile, &job.prompt, job.purpose.code(), &dir, &flag)
        })?;
    center.queue.video_running = Some(Running { cancel, handle });
    Ok(())
}

pub(super) fn poll(queue: &mut Queue) {
    if !queue
        .video_running
        .as_ref()
        .is_some_and(|task| task.handle.is_finished())
    {
        return;
    }
    let task = queue.video_running.take().unwrap();
    match task.handle.join() {
        Ok(Ok(path)) => queue.files(vec![path]),
        Ok(Err(e)) => queue.finish(false, format!("{e:#}")),
        Err(_) => queue.finish(false, "视频生成线程中断".into()),
    }
}

pub(super) fn review(ui: &mut Ui, item: &Report, doc: &mut Document, message: &mut String) {
    let (Some(store::Saved::Video(job, _)), true, Some(path)) =
        (&item.job, item.ok, item.files.first())
    else {
        return;
    };
    let imported = job.imported(doc);
    if ui
        .add_enabled(
            job.project == doc.path && !imported,
            egui::Button::new(if imported {
                "已导入素材库"
            } else {
                "导入所属工程素材库"
            }),
        )
        .clicked()
    {
        *message = job.import(path, doc).map_or_else(
            |e| format!("视频导入失败：{e:#}"),
            |_| "已导入工程素材库".into(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_job_retry_preserves_identity_until_explicit_restart() -> Result<()> {
        let mut center = Center::default();
        let mut profile = PLATFORMS
            .iter()
            .map(|p| p.instance())
            .find(Profile::video)
            .unwrap();
        profile.key = "video-secret".into();
        center.profiles.push(profile.clone());
        let job = Job::new("project".into(), "prompt".into(), Purpose::Effect);
        let saved = store::Saved::capture(&Work::Video(job.clone(), Box::new(profile)));
        let json = serde_json::to_string(&saved)?;
        assert!(!json.contains("video-secret"));
        let saved: store::Saved = serde_json::from_str(&json)?;
        let Work::Video(mut restored, profile) = saved.restore(&center)? else {
            anyhow::bail!("视频任务恢复类型错误");
        };
        assert_eq!(restored.id, job.id);
        assert_eq!(restored.project, job.project);
        assert_eq!(restored.purpose.asset_kind(), ("prop", "props"));
        assert_eq!(
            Purpose::Background.asset_kind(),
            ("background", "backgrounds")
        );
        assert_eq!(profile.key, "video-secret");
        let report = Report {
            elapsed_ms: None,
            files: vec![],
            review: Default::default(),
            name: job.label("demo"),
            job: Some(store::Saved::capture(&Work::Video(
                restored.clone(),
                profile,
            ))),
            ok: false,
            message: String::new(),
            source: None,
        };
        assert!(serde_json::to_string(&report)?.contains(&job.id));
        restored.fresh();
        assert_ne!(restored.id, job.id);
        Ok(())
    }

    #[test]
    #[ignore = "requires local FFmpeg with an MP4 decoder"]
    fn import_generated_mp4_into_original_project_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let project = dir.path().join("original.aaproj");
        let clip = dir.path().join("generated.mp4");
        crate::editor::create(&project)?;
        std::fs::write(
            &clip,
            include_bytes!("../../../engine/media/video-fixtures/opaque.mp4"),
        )?;

        let job = Job::new(project.clone(), "prompt".into(), Purpose::Background);
        assert!(job.import(&clip, &mut Document::default()).is_err());
        let mut doc = Document::open(&project)?;
        job.import(&clip, &mut doc)?;
        assert!(job.imported(&doc));
        doc = Document::open(&project)?;
        job.import(&clip, &mut doc)?;
        let assets = arr(&doc.p["assets"], "backgrounds");
        assert_eq!(
            assets
                .iter()
                .filter(|a| st(a, "aaVideoJob") == job.id)
                .count(),
            1
        );
        let asset = assets
            .iter()
            .find(|a| st(a, "aaVideoJob") == job.id)
            .unwrap();
        assert_eq!(asset["type"], "video");
        assert!(asset["durationMs"].as_f64().unwrap_or_default() > 0.);
        assert!(doc.root().join(st(asset, "url")).is_file());
        Ok(())
    }
}
