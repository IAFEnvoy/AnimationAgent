use crate::protocol::*;
use anyhow::{Result as AnyResult, anyhow};
use std::{
    ffi::c_void,
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

type Emit = unsafe extern "C" fn(*mut c_void, u32, *const u8, usize) -> i32;
type Entry = unsafe extern "C" fn(u32, *const u8, usize, Option<Emit>, *mut c_void) -> i32;

struct Module {
    // Keeping the library alive keeps the function pointer valid for the cache.
    _library: libloading::Library,
    entry: Entry,
}

static MODULE: OnceLock<Mutex<Option<Module>>> = OnceLock::new();

/// Failure to load, reach or understand the shared Agent component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    MissingDll(PathBuf),
    Load { path: PathBuf, message: String },
    Unsupported,
    Protocol(String),
    Call(String),
    Stopped,
    Encode(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingDll(path) => write!(
                f,
                "未找到 {}；离线编辑仍可用，请将同版本 aa_agent.dll 放到程序目录后重试",
                path.display()
            ),
            Self::Load { path, message } => {
                write!(f, "无法加载 {}：{message}", path.display())
            }
            Self::Unsupported => write!(
                f,
                "当前 aa_agent.dll 不支持单阶段生成接口，请使用同版本组件"
            ),
            Self::Protocol(message) => write!(f, "Agent 协议错误：{message}"),
            Self::Call(message) => write!(f, "{message}"),
            Self::Stopped => write!(f, "已停止"),
            Self::Encode(message) => write!(f, "无法编码 Agent 请求：{message}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<serde_json::Error> for ClientError {
    fn from(error: serde_json::Error) -> Self {
        Self::Encode(error.to_string())
    }
}

fn module_path() -> Result<PathBuf, ClientError> {
    let exe = std::env::current_exe().map_err(|error| ClientError::Load {
        path: PathBuf::new(),
        message: error.to_string(),
    })?;
    Ok(exe.with_file_name(libloading::library_filename("aa_agent")))
}

fn load_uncached(path: &Path) -> Result<libloading::Library, ClientError> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
        unsafe { Library::load_with_flags(path, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map(Into::into)
            .map_err(|error| ClientError::Load {
                path: path.to_owned(),
                message: error.to_string(),
            })
    }
    #[cfg(not(windows))]
    {
        unsafe { libloading::Library::new(path) }.map_err(|error| ClientError::Load {
            path: path.to_owned(),
            message: error.to_string(),
        })
    }
}

fn load_entry() -> Result<Entry, ClientError> {
    let cache = MODULE.get_or_init(|| Mutex::new(None));
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(module) = guard.as_ref() {
        return Ok(module.entry);
    }
    let path = module_path()?;
    if !path.is_file() {
        return Err(ClientError::MissingDll(path));
    }
    let library = load_uncached(&path)?;
    let entry = unsafe {
        *library
            .get::<Entry>(b"aa_agent_v1\0")
            .map_err(|error| ClientError::Load {
                path: path.clone(),
                message: error.to_string(),
            })?
    };
    *guard = Some(Module {
        _library: library,
        entry,
    });
    Ok(entry)
}

struct Receiver<'a> {
    sink: &'a mut dyn FnMut(u32, &[u8]) -> Result<(), ClientError>,
    error: Option<ClientError>,
}

/// The receiver only lives for the duration of one synchronous ABI call. It
/// never retains the sender's callback or context pointer.
unsafe extern "C" fn receive(ctx: *mut c_void, tag: u32, ptr: *const u8, len: usize) -> i32 {
    if ctx.is_null() || ptr.is_null() || len > isize::MAX as usize {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let receiver = unsafe { &mut *ctx.cast::<Receiver>() };
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        if receiver.error.is_some() {
            return 1;
        }
        if tag == u32::MAX {
            receiver.error = Some(classify_component_error(
                String::from_utf8_lossy(bytes).into_owned(),
            ));
            return 0;
        }
        if let Err(error) = (receiver.sink)(tag, bytes) {
            receiver.error = Some(error);
            return 1;
        }
        0
    }))
    .unwrap_or(-1)
}

fn classify_component_error(message: String) -> ClientError {
    if message.contains("未知 Agent 请求") {
        ClientError::Unsupported
    } else {
        ClientError::Call(message)
    }
}

fn invoke_entry(
    op: u32,
    input: &[u8],
    sink: &mut dyn FnMut(u32, &[u8]) -> Result<(), ClientError>,
) -> Result<(), ClientError> {
    if input.len() > isize::MAX as usize {
        return Err(ClientError::Protocol("请求过大".into()));
    }
    let entry = load_entry()?;
    let mut receiver = Receiver { sink, error: None };
    let status = unsafe {
        entry(
            op,
            input.as_ptr(),
            input.len(),
            Some(receive),
            std::ptr::from_mut(&mut receiver).cast(),
        )
    };
    if let Some(error) = receiver.error {
        return Err(error);
    }
    if status != 0 {
        return Err(ClientError::Call(format!("aa_agent 调用失败 ({status})")));
    }
    Ok(())
}

