//! Heading detection, stable chapter identities and paragraph/sentence chunks.
//!
//! Chapter bodies are partitioned into non-overlapping chunks; optional
//! neighbouring context is stored separately and never counted as primary
//! text. No offset here is a UTF-8 byte offset in the normalized source.

use super::normalize::{short_hash, NormalizedSource};
use serde::{Deserialize, Serialize};

pub const CHUNK_SPEC_VERSION: u32 = 1;
pub const DEFAULT_CHUNK_CHARS: usize = 1_200;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChapterLevel {
    #[default]
    Section,
    Volume,
    Chapter,
    Document,
}

impl ChapterLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Volume => "卷",
            Self::Chapter => "章",
            Self::Section => "节",
            Self::Document => "无标题正文",
        }
    }
    pub fn is_volume(self) -> bool {
        self == Self::Volume
    }
}

#[derive(Clone, Debug)]
pub struct BuiltChapter {
    pub key: String,
    pub ordinal: usize,
    pub title: String,
    pub normalized_title: String,
    pub level: ChapterLevel,
    pub volume: String,
    pub start: usize,
    pub body_start: usize,
    pub end: usize,
    pub raw_start: usize,
    pub raw_end: usize,
    pub content_hash: String,
    pub title_hash: String,
}

#[derive(Clone, Debug)]
pub struct BuiltChunk {
    pub id: String,
    pub stable_key: String,
    pub chapter_key: String,
    pub ordinal: usize,
    pub start: usize,
    pub end: usize,
    pub context_start: usize,
    pub context_end: usize,
    pub content_hash: String,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct BuiltIndex {
    pub chapters: Vec<BuiltChapter>,
    pub chunks: Vec<BuiltChunk>,
}

pub fn build(source: &NormalizedSource, chunk_chars: usize) -> BuiltIndex {
    let max_chunk = chunk_chars.clamp(32, 8_000);
    let chars = source.text.chars().collect::<Vec<_>>();
    let mut headings = Vec::new();
    let mut line_start = 0usize;
    let mut line_chars = Vec::new();
    for (index, &ch) in chars.iter().enumerate() {
        if ch == '\n' {
            let line = line_chars.iter().collect::<String>();
            if let Some((level, title)) = detect_heading(&line) {
                headings.push((line_start, index + 1, level, title));
            }
            line_chars.clear();
            line_start = index + 1;
        } else {
            line_chars.push(ch);
        }
    }
    if line_start < chars.len() {
        let line = line_chars.iter().collect::<String>();
        if let Some((level, title)) = detect_heading(&line) {
            headings.push((line_start, chars.len(), level, title));
        }
    }

    let mut built = BuiltIndex::default();
    let mut current_volume = String::new();
    let mut normalized_title_counts = std::collections::HashMap::<String, usize>::new();
    let mut heading_chapters = Vec::<(usize, usize, ChapterLevel, String, usize)>::new();
    if let Some((first_line, _, _, _)) = headings.first()
        && *first_line > 0
    {
        let prefix = chars[..*first_line].iter().collect::<String>();
        if !prefix.trim().is_empty() {
            // Preface/front matter before the first recognized heading is
            // still primary source text. Index it instead of silently losing
            // characters before the first heading.
            heading_chapters.push((
                0,
                0,
                ChapterLevel::Section,
                "前言（标题前正文）".to_owned(),
                *first_line,
            ));
        }
    }
    heading_chapters.extend(headings.iter().enumerate().map(
        |(index, (line_start, body_start, level, title))| {
            let end = headings
                .get(index + 1)
                .map(|next| next.0)
                .unwrap_or(chars.len());
            (*line_start, *body_start, *level, title.clone(), end)
        },
    ));

    if heading_chapters.is_empty() {
        let body = chars.iter().collect::<String>();
        let content_hash = super::normalize::sha256_hex(body.as_bytes());
        let normalized_title = "无标题正文".to_owned();
        let key = format!(
            "ch_{}",
            short_hash(
                "AnimationAgentSourceChapterV1",
                &[&normalized_title, &content_hash],
                20
            )
        );
        built.chapters.push(BuiltChapter {
            key,
            ordinal: 0,
            title: "正文（按段落索引）".into(),
            normalized_title,
            level: ChapterLevel::Document,
            volume: String::new(),
            start: 0,
            body_start: 0,
            end: chars.len(),
            raw_start: source.raw_offset(0).unwrap_or(0),
            raw_end: source.raw_offset(chars.len()).unwrap_or(source.raw_bytes),
            content_hash,
            title_hash: short_hash("AnimationAgentSourceTitleV1", &["无标题正文"], 64),
        });
    } else {
        for (line_start, body_start, level, title, end) in heading_chapters {
            let normalized_title = normalize_title(&title);
            if level == ChapterLevel::Volume {
                current_volume = title.clone();
            }
            let body = chars[body_start..end].iter().collect::<String>();
            let content_hash = super::normalize::sha256_hex(body.as_bytes());
            let occurrence = normalized_title_counts
                .entry(format!("{normalized_title}\0{content_hash}"))
                .or_insert(0);
            let key = format!(
                "ch_{}",
                short_hash(
                    "AnimationAgentSourceChapterV1",
                    &[
                        &normalized_title,
                        &content_hash,
                        &occurrence.to_string()
                    ],
                    20
                )
            );
            *occurrence += 1;
            built.chapters.push(BuiltChapter {
                key,
                ordinal: 0,
                title: title.clone(),
                title_hash: short_hash("AnimationAgentSourceTitleV1", &[&normalized_title], 64),
                normalized_title,
                level,
                volume: current_volume.clone(),
                start: line_start,
                body_start,
                end,
                raw_start: source.raw_offset(line_start).unwrap_or(0),
                raw_end: source.raw_offset(end).unwrap_or(source.raw_bytes),
                content_hash,
            });
        }
    }

    for (ordinal, chapter) in built.chapters.iter_mut().enumerate() {
        chapter.ordinal = ordinal;
    }
    for chapter in &built.chapters {
        let body = &chars[chapter.body_start..chapter.end];
        let ranges = split_chunks(body, max_chunk);
        let mut duplicate_counts = std::collections::HashMap::<String, usize>::new();
        for (chunk_ordinal, (local_start, local_end)) in ranges.into_iter().enumerate() {
            let start = chapter.body_start + local_start;
            let end = chapter.body_start + local_end;
            if start >= end {
                continue;
            }
            let text = chars[start..end].iter().collect::<String>();
            let content_hash = super::normalize::sha256_hex(text.as_bytes());
            let occurrence = duplicate_counts
                .entry(content_hash.clone())
                .or_insert(0);
            let stable_key = format!(
                "ck_{}",
                short_hash(
                    "AnimationAgentSourceChunkV1",
                    &[
                        &chapter.key,
                        &content_hash,
                        &occurrence.to_string(),
                        &CHUNK_SPEC_VERSION.to_string()
                    ],
                    24
                )
            );
            *occurrence += 1;
            let context_chars = 80usize;
            built.chunks.push(BuiltChunk {
                id: format!(
                    "chapter_{:03}_chunk_{:03}",
                    chapter.ordinal.saturating_add(1),
                    chunk_ordinal.saturating_add(1)
                ),
                stable_key,
                chapter_key: chapter.key.clone(),
                ordinal: chunk_ordinal,
                start,
                end,
                context_start: start.saturating_sub(context_chars).max(chapter.body_start),
                context_end: (end + context_chars).min(chapter.end),
                content_hash,
                text,
            });
        }
    }
    built
}

pub fn normalize_title(title: &str) -> String {
    title
        .chars()
        .filter(|ch| !ch.is_whitespace() && !"：:．.、·—-_#".contains(*ch))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Conservative standalone-line heading recognition. It prefers missed
/// headings (which simply become paragraphs of a larger section) over
/// splitting body prose that merely mentions a chapter in a sentence.
pub fn detect_heading(raw_line: &str) -> Option<(ChapterLevel, String)> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 72 {
        return None;
    }
    if trimmed.starts_with("```") || trimmed.starts_with('>') {
        return None;
    }
    if trimmed.ends_with(['。', '！', '？', '；', '，', '.', '!', '?', ';', ',']) {
        return None;
    }
    if trimmed.starts_with('#') {
        let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
        let rest = trimmed[hashes..].trim();
        if (1..=6).contains(&hashes) && !rest.is_empty() && trimmed[hashes..].starts_with([' ', '\t'])
        {
            let title = rest.trim_end_matches('#').trim().to_owned();
            if title.chars().count() > 60 {
                return None;
            }
            let level = if hashes <= 2 {
                ChapterLevel::Chapter
            } else {
                ChapterLevel::Section
            };
            return Some((level, title));
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    for (word, level) in [
        ("chapter", ChapterLevel::Chapter),
        ("prologue", ChapterLevel::Chapter),
        ("epilogue", ChapterLevel::Chapter),
    ] {
        if let Some(rest) = lower.strip_prefix(word)
            && rest.starts_with(char::is_whitespace)
        {
            let original_rest = trimmed[word.len()..].trim();
            let first = original_rest
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches([':', '：', '.', '、', '-', '—']);
            let looks_number = !first.is_empty()
                && first.chars().all(|ch| ch.is_ascii_digit() || "ivxlcdmIVXLCDM".contains(ch));
            if word == "chapter" && !looks_number {
                return None;
            }
            if original_rest.chars().count() > 60 {
                return None;
            }
            let title = original_rest.trim_matches([':', '：', '.', '、', '-', '—']).trim();
            if title.is_empty() {
                return None;
            }
            return Some((level, trimmed.to_owned()));
        }
    }
    for marker in ["序章", "楔子", "引子", "尾声", "终章", "番外", "后记", "前言"] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            let rest = rest.trim_start_matches([' ', '\t', '：', ':', '·', '、', '-', '—']);
            if rest.chars().count() <= 42 && !rest.contains(['，', ',', '。']) {
                return Some((ChapterLevel::Chapter, trimmed.to_owned()));
            }
        }
    }
    if let Some(rest) = trimmed.strip_prefix('第') {
        let chars = rest.char_indices().take(16).collect::<Vec<_>>();
        for (index, (byte_pos, ch)) in chars.into_iter().enumerate() {
            let level = match ch {
                '卷' | '部' | '篇' => ChapterLevel::Volume,
                '章' | '回' | '集' => ChapterLevel::Chapter,
                '节' | '幕' => ChapterLevel::Section,
                _ if ch.is_ascii_digit() || "零〇一二三四五六七八九十百千万两".contains(ch) => {
                    continue;
                }
                _ => break,
            };
            if index == 0 {
                return None;
            }
            let prefix = &rest[..byte_pos];
            if !prefix
                .chars()
                .all(|c| c.is_ascii_digit() || "零〇一二三四五六七八九十百千万两".contains(c))
            {
                return None;
            }
            let suffix = rest[byte_pos + ch.len_utf8()..].trim();
            if suffix.chars().count() > 52 {
                return None;
            }
            if suffix.starts_with(['，', ',', '。', '；', ';', '！', '!', '？', '?']) {
                return None;
            }
            return Some((level, trimmed.to_owned()));
        }
    }
    None
}

/// Split one chapter body into contiguous, non-overlapping primary chunks.
/// The preferred boundary is a paragraph break, then a sentence boundary, and
/// only then a hard scalar boundary for an ultra-long unpunctuated paragraph.
fn split_chunks(chars: &[char], max: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        // Whitespace at a chunk edge is not discarded from the global offsets:
        // it is simply attached to the preceding or following primary range.
        let remaining = chars.len() - start;
        let end = if remaining <= max {
            chars.len()
        } else {
            let hard = start + max;
            let low = start + (max / 3).max(1);
            let mut chosen = None;
            // Prefer a blank-line boundary or a line boundary in the last 70%.
            for index in (low..hard).rev() {
                if chars[index - 1] == '\n' {
                    chosen = Some(index);
                    break;
                }
            }
            if chosen.is_none() {
                for index in (low..hard).rev() {
                    if matches!(chars[index - 1], '。' | '！' | '？' | '!' | '?' | '；' | ';' | '…')
                    {
                        let mut boundary = index;
                        while boundary < hard
                            && matches!(chars[boundary], '”' | '’' | '」' | '』' | '）' | ')' | '"')
                        {
                            boundary += 1;
                        }
                        chosen = Some(boundary);
                        break;
                    }
                }
            }
            chosen.unwrap_or(hard).max(start + 1)
        };
        out.push((start, end));
        start = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_index::normalize::normalize_bytes;

    fn index(text: &str) -> BuiltIndex {
        let normalized = normalize_bytes(text.as_bytes()).unwrap();
        build(&normalized, DEFAULT_CHUNK_CHARS)
    }

    #[test]
    fn recognizes_common_headings_but_not_inline_mentions() {
        let text = "第一章 穿越\n正文。\n第123章 真相\n第二章不是标题，只是正文里的句子。\n第1卷 风起\n第三回 夜探\n番外\nChapter 12: Home\n## Markdown 标题\n他读到“第三章 伪标题”时笑了。";
        let built = index(text);
        let titles = built.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>();
        assert!(titles.contains(&"第一章 穿越"));
        assert!(titles.contains(&"第123章 真相"));
        assert!(titles.iter().any(|title| title.starts_with("Chapter 12")));
        assert!(titles.contains(&"Markdown 标题"));
        assert!(!titles.iter().any(|title| title.contains("伪标题")));
        assert!(!titles.contains(&"第二章不是标题，只是正文里的句子。"));
        assert!(built.chapters.iter().any(|c| c.level == ChapterLevel::Volume));
    }

    #[test]
    fn chunks_cover_all_body_without_overlap_even_without_paragraphs() {
        let mut body = String::new();
        for i in 0..900 {
            body.push(if i % 71 == 0 { '。' } else { '林' });
        }
        let text = format!("第一章 超长\n{body}\n尾声\n结束。");
        let built = index(&text);
        let normalized = normalize_bytes(text.as_bytes()).unwrap();
        let chars = normalized.text.chars().collect::<Vec<_>>();
        for chapter in &built.chapters {
            let mut cursor = chapter.body_start;
            for chunk in built.chunks.iter().filter(|c| c.chapter_key == chapter.key) {
                assert!(chunk.start >= cursor);
                assert_eq!(chunk.end - chunk.start, chunk.text.chars().count());
                assert_eq!(chunk.text, chars[chunk.start..chunk.end].iter().collect::<String>());
                assert!(chunk.end - chunk.start <= DEFAULT_CHUNK_CHARS);
                cursor = chunk.end;
            }
            assert_eq!(cursor, chapter.end);
        }
    }

    #[test]
    fn no_heading_falls_back_to_paragraph_index() {
        let built = index("林夏醒来。\n\n窗外下雨。\n她看见一枚玉佩。");
        assert_eq!(built.chapters.len(), 1);
        assert_eq!(built.chapters[0].level, ChapterLevel::Document);
        assert_eq!(built.chunks.len(), 1);
    }

    #[test]
    fn front_matter_before_first_heading_is_indexed_not_dropped() {
        let text = "新增前言：这段文字在第一行章节标题之前，不能被省略。\n\n第一章 开端\n第一章的正式正文。\n";
        let built = index(text);
        assert_eq!(built.chapters.len(), 2);
        assert!(built.chapters[0].title.contains("前言"));
        assert_eq!(built.chapters[0].start, 0);
        assert!(built.chapters[0].end > 0);
        assert!(built.chunks.iter().any(|chunk| chunk.text.contains("不能被省略")));
        assert!(built.chunks.iter().any(|chunk| chunk.text.contains("正式正文")));
    }
}
