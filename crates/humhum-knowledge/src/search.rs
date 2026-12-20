use crate::{
    Result, invalid,
    model::DIM,
    package::{Record, decode_vector},
};
use humhum_schema::knowledge::{KnowledgeResults, SearchKnowledgeArgs};
use rusqlite::Connection;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct Sound<'a> {
    pub id: &'a str,
    pub class_id: &'a str,
    pub kind: &'a str,
    pub key: &'a str,
}

#[derive(Default)]
pub(crate) struct Index {
    pub rows: Vec<Record>,
    pub by_id: HashMap<Uuid, usize>,
    docids: HashMap<i64, usize>,
    facets: Vec<Facets>,
    pub edited: HashSet<Uuid>,
    pub manual: HashMap<String, Uuid>,
    aliases: HashMap<String, Vec<usize>>,
    pub vectors: Vec<f32>,
    pub vector_rows: Vec<usize>,
}

impl Index {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut index = Self::default();
        let mut stmt = db.prepare(
            "SELECT e.original, o.current, v.vector, o.vector, e.docid
             FROM entries e LEFT JOIN overrides o USING(id)
             JOIN embeddings v ON v.entry_id=e.id AND v.space='text' ORDER BY e.docid",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let n = index.rows.len();
            let mut item: Record = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
            let edited = row.get_ref(1)?.as_str_or_null()?;
            if let Some(local) = edited {
                item.text = serde_json::from_str(local)?;
                index.edited.insert(item.id);
            }
            if let Some(m) = &item.identity {
                for key in &m.keys {
                    index.aliases.entry(key.clone()).or_default().push(n);
                }
            }
            index.by_id.insert(item.id, n);
            if let Some(vector) = row
                .get_ref(if edited.is_some() { 3 } else { 2 })?
                .as_blob_or_null()?
            {
                decode_vector(vector, &mut index.vectors)?;
                index.vector_rows.push(n);
            }
            index.docids.insert(row.get(4)?, n);
            index.facets.push(Facets::new(&item));
            index.rows.push(item);
        }
        let mut bindings = db.prepare("SELECT sound, entry_id FROM bindings")?;
        for pair in
            bindings.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (id, key) = pair?;
            index.manual.insert(id, Uuid::parse_str(&key)?);
        }
        Ok(index)
    }

    pub fn linked(&self, sound: Sound<'_>) -> Option<usize> {
        let matches = |n: &usize| {
            let r = &self.rows[*n];
            r.kind == sound.kind
                && r.identity
                    .as_ref()
                    .is_some_and(|m| m.class_id == sound.class_id)
        };
        if let Some(id) = self.manual.get(sound.id) {
            return self.by_id.get(id).copied().filter(matches);
        }
        // Adapter keys are scoped to a component and kind. Conflicting claims remain unbound.
        let mut candidates = self.aliases.get(sound.key)?.iter().copied().filter(matches);
        let n = candidates.next()?;
        candidates.next().is_none().then_some(n)
    }

    pub fn bound(&self, sounds: &[Sound<'_>]) -> HashSet<Uuid> {
        sounds
            .iter()
            .filter_map(|&s| self.linked(s))
            .map(|n| self.rows[n].id)
            .collect()
    }
}

pub(crate) type Offsets = Arc<[Option<usize>]>;

pub struct BoundGroup<'a> {
    ranking: &'a Ranking,
    offsets: &'a [Option<usize>],
}
impl<'a> BoundGroup<'a> {
    pub fn get(&self, position: usize) -> Option<SoundMatch<'a>> {
        let n = (*self.offsets.get(position)?)?;
        self.ranking.hit(n)
    }
}

pub struct Ranking {
    pub(crate) groups: HashMap<Uuid, Offsets>,
    pub(crate) index: Arc<Index>,
    scores: Vec<i32>,
    pub generation: u64,
    pub notice: Option<String>,
}

pub struct SoundMatch<'a> {
    pub category: &'a str,
    pub score: i32,
}

