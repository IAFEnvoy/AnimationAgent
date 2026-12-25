use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering::SeqCst},
};

const RUN: u8 = 0;
const PAUSING: u8 = 1;
const PAUSED: u8 = 2;
type Gate = Arc<AtomicU8>;

#[derive(Default)]
pub(super) struct Delegation {
    pub(super) active: bool,
    pub(super) plan: V,
    result: V,
    pub(super) round: usize,
    gate: Gate,
}
impl Delegation {
    pub(super) fn new_gate(&mut self) -> Gate {
        self.round = 0;
        self.plan = V::Null;
        self.gate = Gate::default();
        self.gate.clone()
    }
}
pub(super) fn wait_for_round(gate: &Gate, tx: &mpsc::Sender<Update>) -> Result<()> {
    if gate
        .compare_exchange(PAUSING, PAUSED, SeqCst, SeqCst)
        .is_ok()
    {
        while gate.load(SeqCst) == PAUSED {
            tx.send(Update::Tick).context("已停止")?;
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
    Ok(())
}
impl Chat {
    pub(in crate::desktop) fn mark_delegated(&mut self) {
        self.delegation.active = true;
        self.delegation.result = V::Null;
    }
    fn progress(&self) -> V {
        let turn = self.sessions.get(self.active).and_then(|s| s.turns.last());
        let rows = turn.map_or(&[][..], |t| t.replies.as_slice());
        let state = if self.proposal.is_some() {
            "awaiting_confirmation"
        } else if rows.iter().any(|r| r.question.is_some()) {
            "awaiting_user"
        } else {
            match self.delegation.gate.load(SeqCst) {
                PAUSING => "pausing",
                PAUSED => "paused",
                _ => "running",
            }
        };
        json!({"plan":self.delegation.plan,"status":state,"round":self.delegation.round,"round_limit":50,"tools":rows.iter().map(|r|r.tools.len()).sum::<usize>()})
    }
    pub(super) fn end_delegation(&mut self, state: &str) {
        if !self.delegation.active {
            return;
        }
        let mut result = self.progress();
        result["status"] = json!(state);
        if matches!(state, "completed" | "applied")
            && let Some(count) = result["plan"]["steps"].as_array().map(Vec::len)
        {
            result["plan"]["current"] = json!(count);
            result["plan"]["finished"] = json!(true);
        }
        let turn = self.current().turns.last().unwrap();
        if state == "failed" {
            result["error"] = json!(turn.note.chars().take(512).collect::<String>());
            result["can_continue_locally"] = json!(turn.can_resume());
        } else if matches!(state, "completed" | "applied") {
            result["scenes"]=json!(turn.replies.iter().map(|r|json!({"scene":r.id,"answer":r.answer.chars().take(500).collect::<String>()})).collect::<Vec<_>>());
            result["answer"] = json!(
                turn.replies[0]
                    .answer
                    .chars()
                    .take(2000)
                    .collect::<String>()
            );
        }
        self.delegation.result = result;
        self.delegation.active = false;
    }
    pub(in crate::desktop) fn delegated(&mut self, action: Option<&str>) -> Result<V> {
        if let Some(action) = action {
            ensure!(
                self.delegation.active && self.rx.is_some(),
                "仅能控制运行中的委托"
            );
            match action {
                "pause" => {
                    ensure!(self.progress()["status"] == "running", "当前不能暂停");
                    self.delegation.gate.store(PAUSING, SeqCst);
                }
                "resume" => {
                    ensure!(self.delegation.gate.swap(RUN, SeqCst) != RUN, "任务未暂停");
                }
                "stop" => self.failed("已停止，未提交本轮修改".into()),
                _ => anyhow::bail!("未知任务动作"),
            }
        }
        Ok(if self.delegation.active {
            self.progress()
        } else {
            self.delegation.result.clone()
        })
    }
    pub(super) fn progress_ui(&mut self, ui: &mut Ui) {
        if self.rx.is_none() {
            return;
        }
        let info = self.progress();
        let label = match info["status"].as_str() {
            Some("awaiting_user") => "等待回答",
            Some("paused") => "已暂停",
            Some("pausing") => "下一轮前暂停",
            _ if self.delegation.round == 0 => "准备场景",
            _ => "执行中",
        };
        if let Some(n) = info["plan"]["current"].as_u64() {
            let steps = arr(&info["plan"], "steps");
            if let Some(step) = steps.get((n as usize).saturating_sub(1)) {
                e::CollapsingHeader::new(format!(
                    "{n}/{} · {}",
                    steps.len(),
                    step.as_str().unwrap_or("")
                ))
                .id_salt("task-plan")
                .show(ui, |ui| {
                    for (i, item) in steps.iter().enumerate() {
                        ui.label(format!(
                            "{} {}",
                            if i + 1 < n as usize {
                                "✓"
                            } else if i + 1 == n as usize {
                                "→"
                            } else {
                                "·"
                            },
                            item.as_str().unwrap_or("")
                        ));
                    }
                });
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!(
                "{label} · 第 {}/50 轮 · {} 条工具记录",
                self.delegation.round, info["tools"]
            ));
            if self.delegation.active && info["status"] != "awaiting_user" {
                let running = self.delegation.gate.load(SeqCst) == RUN;
                if ui
                    .small_button(if running { "暂停" } else { "继续" })
                    .clicked()
                {
                    let _ = self.delegated(Some(if running { "pause" } else { "resume" }));
                }
            }
        });
    }
}

#[test]
fn gate_waits_for_resume_and_disconnect_cancels() {
    for cancel in [false, true] {
        let gate = Arc::new(AtomicU8::new(PAUSING));
        let other = gate.clone();
        let (tx, rx) = mpsc::channel();
        let job = std::thread::spawn(move || wait_for_round(&other, &tx));
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(3)),
            Ok(Update::Tick)
        ));
        assert_eq!(gate.load(SeqCst), PAUSED);
        if cancel {
            drop(rx)
        } else {
            gate.store(RUN, SeqCst);
        }
        assert_eq!(job.join().unwrap().is_err(), cancel);
    }
}

pub(super) fn check_verdict(replies: &[Reply]) -> Result<()> {
    let [review] = replies else {
        anyhow::bail!("视觉复核数量异常")
    };
    ensure!(review.change.is_none(), "视觉评审不得修改工程");
    let answer = review
        .history
        .last()
        .filter(|m| m["role"] == "assistant")
        .and_then(|m| m["content"].as_str())
        .context("缺少视觉评审回复")?
        .trim();
    ensure!(
        answer == "PASS",
        "候选帧未通过视觉复核：{}",
        answer.chars().take(240).collect::<String>()
    );
    Ok(())
}
#[test]
fn visual_verdict_requires_explicit_review_without_edits() {
    for (word, pass) in [
        ("PASS", true),
        ("REJECT: 主体裁切", false),
        ("PASS?", false),
    ] {
        let reply = Reply {
            change: None,
            history: vec![json!({"role":"assistant","content":word})],
        };
        assert_eq!(check_verdict(&[reply]).is_ok(), pass);
    }
}
