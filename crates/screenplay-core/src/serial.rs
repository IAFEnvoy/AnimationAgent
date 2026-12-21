//! Chapter scheduling is local. A child has its own restricted index and never inherits book cards.
use crate::{source_index::*, *};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
pub const CHILD: &str = "serialEpisodeV1";
pub const BOOK: &str = "serialBookV1";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    Free,
    Chapter,
    Group,
    Timed,
    Custom,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Options {
    pub mode: Mode,
    pub n: usize,
    pub minutes: u32,
    pub rate: u32,
    pub custom: String,
    pub merge: bool,
    pub split: bool,
    pub title: bool,
    pub sequential: bool,
    pub continuity: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Free,
            n: 2,
            minutes: 5,
            rate: 240,
            custom: String::new(),
            merge: true,
            split: true,
            title: true,
            sequential: true,
            continuity: true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub first: usize,
    pub last: usize,
    pub start: usize,
    pub end: usize,
    pub chars: usize,
    pub title: String,
    pub drafts: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub options: Options,
    pub source: String,
    pub hash: String,
    pub slots: Vec<Slot>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Binding {
    pub parent: String,
    pub file: String,
    pub hash: String,
    pub number: u32,
    pub start: usize,
    pub end: usize,
    pub title: Option<String>,
    pub previous: String,
    pub recap: String,
    pub ordered: bool,
}
pub fn binding(d: &Aascript) -> Result<Option<Binding>> {
    Ok(d.header()
        .extra
        .get(CHILD)
        .cloned()
        .map(serde_json::from_value)
        .transpose()?)
}
pub fn book(d: &Aascript) -> Result<Option<Book>> {
    Ok(d.header()
        .extra
        .get(BOOK)
        .cloned()
        .map(serde_json::from_value)
        .transpose()?)
}
pub fn sibling(base: &Path, file: &str) -> Result<PathBuf> {
    ensure!(
        !file.contains(['/', '\\', ':'])
            && Path::new(file)
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("aascript")),
        "无效的同目录剧本名"
    );
    Ok(base.with_file_name(file))
}
fn source<'a>(d: &'a Aascript, id: &str) -> Result<(&'a SourceMaterial, &'a ExternalReference)> {
    let m = d
        .sources
        .materials
        .iter()
        .find(|m| m.id == id)
        .context("来源缺失")?;
    let r = d
        .references
        .files
        .iter()
        .find(|r| Some(&r.id) == m.external_reference.as_ref())
        .context("需要外部小说文件")?;
    ensure!(
        r.sha256.len() == 64 && m.content.is_none(),
        "请核对并刷新小说索引"
    );
    Ok((m, r))
}
fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
pub fn plan(d: &Aascript, ctx: &IndexedContext, opt: Options) -> Result<Book> {
    let idx = &d.sources.index;
    ensure!(
        d.header().input.kind == InputKind::Novel
            && binding(d)?.is_none()
            && idx.status.is_usable()
            && !idx.generation.is_empty()
            && idx.generation == ctx.generation,
        "请先载入总稿的本地索引"
    );
    ensure!(
        (1..=9999).contains(&opt.n)
            && (1..=600).contains(&opt.minutes)
            && (30..=5000).contains(&opt.rate),
        "编排参数超出范围"
    );
    let usable = idx
        .chapters
        .iter()
        .filter(|c| c.chunk_count > 0)
        .collect::<Vec<_>>();
    let range = idx.range_chapters();
    let selected = range
        .into_iter()
        .filter(|c| c.chunk_count > 0)
        .collect::<Vec<_>>();
    let first = selected.first().context("请先确认改编范围")?;
    let offset = usable
        .iter()
        .position(|c| c.key == first.key)
        .context("章节缺失")?
        + 1;
    let (_, reference) = source(d, &first.source_id)?;
    let mut slots = Vec::<Slot>::new();
    let budget = (opt.minutes * opt.rate) as usize;
    let mut ends = Vec::new();
    if opt.mode == Mode::Custom {
        let mut next = offset;
        for part in opt
            .custom
            .split([',', '，', ';', '；', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            let a: usize = a.trim().parse().context("格式示例：1-3,4,5-7")?;
            let b: usize = b.trim().parse()?;
            ensure!(
                a == next && b >= a && b < offset + selected.len(),
                "须按顺序完整覆盖范围，下一章应为 {next}"
            );
            ends.push(b);
            next = b + 1;
        }
        ensure!(
            next == offset + selected.len(),
            "尚未覆盖第 {next} 章起的正文"
        );
    }
    let lookup = ctx
        .chapters
        .iter()
        .map(|c| (&c.key, c))
        .collect::<std::collections::HashMap<_, _>>();
    for (i, c) in selected.iter().enumerate() {
        let no = offset + i;
        let rc = lookup.get(&c.key).context("章节缓存缺失")?;
        ensure!(
            rc.chunks.len() == c.chunk_count
                && c.source_id == first.source_id
                && rc.content_hash == c.content_hash,
            "章节已变动，请刷新"
        );
        // Divide the chapter, not the indexer's storage chunks. Balance the
        // remaining installments so a final newline never becomes an episode.
        let start = rc.chunks.first().context("空章节")?.start as usize;
        let end = rc.chunks.last().unwrap().end as usize;
        ensure!(
            end > start
                && rc
                    .chunks
                    .windows(2)
                    .all(|pair| pair[0].end == pair[1].start),
            "章节正文缺失或重叠"
        );
        let total = end - start;
        let mut pieces = Vec::new();
        let mut a = start;
        if opt.mode == Mode::Timed && opt.split && total > budget {
            let text = rc
                .chunks
                .iter()
                .flat_map(|c| c.text.chars())
                .collect::<Vec<_>>();
            ensure!(text.len() == total, "正文位置错误");
            while end - a > budget {
                let remaining = end - a;
                let count = remaining.div_ceil(budget);
                let ideal = a + remaining.div_ceil(count);
                let low = (end - (count - 1) * budget)
                    .max(ideal.saturating_sub(budget / 6))
                    .max(a + 1);
                let high = (a + budget).min(ideal + budget / 6);
                let at = (low..=high)
                    .filter(|p| "。！？；.!?\n".contains(text[p - start - 1]))
                    .min_by_key(|p| p.abs_diff(ideal))
                    .unwrap_or(ideal);
                pieces.push((a, at));
                a = at;
            }
        }
        pieces.push((a, end));
        for (j, (a, b)) in pieces.into_iter().enumerate() {
            let new = match opt.mode {
                Mode::Free => anyhow::bail!("自由改编使用原创作流程"),
                Mode::Chapter => j == 0,
                Mode::Group => j == 0 && i % opt.n == 0,
                Mode::Custom => j == 0 && ends.binary_search(&(no - 1)).is_ok(),
                Mode::Timed => slots.last().is_some_and(|s| {
                    if j == 0 {
                        !opt.merge || s.chars + total > budget
                    } else {
                        opt.split && s.chars + b - a > budget
                    }
                }),
            };
            if new || slots.is_empty() {
                slots.push(Slot {
                    first: no,
                    last: no,
                    start: a,
                    end: a,
                    chars: 0,
                    title: short(&c.title, 80),
                    drafts: vec![],
                });
            }
            let s = slots.last_mut().unwrap();
            ensure!(a >= s.end, "章节位置重叠");
            s.last = no;
            s.end = b;
            s.chars += b - a;
        }
    }
    let mut part = 0;
    for i in 0..slots.len() {
        let prev = i > 0 && slots[i - 1].last == slots[i].first;
        let next = slots.get(i + 1).is_some_and(|s| s.first == slots[i].last);
        part = if prev { part + 1 } else { 1 };
        let s = &mut slots[i];
        if s.last > s.first {
            s.title = format!("{} — {}", s.title, short(&usable[s.last - 1].title, 50));
        }
        if prev || next {
            s.title.push_str(&format!("（{part}）"));
        }
    }
    ensure!(
        !slots.is_empty() && slots.len() <= 9999,
        "单次请编排 1–9999 集"
    );
    Ok(Book {
        options: opt,
        source: first.source_id.clone(),
        hash: reference.sha256.clone(),
        slots,
    })
}
impl Binding {
    pub fn restrict(&self, b: &mut BuiltIndex, raw_hash: &str) -> Result<()> {
        ensure!(
            raw_hash == self.hash && self.start < self.end,
            "连载原文已变更，请返回总稿核对并重新编排"
        );
        b.chunks.retain_mut(|c| {
            let a = c.start.max(self.start);
            let z = c.end.min(self.end);
            if a >= z {
                return false;
            }
            if a != c.start || z != c.end {
                c.text = c.text.chars().skip(a - c.start).take(z - a).collect();
                c.content_hash = sha256_hex(c.text.as_bytes());
                c.stable_key = format!(
                    "ck_{}",
                    &sha256_hex(format!("{}:{a}:{z}", c.stable_key).as_bytes())[..24]
                );
            }
            c.start = a;
            c.end = z;
            c.context_start = a;
            c.context_end = z;
            true
        });
        ensure!(
            b.chunks.first().is_some_and(|c| c.start == self.start)
                && b.chunks.last().is_some_and(|c| c.end == self.end),
            "分集边界不再匹配原文"
        );
        let keys = b
            .chunks
            .iter()
            .map(|c| &c.chapter_key)
            .collect::<std::collections::HashSet<_>>();
        b.chapters.retain(|c| keys.contains(&c.key));
        Ok(())
    }
}
pub fn accepted(d: &Aascript) -> bool {
    d.header().episodes.len() == 1
        && !d.scenes.is_empty()
        && d.scenes
            .iter()
            .all(|s| s.accepted.is_some() && s.status.is_accepted() && !s.stale)
}
pub fn digest(d: &Aascript) -> Result<String> {
    Ok(sha256_hex(&serde_json::to_vec(&(
        &d.header().id,
        &d.entities,
        &d.ledger,
        &d.plot,
        d.scenes
            .iter()
            .map(|s| (&s.title, &s.accepted))
            .collect::<Vec<_>>(),
    ))?))
}
fn recap(d: &Aascript) -> String {
    let mut items = vec![];
    for thread in d.plot.threads.iter().rev().take(6) {
        items.push(format!(
            "伏笔（{}）：{}",
            thread.status.label(),
            short(&thread.title, 64)
        ));
    }
    for c in d.entities.characters.iter().take(12) {
        items.push(format!(
            "{}：{}",
            short(&c.name, 32),
            short(&c.identity, 64)
        ));
    }
    for e in d.ledger.entries.iter().rev().take(10) {
        for x in e.changes.iter().take(2) {
            items.push(format!(
                "{}：{}",
                short(d.character(&e.character_id).map_or("剧情", |c| &c.name), 32),
                short(&x.value, 96)
            ));
        }
    }
    for e in d.plot.events.iter().rev().take(8) {
        items.push(format!(
            "{} → {}",
            short(&e.reason, 80),
            short(&e.consequence, 80)
        ));
    }
    for s in d.scenes.iter().rev().take(8) {
        items.push(short(&s.title, 80));
    }
    if let Ok(Some(b)) = binding(d)
        && !b.recap.is_empty()
    {
        items.push(format!("更早记录：{}", short(&b.recap, 1024)));
    }
    short(&items.join("\n"), 4096)
}
impl Book {
    pub fn child(
        &self,
        d: &Aascript,
        path: &Path,
        i: usize,
        prev: Option<&Aascript>,
    ) -> Result<Aascript> {
        let s = self.slots.get(i).context("分集不存在")?;
        let (m, r) = source(d, &self.source)?;
        ensure!(self.hash == r.sha256, "小说已更新，请重新预览");
        let mut child = Aascript::new(format!("第 {} 集 · {}", i + 1, s.title), InputKind::Novel);
        child.references.files.push(r.clone());
        child.sources.materials.push(m.clone());
        let h = child.header_mut();
        h.input.source_refs.push(m.id.clone());
        h.input.ingest = IngestPath::Indexed;
        h.language = d.header().language.clone();
        h.input.target = d.header().input.target.clone();
        h.input.target.episodes = Some(1);
        h.input.target.episode_minutes = Some(self.options.minutes);
        h.input.brief = format!(
            "仅改编第 {} 集，取材第 {}–{} 章，禁止引入后续情节。",
            i + 1,
            s.first,
            s.last
        );
        if !self.options.title {
            h.title = format!("第 {} 集", i + 1);
        }
        let mut b = Binding {
            parent: d.header().id.clone(),
            file: path
                .file_name()
                .and_then(|v| v.to_str())
                .context("请先保存总稿")?
                .into(),
            hash: self.hash.clone(),
            number: (i + 1) as u32,
            start: s.start,
            end: s.end,
            title: self.options.title.then(|| s.title.clone()),
            previous: String::new(),
            recap: String::new(),
            ordered: self.options.sequential,
        };
        if i > 0 && self.options.continuity {
            let p = prev.context("请先采纳上一集")?;
            self.check(d, p, i - 1)?;
            ensure!(accepted(p), "上集尚未全部采纳");
            b.previous = digest(p)?;
            b.recap = recap(p);
        }
        h.extra.insert(CHILD.into(), serde_json::to_value(b)?);
        child.validate()?;
        Ok(child)
    }
    pub fn check(&self, d: &Aascript, child: &Aascript, i: usize) -> Result<Binding> {
        let b = binding(child)?.context("不是连载分集")?;
        let s = self.slots.get(i).context("分集不存在")?;
        ensure!(
            b.parent == d.header().id
                && b.hash == self.hash
                && b.number as usize == i + 1
                && b.start == s.start
                && b.end == s.end,
            "分集与总稿不匹配"
        );
        Ok(b)
    }
}