impl Ranking {
    pub fn group(&self, generation: Uuid) -> Option<BoundGroup<'_>> {
        Some(BoundGroup {
            ranking: self,
            offsets: self.groups.get(&generation)?,
        })
    }

    fn hit(&self, n: usize) -> Option<SoundMatch<'_>> {
        Some(SoundMatch {
            category: &self.index.rows.get(n)?.text.category,
            score: self.scores[n],
        })
    }

    pub(crate) fn results(
        &self,
        args: &SearchKnowledgeArgs,
        edited: bool,
        exclude: Option<&HashSet<Uuid>>,
        offset: usize,
    ) -> Result<KnowledgeResults> {
        let limit = args.limit.unwrap_or(5) as usize;
        if !(1..=20).contains(&limit) {
            return invalid("limit 必须在 1 到 20 之间");
        }
        let mut hits = self
            .index
            .rows
            .iter()
            .enumerate()
            .filter(|(n, r)| {
                (self.scores[*n] > 0 || args.query.trim().is_empty())
                    && (!edited || self.index.edited.contains(&r.id))
                    && exclude.is_none_or(|b| r.identity.is_some() && !b.contains(&r.id))
                    && args.kind.as_ref().is_none_or(|kind| r.kind == *kind)
                    && args.role.as_ref().is_none_or(|role| {
                        r.text.roles.iter().any(|s| s.eq_ignore_ascii_case(role))
                    })
            })
            .collect::<Vec<_>>();
        hits.sort_unstable_by_key(|(n, r)| {
            (std::cmp::Reverse(self.scores[*n]), &r.text.title, r.id)
        });
        let hits = hits
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(_, r)| {
                let mut hit = r.hit(self.index.edited.contains(&r.id));
                hit.tags.truncate(8);
                hit
            })
            .collect();
        Ok(KnowledgeResults {
            hits,
            notice: self.notice.clone(),
        })
    }
}

fn cjk(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{9fff}'|'\u{3040}'..='\u{30ff}'|'\u{ac00}'..='\u{d7af}')
}

// unicode61 treats a contiguous sentence as one token. Index overlapping CJK pairs
// on both sides, retaining intact English terms and quoted literal FTS queries.
pub(crate) fn terms(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut latin = String::new();
    let mut prev = None;
    for ch in text.chars().chain([' ']) {
        if cjk(ch) {
            if !latin.is_empty() {
                tokens.push(std::mem::take(&mut latin));
            }
            if let Some(p) = prev {
                tokens.push(format!("{p}{ch}"));
            }
            prev = Some(ch);
        } else {
            prev = None;
            if ch.is_alphanumeric() {
                latin.extend(ch.to_lowercase());
            } else if !latin.is_empty() {
                tokens.push(std::mem::take(&mut latin));
            }
        }
    }
    tokens
}

pub(crate) fn fts_text(text: &str) -> String {
    terms(text).join(" ")
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0f32; 16];
    for (x, y) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        for i in 0..16 {
            lanes[i] += x[i] * y[i];
        }
    }
    lanes.iter().sum()
}

#[derive(Default)]
pub(crate) struct Filter<'a> {
    pub available: Option<&'a [bool]>,
    pub category: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub role: Option<&'a str>,
}

// Interpret primary musical families independently of display names, so a
// 12-string guitar is not an orchestral string and a synth bass is not a cello.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Piano,
    Strings,
    Bass,
    Guitar,
    Drums,
    Pad,
    Brass,
    Winds,
    Choir,
    Other,
}
struct Facets {
    family: Family,
    instrument: bool,
    described: bool,
    standalone: bool,
    upright: bool,
    upright_piano: bool,
    acoustic: bool,
    viola: bool,
    grand: bool,
    ensemble: bool,
    violin: bool,
    cello: bool,
    electric: bool,
    slow: bool,
    evolving: bool,
    pad: bool,
}

impl Facets {
    fn new(r: &Record) -> Self {
        let t = &r.text;
        let has = |tag: &str| t.tags.iter().any(|s| s.eq_ignore_ascii_case(tag));
        let grand = has("Grand Piano");
        let title = t.title.to_lowercase();
        let family = match t.category.as_str() {
            "strings" => Family::Strings,
            "drums" => Family::Drums,
            "bass" => Family::Bass,
            "guitar" => Family::Guitar,
            "keys"
                if grand
                    || has("Upright Piano")
                    || has("Electric Piano")
                    || title.contains("piano") =>
            {
                Family::Piano
            }
            "pad" => Family::Pad,
            "brass" => Family::Brass,
            "winds" => Family::Winds,
            "vocals" if t.tags.iter().any(|t| t.ends_with("Choir")) || title.contains("choir") => {
                Family::Choir
            }
            _ => Family::Other,
        };
        Self {
            family,
            instrument: r.kind == "instrument",
            described: !t.description.is_empty(),
            standalone: !r.library.is_empty() && t.title.eq_ignore_ascii_case(&r.library),
            upright: has("Upright") || has("Double Bass") || title.contains("upright bass"),
            grand,
            viola: has("Viola") || title.contains("viola"),
            acoustic: has("Acoustic")
                || title.contains("acoustic")
                || grand
                || has("Upright Piano"),
            upright_piano: has("Upright Piano") || title.contains("upright piano"),
            ensemble: has("Ensemble")
                || has("String Ensemble")
                || has("Wind Ensemble")
                || title.contains("ensemble"),
            violin: has("Violin") || title.contains("violin"),
            cello: has("Cello") || title.contains("cello") || title == "celli",
            electric: has("Electric")
                || has("Electric Piano")
                || title.contains("electric")
                || t.aliases.iter().any(|s| s.contains("electric ")),
            pad: has("Synth Pad"),
            slow: has("Slow Attack"),
            evolving: has("Evolving") || has("Long/Evolving") || has("Long Release"),
        }
    }
}

