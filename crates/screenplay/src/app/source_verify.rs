//! Background SHA-256 verification of the currently selected indexed range.
//! File contents are hashed in a worker with bounded streaming reads; the UI
//! never computes a full-file hash and no model request is issued before a
//! fresh verification result has been accepted.

use super::source_jobs::{
    IndexJobEvent, JobHandle, JobKind, SourceLibraryState, VerifyIntent, VerifyProgress,
    VerifyPurpose,
};
use anyhow::{Context, Result, bail};
use screenplay_core::Aascript;
use screenplay_core::source_index::normalize::{
    normalize_bytes, sha256_file_streaming,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
struct VerifyTarget {
    title: String,
    path: Option<PathBuf>,
    inline: Option<String>,
    expected_sha256: String,
    expected_bytes: u64,
}

fn resolve_path(reference: &str, document_path: Option<&Path>) -> PathBuf {
    let path = Path::new(reference);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        document_path
            .and_then(Path::parent)
            .unwrap_or_else(|| Path::new("."))
            .join(path)
    }
}

fn build_targets(document: &Aascript, document_path: Option<&Path>) -> Result<Vec<VerifyTarget>> {
    let index = &document.sources.index;
    if index.generation.trim().is_empty() {
        bail!("当前文档没有可校验的本地索引");
    }
    let ranged = index.range_chapters();
    if ranged.is_empty() && index.range.is_some() {
        bail!("改编范围端点已失效；请重新选择并确认范围，未开始校验或外发");
    }
    let source_ids = ranged
        .iter()
        .map(|chapter| chapter.source_id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let mut targets = Vec::new();
    for material in &document.sources.materials {
        if !source_ids.contains(&material.id) {
            continue;
        }
        if material.id == "src_brief"
            && document.header().input.kind == screenplay_core::InputKind::Description
        {
            let expected = material
                .extra
                .get("normalizedSha256")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("长篇故事描述缺少已绑定内容指纹，请重新建立本地索引"))?;
            let brief = &document.header().input.brief;
            targets.push(VerifyTarget {
                title: "故事描述".into(),
                path: None,
                inline: Some(brief.clone()),
                expected_sha256: expected.to_owned(),
                expected_bytes: brief.len() as u64,
            });
            continue;
        }
        let Some(reference_id) = material.external_reference.as_ref() else {
            continue;
        };
        let reference = document
            .references
            .files
            .iter()
            .find(|item| &item.id == reference_id)
            .ok_or_else(|| anyhow::anyhow!("来源材料 {} 缺少外部引用记录", material.id))?;
        targets.push(VerifyTarget {
            title: material.title.clone(),
            path: Some(resolve_path(&reference.path, document_path)),
            inline: None,
            expected_sha256: reference.sha256.clone(),
            expected_bytes: reference.size,
        });
    }
    if targets.is_empty() {
        bail!("所选改编范围没有可校验的来源文件");
    }
    Ok(targets)
}

