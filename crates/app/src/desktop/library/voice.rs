use super::job::Job;
use super::*;
use crate::{
    ai::Provider,
    media::{Mix, plan_speech},
};
use std::{
    sync::{Arc, atomic::AtomicU32},
    time::Duration,
};

const SAMPLE: &str = "你好，这是一段人物配音试听。";
const HTTP_ENDPOINT: &str = "http://127.0.0.1:7860/synthesize";
const HTTP_VOICE: u32 = 101026;

#[derive(Clone)]
struct Preview {
    query: String,
    gender: &'static str,
    endpoint: String,
    status: String,
    job: Option<Job<()>>,
}
impl Default for Preview {
    fn default() -> Self {
        Self {
            query: String::new(),
            gender: "",
            endpoint: HTTP_ENDPOINT.into(),
            status: String::new(),
            job: None,
        }
    }
}

struct Voice {
    id: String,
    name: String,
    gender: &'static str,
}

fn metadata(provider: &Provider) -> Vec<Voice> {
    match provider {
        // Compatibility IDs from the upstream CE snapshot, not a service availability claim.
        Provider::Http => [
            (101001, "智瑜", "female"),
            (101004, "智云", "male"),
            (101011, "智燕", "female"),
            (101013, "智辉", "male"),
            (101015, "智萌", "male"),
            (101016, "智甜", "female"),
            (101019, "智彤", "female"),
            (101021, "智瑞", "male"),
            (101026, "智希", "female"),
            (101027, "智梅", "female"),
            (101030, "智柯", "male"),
            (101054, "智友", "male"),
            (101055, "智付", "female"),
            (501000, "智斌", "male"),
            (501001, "智兰", "female"),
            (501002, "智菊", "female"),
            (501003, "智宇", "male"),
            (501004, "月华", "female"),
            (501005, "飞镜", "male"),
            (501006, "千嶂", "male"),
            (501007, "浅草", "male"),
            (501008, "WeJames", "male"),
            (501009, "WeWinny", "female"),
            (502001, "智小柔", "female"),
            (502003, "智小敏", "female"),
            (502004, "智小满", "female"),
            (502005, "智小解", "male"),
            (502006, "智小悟", "male"),
            (502007, "智小虎", "male"),
            (601008, "爱小豪", "male"),
            (601009, "爱小芊", "female"),
            (601010, "爱小娇", "female"),
            (601011, "爱小川", "male"),
            (601012, "爱小璟", "female"),
            (601013, "爱小伊", "female"),
            (601014, "爱小简", "male"),
            (602003, "爱小悠", "female"),
            (602004, "暖心阿灿", "male"),
            (602005, "专业梓欣", "female"),
            (603000, "懂事少年", "male"),
            (603001, "潇湘妹妹", "female"),
            (603002, "软萌心心", "male"),
            (603003, "随和老李", "male"),
            (603004, "温柔小柠", "female"),
            (603005, "知心大林", "male"),
            (603006, "沉稳青叔", "male"),
            (603007, "邻家女孩", "female"),
        ]
        .into_iter()
        .map(|(id, name, gender)| Voice {
            id: id.to_string(),
            name: name.into(),
            gender,
        })
        .collect(),
        Provider::LocalCpu(_) => (0..=173)
            .map(|id| Voice {
                id: id.to_string(),
                name: format!("本地说话人 {id}"),
                gender: "unknown",
            })
            .collect(),
        Provider::Approved(p) => p
            .platform()
            .into_iter()
            .flat_map(|platform| &platform.voices)
            .map(|id| {
                let gender = if p.base.trim_end_matches('/') == "https://dashscope.aliyuncs.com" {
                    match id.as_str() {
                        "Cherry" | "Serena" | "Chelsie" | "Jada" => "female",
                        "Ethan" | "Dylan" => "male",
                        _ => "unknown",
                    }
                } else {
                    "unknown"
                };
                Voice {
                    id: id.clone(),
                    name: id.clone(),
                    gender,
                }
            })
            .collect(),
        _ => vec![],
    }
}

fn matches(voice: &Voice, query: &str, gender: &str) -> bool {
    let q = query.trim().to_lowercase();
    (gender.is_empty() || voice.gender == gender)
        && (voice.id.to_lowercase().contains(&q) || voice.name.to_lowercase().contains(&q))
}

