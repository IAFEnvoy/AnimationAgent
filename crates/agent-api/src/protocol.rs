use serde::{Deserialize, Serialize};

/// Operation number of the project-free, single-stage text generation API.
pub const OP_SINGLE_STAGE: u32 = 3;
/// Current version of the JSON request/event protocol carried by [`OP_SINGLE_STAGE`].
pub const PROTOCOL_VERSION: u32 = 1;
/// Existing bridge tags: one result, streamed events and heartbeats.
pub const TAG_RESULT: u32 = 0;
pub const TAG_EVENT: u32 = 1;
pub const TAG_HEARTBEAT: u32 = 2;

/// Character budgets are deliberately independent from token estimates: the
/// server usage is authoritative and is never derived from these numbers.
pub const MAX_QUESTION_CHARS: usize = 8_000;
pub const MAX_SELECTION_CHARS: usize = 8_000;
pub const MAX_SCENE_CHARS: usize = 20_000;
pub const MAX_HISTORY_CHARS: usize = 16_000;
pub const MAX_HISTORY_TURNS: usize = 16;
pub const MAX_TOTAL_CONTEXT_CHARS: usize = 32_000;
pub const MAX_OUTPUT_CHARS: u32 = 32_000;
pub const MIN_OUTPUT_CHARS: u32 = 200;

/// The structured prompt is supplied by `screenplay-core`; the DLL only wraps
/// it with the project-free safety boundary and forwards it to the model. The
/// limits keep one request bounded and are checked before any network call.
pub const MAX_STRUCTURED_SYSTEM_CHARS: usize = 12_000;
pub const MAX_STRUCTURED_SCHEMA_CHARS: usize = 8_000;
pub const MAX_STRUCTURED_INPUT_CHARS: usize = 64_000;
pub const MAX_STRUCTURED_TOTAL_CHARS: usize = 84_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub protocol: u32,
    pub single_stage: bool,
    pub configured: bool,
    pub model: String,
    pub error: Option<String>,
    /// Structured workflow stages explicitly implemented by this DLL build.
    /// A DLL that only knows op 3's question/suggestion stages returns an empty
    /// list, so the workbench never infers SP03 support from `single_stage`.
    #[serde(default)]
    pub structured_stages: Vec<GenerationStage>,
}

impl Capability {
    pub fn supports_structured_stage(&self, stage: GenerationStage) -> bool {
        self.structured_stages.contains(&stage)
    }

    pub fn supports_workspace_workflow(&self) -> bool {
        self.single_stage
            && GenerationStage::ALL
                .iter()
                .all(|stage| self.supports_structured_stage(*stage))
    }

    /// SP05 source material extraction is an explicit optional capability:
    /// old DLLs advertising the seven SP03 stages keep chat and short-workflow
    /// support, while long-source indexing stays disabled with an explanation.
    pub fn supports_source_index(&self) -> bool {
        self.single_stage && self.supports_structured_stage(GenerationStage::WorkflowIndex)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CancelAck {
    pub protocol: u32,
    pub accepted: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SingleStageRequest {
    pub request_id: String,
    pub document_id: String,
    pub input_version: String,
    pub stage: GenerationStage,
    pub context: ContextBundle,
    pub question: String,
    pub output: OutputConstraint,
    /// SP03 structured generation. Old callers omit it; old DLLs ignore the
    /// unknown field, but will reject the new stage enum values. The shared
    /// client only sends a structured stage after capability negotiation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<StructuredPrompt>,
}

/// A versioned structured-output contract assembled by `screenplay-core`.
/// The DLL does not interpret `input` or the schema; it must not attach project
/// tools, files or editor commands. The engine validates the final JSON.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StructuredPrompt {
    pub contract: String,
    pub version: u32,
    pub system: String,
    pub input: serde_json::Value,
    pub schema: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GenerationStage {
    Qa,
    Suggestion,
    WorkflowAnalysis,
    WorkflowOutline,
    WorkflowPlan,
    WorkflowScene,
    WorkflowAudit,
    WorkflowRevision,
    WorkflowLedger,
    WorkflowIndex,
}

impl GenerationStage {
    pub const ALL: [GenerationStage; 7] = [
        GenerationStage::WorkflowAnalysis,
        GenerationStage::WorkflowOutline,
        GenerationStage::WorkflowPlan,
        GenerationStage::WorkflowScene,
        GenerationStage::WorkflowAudit,
        GenerationStage::WorkflowRevision,
        GenerationStage::WorkflowLedger,
    ];

    pub fn is_structured(self) -> bool {
        !matches!(self, Self::Qa | Self::Suggestion)
    }

    /// Stages advertised by the SP05 DLL build. `ALL` deliberately remains the
    /// seven SP03 stages so old capability fixtures stay backward compatible.
    pub fn advertised() -> Vec<Self> {
        let mut stages = Self::ALL.to_vec();
        stages.push(Self::WorkflowIndex);
        stages
    }
}

impl GenerationStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Qa => "问答",
            Self::Suggestion => "文本建议",
            Self::WorkflowAnalysis => "分析创作需求",
            Self::WorkflowOutline => "生成故事提纲",
            Self::WorkflowPlan => "规划分集与场次",
            Self::WorkflowScene => "编写单场剧本",
            Self::WorkflowAudit => "连续性审校",
            Self::WorkflowRevision => "定向修订",
            Self::WorkflowLedger => "场记与连续性变化",
            Self::WorkflowIndex => "长篇小说资料整理",
        }
    }