/// Low-level call used by the main editor's existing bridge. The caller owns
/// the existing tag conventions (op 0/1/2 remain unchanged).
pub fn invoke(
    op: u32,
    input: &[u8],
    sink: &mut dyn FnMut(u32, &[u8]) -> AnyResult<()>,
) -> AnyResult<()> {
    let mut bridge_sink = |tag: u32, data: &[u8]| -> Result<(), ClientError> {
        sink(tag, data).map_err(|error| ClientError::Call(format!("{error:#}")))
    };
    invoke_entry(op, input, &mut bridge_sink).map_err(|error| anyhow!("{error}"))
}

fn result_packet(data: Option<&[u8]>) -> Result<&[u8], ClientError> {
    data.ok_or_else(|| ClientError::Protocol("Agent 未返回结果".into()))
}

/// Probe availability and configuration. This never sends a model request.
pub fn probe() -> Result<Capability, ClientError> {
    let wire = AgentRequest::Capabilities {
        protocol: PROTOCOL_VERSION,
    };
    let bytes = serde_json::to_vec(&wire)?;
    let mut output: Option<Vec<u8>> = None;
    invoke_entry(OP_SINGLE_STAGE, &bytes, &mut |tag, data| match tag {
        TAG_RESULT => {
            if output.is_some() {
                return Err(ClientError::Protocol("Agent 返回重复结果".into()));
            }
            output = Some(data.to_vec());
            Ok(())
        }
        TAG_EVENT | TAG_HEARTBEAT => Ok(()),
        _ => Err(ClientError::Protocol(format!("未知 Agent 结果标签 {tag}"))),
    })?;
    let data = result_packet(output.as_deref())?;
    let capability: Capability =
        serde_json::from_slice(data).map_err(|error| ClientError::Protocol(error.to_string()))?;
    if capability.protocol != PROTOCOL_VERSION || !capability.single_stage {
        return Err(ClientError::Unsupported);
    }
    Ok(capability)
}

/// Run a project-free, single-stage request. The returned events carry the
/// request ID; the terminal event is unique when the DLL behaves as specified.
pub fn start(
    request: &SingleStageRequest,
    stop: Option<Arc<AtomicBool>>,
    mut on_event: impl FnMut(AgentEvent),
) -> Result<(), ClientError> {
    let request_id = request.request_id.clone();
    let wire = AgentRequest::Start {
        protocol: PROTOCOL_VERSION,
        request: request.clone(),
    };
    let bytes = serde_json::to_vec(&wire)?;
    let mut terminal_seen = false;
    let mut sink = |tag: u32, data: &[u8]| -> Result<(), ClientError> {
        if stop
            .as_ref()
            .is_some_and(|stop| stop.load(Ordering::SeqCst))
        {
            return Err(ClientError::Stopped);
        }
        match tag {
            TAG_EVENT => {
                let event: AgentEvent = serde_json::from_slice(data).map_err(|error| {
                    ClientError::Protocol(format!("Agent 事件解析失败：{error}"))
                })?;
                if event.request_id() != request_id {
                    return Err(ClientError::Protocol("Agent 事件的请求 ID 不匹配".into()));
                }
                if terminal_seen {
                    return Err(ClientError::Protocol("Agent 在终态之后继续发送事件".into()));
                }
                if event.is_terminal() {
                    terminal_seen = true;
                }
                on_event(event);
                Ok(())
            }
            TAG_HEARTBEAT => Ok(()),
            TAG_RESULT => Err(ClientError::Protocol("单阶段生成返回了意外的结果包".into())),
            other => Err(ClientError::Protocol(format!(
                "未知 Agent 事件标签 {other}"
            ))),
        }
    };
    invoke_entry(OP_SINGLE_STAGE, &bytes, &mut sink)?;
    if !terminal_seen {
        return Err(ClientError::Protocol("Agent 未返回终态".into()));
    }
    Ok(())
}

/// Request cancellation of an active op 3 request. The cancellation operation
/// can arrive before the start call has registered; the DLL remembers such
/// early cancellations for a bounded period.
pub fn cancel(request_id: &str) -> Result<CancelAck, ClientError> {
    let wire = AgentRequest::Cancel {
        protocol: PROTOCOL_VERSION,
        request_id: request_id.to_owned(),
    };
    let bytes = serde_json::to_vec(&wire)?;
    let mut output: Option<Vec<u8>> = None;
    invoke_entry(OP_SINGLE_STAGE, &bytes, &mut |tag, data| match tag {
        TAG_RESULT => {
            if output.is_some() {
                return Err(ClientError::Protocol("Agent 返回重复结果".into()));
            }
            output = Some(data.to_vec());
            Ok(())
        }
        TAG_EVENT | TAG_HEARTBEAT => Ok(()),
        _ => Err(ClientError::Protocol(format!("未知 Agent 结果标签 {tag}"))),
    })?;
    let data = result_packet(output.as_deref())?;
    let ack: CancelAck =
        serde_json::from_slice(data).map_err(|error| ClientError::Protocol(error.to_string()))?;
    if ack.protocol != PROTOCOL_VERSION {
        return Err(ClientError::Unsupported);
    }
    Ok(ack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_component_error_is_classified() {
        assert_eq!(
            classify_component_error("未知 Agent 请求".into()),
            ClientError::Unsupported
        );
        assert_eq!(
            classify_component_error("其他错误".into()),
            ClientError::Call("其他错误".into())
        );
    }
}