/// Pure-ish background worker core; unit tests call it with a real temporary
/// file and an atomic cancel flag.
fn run_verification(
    targets: &[VerifyTarget],
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(&str, usize, usize, u64, u64),
) -> Result<()> {
    let files_total = targets.len();
    #[cfg(feature = "smoke-index")]
    let pacing_ms = std::env::var("ANIMATION_AGENT_SCREENPLAY_VERIFY_CHUNK_DELAY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    #[cfg(not(feature = "smoke-index"))]
    let pacing_ms = 0u64;
    let progress_interval = if pacing_ms > 0 {
        Duration::ZERO
    } else {
        Duration::from_millis(45)
    };
    for (file_index, target) in targets.iter().enumerate() {
        if cancelled() {
            bail!("已取消来源校验");
        }
        progress(&target.title, file_index, files_total, 0, target.expected_bytes);
        if let Some(inline) = &target.inline {
            let total = inline.len() as u64;
            let mut step = 0usize;
            let _ = &mut step;
            // normalize_bytes is CPU work in this worker, never on the UI.
            let normalized = normalize_bytes(inline.as_bytes()).map_err(anyhow::Error::msg)?;
            if cancelled() {
                bail!("已取消来源校验");
            }
            if normalized.normalized_sha256 != target.expected_sha256 {
                bail!("故事描述在建立索引后已修改；未发送旧索引或旧证据，请核对并刷新索引");
            }
            progress(
                &target.title,
                file_index + 1,
                files_total,
                total,
                total,
            );
            continue;
        }
        let path = target
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("来源「{}」缺少路径", target.title))?;
        let mut last_sent = Instant::now() - Duration::from_secs(1);
        let (actual, bytes) = sha256_file_streaming(path, cancelled, &mut |done, total| {
            if progress_interval.is_zero()
                || last_sent.elapsed() >= progress_interval
                || done == total
            {
                progress(&target.title, file_index, files_total, done, total);
                last_sent = Instant::now();
            }
        })
        .map_err(anyhow::Error::msg)?;
        if cancelled() {
            bail!("已取消来源校验");
        }
        if bytes != target.expected_bytes {
            bail!(
                "来源《{}》大小已变化（绑定 {} 字节，当前 {} 字节）；旧索引已过期，请核对并刷新索引",
                target.title,
                target.expected_bytes,
                bytes
            );
        }
        if !actual.eq_ignore_ascii_case(&target.expected_sha256) {
            bail!(
                "来源《{}》内容指纹已变化；旧索引已过期，请核对并刷新索引",
                target.title
            );
        }
        progress(
            &target.title,
            file_index + 1,
            files_total,
            bytes,
            bytes,
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_verification(
    state: &mut SourceLibraryState,
    document: Aascript,
    document_path: Option<PathBuf>,
    purpose: VerifyPurpose,
    model: String,
    consent: Option<super::source_jobs::MaterialConsent>,
) -> Result<()> {
    if state.job.is_some() {
        bail!("已有索引或校验任务在运行，请先等待或取消");
    }
    let targets = build_targets(&document, document_path.as_deref())?;
    let doc_id = document.header().id.clone();
    let index = &document.sources.index;
    let intent = VerifyIntent {
        purpose,
        document_id: doc_id.clone(),
        generation: index.generation.clone(),
        range: index.range.clone(),
        model,
        consent,
    };
    let job_id = state.next_job_id;
    state.next_job_id = state.next_job_id.saturating_add(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();
    state.receiver = Some(receiver);
    state.verify_intent = Some(intent);
    let files_total = targets.len();
    state.verify = Some(VerifyProgress {
        files_total,
        ..Default::default()
    });
    state.job = Some(JobHandle {
        id: job_id,
        kind: JobKind::VerifySource,
        document_id: doc_id.clone(),
        cancel: cancel.clone(),
        request_id: Arc::new(Mutex::new(String::new())),
        started: Instant::now(),
    });
    state.error = None;
    state.notice = None;
    std::thread::Builder::new()
        .name("sp05-verify-source".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_verification(&targets, &|| cancel.load(Ordering::SeqCst), &mut |title, file_index, files_total, done, total| {
                    let _ = sender.send(IndexJobEvent::VerifyProgress {
                        job_id,
                        document_id: doc_id.clone(),
                        file_name: title.to_owned(),
                        files_done: file_index,
                        files_total,
                        done,
                        total,
                    });
                    #[cfg(feature = "smoke-index")]
                    if done < total
                        && let Some(ms) = std::env::var("ANIMATION_AGENT_SCREENPLAY_VERIFY_CHUNK_DELAY_MS")
                            .ok()
                            .and_then(|value| value.parse::<u64>().ok())
                    {
                        // Test-only pacing after real bytes were hashed. No
                        // progress value is fabricated and the delay is absent
                        // from the normal Release build.
                        std::thread::sleep(Duration::from_millis(ms));
                    }
                })
            }));
            match result {
                Ok(Ok(())) => {
                    let _ = sender.send(IndexJobEvent::Verified {
                        job_id,
                        document_id: doc_id,
                        purpose,
                    });
                }
                Ok(Err(error)) => {
                    let message = error.to_string();
                    let _ = sender.send(if cancel.load(Ordering::SeqCst) {
                        IndexJobEvent::Cancelled {
                            job_id,
                            document_id: doc_id,
                            portable: None,
                            message: "已取消来源校验；没有开始外发或模型请求".into(),
                        }
                    } else {
                        IndexJobEvent::Failed {
                            job_id,
                            document_id: doc_id,
                            message,
                        }
                    });
                }
                Err(_) => {
                    let _ = sender.send(IndexJobEvent::Failed {
                        job_id,
                        document_id: doc_id,
                        message: "来源校验线程异常终止；没有开始外发".into(),
                    });
                }
            }
        })
        .context("无法启动来源校验线程")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn source_verification_can_be_cancelled() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("large.txt");
        std::fs::write(&path, vec![b'a'; 4 * 1024 * 1024])?;
        let hash = screenplay_core::sha256_file(&path)?;
        let target = VerifyTarget {
            title: "large".into(),
            path: Some(path),
            inline: None,
            expected_sha256: hash,
            expected_bytes: 4 * 1024 * 1024,
        };
        let cancel = AtomicBool::new(false);
        let error = run_verification(
            &[target],
            &|| cancel.load(Ordering::SeqCst),
            &mut |_, _, _, done, _| {
                if done > 0 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("已取消"), "{error}");
        Ok(())
    }
}
