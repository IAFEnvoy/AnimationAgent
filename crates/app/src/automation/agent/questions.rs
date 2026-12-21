use super::*;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::oneshot;

#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    pub question: String,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(serde::Serialize, Deserialize)]
pub struct Question {
    pub id: u64,
    #[serde(flatten)]
    pub prompt: Prompt,
}

pub fn tool() -> V {
    json!({"type":"function","function":{"name":"ask_user",
        "description":"缺少必要创作信息时暂停并向用户提一个问题；可提供建议选项，用户也可自由回答。回答不是授权变更。请单独调用此工具，不要同批提交编辑。",
        "parameters":{"type":"object","required":["question"],"additionalProperties":false,"properties":{
            "question":{"type":"string","maxLength":500},
            "options":{"type":"array","maxItems":4,"items":{"type":"string","maxLength":100}}
        }}
    }})
}

type Pending = std::collections::HashMap<u64, oneshot::Sender<String>>;
fn pending() -> &'static Mutex<Pending> {
    static PENDING: OnceLock<Mutex<Pending>> = OnceLock::new();
    PENDING.get_or_init(Default::default)
}

struct Ticket(u64);
impl Drop for Ticket {
    fn drop(&mut self) {
        pending().lock().unwrap().remove(&self.0);
    }
}

pub fn answer(id: u64, text: String) -> Result<()> {
    let text = text.trim();
    ensure!(
        !text.is_empty() && text.chars().count() <= 2000,
        "回答须为 1–2000 个字符"
    );
    let tx = pending()
        .lock()
        .unwrap()
        .remove(&id)
        .context("问题已结束或已回答")?;
    tx.send(text.to_owned())
        .map_err(|_| anyhow::anyhow!("问题已结束"))
}

pub async fn ask(args: V, emit: impl FnOnce(&Question) -> Result<()>) -> Result<V> {
    let mut prompt: Prompt = serde_json::from_value(args)?;
    prompt.question = prompt.question.trim().to_owned();
    ensure!(
        !prompt.question.is_empty() && prompt.question.chars().count() <= 500,
        "问题须为 1–500 个字符"
    );
    ensure!(prompt.options.len() <= 4, "最多四个选项");
    let mut unique = HashSet::new();
    for option in &mut prompt.options {
        *option = option.trim().to_owned();
        ensure!(
            !option.is_empty() && option.chars().count() <= 100 && unique.insert(option.clone()),
            "选项为空、过长或重复"
        );
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let ticket = Ticket(NEXT.fetch_add(1, Ordering::Relaxed));
    let (tx, rx) = oneshot::channel();
    pending().lock().unwrap().insert(ticket.0, tx);
    emit(&Question {
        id: ticket.0,
        prompt,
    })?;
    let text = tokio::time::timeout(Duration::from_secs(300), rx)
        .await
        .context("等待回答超时，未提交本轮修改")??;
    Ok(json!({"answer":text}))
}

#[test]
fn question_routing_and_cancel() -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut jobs = JoinSet::new();
            for question in ["场景 A", "场景 B"] {
                let tx = tx.clone();
                jobs.spawn(async move {
                    ask(json!({"question":question}), |q| {
                        tx.send((question, q.id))?;
                        Ok(())
                    })
                    .await
                });
            }
            let a = rx.recv().await.unwrap();
            let b = rx.recv().await.unwrap();
            assert_ne!(a.1, b.1);
            assert!(answer(b.1, "  ".into()).is_err());
            answer(b.1, "自由回答".into())?;
            assert_eq!(jobs.join_next().await.unwrap()??["answer"], "自由回答");
            assert!(answer(b.1, "重复".into()).is_err());
            jobs.shutdown().await;
            assert!(answer(a.1, "迟到".into()).is_err());
            Ok(())
        })
}
