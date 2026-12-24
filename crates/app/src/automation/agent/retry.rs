use super::*;
use std::fmt;

#[derive(Debug)]
pub(super) struct Failure {
    pub resumable: bool,
    reason: String,
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}
impl std::error::Error for Failure {}

const DELAYS: [u64; 3] = [2, 4, 8];
fn transient(code: u16) -> bool {
    matches!(code, 408 | 429 | 500 | 502 | 503 | 504)
}

pub(super) async fn request(
    request: reqwest::RequestBuilder,
    round: usize,
    send: impl Fn(&str, &str) + Copy,
) -> std::result::Result<(V, Option<stream::Reported>), Failure> {
    for attempt in 0..=DELAYS.len() {
        let mut wait = 0;
        let mut received = false;
        let mut status = None;
        let next = request.try_clone().ok_or_else(|| Failure {
            resumable: false,
            reason: "无法复制模型请求".into(),
        })?;
        let error = match next.send().await {
            Err(e) => anyhow::Error::new(e.without_url()),
            Ok(response) => {
                if !response.status().is_success() {
                    status = Some(response.status().as_u16());
                    wait = response
                        .headers()
                        .get("retry-after")
                        .and_then(|s| s.to_str().ok()?.parse::<u64>().ok())
                        .unwrap_or(0);
                }
                match stream::read(response, &mut received, send).await {
                    Ok(result) => return Ok(result),
                    Err(err) => err,
                }
            }
        };
        let network = error.downcast_ref::<reqwest::Error>();
        let incomplete = error.to_string().contains("响应中断");
        let resumable = status.map_or_else(
            || {
                incomplete
                    || network.is_some_and(|e| {
                        e.is_connect()
                            || e.is_timeout()
                            || e.is_body()
                            || e.is_request()
                            || e.is_decode()
                    })
            },
            transient,
        );
        let reason = match status {
            Some(429) => "模型服务限流（429）",
            Some(408 | 504) => "模型服务超时",
            Some(401 | 403) => "模型服务拒绝访问，请检查密钥和权限",
            Some(402) => "模型服务余额不足，请检查账户",
            Some(500..=599) => "模型服务暂时不可用",
            Some(_) => "模型服务拒绝了请求",
            None if network.is_some_and(|e| e.is_timeout()) => "模型请求超时",
            None if network.is_some() || incomplete => "模型连接中断",
            _ => "模型响应异常",
        };
        // Once any SSE bytes arrived, even a tool fragment, never replay automatically.
        if resumable
            && !received
            && wait <= 60
            && let Some(delay) = DELAYS.get(attempt)
        {
            let seconds = wait.max(*delay);
            send(
                "retry",
                &format!(
                    "第 {round} 轮 · {reason}，{seconds} 秒后重试（{}/3）",
                    attempt + 1
                ),
            );
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            send("retry", "正在重新连接模型…");
            continue;
        }
        let note = if received && resumable {
            "，已收到部分响应，未自动重发，继续可能重复计费"
        } else if wait > 60 && resumable {
            "，请按服务端要求稍后继续"
        } else if attempt == DELAYS.len() {
            "，已重试 3 次"
        } else {
            ""
        };
        return Err(Failure {
            resumable,
            reason: format!("第 {round} 轮 · {reason}{note}\n{error:#}"),
        });
    }
    unreachable!()
}
