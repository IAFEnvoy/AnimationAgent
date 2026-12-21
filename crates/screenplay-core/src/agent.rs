//! Build the bounded, project-free context sent to `aa_agent.dll` op 3.
//!
//! This module never reads external source files, never includes file paths and
//! never turns the complete novel or screenplay into a request. Callers choose
//! one visible scope: no context, the current scene snapshot, or a selected
//! text range. Only complete, already-finished chat turns may be supplied as
//! history; the most recent turns that fit the budget are included.

use crate::document::Aascript;
use aa_agent_api::{
    BlockContext, ContextBundle, ContextScope, DraftContext, GenerationStage, HistoryMessage,
    HistoryRole, MAX_HISTORY_CHARS, MAX_HISTORY_TURNS, MAX_QUESTION_CHARS, MAX_SCENE_CHARS,
    MAX_SELECTION_CHARS, MAX_TOTAL_CONTEXT_CHARS, OutputConstraint, OutputFormat,
    ProtocolBlockKind, SceneContext, SelectionContext, SingleStageRequest,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryTurn {
    pub question: String,
    pub answer: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContextSnapshot {
    pub context: ContextBundle,
    pub version: String,
    pub context_chars: usize,
    pub scope: ContextScope,
    pub scene_title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextSummary {
    pub scope: ContextScope,
    pub scene_title: Option<String>,
    pub context_chars: usize,
    pub included_turns: usize,
    pub omitted_turns: usize,
    pub question_chars: usize,
    pub output_chars: u32,
}

impl fmt::Display for ContextSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.scope {
            ContextScope::None => write!(f, "仅问题")?,
            ContextScope::CurrentScene => write!(
                f,
                "当前场次《{}》（{} 字）",
                self.scene_title.as_deref().unwrap_or("未命名"),
                self.context_chars
            )?,
            ContextScope::Selection => write!(f, "选中文本（{} 字）", self.context_chars)?,
        }
        if self.included_turns > 0 {
            write!(f, " · 历史 {} 轮", self.included_turns)?;
        }
        if self.omitted_turns > 0 {
            write!(f, " · 省略 {} 轮历史", self.omitted_turns)?;
        }
        if self.scope == ContextScope::None && self.included_turns == 0 {
            write!(f, " · 无历史")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BuiltRequest {
    pub request: SingleStageRequest,
    pub summary: ContextSummary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextError {
    NoDocument(String),
    SceneNotFound(String),
    SceneRequired,
    SelectionRequired,
    EmptyQuestion,
    QuestionTooLong { chars: usize, max: usize },
    SceneTooLong { chars: usize, max: usize },
    SelectionTooLong { chars: usize, max: usize },
    TotalTooLong { chars: usize, max: usize },
    Invalid(String),
    Serialize(String),
}

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDocument(message) => write!(f, "{message}"),
            Self::SceneNotFound(id) => write!(f, "找不到当前场次：{id}"),
            Self::SceneRequired => write!(f, "请先选中一个场次，或改用其他上下文范围"),
            Self::SelectionRequired => write!(f, "当前没有可发送的选中文本"),
            Self::EmptyQuestion => write!(f, "请输入问题或需要参考的文本"),
            Self::QuestionTooLong { chars, max } => {
                write!(f, "问题 {chars} 字，超过 {max} 字上限")
            }
            Self::SceneTooLong { chars, max } => write!(
                f,
                "当前场次上下文 {chars} 字，超过 {max} 字上限；请改用选中文本或仅问题"
            ),
            Self::SelectionTooLong { chars, max } => {
                write!(f, "选中文本 {chars} 字，超过 {max} 字上限")
            }
            Self::TotalTooLong { chars, max } => {
                write!(
                    f,
                    "本次上下文合计 {chars} 字，超过 {max} 字上限；请缩小选区或减少历史"
                )
            }
            Self::Invalid(message) => write!(f, "{message}"),
            Self::Serialize(message) => write!(f, "无法生成 Agent 请求：{message}"),
        }
    }
}

impl std::error::Error for ContextError {}

/// Resolve one context scope without reading files or adding history.
pub fn context_snapshot(
    document: Option<&Aascript>,
    scope: ContextScope,
    scene_id: Option<&str>,
    selection: Option<&str>,
) -> Result<ContextSnapshot, ContextError> {
    let mut context = ContextBundle {
        scope,
        ..ContextBundle::default()
    };
    let mut scene_title = None;
    match scope {
        ContextScope::None => {}
        ContextScope::CurrentScene => {
            let document =
                document.ok_or_else(|| ContextError::NoDocument("当前没有打开的剧本".into()))?;
            let scene_id = scene_id.ok_or(ContextError::SceneRequired)?;
            let scene = document
                .scene(scene_id)
                .ok_or_else(|| ContextError::SceneNotFound(scene_id.to_owned()))?;
            let context_scene = scene_context(document, scene);
            scene_title = Some(context_scene.title.clone());
            context.scene = Some(context_scene);
        }
        ContextScope::Selection => {
            let selection = selection.ok_or(ContextError::SelectionRequired)?;
            let chars = selection.chars().count();
            if chars == 0 {
                return Err(ContextError::SelectionRequired);
            }
            context.selection = Some(SelectionContext {
                label: "选区".into(),
                text: selection.to_owned(),
            });
        }
    }
    let context_chars = context.content_chars();
    let version = context_version(&context)?;
    Ok(ContextSnapshot {
        context,
        version,
        context_chars,
        scope,
        scene_title,
    })
}

/// Build a validated single-stage request. History is limited to complete
/// turns, oldest turns are omitted first, and any remaining over-budget input
/// is an explicit error rather than a silent truncation.
pub fn build_request(
    document: Option<&Aascript>,
    request_id: &str,
    stage: GenerationStage,
    scope: ContextScope,
    scene_id: Option<&str>,
    selection: Option<&str>,
    history: &[HistoryTurn],
    question: &str,
) -> Result<BuiltRequest, ContextError> {
    let question = question.trim();
    if question.is_empty() {
        return Err(ContextError::EmptyQuestion);
    }
    let question_chars = question.chars().count();
    if question_chars > MAX_QUESTION_CHARS {
        return Err(ContextError::QuestionTooLong {
            chars: question_chars,
            max: MAX_QUESTION_CHARS,
        });
    }
    let snapshot = context_snapshot(document, scope, scene_id, selection)?;
    if let Some(scene) = &snapshot.context.scene {
        let chars = scene.char_count();
        if chars > MAX_SCENE_CHARS {
            return Err(ContextError::SceneTooLong {
                chars,
                max: MAX_SCENE_CHARS,
            });
        }
    }
    if let Some(selection) = &snapshot.context.selection {
        let chars = selection.text.chars().count();
        if chars > MAX_SELECTION_CHARS {
            return Err(ContextError::SelectionTooLong {
                chars,
                max: MAX_SELECTION_CHARS,
            });
        }
    }
    let base_chars = snapshot.context_chars;
    if question_chars + base_chars > MAX_TOTAL_CONTEXT_CHARS {
        return Err(ContextError::TotalTooLong {
            chars: question_chars + base_chars,
            max: MAX_TOTAL_CONTEXT_CHARS,
        });
    }
    let history_budget = MAX_HISTORY_CHARS
        .min(MAX_TOTAL_CONTEXT_CHARS.saturating_sub(question_chars.saturating_add(base_chars)));
    let mut included = Vec::new();
    let mut history_chars = 0usize;
    let available = history.len().min(MAX_HISTORY_TURNS);
    for turn in history.iter().rev().take(available) {
        if turn.question.trim().is_empty() || turn.answer.trim().is_empty() {
            continue;
        }
        let chars = turn.question.chars().count() + turn.answer.chars().count();
        if history_chars + chars > history_budget {
            break;
        }
        history_chars += chars;
        included.push(turn);
    }
    included.reverse();
    let included_turns = included.len();
    let omitted_turns = history.len().saturating_sub(included_turns);
    let mut context = snapshot.context;
    context.history = included
        .into_iter()
        .flat_map(|turn| {
            [
                HistoryMessage {
                    role: HistoryRole::User,
                    content: turn.question.clone(),
                },
                HistoryMessage {
                    role: HistoryRole::Assistant,
                    content: turn.answer.clone(),
                },
            ]
        })
        .collect();
    let output = OutputConstraint {
        format: OutputFormat::Markdown,
        language: document
            .map(|document| document.header().language.trim())
            .filter(|language| !language.is_empty())
            .unwrap_or("zh-CN")
            .to_owned(),
        max_chars: 6_000,
    };
    let output_chars = output.max_chars;
    let request = SingleStageRequest {
        request_id: request_id.to_owned(),
        document_id: document.map(|d| d.header().id.clone()).unwrap_or_default(),
        input_version: snapshot.version,
        stage,
        context,
        question: question.to_owned(),
        output,
        structured: None,
    };
    request
        .validate()
        .map_err(|message| ContextError::Invalid(message))?;
    let summary = ContextSummary {
        scope,
        scene_title: snapshot.scene_title,
        context_chars: base_chars + history_chars,
        included_turns,
        omitted_turns,
        question_chars,
        output_chars,
    };
    Ok(BuiltRequest { request, summary })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifact::{BlockKind, FactOrigin, InputKind};
    use crate::document::Aascript;

    fn document() -> (Aascript, String, String) {
        let mut document = Aascript::new("测试剧本", InputKind::Idea);
        let character = document.add_character("林夏");
        let episode = document.add_episode("第一集").unwrap();
        let scene = document.add_scene(&episode, "仓库").unwrap();
        let scene_mut = document.scene_mut(&scene).unwrap();
        scene_mut.plan.purpose = "让主角第一次怀疑搭档".into();
        scene_mut.plan.cast.push(character.clone());
        scene_mut.plan.time = "雨夜".into();
        scene_mut.plan.lookahead = "保留证据".into();
        let location = document.entities.locations.len();
        document.entities.locations.push(crate::artifact::Location {
            id: format!("loc_{location}"),
            name: "旧仓库".into(),
            ..Default::default()
        });
        document.scene_mut(&scene).unwrap().plan.location_id = Some(format!("loc_{location}"));
        document.add_beat(&scene).unwrap();
        document.scene_mut(&scene).unwrap().plan.beats[0].action = "回避追问".into();
        document.add_block(&scene, BlockKind::Dialogue).unwrap();
        let block = &mut document
            .scene_mut(&scene)
            .unwrap()
            .draft
            .as_mut()
            .unwrap()
            .blocks[0];
        block.speaker = Some(character.clone());
        block.text = "你昨晚去了哪里？".into();
        document.add_scene(&episode, "天台").unwrap();
        (document, scene, character)
    }

    #[test]
    fn scene_context_is_bounded_and_has_no_source_paths() {
        let (mut document, scene, _) = document();
        document
            .sources
            .materials
            .push(crate::artifact::SourceMaterial {
                id: "src".into(),
                title: "整本小说".into(),
                origin: FactOrigin::Source,
                content: Some("不应自动发送的来源全文".repeat(100)),
                external_reference: Some("ref".into()),
                char_count: Some(1),
                ..Default::default()
            });
        document
            .references
            .files
            .push(crate::artifact::ExternalReference {
                id: "ref".into(),
                title: "小说".into(),
                path: "D:\\私密路径\\小说.txt".into(),
                size: 10,
                sha256: "abc".into(),
                extra: Default::default(),
            });
        let built = build_request(
            Some(&document),
            "req",
            GenerationStage::Qa,
            ContextScope::CurrentScene,
            Some(&scene),
            None,
            &[],
            "这场如何收尾？",
        )
        .unwrap();
        assert!(built.request.validate().is_ok());
        assert_eq!(built.request.document_id, document.header().id);
        assert_eq!(built.summary.included_turns, 0);
        let scene_context = built.request.context.scene.as_ref().unwrap();
        assert_eq!(scene_context.title, "仓库");
        assert_eq!(scene_context.location, "旧仓库");
        assert_eq!(scene_context.cast, vec!["林夏".to_string()]);
        assert_eq!(
            scene_context.draft.as_ref().unwrap().blocks[0]
                .speaker
                .as_deref(),
            Some("林夏")
        );
        let text = serde_json::to_string(&built.request).unwrap();
        assert!(!text.contains("整本小说"));
        assert!(!text.contains("私密路径"));
        assert!(!text.contains("不应自动发送"));
    }

    #[test]
    fn history_is_explicitly_trimmed_to_recent_turns() {
        let (document, scene, _) = document();
        let history = (0..20)
            .map(|index| HistoryTurn {
                question: format!("问题 {index}").into(),
                answer: "答".repeat(2_000),
            })
            .collect::<Vec<_>>();
        let built = build_request(
            Some(&document),
            "req",
            GenerationStage::Qa,
            ContextScope::CurrentScene,
            Some(&scene),
            None,
            &history,
            "继续",
        )
        .unwrap();
        assert!(built.summary.included_turns > 0);
        assert!(built.summary.omitted_turns > 0);
        assert_eq!(
            built.request.context.history.len(),
            built.summary.included_turns * 2
        );
        assert_eq!(built.request.context.history[0].role, HistoryRole::User);
        assert!(built.request.validate().is_ok());
    }

    #[test]
    fn version_tracks_restricted_scene_not_chat_text() {
        let (mut document, scene, _) = document();
        let first = build_request(
            Some(&document),
            "a",
            GenerationStage::Qa,
            ContextScope::CurrentScene,
            Some(&scene),
            None,
            &[],
            "问题一",
        )
        .unwrap();
        let second = build_request(
            Some(&document),
            "b",
            GenerationStage::Suggestion,
            ContextScope::CurrentScene,
            Some(&scene),
            None,
            &[HistoryTurn {
                question: "旧问题".into(),
                answer: "旧回答".into(),
            }],
            "问题二",
        )
        .unwrap();
        assert_eq!(first.request.input_version, second.request.input_version);
        document.scene_mut(&scene).unwrap().plan.purpose = "修改后的目的".into();
        let third = build_request(
            Some(&document),
            "c",
            GenerationStage::Qa,
            ContextScope::CurrentScene,
            Some(&scene),
            None,
            &[],
            "问题一",
        )
        .unwrap();
        assert_ne!(first.request.input_version, third.request.input_version);
    }

    #[test]
    fn selection_and_no_context_work_without_any_project() {
        let selected = build_request(
            None,
            "a",
            GenerationStage::Qa,
            ContextScope::Selection,
            None,
            Some("一段选中的对白"),
            &[],
            "这句话怎么写得更克制？",
        )
        .unwrap();
        assert_eq!(selected.request.context.scope, ContextScope::Selection);
        assert_eq!(
            selected.request.context.selection.as_ref().unwrap().text,
            "一段选中的对白"
        );

        let blank = build_request(
            None,
            "b",
            GenerationStage::Qa,
            ContextScope::None,
            None,
            None,
            &[],
            "没有工程和文档时也能提问吗？",
        )
        .unwrap();
        assert_eq!(blank.request.context.scope, ContextScope::None);
        assert_eq!(blank.request.document_id, "");
        assert_eq!(blank.request.context.scene, None);
        assert_eq!(blank.request.context.selection, None);
    }

    #[test]
    fn over_budget_scene_and_question_are_explicit_errors() {
        let (mut document, scene, _) = document();
        document.scene_mut(&scene).unwrap().plan.purpose = "字".repeat(MAX_SCENE_CHARS + 1);
        assert!(matches!(
            build_request(
                Some(&document),
                "a",
                GenerationStage::Qa,
                ContextScope::CurrentScene,
                Some(&scene),
                None,
                &[],
                "问题",
            ),
            Err(ContextError::SceneTooLong { .. })
        ));
        assert!(matches!(
            build_request(
                None,
                "b",
                GenerationStage::Qa,
                ContextScope::None,
                None,
                None,
                &[],
                &"字".repeat(MAX_QUESTION_CHARS + 1),
            ),
            Err(ContextError::QuestionTooLong { .. })
        ));
    }
}

fn context_version(context: &ContextBundle) -> Result<String, ContextError> {
    #[derive(Serialize)]
    struct VersionInput<'a> {
        scope: ContextScope,
        scene: Option<&'a SceneContext>,
        selection: Option<&'a SelectionContext>,
    }
    let input = VersionInput {
        scope: context.scope,
        scene: context.scene.as_ref(),
        selection: context.selection.as_ref(),
    };
    let bytes =
        serde_json::to_vec(&input).map_err(|error| ContextError::Serialize(error.to_string()))?;
    let mut hasher = Sha256::new();
    hasher.update(b"AnimationAgentScriptAgentContextV1\0");
    hasher.update(bytes);
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn scene_context(document: &Aascript, scene: &crate::artifact::Scene) -> SceneContext {
    let cast = scene
        .plan
        .cast
        .iter()
        .map(|id| {
            document
                .character(id)
                .map(|character| character.name.clone())
                .unwrap_or_else(|| id.clone())
        })
        .collect();
    let location = scene
        .plan
        .location_id
        .as_deref()
        .and_then(|id| {
            document
                .entities
                .locations
                .iter()
                .find(|location| location.id == id)
                .map(|location| location.name.clone())
        })
        .unwrap_or_default();
    let audit = scene
        .audit
        .issues
        .iter()
        .map(|issue| format!("{} · {}", issue.severity.label(), issue.message))
        .collect();
    SceneContext {
        title: scene.title.clone(),
        purpose: scene.plan.purpose.clone(),
        location,
        time: scene.plan.time.clone(),
        cast,
        beats: scene
            .plan
            .beats
            .iter()
            .map(|beat| aa_agent_api::BeatContext {
                action: beat.action.clone(),
                intent: beat.intent.clone(),
                turn: beat.turn.clone(),
                change: beat.change.clone(),
            })
            .collect(),
        draft: scene
            .draft
            .as_ref()
            .map(|draft| draft_context(document, draft)),
        accepted: scene
            .accepted
            .as_ref()
            .map(|draft| draft_context(document, draft)),
        audit,
        lookahead: scene.plan.lookahead.clone(),
    }
}

fn draft_context(document: &Aascript, draft: &crate::artifact::ScriptDraft) -> DraftContext {
    DraftContext {
        revision: draft.revision,
        blocks: draft
            .blocks
            .iter()
            .map(|block| BlockContext {
                kind: match block.kind {
                    crate::artifact::BlockKind::Dialogue => ProtocolBlockKind::Dialogue,
                    crate::artifact::BlockKind::Narration => ProtocolBlockKind::Narration,
                    crate::artifact::BlockKind::VisualNote => ProtocolBlockKind::VisualNote,
                },
                speaker: block.speaker.as_deref().map(|id| {
                    document
                        .character(id)
                        .map(|character| character.name.clone())
                        .unwrap_or_else(|| id.to_owned())
                }),
                text: block.text.clone(),
            })
            .collect(),
    }
}