    pub fn instruction(self) -> &'static str {
        match self {
            Self::Qa => "回答用户关于当前剧本的问题，解释原因并给出可执行建议；不要直接改写文档。",
            Self::Suggestion => {
                "根据上下文提供参考文本或修改建议。以建议形式输出，可给出多个方案；不要声称已经写入或修改文档。"
            }
            Self::WorkflowAnalysis => {
                "只分析创作需求、硬约束和可能的冲突，输出结构化分析；不要写故事正文。"
            }
            Self::WorkflowOutline => {
                "只生成故事纲、人物、关系、事件、伏笔和分集概要，输出结构化提纲；不要写逐场台词。"
            }
            Self::WorkflowPlan => {
                "只在已确认故事纲范围内规划分集、场次和节拍，输出结构化场次计划；不要写完整剧本。"
            }
            Self::WorkflowScene => {
                "只写当前场次的动作、旁白和对白，输出结构化剧本块；不要新增未经批准的核心事实。"
            }
            Self::WorkflowAudit => {
                "只审校当前场次并列出可定位的问题，不改写、不更新账本、不输出剧本正文。"
            }
            Self::WorkflowRevision => {
                "只根据本轮审校问题修订当前场次，保留未涉及的块；不要改动故事纲或已采纳场次。"
            }
            Self::WorkflowLedger => {
                "只从当前候选正文提取实际发生的连续性变化，输出结构化建议；不推断正文没写的变化。"
            }
            Self::WorkflowIndex => {
                "只从本次提供的长篇小说片段中整理资料卡：摘要、人物别名、关系、事件前提与结果、道具变化、伏笔及逐字原文证据。不得改编，不得把摘要当证据，不得引用未提供片段。"
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContextScope {
    None,
    CurrentScene,
    Selection,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContextBundle {
    pub scope: ContextScope,
    #[serde(default)]
    pub scene: Option<SceneContext>,
    #[serde(default)]
    pub selection: Option<SelectionContext>,
    #[serde(default)]
    pub history: Vec<HistoryMessage>,
}

impl Default for ContextBundle {
    fn default() -> Self {
        Self {
            scope: ContextScope::None,
            scene: None,
            selection: None,
            history: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SceneContext {
    pub title: String,
    pub purpose: String,
    pub location: String,
    pub time: String,
    pub cast: Vec<String>,
    pub beats: Vec<BeatContext>,
    pub draft: Option<DraftContext>,
    pub accepted: Option<DraftContext>,
    pub audit: Vec<String>,
    pub lookahead: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BeatContext {
    pub action: String,
    pub intent: String,
    pub turn: String,
    pub change: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DraftContext {
    pub revision: u64,
    pub blocks: Vec<BlockContext>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BlockContext {
    pub kind: ProtocolBlockKind,
    pub speaker: Option<String>,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolBlockKind {
    Dialogue,
    Narration,
    VisualNote,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SelectionContext {
    pub label: String,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryMessage {
    pub role: HistoryRole,
    pub content: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRole {
    User,
    Assistant,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OutputConstraint {
    pub format: OutputFormat,
    pub language: String,
    pub max_chars: u32,
}

impl Default for OutputConstraint {
    fn default() -> Self {
        Self {
            format: OutputFormat::Markdown,
            language: "zh-CN".into(),
            max_chars: 6_000,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    Markdown,
    PlainText,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerUsage {
    pub input: u64,
    pub output: u64,
    pub total: u64,
    pub cached: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentRequest {
    Capabilities {
        protocol: u32,
    },
    Start {
        protocol: u32,
        #[serde(flatten)]
        request: SingleStageRequest,
    },
    Cancel {
        protocol: u32,
        request_id: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentEvent {
    Started {
        request_id: String,
    },
    Delta {
        request_id: String,
        channel: DeltaChannel,
        text: String,
    },
    Usage {
        request_id: String,
        usage: Option<ServerUsage>,
    },
    Finished {
        request_id: String,
    },
    Failed {
        request_id: String,
        message: String,
    },
    Cancelled {
        request_id: String,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeltaChannel {
    Answer,
    Thinking,
}

impl AgentEvent {
    pub fn request_id(&self) -> &str {
        match self {
            Self::Started { request_id }
            | Self::Delta { request_id, .. }
            | Self::Usage { request_id, .. }
            | Self::Finished { request_id }
            | Self::Failed { request_id, .. }
            | Self::Cancelled { request_id } => request_id,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Finished { .. } | Self::Failed { .. } | Self::Cancelled { .. }
        )
    }
}

impl SingleStageRequest {
    pub fn validate(&self) -> Result<(), String> {
        if self.request_id.trim().is_empty() || self.request_id.chars().count() > 200 {
            return Err("请求 ID 无效".into());
        }
        if self.document_id.chars().count() > 200 {
            return Err("文档 ID 无效".into());
        }
        if self.input_version.trim().is_empty() || self.input_version.chars().count() > 200 {
            return Err("输入版本无效".into());
        }
        let question = self.question.trim();
        if question.is_empty() {
            return Err("问题不能为空".into());
        }
        if question.chars().count() > MAX_QUESTION_CHARS {
            return Err(format!("问题超过 {} 字符上限", MAX_QUESTION_CHARS));
        }
        if self.output.language.trim().is_empty() || self.output.language.chars().count() > 32 {
            return Err("输出语言无效".into());
        }
        if !(MIN_OUTPUT_CHARS..=MAX_OUTPUT_CHARS).contains(&self.output.max_chars) {
            return Err(format!(
                "输出长度限制应在 {MIN_OUTPUT_CHARS}–{MAX_OUTPUT_CHARS} 字符之间"
            ));
        }
        if let Some(structured) = &self.structured {
            if !self.stage.is_structured() {
                return Err("普通问答不应附带结构化输出契约".into());
            }
            if !self.context.history.is_empty()
                || self.context.scene.is_some()
                || self.context.selection.is_some()
            {
                return Err("结构化阶段只发送阶段上下文，不附带聊天历史或场景选区".into());
            }
            structured.validate()?;
        } else if self.stage.is_structured() {
            return Err("工作流阶段缺少结构化输出契约".into());
        }
        match self.context.scope {
            ContextScope::None => {
                if self.context.scene.is_some() || self.context.selection.is_some() {
                    return Err("上下文范围与附带内容不一致".into());
                }
            }
            ContextScope::CurrentScene => {
                let scene = self
                    .context
                    .scene
                    .as_ref()
                    .ok_or_else(|| "请求附带当前场次，但场次为空".to_owned())?;
                if self.context.selection.is_some() {
                    return Err("上下文范围与附带内容不一致".into());
                }
                let chars = scene.char_count();
                if chars > MAX_SCENE_CHARS {
                    return Err(format!("场次上下文超过 {MAX_SCENE_CHARS} 字符上限"));
                }
            }
            ContextScope::Selection => {
                let selection = self
                    .context
                    .selection
                    .as_ref()
                    .ok_or_else(|| "请求附带选区，但选区为空".to_owned())?;
                if self.context.scene.is_some() {
                    return Err("上下文范围与附带内容不一致".into());
                }
                let chars = selection.text.chars().count();
                if chars > MAX_SELECTION_CHARS {
                    return Err(format!("选区超过 {MAX_SELECTION_CHARS} 字符上限"));
                }
            }
        }
        let history_chars = self.context.history_chars();
        if history_chars > MAX_HISTORY_CHARS {
            return Err(format!("对话历史超过 {MAX_HISTORY_CHARS} 字符上限"));
        }
        if self.context.history.len() > MAX_HISTORY_TURNS * 2 {
            return Err(format!("对话历史上限为 {MAX_HISTORY_TURNS} 轮"));
        }
        let mut expect_user = true;
        for message in &self.context.history {
            if message.content.trim().is_empty() {
                return Err("对话历史包含空消息".into());
            }
            let is_user = message.role == HistoryRole::User;
            if is_user != expect_user {
                return Err("对话历史必须是完整的用户/助手轮次".into());
            }
            expect_user = !expect_user;
        }
        if !expect_user {
            return Err("对话历史不能以未完成的用户消息结尾".into());
        }
        let total = question.chars().count()
            + self
                .context
                .scene
                .as_ref()
                .map_or(0, SceneContext::char_count)
            + self
                .context
                .selection
                .as_ref()
                .map_or(0, |selection| selection.text.chars().count())
            + history_chars;
        if total > MAX_TOTAL_CONTEXT_CHARS {
            return Err(format!(
                "上下文合计 {total} 字符，超过 {MAX_TOTAL_CONTEXT_CHARS} 字符上限"
            ));
        }
        Ok(())
    }
}

impl StructuredPrompt {
    pub fn input_chars(&self) -> usize {
        serde_json::to_string(&self.input)
            .map(|text| text.chars().count())
            .unwrap_or(usize::MAX)
    }

    pub fn total_chars(&self) -> usize {
        self.contract.chars().count()
            + self.system.chars().count()
            + self.schema.chars().count()
            + self.input_chars()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.contract.trim().is_empty() || self.contract.chars().count() > 100 {
            return Err("结构化输出契约名称无效".into());
        }
        if self.version == 0 {
            return Err("结构化输出契约版本无效".into());
        }
        if self.system.trim().is_empty()
            || self.system.chars().count() > MAX_STRUCTURED_SYSTEM_CHARS
        {
            return Err(format!(
                "结构化阶段系统提示应为 1–{MAX_STRUCTURED_SYSTEM_CHARS} 字符"
            ));
        }
        if self.schema.trim().is_empty()
            || self.schema.chars().count() > MAX_STRUCTURED_SCHEMA_CHARS
        {
            return Err(format!(
                "结构化输出说明应为 1–{MAX_STRUCTURED_SCHEMA_CHARS} 字符"
            ));
        }
        if !self.input.is_object() {
            return Err("结构化阶段输入必须是 JSON 对象".into());
        }
        let input = self.input_chars();
        if input > MAX_STRUCTURED_INPUT_CHARS {
            return Err(format!(
                "结构化阶段输入超过 {MAX_STRUCTURED_INPUT_CHARS} 字符上限"
            ));
        }
        if self.total_chars() > MAX_STRUCTURED_TOTAL_CHARS {
            return Err(format!(
                "结构化请求超过 {MAX_STRUCTURED_TOTAL_CHARS} 字符上限"
            ));
        }
        Ok(())
    }
}

impl ContextBundle {
    pub fn history_chars(&self) -> usize {
        self.history
            .iter()
            .map(|message| message.content.chars().count())
            .sum()
    }

    pub fn content_chars(&self) -> usize {
        self.scene.as_ref().map_or(0, SceneContext::char_count)
            + self
                .selection
                .as_ref()
                .map_or(0, |selection| selection.text.chars().count())
            + self.history_chars()
    }
}

impl SceneContext {
    pub fn char_count(&self) -> usize {
        self.title.chars().count()
            + self.purpose.chars().count()
            + self.location.chars().count()
            + self.time.chars().count()
            + self
                .cast
                .iter()
                .map(|name| name.chars().count())
                .sum::<usize>()
            + self
                .beats
                .iter()
                .map(|beat| {
                    beat.action.chars().count()
                        + beat.intent.chars().count()
                        + beat.turn.chars().count()
                        + beat.change.chars().count()
                })
                .sum::<usize>()
            + self.draft.as_ref().map_or(0, DraftContext::char_count)
            + self.accepted.as_ref().map_or(0, DraftContext::char_count)
            + self
                .audit
                .iter()
                .map(|line| line.chars().count())
                .sum::<usize>()
            + self.lookahead.chars().count()
    }
}

impl DraftContext {
    pub fn char_count(&self) -> usize {
        self.blocks
            .iter()
            .map(|block| {
                block.text.chars().count()
                    + block
                        .speaker
                        .as_ref()
                        .map_or(0, |speaker| speaker.chars().count())
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value as V;

    fn sample() -> SingleStageRequest {
        SingleStageRequest {
            request_id: "req-1".into(),
            document_id: "scr_1".into(),
            input_version: "v1".into(),
            stage: GenerationStage::Qa,
            context: ContextBundle {
                scope: ContextScope::CurrentScene,
                scene: Some(SceneContext {
                    title: "仓库".into(),
                    purpose: "让主角产生怀疑".into(),
                    location: "仓库".into(),
                    time: "雨夜".into(),
                    cast: vec!["林".into()],
                    beats: vec![BeatContext {
                        action: "回避追问".into(),
                        intent: "确认对方是否说谎".into(),
                        turn: "承认一半".into(),
                        change: "开始怀疑".into(),
                    }],
                    draft: Some(DraftContext {
                        revision: 1,
                        blocks: vec![BlockContext {
                            kind: ProtocolBlockKind::Dialogue,
                            speaker: Some("林".into()),
                            text: "你昨晚去了哪里？".into(),
                        }],
                    }),
                    accepted: None,
                    audit: vec!["未审校".into()],
                    lookahead: "保留证据".into(),
                }),
                selection: None,
                history: vec![
                    HistoryMessage {
                        role: HistoryRole::User,
                        content: "上一问".into(),
                    },
                    HistoryMessage {
                        role: HistoryRole::Assistant,
                        content: "上一答".into(),
                    },
                ],
            },
            question: "这场如何收尾？".into(),
            output: OutputConstraint::default(),
            structured: None,
        }
    }

    #[test]
    fn request_roundtrip_and_validation() {
        let request = sample();
        let value = serde_json::to_value(AgentRequest::Start {
            protocol: PROTOCOL_VERSION,
            request: request.clone(),
        })
        .unwrap();
        assert_eq!(value["action"], "start");
        assert_eq!(value["protocol"], 1);
        assert_eq!(value["requestId"], "req-1");
        assert_eq!(
            value["context"]["scene"]["draft"]["blocks"][0]["kind"],
            "dialogue"
        );
        assert!(value.get("tools").is_none());
        let decoded: AgentRequest = serde_json::from_value(value).unwrap();
        let AgentRequest::Start {
            request: decoded, ..
        } = decoded
        else {
            panic!("expected start");
        };
        assert_eq!(decoded, request);
        request.validate().unwrap();
    }

    #[test]
    fn structured_prompt_is_versioned_bounded_and_not_mixed_with_chat() {
        let mut request = sample();
        request.stage = GenerationStage::WorkflowOutline;
        request.context = ContextBundle::default();
        request.question = "生成提纲".into();
        request.structured = Some(StructuredPrompt {
            contract: "outline".into(),
            version: 1,
            system: "只输出结构化提纲".into(),
            input: serde_json::json!({"brief": "一个故事"}),
            schema: r#"{"version":1}"#.into(),
        });
        request.validate().unwrap();
        let value = serde_json::to_value(AgentRequest::Start {
            protocol: PROTOCOL_VERSION,
            request: request.clone(),
        })
        .unwrap();
        assert_eq!(value["stage"], "workflow_outline");
        assert_eq!(value["structured"]["contract"], "outline");
        assert!(value.get("tools").is_none());

        let mut invalid = request.clone();
        invalid.structured.as_mut().unwrap().version = 0;
        assert!(invalid.validate().is_err());
        let mut invalid = request.clone();
        invalid.structured = None;
        assert!(invalid.validate().is_err());
        let mut invalid = request;
        invalid.stage = GenerationStage::Qa;
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn capability_explicitly_declares_structured_stages() {
        let old = serde_json::json!({
            "protocol": 1,
            "singleStage": true,
            "configured": true,
            "model": "m",
            "error": null
        });
        let decoded: Capability = serde_json::from_value(old).unwrap();
        assert!(decoded.structured_stages.is_empty());
        let current = Capability {
            protocol: PROTOCOL_VERSION,
            single_stage: true,
            configured: true,
            model: "m".into(),
            error: None,
            structured_stages: GenerationStage::ALL.to_vec(),
        };
        let roundtrip: Capability =
            serde_json::from_value(serde_json::to_value(&current).unwrap()).unwrap();
        assert_eq!(roundtrip.structured_stages, GenerationStage::ALL);
        assert!(
            roundtrip
                .structured_stages
                .contains(&GenerationStage::WorkflowAudit)
        );
        assert!(current.supports_workspace_workflow());
        assert!(
            !current.supports_source_index(),
            "old SP03 DLL capability keeps chat/short workflow but long-source material indexing stays disabled"
        );
        let sp05 = Capability {
            structured_stages: GenerationStage::advertised(),
            ..current.clone()
        };
        assert!(sp05.supports_workspace_workflow());
        assert!(sp05.supports_source_index());
        assert_eq!(GenerationStage::ALL.len(), 7);
        assert!(sp05.structured_stages.contains(&GenerationStage::WorkflowIndex));
        let partial = Capability {
            structured_stages: vec![GenerationStage::WorkflowAudit],
            ..current
        };
        assert!(!partial.supports_workspace_workflow());
        assert!(partial.supports_structured_stage(GenerationStage::WorkflowAudit));
        assert!(!partial.supports_structured_stage(GenerationStage::WorkflowOutline));
    }

    #[test]
    fn invalid_context_is_rejected() {
        let mut r = sample();
        r.context.selection = Some(SelectionContext {
            label: "选区".into(),
            text: "x".into(),
        });
        assert!(r.validate().is_err());
        let mut r = sample();
        r.context.history.pop();
        assert!(r.validate().is_err());
        let mut r = sample();
        r.context.scene.as_mut().unwrap().title = "字".repeat(MAX_SCENE_CHARS + 1);
        assert!(r.validate().is_err());
        let mut r = sample();
        r.question = "字".repeat(MAX_QUESTION_CHARS + 1);
        assert!(r.validate().is_err());
    }

    #[test]
    fn events_are_versioned_correlated_and_have_one_terminal() {
        let events = vec![
            AgentEvent::Started {
                request_id: "r".into(),
            },
            AgentEvent::Delta {
                request_id: "r".into(),
                channel: DeltaChannel::Answer,
                text: "你".into(),
            },
            AgentEvent::Usage {
                request_id: "r".into(),
                usage: None,
            },
            AgentEvent::Finished {
                request_id: "r".into(),
            },
        ];
        let values = events
            .iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(values[0]["type"], "started");
        assert_eq!(values[1]["type"], "delta");
        assert_eq!(values[1]["requestId"], "r");
        assert_eq!(values[2]["usage"], V::Null);
        assert!(events.iter().filter(|e| e.is_terminal()).count() == 1);
        assert_eq!(
            AgentEvent::Failed {
                request_id: "r".into(),
                message: "x".into()
            }
            .request_id(),
            "r"
        );
    }
}