struct Intent {
    family: Family,
    acoustic: bool,
    upright_piano: bool,
    viola: bool,
    violin: bool,
    cello: bool,
    electric: bool,
    ensemble: bool,
    slow: bool,
    grand: bool,
    upright: bool,
    solo: bool,
}

impl Intent {
    fn parse(q: &str, tokens: &[String]) -> Self {
        let has = |en: &str, cn: &str| q.contains(cn) || tokens.iter().any(|t| t == en);
        let violin = has("violin", "小提琴");
        let viola = has("viola", "中提琴");
        let cello = has("cello", "大提琴");
        let family = if has("piano", "钢琴") || q.contains("电钢") {
            Family::Piano
        } else if has("pad", "铺底") || has("pads", "铺垫") {
            Family::Pad
        } else if has("bass", "贝斯") || q.contains("低音提琴") {
            Family::Bass
        } else if has("guitar", "吉他") {
            Family::Guitar
        } else if has("brass", "铜管") {
            Family::Brass
        } else if has("woodwinds", "木管") || has("woodwind", "木管") {
            Family::Winds
        } else if has("choir", "合唱") {
            Family::Choir
        } else if violin || viola || cello || has("strings", "弦乐") || has("string", "弦乐") {
            Family::Strings
        } else if has("drums", "鼓组") || has("drum", "架子鼓") {
            Family::Drums
        } else {
            Family::Other
        };
        Self {
            family,
            violin,
            viola,
            upright_piano: family == Family::Piano && has("upright", "立式"),
            acoustic: has("acoustic", "原声") || q.contains("木吉他"),
            cello,
            electric: has("electric", "电吉他") || q.contains("电钢") || q.contains("电贝斯"),
            ensemble: has("ensemble", "弦乐组"),
            slow: has("slow", "慢"),
            grand: has("grand", "三角钢琴"),
            upright: family == Family::Bass
                && (has("upright", "低音提琴") || q.contains("double bass")),
            solo: has("solo", "独奏"),
        }
    }

    fn matches(&self, f: &Facets) -> bool {
        if self.upright {
            return f.upright;
        }
        self.family != Family::Other
            && (self.family == f.family || (self.family == Family::Pad && f.pad))
            && (!self.solo || !f.ensemble)
            && (!self.violin || f.violin)
            && (!self.cello || f.cello)
            && (!self.viola || f.viola)
            && (!self.upright_piano || f.upright_piano)
            && (!self.electric || f.electric)
            && (!self.acoustic || f.acoustic)
            && (!self.grand || f.grand)
    }

    fn boost(&self, f: &Facets) -> i32 {
        if !self.matches(f) {
            return 0;
        }
        let mut score = 320;
        if f.instrument {
            score += 1800;
        }
        if f.standalone && f.instrument {
            score += 850;
        }
        if f.described && f.instrument {
            score += 1700;
        }
        if self.family == Family::Piano && f.grand && !self.electric {
            score += 700;
        }
        if matches!(self.family, Family::Strings | Family::Brass | Family::Winds)
            && f.ensemble
            && !self.violin
            && !self.cello
            && !self.viola
        {
            score += if self.ensemble { 1600 } else { 500 };
        }
        if self.slow && self.family == Family::Pad {
            score += if f.slow {
                1800
            } else if f.evolving {
                200
            } else {
                0
            };
        }
        score
    }
}