pub(super) fn controls(ui: &mut Ui, cfg: &mut V, center: &mut super::super::models::Center) {
    let id = ui.scope_id().with("voice-catalog");
    let mut state = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Preview>(id).unwrap_or_default());
    if let Some(result) = state.job.as_ref().and_then(Job::poll) {
        state.job = None;
        state.status = result.map_or_else(|e| format!("试听失败：{e:#}"), |()| "试听完成".into());
    }
    if let Ok(provider) = center.resolve_voice(cfg) {
        let voices = metadata(&provider);
        let inactive =
            matches!(&provider, Provider::Approved(_)) && st(cfg, "aaService").is_empty();
        if inactive && !voices.is_empty() {
            ui.weak("要指定 API 音色，请先明确绑定 API 服务；否则沿用全局音色。");
        }
        if !voices.is_empty() && !inactive {
            ui.menu_button("检索音色（名称 / ID / 性别）", |ui| {
                ui.add(egui::TextEdit::singleline(&mut state.query).hint_text("音色名或 ID"));
                ui.horizontal_wrapped(|ui| {
                    for (key, label) in [
                        ("", "全部"),
                        ("female", "女声"),
                        ("male", "男声"),
                        ("unknown", "未标注"),
                    ] {
                        ui.selectable_value(&mut state.gender, key, label);
                    }
                });
                egui::ScrollArea::vertical()
                    .max_height(205.)
                    .show(ui, |ui| {
                        let mut count = 0;
                        for v in voices
                            .iter()
                            .filter(|v| matches(v, &state.query, state.gender))
                        {
                            count += 1;
                            let active = match &provider {
                                Provider::Http => st(cfg, "voiceId") == v.id,
                                Provider::LocalCpu(_) => {
                                    cfg["aaSpeaker"]
                                        .as_u64()
                                        .unwrap_or(center.speaker as u64)
                                        .to_string()
                                        == v.id
                                }
                                Provider::Approved(p) => p.voice == v.id,
                                _ => false,
                            };
                            let gender = match v.gender {
                                "female" => "女",
                                "male" => "男",
                                _ => "未标注",
                            };
                            if ui
                                .selectable_label(
                                    active,
                                    format!("{} · {} · {gender}", v.name, v.id),
                                )
                                .clicked()
                            {
                                match &provider {
                                    Provider::Http => cfg["voiceId"] = json!(v.id),
                                    Provider::LocalCpu(_) => {
                                        cfg["aaSpeaker"] =
                                            json!(v.id.parse::<u32>().unwrap_or_default())
                                    }
                                    Provider::Approved(_) => cfg["aaVoice"] = json!(v.id),
                                    _ => (),
                                }
                                ui.close();
                            }
                        }
                        if count == 0 {
                            ui.weak("无匹配音色");
                        }
                    });
            });
        }
        if matches!(provider, Provider::Http) {
            ui.add(
                egui::TextEdit::singleline(&mut state.endpoint)
                    .hint_text("HTTP 试听地址（不修改主配音配置）"),
            );
        }
        if ui
            .add_enabled(state.job.is_none(), egui::Button::new("合成并试听当前音色"))
            .clicked()
        {
            let endpoint = state.endpoint.trim().to_owned();
            let plan = plan_speech(
                &json!({"script":[{"type":"narration","text":SAMPLE}]}),
                Some(0),
                &V::Null,
                &json!({"voice":cfg}),
                HTTP_VOICE,
                center.speaker,
                |v| center.resolve_voice(v),
            );
            match plan {
                Ok(mut groups) => {
                    let allowed = if matches!(provider, Provider::Http) {
                        rfd::MessageDialog::new()
                            .set_title("确认 HTTP 音色试听")
                            .set_description(format!(
                                "向 {endpoint} 发送固定试听文本及音色参数。继续吗？"
                            ))
                            .set_buttons(rfd::MessageButtons::OkCancel)
                            .show()
                            == rfd::MessageDialogResult::Ok
                    } else {
                        center.confirm_groups(&groups, &endpoint)
                    };
                    if allowed {
                        let group = groups.remove(0);
                        let line = group.lines.into_iter().next().unwrap().2;
                        state.job = Some(Job::spawn(ui.ctx(), move || {
                            audition(group.provider, endpoint, line)
                        }));
                        state.status = "正在合成或播放试听…".into();
                    }
                }
                Err(e) => state.status = format!("试听失败：{e:#}"),
            }
        }
    }
    if state.job.is_some() {
        ui.spinner();
    }
    if !state.status.is_empty() {
        ui.weak(&state.status);
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, state));
}

fn audition(provider: Provider, endpoint: String, line: V) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut audio = None;
    crate::ai::synth(provider, endpoint, vec![line], |tag, bytes| {
        ensure!(
            tag == 1 && audio.is_none() && !bytes.is_empty(),
            "无效试听音频响应"
        );
        let name = if bytes.starts_with(b"RIFF") {
            "sample.wav"
        } else {
            "sample.mp3"
        };
        fs::write(dir.path().join(name), bytes)?;
        audio = Some(name);
        Ok(())
    })?;
    let name = audio.context("服务没有返回试听音频")?;
    let (ms, _) = crate::media::record_timing(dir.path(), name)?;
    ensure!((1..=60_000).contains(&ms), "试听音频时长无效");
    let episode = json!({"scenes":[{"script":[{"type":"narration","text":SAMPLE,"ttsConfig":{"audioPath":name,"duration":ms,"volume":1}}]}]});
    let mix = Mix::episode(dir.path(), &V::Null, &episode)?;
    let stream = mix
        .play(0., 1., Arc::new(AtomicU32::new(1f32.to_bits())), None)?
        .context("没有可播放的试听音频")?;
    std::thread::sleep(Duration::from_millis(ms + 120));
    drop(stream);
    Ok(())
}

#[test]
fn voice_search_checks_id_name_and_gender_without_guessing_local_metadata() {
    let voices = metadata(&Provider::Http);
    assert!(voices.iter().any(|v| matches(v, "502005", "male")));
    assert!(!voices.iter().any(|v| matches(v, "502005", "female")));
    assert!(voices.iter().any(|v| matches(v, " 小敏 ", "female")));
    let local = metadata(&Provider::LocalCpu("test".into()));
    assert!(local.iter().all(|v| matches(v, "", "unknown")));
}
