use super::*;
use screenplay_core::source_index::retrieval::query_terms;
use screenplay_core::source_index::summary::{
    PortableGroupSummary, PortableMaterialCard,
};

impl IndexStore {
    /// Local full-text search over the active generation. SQLite's Unicode
    /// `instr` finds Chinese substrings without relying on whitespace words;
    /// deterministic scoring adds length-weighted multi-term ranking.
    pub fn search_active(
        &self,
        document_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<LocalSearchHit>> {
        let terms = query_terms(query);
        if terms.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let Some(generation) = self.active_generation(document_id)? else {
            return Ok(Vec::new());
        };
        let connection = self.connection()?;
        let clauses = (0..terms.len())
            .map(|index| format!("instr(lower(c.text), lower(?{})) > 0", index + 2))
            .collect::<Vec<_>>()
            .join(" OR ");
        let sql = format!(
            "SELECT c.chunk_id,c.stable_key,c.chapter_key,c.start_char,c.end_char,c.text,h.title
             FROM chunks c JOIN chapters h ON h.build_id=c.build_id AND h.chapter_key=c.chapter_key
             WHERE c.build_id=?1 AND ({clauses})
             ORDER BY h.ordinal,c.ordinal LIMIT ?{}",
            terms.len() + 2
        );
        let mut params_vec: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        params_vec.push(Box::new(generation));
        for term in &terms {
            params_vec.push(Box::new(term.clone()));
        }
        params_vec.push(Box::new((limit.saturating_mul(20).min(2_000)) as i64));
        let mut statement = connection.prepare(&sql)?;
        let params_ref = params_vec
            .iter()
            .map(|value| value.as_ref())
            .collect::<Vec<&dyn rusqlite::ToSql>>();
        let rows = statement.query_map(params_ref.as_slice(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)? as u64,
                row.get::<_, i64>(4)? as u64,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (chunk_id, stable_key, chapter_key, start, end, text, chapter_title) = row?;
            let lower = text.to_lowercase();
            let score = terms
                .iter()
                .filter(|term| lower.contains(term.as_str()))
                .map(|term| term.chars().count())
                .sum::<usize>();
            if score == 0 {
                continue;
            }
            let excerpt = snippet(&text, &terms).unwrap_or_else(|| text.chars().take(120).collect());
            hits.push(LocalSearchHit {
                chunk_id,
                stable_key,
                chapter_key,
                chapter_title,
                start,
                end,
                score,
                excerpt,
            });
        }
        hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.start.cmp(&b.start)).then(a.chunk_id.cmp(&b.chunk_id)));
        hits.truncate(limit);
        Ok(hits)
    }

    pub fn get_cached_card(&self, cache_key: &str) -> Result<Option<PortableMaterialCard>> {
        let connection = self.connection()?;
        let payload: Option<String> = connection
            .query_row(
                "SELECT payload FROM summaries WHERE cache_key=?1 AND kind='card'",
                params![cache_key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(payload
            .and_then(|payload| serde_json::from_str::<PortableMaterialCard>(&payload).ok()))
    }

    pub fn put_cached_card(&self, card: &PortableMaterialCard) -> Result<()> {
        let connection = self.connection()?;
        connection.execute(
            "INSERT OR REPLACE INTO summaries(cache_key,kind,source_id,key,content_hash,model,prompt_version,contract_version,payload,created_at) VALUES(?1,'card',?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                card.cache_key,
                card.source_id,
                card.chunk_key,
                card.content_hash,
                card.model,
                card.prompt_version,
                screenplay_core::source_index::MATERIAL_DTO_VERSION,
                serde_json::to_string(card)?,
                now_millis(),
            ],
        )?;
        Ok(())
    }

    pub fn get_cached_group(&self, cache_key: &str) -> Result<Option<PortableGroupSummary>> {
        let connection = self.connection()?;
        let payload: Option<String> = connection
            .query_row(
                "SELECT payload FROM summaries WHERE cache_key=?1 AND kind='group'",
                params![cache_key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(payload
            .and_then(|payload| serde_json::from_str::<PortableGroupSummary>(&payload).ok()))
    }

    pub fn put_cached_group(&self, group: &PortableGroupSummary) -> Result<()> {
        let connection = self.connection()?;
        connection.execute(
            "INSERT OR REPLACE INTO summaries(cache_key,kind,source_id,key,content_hash,model,prompt_version,contract_version,payload,created_at) VALUES(?1,'group','all',?2,?3,?4,?5,?6,?7,?8)",
            params![
                group.cache_key,
                group.member_chapters.join(","),
                group.content_hash,
                group.model,
                group.prompt_version,
                screenplay_core::source_index::MATERIAL_DTO_VERSION,
                serde_json::to_string(group)?,
                now_millis(),
            ],
        )?;
        Ok(())
    }
}

fn snippet(text: &str, terms: &[String]) -> Option<String> {
    let chars = text.chars().collect::<Vec<_>>();
    let lower = text.to_lowercase();
    let mut byte = None;
    for term in terms {
        if let Some(found) = lower.find(term) {
            byte = Some(byte.map_or(found, |current: usize| current.min(found)));
        }
    }
    let byte = byte?;
    let char_pos = text[..byte].chars().count();
    let start = char_pos.saturating_sub(30);
    let end = (char_pos + 100).min(chars.len());
    let prefix = if start > 0 { "…" } else { "" };
    let suffix = if end < chars.len() { "…" } else { "" };
    Some(format!("{prefix}{}{suffix}", chars[start..end].iter().collect::<String>()))
}