pub(crate) fn rank(
    db: &Connection,
    index: Arc<Index>,
    generation: u64,
    query: &str,
    vector: Option<&[f32]>,
    notice: Option<String>,
    filter: Filter<'_>,
) -> Result<Ranking> {
    let q = query.trim().to_lowercase();
    let mut scores = vec![0i32; index.rows.len()];
    let mut tokens = terms(&q);
    tokens.sort_unstable();
    tokens.dedup();
    tokens.truncate(32);
    let intent = Intent::parse(&q, &tokens);
    let by_library = !q.is_empty()
        && intent.family == Family::Other
        && index.rows.iter().enumerate().any(|(n, r)| {
            filter.available.is_none_or(|mask| mask[n]) && r.library.eq_ignore_ascii_case(&q)
        });
    let mut eligible = index
        .rows
        .iter()
        .enumerate()
        .map(|(n, r)| {
            filter.available.is_none_or(|mask| mask[n])
                && (!by_library
                    || r.library.eq_ignore_ascii_case(&q)
                    || r.text.title.eq_ignore_ascii_case(&q))
                && filter.category.is_none_or(|category| {
                    r.text.category.is_empty() || category == r.text.category
                })
                && filter.kind.is_none_or(|k| k == r.kind)
                && filter
                    .role
                    .is_none_or(|role| r.text.roles.iter().any(|s| s.eq_ignore_ascii_case(role)))
        })
        .collect::<Vec<bool>>();
    let in_family = |f: &Facets, allowed: &bool| *allowed && intent.matches(f);
    let focus = filter.available.is_some()
        && intent.family != Family::Other
        && index
            .facets
            .iter()
            .zip(&eligible)
            .any(|(f, allowed)| in_family(f, allowed));
    let mut notice = notice;
    if focus {
        for (f, allowed) in index.facets.iter().zip(&mut eligible) {
            *allowed = in_family(f, allowed);
        }
        if intent.family == Family::Strings
            && intent.ensemble
            && index
                .facets
                .iter()
                .zip(&eligible)
                .any(|(f, &ok)| ok && f.ensemble)
        {
            for (f, allowed) in index.facets.iter().zip(&mut eligible) {
                *allowed &= f.ensemble;
            }
        }
        if intent.family == Family::Pad && intent.slow {
            if index
                .facets
                .iter()
                .zip(&eligible)
                .any(|(f, &ok)| ok && f.slow)
            {
                for (f, allowed) in index.facets.iter().zip(&mut eligible) {
                    *allowed &= f.slow;
                }
            } else {
                notice = Some(format!(
                    "{}当前范围没有标注慢起音的铺底，以下为待试听的铺底候选。",
                    notice.as_deref().unwrap_or_default()
                ));
            }
        }
    }
    if !tokens.is_empty() {
        let expression = tokens
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut stmt=db.prepare_cached(
            "SELECT rowid FROM words WHERE words MATCH ?1 AND rank MATCH 'bm25(10.0,6.0,4.0,2.5,1.0,1.5)' ORDER BY rank, rowid")?;
        let mut rank = 0;
        for id in stmt.query_map([expression], |r| r.get::<_, i64>(0))? {
            if let Some(&n) = index.docids.get(&id?)
                && eligible[n]
            {
                scores[n] += 72_000 / (60 + rank);
                rank += 1;
                if rank == 768 {
                    break;
                }
            }
        }
    }
    if let Some(v) = vector {
        let mut sims = index
            .vectors
            .as_chunks::<DIM>()
            .0
            .iter()
            .zip(&index.vector_rows)
            .filter(|&(_, &n)| eligible[n])
            .map(|(row, &n)| (cosine(row, v), n))
            .collect::<Vec<_>>();
        let order =
            |a: &(f32, usize), b: &(f32, usize)| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1));
        if sims.len() > 128 {
            sims.select_nth_unstable_by(128, order);
            sims.truncate(128);
        }
        sims.sort_unstable_by(order);
        let threshold = sims.first().map_or(1., |s| (s.0 - 0.045).max(0.74));
        for (rank, (sim, n)) in sims.into_iter().enumerate() {
            if sim >= threshold {
                scores[n] += 60_000 / (60 + rank as i32);
            }
        }
    }
    // Fuse ranks rather than mixing cosine similarity with unbounded BM25 values.
    for (n, score) in scores.iter_mut().enumerate() {
        if !eligible[n] {
            continue;
        }
        let f = &index.facets[n];
        *score += intent.boost(f);
        if *score == 0 {
            continue;
        }
        let r = &index.rows[n];
        if r.text.title.eq_ignore_ascii_case(&q) {
            *score += 12_000;
        }
        if r.text.aliases.iter().any(|a| a.eq_ignore_ascii_case(&q)) {
            *score += 900;
        }
        if r.library.eq_ignore_ascii_case(&q) {
            *score += 1200;
        }
    }
    if focus {
        for (score, allowed) in scores.iter_mut().zip(eligible) {
            if !allowed {
                *score = -1;
            }
        }
    }
    Ok(Ranking {
        groups: HashMap::new(),
        index,
        scores,
        generation,
        notice,
    })
}
