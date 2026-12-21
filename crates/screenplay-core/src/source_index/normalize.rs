//! Deterministic decoding and normalization for local long-form sources.
//! Offsets in the index are zero-based Unicode scalar half-open ranges in the
//! normalized text ([`NormalizedSource::text`]); raw byte offsets are kept only
//! for diagnostics and traceability back to the original file.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

pub const MAX_LOCAL_SOURCE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_LOCAL_SOURCE_CHARS: usize = 12_000_000;

#[derive(Clone, Debug)]
pub struct NormalizedSource {
    pub text: String,
    /// `char_raw_bytes[i]` is the original UTF-8 byte offset of normalized
    /// scalar `i`; the final element is the original byte length. CRLF maps to
    /// one LF scalar whose raw start points at `\r`.
    pub char_raw_bytes: Vec<usize>,
    pub had_bom: bool,
    pub original_sha256: String,
    pub normalized_sha256: String,
    pub raw_bytes: usize,
}

impl NormalizedSource {
    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    pub fn raw_offset(&self, char_offset: usize) -> Option<usize> {
        self.char_raw_bytes.get(char_offset).copied()
    }
}

pub fn normalize_bytes(raw: &[u8]) -> Result<NormalizedSource, String> {
    if raw.len() as u64 > MAX_LOCAL_SOURCE_BYTES {
        return Err(format!(
            "来源文件 {} 字节，超过本地处理上限 {} MiB；请拆分文件或选择较小范围。",
            raw.len(),
            MAX_LOCAL_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    if raw.is_empty() {
        return Err("来源文件为空；请选择含正文的 UTF-8 TXT 或 Markdown 文件。".into());
    }
    let (had_bom, bytes) = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (true, &raw[3..])
    } else {
        (false, raw)
    };
    let original = std::str::from_utf8(bytes).map_err(|error| {
        format!(
            "来源不是有效的 UTF-8 文本（首个无效字节位于偏移 {}）；请转存为 UTF-8 后重试，当前不会读取或截断。",
            error.valid_up_to() + usize::from(had_bom) * 3
        )
    })?;
    if original.trim().is_empty() {
        return Err("来源文件只含空白，没有可索引的正文。".into());
    }
    let original_chars = original.chars().count();
    if original_chars > MAX_LOCAL_SOURCE_CHARS {
        return Err(format!(
            "来源约 {original_chars} 个 Unicode 字符，超过本地处理上限 {MAX_LOCAL_SOURCE_CHARS}；请拆分文件。"
        ));
    }
    let mut text = String::with_capacity(original.len());
    let mut offsets = Vec::with_capacity(original_chars + 1);
    let mut iter = original.char_indices().peekable();
    while let Some((byte_offset, ch)) = iter.next() {
        let raw_offset = byte_offset + if had_bom { 3 } else { 0 };
        if ch == '\r' {
            offsets.push(raw_offset);
            text.push('\n');
            if iter.peek().is_some_and(|(_, next)| *next == '\n') {
                iter.next();
            }
        } else {
            offsets.push(raw_offset);
            text.push(ch);
        }
    }
    offsets.push(raw.len());
    let normalized_sha256 = sha256_hex(text.as_bytes());
    Ok(NormalizedSource {
        text,
        char_raw_bytes: offsets,
        had_bom,
        original_sha256: sha256_hex(raw),
        normalized_sha256,
        raw_bytes: raw.len(),
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Background source verification reads a file once in bounded chunks. It
/// never copies the novel into memory and never uses modification time as a
/// substitute for content hash. Progress is reported in real file bytes.
pub fn sha256_file_streaming(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(String, u64), String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("无法打开来源文件校验：{error}"))?;
    let total = file
        .metadata()
        .map_err(|error| format!("无法读取来源文件信息：{error}"))?
        .len();
    if total > MAX_LOCAL_SOURCE_BYTES {
        return Err(format!(
            "来源文件 {total} 字节超过 {} MiB 上限，拒绝校验与整理",
            MAX_LOCAL_SOURCE_BYTES / 1024 / 1024
        ));
    }
    let mut reader = std::io::BufReader::with_capacity(128 * 1024, file);
    let mut buffer = vec![0u8; 128 * 1024];
    let mut hash = Sha256::new();
    let mut done = 0u64;
    progress(0, total);
    loop {
        if cancelled() {
            return Err("已取消来源校验".into());
        }
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("读取来源文件校验失败：{error}"))?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
        done = done.saturating_add(read as u64);
        progress(done, total);
    }
    Ok((format!("{:x}", hash.finalize()), done))
}

pub fn short_hash(domain: &str, parts: &[&str], chars: usize) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain.as_bytes());
    for part in parts {
        hasher.update([0]);
        hasher.update(part.as_bytes());
    }
    let mut out = String::new();
    for byte in hasher.finalize() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out.truncate(chars);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_bom_crlf_and_emoji_while_preserving_raw_byte_map() {
        let raw = b"\xEF\xBB\xBF\xE7\xAC\xAC\xE4\xB8\x80\xE7\xAB\xA0 \xF0\x9F\x8C\x99\r\n\xE6\x9E\x97\xE5\xA4\x8F\r\n";
        let normalized = normalize_bytes(raw).unwrap();
        assert!(normalized.had_bom);
        assert_eq!(normalized.text, "第一章 🌙\n林夏\n");
        assert_eq!(normalized.char_count(), 9);
        // Every normalized char's raw byte start points at the original bytes
        // (BOM skipped; CRLF's one LF points at the CR).
        let scalar_at = normalized.text.char_indices().find(|(_, ch)| *ch == '🌙').unwrap().0;
        let char_index = normalized.text[..scalar_at].chars().count();
        assert_eq!(normalized.raw_offset(char_index), Some(3 + "第一章 ".len()));
        let lf_index = normalized.text[..normalized.text.find('\n').unwrap()].chars().count();
        assert_eq!(normalized.raw_offset(lf_index), Some(3 + "第一章 ".len() + "🌙".len()));
        assert_eq!(normalized.normalized_sha256.len(), 64);
        assert_ne!(normalized.original_sha256, normalized.normalized_sha256);
        assert_eq!(normalized.raw_offset(normalized.char_count()), Some(raw.len()));
    }

    #[test]
    fn rejects_empty_whitespace_and_invalid_utf8_with_actionable_messages() {
        assert!(normalize_bytes(b"").unwrap_err().contains("为空"));
        assert!(normalize_bytes(b" \r\n\t").unwrap_err().contains("空白"));
        let invalid = b"valid\xffrest";
        let error = normalize_bytes(invalid).unwrap_err();
        assert!(error.contains("UTF-8") && error.contains("无效字节"), "{error}");
    }
}
