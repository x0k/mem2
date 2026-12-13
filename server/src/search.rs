//! Search: full text, semantic, and the hybrid merge of the two.
//!
//! Three legs, one answer:
//!
//! - **text** — FTS5 with the `trigram` tokenizer, so a query is a substring
//!   search. That is what a person typing half a remembered sentence actually
//!   wants, and it needs no embeddings at all.
//! - **semantic** — `vec0` KNN over the int8 vectors, top candidates by cosine
//!   distance.
//! - **hybrid** — reciprocal rank fusion of the two, grouped by document.
//!
//! Grouping by document matters: a long page is many chunks, and a result list
//! where one document occupies eight of ten slots is not a search result, it is a
//! leak from the chunker.
//!
//! RRF (`1 / (60 + rank)`) is used instead of mixing bm25 scores with cosine
//! distances because those numbers are not comparable: bm25 is a corpus-dependent
//! magnitude, cosine distance is absolute. Rank is the only thing both have in
//! common, and 60 is the conventional smoothing constant that keeps a strong
//! single-leg hit from being erased by a weak second opinion.

use crate::persistence::Store;
use crate::store::Category;
use crate::time;
use crate::url;
use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Instant;
use utoipa::ToSchema;

use rusqlite::Connection;

/// Candidates the vector leg examines before grouping. Larger than the page size
/// because several candidates usually belong to the same document.
pub const SEMANTIC_CANDIDATES: usize = 50;

/// Candidates the text leg examines, for the same reason.
pub const TEXT_CANDIDATES: usize = 100;

/// Longest query accepted. A query longer than this is a pasted document, which is
/// a capture, not a search.
pub const MAX_QUERY_CHARS: usize = 2000;

/// A term shorter than this cannot match anything in a trigram index.
pub(crate) const MIN_TERM_CHARS: usize = 3;

/// Snippet budget, in tokens, around the matched text.
///
/// FTS5 caps this at 64 (the argument must be > 0 and <= 64), and with the trigram
/// tokenizer a token is three characters — so a token is about a third of a word and
/// 64 tokens lands near 200 characters of context. That is the widest window available
/// and about as much as the UI shows anyway, so it is used instead of a narrower one:
/// 16 tokens was so short it chopped words in half ("… trapezoidal commut …").
const SNIPPET_TOKENS: usize = 64;

/// What FTS5 is asked to put where the excerpt is cut.
const SNIPPET_MARKER: &str = " … ";

/// RRF smoothing constant.
const RRF_K: f64 = 60.0;

/// Largest cosine distance a related document may have. Beyond it the closest
/// chunk pair is nearer orthogonal than related (distance 1.0), and calling
/// the document "related" would be a lie the distance badge then has to
/// excuse. 0.7 (similarity 0.3) is generous for `bge-m3`: same-topic passages
/// from different documents typically land well under it, unrelated ones do
/// not. Exported so the threshold is visible — and testable — in one place.
pub const MAX_RELATED_DISTANCE: f64 = 0.7;

/// Candidates one query chunk examines when looking for related documents.
/// Larger than the page size by enough that several candidates belonging to
/// the same document cannot crowd the others out.
pub const RELATED_CANDIDATES: usize = 50;

/// Most of a document's chunk vectors used as related-search queries. A long
/// document can have hundreds of chunks; running one KNN per chunk would make
/// the document page pay for all of them. Evenly spaced sampling (see
/// `sample_vectors`) keeps coverage of the whole text at a bounded cost.
pub const MAX_RELATED_QUERY_CHUNKS: usize = 16;

/// Default and maximum number of related documents one response carries.
pub const DEFAULT_RELATED_LIMIT: usize = 5;
pub const MAX_RELATED_LIMIT: usize = 20;

#[derive(ToSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Text,
    Semantic,
    Hybrid,
}

impl Mode {
    pub fn parse(raw: &str) -> Result<Self, SearchError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "text" | "fts" | "full" => Ok(Mode::Text),
            "semantic" | "vector" | "nn" => Ok(Mode::Semantic),
            "hybrid" | "" => Ok(Mode::Hybrid),
            other => Err(SearchError::Invalid(format!(
                "mode {other:?} is not one of: text, semantic, hybrid"
            ))),
        }
    }
}

/// The wire form of the filter fields, shared by `/search` and `/documents` so
/// both accept the same `?domain=`, `?since=`, … names.
#[derive(ToSchema, Debug, Clone, Default, Serialize)]
pub struct FilterQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// Exact client-chosen identity. Lets a client look up what it stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// Exact provenance URL. Not canonicalised: the stored string is what the
    /// client sent, so match it verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Assigned categories as `kind:label` entries (`topic:technology`,
    /// `durability:ephemeral`, …). Repeatable in a query string
    /// (`?category=…&category=…`), an array in JSON, or comma-separated in one
    /// entry. Faceted: OR within a kind, AND across kinds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub category: Vec<String>,
}

/// The wire form: the same fields arrive as a query string (`GET /search`) or as a
/// JSON body (`POST /search`).
#[derive(ToSchema, Debug, Clone, Default, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    /// `text`, `semantic` or `hybrid` (default); aliases `fts`/`full` and
    /// `vector`/`nn` are also accepted.
    pub mode: Option<String>,
    #[serde(default)]
    #[schema(minimum = 1, maximum = 200)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub offset: Option<u32>,
    #[serde(flatten)]
    pub filters: FilterQuery,
}

/// Filters, validated and rendered in the canonical timestamp format so string
/// comparison against `captured_at` is chronological.
#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub source_type: Option<String>,
    pub domain: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    /// Exact, case-sensitive client identity.
    pub external_id: Option<String>,
    /// Exact, case-sensitive provenance URL.
    pub url: Option<String>,
    /// Required assigned categories, grouped by kind at match time:
    /// OR within a kind, AND across kinds (see `category_groups`).
    pub categories: Vec<Category>,
}

/// One `category` value however it arrives: a single string
/// (`?category=topic:technology`, a JSON string) or a list (repeated query
/// parameters buffered by `#[serde(flatten)]`, a JSON array). A derived
/// `Vec<String>` field rejects the lone-string form ("expected a sequence").
struct CategoryList(Vec<String>);

impl<'de> Deserialize<'de> for CategoryList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct CategoryListVisitor;
        impl<'de> serde::de::Visitor<'de> for CategoryListVisitor {
            type Value = CategoryList;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a category string or a list of category strings")
            }

            fn visit_str<E>(self, value: &str) -> Result<CategoryList, E>
            where
                E: serde::de::Error,
            {
                Ok(CategoryList(vec![value.to_string()]))
            }

            fn visit_string<E>(self, value: String) -> Result<CategoryList, E>
            where
                E: serde::de::Error,
            {
                Ok(CategoryList(vec![value]))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<CategoryList, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut out = Vec::new();
                while let Some(entry) = seq.next_element::<String>()? {
                    out.push(entry);
                }
                Ok(CategoryList(out))
            }
        }
        deserializer.deserialize_any(CategoryListVisitor)
    }
}

/// Hand-written because the derived visitor rejects a repeated `category`
/// key ("duplicate field") — and repeated parameters are a documented form
/// of the filter. Every other field keeps last-value-wins, unknown keys are
/// ignored, exactly as the derived impl behaved for single occurrences.
impl<'de> Deserialize<'de> for FilterQuery {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct FilterQueryVisitor;
        impl<'de> serde::de::Visitor<'de> for FilterQueryVisitor {
            type Value = FilterQuery;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a map of search filters")
            }

            fn visit_map<A>(self, mut map: A) -> Result<FilterQuery, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut out = FilterQuery::default();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "source_type" => out.source_type = map.next_value::<Option<String>>()?,
                        "domain" => out.domain = map.next_value::<Option<String>>()?,
                        "since" => out.since = map.next_value::<Option<String>>()?,
                        "until" => out.until = map.next_value::<Option<String>>()?,
                        "external_id" => out.external_id = map.next_value::<Option<String>>()?,
                        "url" => out.url = map.next_value::<Option<String>>()?,
                        "category" => out.category.extend(map.next_value::<CategoryList>()?.0),
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_any(FilterQueryVisitor)
    }
}

/// Most `category` entries one request may carry. Three kinds exist, so ten
/// already covers redundant spellings; more is a client bug, not a filter.
const MAX_CATEGORY_FILTERS: usize = 10;

impl Filters {
    /// The vector leg cannot filter in SQL: `vec0` only supports metadata equality
    /// on the primary key's neighbours, not ranges or arbitrary predicates. So the
    /// filters are re-checked against the document row after the KNN query.
    fn passes(&self, doc: &DocMeta) -> bool {
        if let Some(want) = &self.source_type
            && !doc.source_type.eq_ignore_ascii_case(want)
        {
            return false;
        }
        if let Some(want) = &self.domain {
            match doc.domain.as_deref() {
                Some(have) if have.eq_ignore_ascii_case(want) => {}
                _ => return false,
            }
        }
        if let Some(since) = &self.since
            && doc.captured_at.as_str() < since.as_str()
        {
            return false;
        }
        if let Some(until) = &self.until
            && doc.captured_at.as_str() > until.as_str()
        {
            return false;
        }
        if let Some(want) = &self.external_id
            && doc.external_id.as_deref() != Some(want.as_str())
        {
            return false;
        }
        if let Some(want) = &self.url
            && doc.url.as_deref() != Some(want.as_str())
        {
            return false;
        }
        // Facet semantics: OR within a kind (technology OR culture), AND
        // across kinds (topic AND durability). A document carries one label
        // per kind, so AND-ing two labels of the same kind could never match.
        for (kind, labels) in self.category_groups() {
            if !doc.categories.iter().any(|have| {
                have.kind.eq_ignore_ascii_case(&kind)
                    && labels
                        .iter()
                        .any(|label| label.eq_ignore_ascii_case(&have.label))
            }) {
                return false;
            }
        }
        true
    }

    /// The category filter grouped by kind, in first-seen kind order: one
    /// `(kind, labels)` pair per kind the caller filtered on. Every SQL leg
    /// and `passes` share this grouping so the facet semantics cannot drift
    /// between backends or legs.
    pub fn category_groups(&self) -> Vec<(String, Vec<String>)> {
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for category in &self.categories {
            match groups.iter_mut().find(|(kind, _)| *kind == category.kind) {
                Some((_, labels)) => labels.push(category.label.clone()),
                None => groups.push((category.kind.clone(), vec![category.label.clone()])),
            }
        }
        groups
    }

    /// Validates the filter fields shared by `/search` and `/documents`, so both
    /// listings narrow the archive the same way. `q` and `mode` are ignored.
    pub fn parse(query: &FilterQuery) -> Result<Self, SearchError> {
        Ok(Filters {
            source_type: query
                .source_type
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase()),
            domain: query
                .domain
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(url::normalize_domain_filter),
            since: query
                .since
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    time::parse_time_filter(s)
                        .map(time::fmt)
                        .map_err(|e| SearchError::Invalid(format!("since: {e}")))
                })
                .transpose()?,
            // A bare `until=2026-11-01` means "through the end of 1 November", not
            // "up to its first instant", which is what a naive parse produces and
            // what silently drops the day people meant to include.
            until: query
                .until
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let dt = time::parse_time_filter(s)
                        .map_err(|e| SearchError::Invalid(format!("until: {e}")))?;
                    let end = if s.trim().len() == 10 {
                        dt + chrono::Duration::days(1) - chrono::Duration::milliseconds(1)
                    } else {
                        dt
                    };
                    Ok(time::fmt(end))
                })
                .transpose()?,
            external_id: query
                .external_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            url: query
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            categories: parse_categories(&query.category)?,
        })
    }
}

/// Parses `category` entries (`kind:label`, optionally comma-joined) into the
/// filter's required labels. The kind must be one of the fixed categorization
/// questions; an unknown *label* is not an error — it simply matches nothing
/// today, and stays meaningful if the vocabulary grows one later.
fn parse_categories(raw: &[String]) -> Result<Vec<Category>, SearchError> {
    let mut out: Vec<Category> = Vec::new();
    for entry in raw {
        for part in entry.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let Some((kind, label)) = part.split_once(':') else {
                return Err(SearchError::Invalid(format!(
                    "category {part:?} is not of the form kind:label (for example topic:technology)"
                )));
            };
            let kind = kind.trim().to_ascii_lowercase();
            let label = label.trim().to_ascii_lowercase();
            if crate::categorize::kind_def(&kind).is_none() {
                return Err(SearchError::Invalid(format!(
                    "category kind {kind:?} is not one of: topic, durability, language"
                )));
            }
            if label.is_empty()
                || label.chars().count() > 32
                || !label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Err(SearchError::Invalid(format!(
                    "category label {label:?} must be lowercase letters, digits, '-' and '_'"
                )));
            }
            let category = Category { kind, label };
            if !out.contains(&category) {
                out.push(category);
            }
        }
    }
    if out.len() > MAX_CATEGORY_FILTERS {
        return Err(SearchError::Invalid(format!(
            "at most {MAX_CATEGORY_FILTERS} category filters per request (got {})",
            out.len()
        )));
    }
    Ok(out)
}

/// A search request after validation.
#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub q: String,
    pub mode: Mode,
    pub limit: usize,
    pub offset: usize,
    pub filters: Filters,
}

impl SearchRequest {
    /// Validates the wire form. `max_query_chars` comes from the configuration.
    pub fn parse(query: SearchQuery, max_query_chars: usize) -> Result<Self, SearchError> {
        let q = query.q.trim().to_string();
        if q.is_empty() {
            return Err(SearchError::Invalid(
                "q is required: pass the text you are looking for".into(),
            ));
        }
        if q.chars().count() > max_query_chars {
            return Err(SearchError::Invalid(format!(
                "q is {} characters, over the limit of {max_query_chars} \
                 (MEM2_MAX_QUERY_CHARS); capture long text rather than searching with it",
                q.chars().count()
            )));
        }

        let mode = match query.mode.as_deref() {
            None => Mode::Hybrid,
            Some(raw) => Mode::parse(raw)?,
        };

        if !(1..=200).contains(&query.limit.unwrap_or(25)) {
            return Err(SearchError::Invalid(
                "limit must be between 1 and 200".into(),
            ));
        }

        let filters = Filters::parse(&query.filters)?;

        Ok(SearchRequest {
            q,
            mode,
            limit: query.limit.unwrap_or(25) as usize,
            offset: query.offset.unwrap_or(0) as usize,
            filters,
        })
    }
}

/// One document in the result list.
#[derive(ToSchema, Debug, Clone, Serialize)]
pub struct Hit {
    pub document_id: String,
    pub seq: i64,
    pub title: Option<String>,
    pub url: Option<String>,
    pub external_id: Option<String>,
    pub domain: Option<String>,
    pub source_type: String,
    pub captured_at: String,
    /// Fusion score. Higher is better, and only comparable within one response.
    pub score: f64,
    /// Which legs found it.
    pub matched: MatchKind,
    /// Text around the match, or the matching chunk's full text for a
    /// semantic-only hit (display shortening is the client's job).
    /// Empty when no text is left at the document's tier; the client decides
    /// whether `summary` is a good stand-in for display.
    pub snippet: String,
    /// Stored preview, if the summary worker has written one. Returned as its own
    /// field rather than folded into `snippet` so the fallback stays a display
    /// decision.
    pub summary: Option<String>,
    /// Labels from the categorization job, shown as context chips. Empty
    /// until that job has run for the document.
    #[serde(default)]
    pub categories: Vec<Category>,
    /// Cosine distance of the best matching chunk, when the semantic leg contributed.
    pub distance: Option<f64>,
    pub chunk_ordinal: Option<i64>,
}

#[derive(ToSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    Text,
    Semantic,
    Both,
}

/// `total` split by match kind, counted over the full answer set before
/// paging, so the UI can show the breakdown without guessing from one page.
#[derive(ToSchema, Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct MatchCounts {
    pub text: usize,
    pub semantic: usize,
    pub both: usize,
}

impl MatchCounts {
    fn add(&mut self, kind: MatchKind) {
        match kind {
            MatchKind::Text => self.text += 1,
            MatchKind::Semantic => self.semantic += 1,
            MatchKind::Both => self.both += 1,
        }
    }
}

#[derive(ToSchema, Debug, Clone, Serialize)]
pub struct SearchResponse {
    pub query: String,
    pub mode: Mode,
    pub limit: usize,
    pub offset: usize,
    pub took_ms: u128,
    /// True when a leg that was asked for could not run (no embeddings configured,
    /// or the endpoint failed). The results are still real, just from one leg.
    pub degraded: bool,
    pub total: usize,
    /// `total` split by match kind (`text`/`semantic`/`both`), before paging.
    pub counts: MatchCounts,
    pub results: Vec<Hit>,
    /// What did not run, and why. Shown in the UI so a degraded answer is never
    /// mistaken for an empty archive.
    pub notes: Vec<String>,
}

impl SearchResponse {
    pub fn with_degraded(mut self, degraded: bool) -> Self {
        self.degraded = degraded;
        self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("{0}")]
    Invalid(String),
    #[error("search failed: {0:#}")]
    Db(#[source] anyhow::Error),
}

/// Runs one search against a persistence backend.
///
/// `query_vector` is the quantised embedding of the query, or `None` when it could
/// not be obtained. `None` on a semantic or hybrid search is not an error: the text
/// leg still answers, and the caller marks the response degraded.
pub async fn run(
    store: &dyn Store,
    user_id: i64,
    req: &SearchRequest,
    query_vector: Option<&[i8]>,
) -> Result<SearchResponse> {
    let started = Instant::now();
    let mut notes: Vec<String> = Vec::new();

    // Candidates, keyed by `document.seq`: the FTS rowid and the vec0 metadata
    // column are the same integer, which is what makes the merge a map join
    // instead of a schema-wide dance.
    let mut fused: HashMap<i64, Candidate> = HashMap::new();

    if req.mode != Mode::Semantic {
        match store.text_search(user_id, req.clone()).await? {
            Some(rows) => {
                for (rank, row) in rows.into_iter().enumerate() {
                    let entry = fused.entry(row.seq).or_default();
                    entry.text_rank = Some(rank);
                    entry.snippet = Some(row.snippet);
                }
            }
            None => notes.push(
                "full text search skipped: every term is shorter than 3 characters, which a \
                 trigram index cannot match"
                    .to_string(),
            ),
        }
    }

    if req.mode != Mode::Text {
        match query_vector {
            Some(vector) => {
                let hits = store
                    .vector_search(user_id, vector.to_vec(), SEMANTIC_CANDIDATES, None)
                    .await?;
                for (rank, hit) in hits.into_iter().enumerate() {
                    let entry = fused.entry(hit.document_seq).or_default();
                    // vec::search returns the closest first, so the first hit for a
                    // document is also its best chunk.
                    entry.vec_rank.get_or_insert(rank);
                    entry.distance.get_or_insert(hit.distance);
                    entry.chunk_id.get_or_insert(hit.chunk_id);
                }
            }
            None => notes.push(
                "semantic search skipped: no query embedding was available, so only full text \
                 results are shown"
                    .to_string(),
            ),
        }
    }

    if fused.is_empty() {
        return Ok(response(
            req,
            started,
            0,
            MatchCounts::default(),
            Vec::new(),
            notes,
        ));
    }

    // Both legs only know integers. Everything the result list needs — id, title,
    // URL, and the filters the vector leg could not apply — comes from `document`.
    let seqs: Vec<i64> = fused.keys().copied().collect();
    let docs = store.documents_by_seq(user_id, seqs).await?;
    let chunk_ids: Vec<i64> = fused.values().filter_map(|c| c.chunk_id).collect();
    let chunks = store.chunks_by_id(chunk_ids).await?;

    let mut hits: Vec<Hit> = Vec::new();
    for (seq, candidate) in fused {
        let Some(doc) = docs.get(&seq) else {
            // Deleted between the index lookup and here. Skipping is the only sane
            // answer: the row is gone, and its replacement has a different seq.
            continue;
        };
        if !req.filters.passes(doc) {
            continue;
        }
        let matched = match (candidate.text_rank, candidate.vec_rank) {
            (Some(_), Some(_)) => MatchKind::Both,
            (Some(_), None) => MatchKind::Text,
            (None, Some(_)) => MatchKind::Semantic,
            (None, None) => continue,
        };
        let mut score = 0.0;
        if let Some(rank) = candidate.text_rank {
            score += 1.0 / (RRF_K + rank as f64);
        }
        if let Some(rank) = candidate.vec_rank {
            score += 1.0 / (RRF_K + rank as f64);
        }
        let chunk = chunks.get(&seq);
        hits.push(Hit {
            document_id: doc.id.clone(),
            seq: doc.seq,
            title: doc.title.clone(),
            url: doc.url.clone(),
            external_id: doc.external_id.clone(),
            domain: doc.domain.clone(),
            source_type: doc.source_type.clone(),
            captured_at: doc.captured_at.clone(),
            score,
            matched,
            // The matching passage when the text leg found it, or the best
            // chunk's full text for a semantic-only hit. A document whose
            // text is gone has neither; `summary` rides alongside.
            snippet: candidate
                .snippet
                .or_else(|| chunk.map(|c| preview(&c.text)).filter(|s| !s.is_empty()))
                .unwrap_or_default(),
            summary: doc.summary.clone(),
            categories: doc.categories.clone(),
            distance: candidate.distance,
            chunk_ordinal: chunk.map(|c| c.ordinal),
        });
    }

    // Score first; `seq DESC` breaks ties towards the most recent capture, which is
    // the copy a person is more likely to mean.
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.seq.cmp(&a.seq))
    });

    let total = hits.len();
    let mut counts = MatchCounts::default();
    for hit in &hits {
        counts.add(hit.matched);
    }
    let page: Vec<Hit> = hits.into_iter().skip(req.offset).take(req.limit).collect();
    Ok(response(req, started, total, counts, page, notes))
}

/// Documents related to the one with `document_seq`, closest first.
///
/// The document's own stored chunk vectors are the queries — no embedding
/// call, so this works without an API key as long as the chunks are embedded,
/// and it works at the `semantic` tier, whose vectors survive its text. Each
/// other document is scored by its closest chunk pair with this one (the same
/// grouping semantic search uses), kept only within
/// [`MAX_RELATED_DISTANCE`], and returned as a [`Hit`] whose `score` is the
/// pair's similarity (`1 - distance`) rather than a fusion score.
///
/// A document with no vectors — not yet embedded, `verbatim`, or `stub` —
/// relates to nothing and returns an empty list; that is a normal state, not
/// an error. The document needs no lookup first: an unknown `seq` has no
/// vectors either, and the HTTP layer resolves existence (404 for a missing
/// document) before calling this.
pub async fn related(
    store: &dyn Store,
    user_id: i64,
    document_seq: i64,
    limit: usize,
) -> Result<Vec<Hit>> {
    let limit = limit.clamp(1, MAX_RELATED_LIMIT);
    let vectors = store.document_vectors(user_id, document_seq).await?;
    if vectors.is_empty() {
        return Ok(Vec::new());
    }
    // Neighbours of a chunk include the document's own chunks (distance 0 to
    // itself), and the index cannot exclude a `document_seq` in the KNN
    // prefilter (`vec0` metadata filters are equalities). Examining
    // `RELATED_CANDIDATES` plus every own vector guarantees at least
    // `RELATED_CANDIDATES` other chunks are examined per query; the self
    // hits are then dropped below.
    let examined = RELATED_CANDIDATES + vectors.len();
    let queries = sample_vectors(&vectors, MAX_RELATED_QUERY_CHUNKS);

    let mut best: HashMap<i64, Candidate> = HashMap::new();
    for query in queries {
        let hits = store
            .vector_search(user_id, query.clone(), examined, Some(MAX_RELATED_DISTANCE))
            .await?;
        for hit in hits {
            if hit.document_seq == document_seq {
                continue;
            }
            let entry = best.entry(hit.document_seq).or_default();
            if entry.distance.is_none_or(|current| hit.distance < current) {
                entry.distance = Some(hit.distance);
                entry.chunk_id = Some(hit.chunk_id);
            }
        }
    }
    if best.is_empty() {
        return Ok(Vec::new());
    }

    let mut ranked: Vec<(i64, Candidate)> = best.into_iter().collect();
    ranked.sort_by(|a, b| {
        a.1.distance
            .unwrap_or(f64::INFINITY)
            .partial_cmp(&b.1.distance.unwrap_or(f64::INFINITY))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.0.cmp(&a.0))
    });
    ranked.truncate(limit);

    let seqs: Vec<i64> = ranked.iter().map(|(seq, _)| *seq).collect();
    let docs = store.documents_by_seq(user_id, seqs).await?;
    let chunk_ids: Vec<i64> = ranked
        .iter()
        .filter_map(|(_, candidate)| candidate.chunk_id)
        .collect();
    let chunks = store.chunks_by_id(chunk_ids).await?;

    let mut hits = Vec::new();
    for (seq, candidate) in ranked {
        let Some(doc) = docs.get(&seq) else {
            // Deleted between the index lookup and here, as in `run`.
            continue;
        };
        let distance = candidate.distance.unwrap_or(1.0);
        let chunk = chunks.get(&seq);
        hits.push(Hit {
            document_id: doc.id.clone(),
            seq: doc.seq,
            title: doc.title.clone(),
            url: doc.url.clone(),
            external_id: doc.external_id.clone(),
            domain: doc.domain.clone(),
            source_type: doc.source_type.clone(),
            captured_at: doc.captured_at.clone(),
            // Similarity, not fusion: there is only one leg here, and
            // `1 - distance` keeps the "higher is better" reading of `score`.
            score: 1.0 - distance,
            matched: MatchKind::Semantic,
            snippet: chunk
                .map(|c| preview(&c.text))
                .filter(|s| !s.is_empty())
                .unwrap_or_default(),
            summary: doc.summary.clone(),
            categories: doc.categories.clone(),
            distance: Some(distance),
            chunk_ordinal: chunk.map(|c| c.ordinal),
        });
    }
    Ok(hits)
}

/// Evenly spaced picks from `vectors`, first and last included.
///
/// Sampling in chunk order rather than taking the first chunks keeps a long
/// document's later sections represented; a document whose related passage
/// sits in an unsampled chunk simply ranks that neighbour lower, it does not
/// break. Indices are deduplicated by construction when `max` is at least 2
/// and the input is longer than `max` (consecutive picks strictly increase).
fn sample_vectors<T: Clone>(vectors: &[T], max: usize) -> Vec<T> {
    if vectors.len() <= max || max == 0 {
        return vectors.to_vec();
    }
    if max == 1 {
        return vec![vectors[0].clone()];
    }
    (0..max)
        .map(|i| vectors[i * (vectors.len() - 1) / (max - 1)].clone())
        .collect()
}

fn response(
    req: &SearchRequest,
    started: Instant,
    total: usize,
    counts: MatchCounts,
    results: Vec<Hit>,
    notes: Vec<String>,
) -> SearchResponse {
    SearchResponse {
        query: req.q.clone(),
        mode: req.mode,
        limit: req.limit,
        offset: req.offset,
        took_ms: started.elapsed().as_millis(),
        degraded: false,
        // Documents that passed the filters, before paging. This is the answer set
        // size, which tells a user a filter was too tight rather than that the
        // archive is empty.
        total,
        counts,
        results,
        notes,
    }
}

#[derive(Debug, Default)]
struct Candidate {
    text_rank: Option<usize>,
    vec_rank: Option<usize>,
    snippet: Option<String>,
    distance: Option<f64>,
    chunk_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct DocMeta {
    pub(crate) id: String,
    pub(crate) seq: i64,
    pub(crate) title: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) external_id: Option<String>,
    pub(crate) domain: Option<String>,
    pub(crate) source_type: String,
    pub(crate) captured_at: String,
    /// Preview written by the summary worker; the only readable text left for a
    /// document whose body and chunk text are gone.
    pub(crate) summary: Option<String>,
    /// Labels from the categorization job; the `?category=` filter and the
    /// hit's context chips both read them.
    pub(crate) categories: Vec<Category>,
}

/// Full text leg.
///
/// `Ok(None)` means the query is unusable against a trigram index (all terms under
/// 3 characters) rather than that nothing matched.
pub(crate) fn text_leg(
    conn: &Connection,
    user_id: i64,
    req: &SearchRequest,
) -> Result<Option<Vec<TextRow>>> {
    let Some(expression) = fts_expression(&req.q) else {
        return Ok(None);
    };
    // Kept before the expression moves into the argument list, so a prepare failure
    // can be reported with the query that caused it.
    let log_expression = trunc_for_log(&expression);

    // Filters are applied in SQL here so a domain-restricted query searches the
    // domain's rows, not the first 100 matches corpus-wide.
    // Column 0 is `body`, so the snippet is taken from the body even when the
    // match was in the title: a title snippet alone rarely answers anything.
    // Weight 2.0 on the title makes a title hit outrank an incidental body hit.
    debug_assert!(
        !SNIPPET_MARKER.contains('\''),
        "the snippet marker is embedded in SQL as a literal"
    );
    let mut sql = String::from("SELECT rowid, snippet(document_fts, 0, '', '', '");
    sql.push_str(SNIPPET_MARKER);
    sql.push_str("', ");
    sql.push_str(&SNIPPET_TOKENS.to_string());
    sql.push_str(") AS snippet FROM document_fts WHERE document_fts MATCH ?1");
    sql.push_str(" AND rowid IN (SELECT seq FROM document WHERE user_id = ?2)");
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(expression), Box::new(user_id)];
    let mut index = 3;

    if let Some(source_type) = &req.filters.source_type {
        sql.push_str(&format!(" AND source_type = ?{index}"));
        args.push(Box::new(source_type.clone()));
        index += 1;
    }
    if let Some(domain) = &req.filters.domain {
        sql.push_str(&format!(" AND domain = ?{index}"));
        args.push(Box::new(domain.clone()));
        index += 1;
    }
    if let Some(since) = &req.filters.since {
        sql.push_str(&format!(" AND captured_at >= ?{index}"));
        args.push(Box::new(since.clone()));
        index += 1;
    }
    if let Some(until) = &req.filters.until {
        sql.push_str(&format!(" AND captured_at <= ?{index}"));
        args.push(Box::new(until.clone()));
        index += 1;
    }
    for (kind, labels) in req.filters.category_groups() {
        let placeholders = (0..labels.len())
            .map(|offset| format!("?{}", index + 1 + offset))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!(
            " AND rowid IN (SELECT d.seq FROM document d
                             JOIN document_category c ON c.document_id = d.id
                            WHERE c.kind = ?{index} AND c.label IN ({placeholders}))"
        ));
        args.push(Box::new(kind));
        for label in labels {
            args.push(Box::new(label));
        }
        // Parameters are 1-based and `args` is in order, so the next free
        // parameter number is the argument count plus one.
        index = args.len() + 1;
    }
    sql.push_str(" ORDER BY bm25(document_fts, 1.0, 2.0)");
    sql.push_str(&format!(" LIMIT ?{index}"));
    args.push(Box::new(TEXT_CANDIDATES as i64));

    let mut stmt = conn
        .prepare(&sql)
        .context("prepare fts query")
        .with_context(|| format!("preparing a fts query for {log_expression:?}"))?;
    // Compared against the excerpts below, so a trim can never eat the text that
    // matched. Prepared once, not per row.
    let terms: Vec<String> = split_terms(&req.q)
        .into_iter()
        .filter(|t| t.chars().count() >= MIN_TERM_CHARS)
        .map(|t| t.to_lowercase())
        .collect();

    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(TextRow {
                seq: r.get(0)?,
                snippet: trim_snippet(&r.get::<_, String>(1)?, &terms),
            })
        })
        .context("run fts query")?;
    let out = rows
        .collect::<Result<Vec<_>, _>>()
        .context("read fts rows")?;
    Ok(Some(out))
}

/// Cuts an excerpt FTS5 returned down to whole words.
///
/// FTS5 counts its budget in tokens and the trigram tokenizer's tokens are three
/// characters, so an excerpt ends mid-word even at the maximum budget: a search for
/// `sensorless` came back as `… he sensorless cas … `. Each cut end is pulled back to
/// the next word boundary, which costs a word and reads like an excerpt instead of
/// like a broken index.
///
/// Trimming is tried widest first (both ends, then one end, then neither) and an
/// attempt is rejected when it would drop a query term the original excerpt contained:
/// a snippet that no longer shows what matched is worse than one that clips a word.
fn trim_snippet(snippet: &str, terms: &[String]) -> String {
    // Strip in order: the suffix is looked for in what is left after the prefix is
    // removed, so an excerpt cut on both sides yields the text between the markers and
    // nothing else.
    let lead = snippet.strip_prefix(SNIPPET_MARKER);
    let without_lead = lead.unwrap_or(snippet);
    let tail = without_lead.strip_suffix(SNIPPET_MARKER);
    let core = tail.unwrap_or(without_lead);
    let (cut_lead, cut_tail) = (lead.is_some(), tail.is_some());

    for (want_lead, want_tail) in [(true, true), (true, false), (false, true), (false, false)] {
        let (do_lead, do_tail) = (want_lead && cut_lead, want_tail && cut_tail);
        let Some(snapped) = snap_to_words(core, do_lead, do_tail) else {
            continue;
        };
        let candidate = format_snippet(snapped, cut_lead, cut_tail);
        if keeps_the_match(snippet, &candidate, terms) {
            return candidate;
        }
    }
    snippet.to_string()
}

/// Drops the leading and/or trailing fragment of a cut excerpt.
///
/// `None` when a side that was cut holds no whitespace at all: then the whole side is
/// one fragment and there is no word boundary to snap to.
fn snap_to_words(core: &str, lead: bool, tail: bool) -> Option<&str> {
    let mut out = core;
    if lead {
        out = out.split_once(char::is_whitespace)?.1.trim_start();
    }
    if tail {
        out = out.rsplit_once(char::is_whitespace)?.0.trim_end();
    }
    (!out.is_empty()).then_some(out)
}

/// Rebuilds the excerpt with its elision markers, keeping the original convention
/// (` … ` on both sides) so the UI sees the same shape it did before.
fn format_snippet(body: &str, lead: bool, tail: bool) -> String {
    let mut out = String::new();
    if lead {
        out.push_str(SNIPPET_MARKER);
    }
    out.push_str(body);
    if tail {
        out.push_str(SNIPPET_MARKER);
    }
    out
}

/// True when the shorter excerpt still contains every query term the original one did.
/// A term that was never in the excerpt is not a loss.
fn keeps_the_match(original: &str, trimmed: &str, terms: &[String]) -> bool {
    let before = original.to_lowercase();
    let after = trimmed.to_lowercase();
    terms
        .iter()
        .all(|term| !before.contains(term) || after.contains(term))
}

pub struct TextRow {
    pub seq: i64,
    pub snippet: String,
}

/// Builds the FTS5 MATCH expression.
///
/// Every term becomes a quoted phrase, which has two effects that matter: the
/// trigram tokenizer treats it as a substring search, and no user text can be read
/// as FTS5 syntax (`AND`, `OR`, `NEAR`, `*`), so a query containing them searches
/// for them.
pub fn fts_expression(query: &str) -> Option<String> {
    let terms = split_terms(query);
    let quoted: Vec<String> = terms
        .iter()
        .filter(|t| t.chars().count() >= MIN_TERM_CHARS)
        .map(|t| format!("\"{}\"", t.replace("\"", "\"\"")))
        .collect();
    if quoted.is_empty() {
        return None;
    }
    Some(quoted.join(" AND "))
}

/// Query terms a trigram index can use, lowercased and deduplicated. A backend
/// that is not FTS5 still shares this notion of "what counts as a term".
pub(crate) fn terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for term in split_terms(query) {
        if term.chars().count() < MIN_TERM_CHARS {
            continue;
        }
        let term = term.to_lowercase();
        if !out.contains(&term) {
            out.push(term);
        }
    }
    out
}

/// Splits on whitespace, keeping double-quoted runs intact.
pub(crate) fn split_terms(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for ch in query.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if !quoted && c.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Loads the metadata of the candidate documents in one query.
pub(crate) fn documents(
    conn: &Connection,
    user_id: i64,
    seqs: &[i64],
) -> Result<HashMap<i64, DocMeta>> {
    let placeholders = seqs
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let owner = seqs.len() + 1;
    let sql = format!(
        "SELECT id, seq, title, url, external_id, domain, source_type, captured_at, summary
         FROM document WHERE seq IN ({placeholders}) AND user_id = ?{owner}"
    );
    let mut stmt = conn.prepare(&sql).context("prepare document lookup")?;
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = seqs
        .iter()
        .map(|seq| Box::new(*seq) as Box<dyn rusqlite::ToSql>)
        .collect();
    args.push(Box::new(user_id));
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(DocMeta {
                id: r.get(0)?,
                seq: r.get(1)?,
                title: r.get(2)?,
                url: r.get(3)?,
                external_id: r.get(4)?,
                domain: r.get(5)?,
                source_type: r.get(6)?,
                captured_at: r.get(7)?,
                summary: r.get(8)?,
                categories: Vec::new(),
            })
        })
        .context("read document metadata")?;
    let mut out = rows
        .collect::<Result<Vec<_>, _>>()
        .context("collect document metadata")?;
    drop(stmt);
    let ids: Vec<String> = out.iter().map(|doc| doc.id.clone()).collect();
    let by_document = crate::store::categories_for(conn, &ids)?;
    for doc in &mut out {
        if let Some(found) = by_document.get(&doc.id) {
            doc.categories = found.clone();
        }
    }
    Ok(out.into_iter().map(|d| (d.seq, d)).collect())
}

/// Which chunk matched, and what it says.
#[derive(Debug, Clone)]
pub struct ChunkMatch {
    pub(crate) ordinal: i64,
    pub(crate) text: String,
}

/// Reads the chunks behind the semantic candidates.
///
/// The text leg already produced a snippet, so this only runs for documents the
/// vector leg found on its own — but the ordinal is needed for both, because the UI
/// wants to know which part of a long document matched. The result is keyed by
/// `document_seq` so it joins directly with the fused candidate map.
pub(crate) fn chunks_by_id(conn: &Connection, ids: &[i64]) -> Result<HashMap<i64, ChunkMatch>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let placeholders = ids
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", i + 1))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT c.id, c.document_seq, c.ordinal, c.text
         FROM chunk c WHERE c.id IN ({placeholders})"
    );
    let mut stmt = conn.prepare(&sql).context("prepare chunk lookup")?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(ids.iter()), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .context("read chunk rows")?;

    let mut out = HashMap::new();
    for row in rows {
        let (_, seq, ordinal, text) = row.context("read chunk")?;
        out.insert(seq, ChunkMatch { ordinal, text });
    }
    Ok(out)
}

/// The snippet for a hit that has no match position to centre an excerpt on
/// (semantic-only search, related documents): the chunk's full text, trimmed.
/// No server-side truncation or marker — a chunk is one bounded unit
/// (`chunk::TARGET_CHARS`), and shortening for display is the client's job
/// (the web UI clamps card snippets with CSS). An artificial cut with a
/// trailing "…" only produced a stray token wrapping onto its own line.
fn preview(text: &str) -> String {
    text.trim().to_string()
}

/// Shortens a query for a log line, so a 2000-character query does not end up in
/// the journal verbatim.
fn trunc_for_log(s: &str) -> String {
    let mut out: String = s.chars().take(120).collect();
    if s.chars().count() > 120 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Shared;
    use crate::chunk::Chunk;
    use crate::schema::Expect;
    use crate::sqlite::{SqliteStore, open_in_memory, shared};
    use crate::store::{self, CaptureInput, DEFAULT_USER_ID};
    use crate::vec;
    use rusqlite::params;
    use std::collections::HashSet;

    fn db() -> Shared {
        shared(open_in_memory(&Expect::new("test-model", 4)).unwrap())
    }

    /// Runs the async search on a current-thread runtime. The tests are plain
    /// `#[test]` functions and the SQLite backend blocks internally, so this is
    /// the whole concurrency story they need.
    fn search(
        db: &Shared,
        user_id: i64,
        req: &SearchRequest,
        query_vector: Option<&Vec<i8>>,
    ) -> Result<SearchResponse> {
        let store = SqliteStore::new(db.clone());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(run(
                &store,
                user_id,
                req,
                query_vector.map(|vector| vector.as_slice()),
            ))
    }

    /// Stores a document directly, bypassing capture, so a search test controls the
    /// `seq` it wants.
    fn add(
        conn: &Shared,
        seq: i64,
        title: &str,
        body: &str,
        url: &str,
        source_type: &str,
        captured_at: &str,
    ) -> String {
        let db = conn.lock().unwrap();
        let id = format!("doc-{seq}");
        let domain = url::domain_of(url).unwrap().to_string();
        db.execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, title, url, domain, source_type,
                                    captured_at, updated_at, word_count, chunk_count, embedded_count)
             VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, 10, 1, 0)",
            params![id, seq, body, format!("hash-{seq}"), title, url, domain, source_type, captured_at],
        )
        .unwrap();
        db.execute(
            "INSERT INTO document_fts (rowid, body, title, document_id, domain, source_type, captured_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![seq, body, title, id, domain, source_type, captured_at],
        )
        .unwrap();
        db.execute(
            "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length, status)
             VALUES (?1, ?2, 0, ?3, 0, ?4, 'embedded')",
            params![id, seq, body, body.len() as i64],
        )
        .unwrap();
        id
    }

    fn req(q: &str) -> SearchRequest {
        SearchRequest::parse(
            SearchQuery {
                q: q.to_string(),
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap()
    }

    /// A unit vector in four dimensions, quantised the way the real pipeline does.
    fn unit(v: [f32; 4]) -> Vec<i8> {
        vec::quantize(v.as_ref())
    }

    #[test]
    fn fts_expression_quotes_terms_and_drops_short_ones() {
        assert_eq!(
            fts_expression("brushless motor").unwrap(),
            "\"brushless\" AND \"motor\""
        );
        // Terms under three characters cannot match a trigram index at all.
        assert_eq!(fts_expression("a b"), None);
        assert_eq!(fts_expression("ab cat"), Some("\"cat\"".into()));
        // FTS5 operators of at least MIN_TERM_CHARS are searched for, not interpreted.
        assert_eq!(
            fts_expression("AND NOT").unwrap(),
            "\"AND\" AND \"NOT\"",
            "operators must be treated as text"
        );
        // "OR" is two characters, so it is dropped with the other short terms.
        assert_eq!(fts_expression("AND OR"), Some("\"AND\"".into()));
        // A double quote groups a phrase and is consumed by the term split, so a
        // quote in the query can never escape the quoting: `quote"inside` searches
        // for the literal `quoteinside`.
        assert_eq!(fts_expression("quote\"inside").unwrap(), "\"quoteinside\"");
        assert_eq!(
            fts_expression("alpha \"beta gamma\" delta").unwrap(),
            "\"alpha\" AND \"beta gamma\" AND \"delta\""
        );
    }

    #[test]
    fn a_quoted_phrase_in_the_query_is_one_term() {
        assert_eq!(
            fts_expression("\"no brushes\" design").unwrap(),
            "\"no brushes\" AND \"design\""
        );
    }

    #[test]
    fn text_search_finds_a_substring_and_snippets_it() {
        let conn = db();
        add(
            &conn,
            1,
            "Brushless motors",
            "A brushless DC motor has no brushes: the rotor is a permanent magnet.",
            "https://example.org/brushless",
            "web",
            "2026-11-01T00:00:00.000Z",
        );

        let out = search(&conn, DEFAULT_USER_ID, &req("permanent magnet"), None).unwrap();
        assert_eq!(out.mode, Mode::Hybrid);
        assert_eq!(out.total, 1);
        assert_eq!(out.results[0].document_id, "doc-1");
        assert_eq!(out.results[0].matched, MatchKind::Text);
        assert!(
            out.results[0].snippet.contains("permanent magnet"),
            "{:?}",
            out.results[0]
        );
        // No query embedding was supplied, so the semantic leg is reported.
        assert!(!out.notes.is_empty());
    }

    #[test]
    fn a_snippet_is_wide_and_never_cuts_a_word_in_half() {
        // The match sits well inside a long body, which is the case a short snippet
        // window ruins: FTS5 takes `tokens` tokens from each side of the match, so a
        // budget of 16 trigram tokens produced "… trapezoidal commut … ".
        let filler = "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima \
                      mike november oscar papa quebec romeo sierra tango uniform victor"
            .repeat(3);
        let body = format!("{filler} the sensorless commutation depends upon timing {filler}");

        let conn = db();
        add(
            &conn,
            1,
            "Sensorless timing",
            &body,
            "https://example.org/timing",
            "web",
            "2026-11-01T00:00:00.000Z",
        );

        let out = search(&conn, DEFAULT_USER_ID, &req("commutation"), None).unwrap();
        assert_eq!(out.total, 1);
        let snippet = &out.results[0].snippet;
        assert!(
            snippet.contains("the sensorless commutation depends upon timing"),
            "the matched text and its neighbours must survive: {snippet}"
        );

        // Whatever is returned must be whole words from the body, not fragments.
        let words: HashSet<&str> = body.split_whitespace().collect();
        for token in snippet
            .split(SNIPPET_MARKER)
            .flat_map(|part| part.split_whitespace())
        {
            assert!(words.contains(token), "fragment in snippet: {snippet}");
        }
    }

    #[test]
    fn snippet_trim_pulls_both_cut_ends_back_to_word_boundaries() {
        let terms = ["sensorless".to_string()];
        // Both ends were mid-word: each partial word is dropped rather than shown
        // chopped. The price is at most one word per side, and only when the cut lands
        // mid-word — which, with trigram tokens, is nearly always.
        assert_eq!(
            trim_snippet(" … he sensorless cas … ", &terms),
            " … sensorless … "
        );
        // Only one side was cut.
        assert_eq!(
            trim_snippet("sensorless case. Sensorless dri … ", &terms),
            "sensorless case. Sensorless … "
        );
        // No trailing marker means the excerpt reaches the end of the column, so the
        // tail is real text and only the leading cut is trimmed.
        assert_eq!(
            trim_snippet(" … trapezoidal commutation now u", &terms),
            " … commutation now u"
        );
        // Nothing was cut: returned as it came.
        assert_eq!(
            trim_snippet("the sensorless case", &terms),
            "the sensorless case"
        );
    }

    #[test]
    fn snippet_trim_never_removes_the_text_that_matched() {
        // A window so narrow FTS5 hands back the match itself clipped. Cutting it would
        // hide why the row is in the results at all, so the excerpt is left alone.
        let terms = ["sensorless".to_string()];
        assert_eq!(trim_snippet(" … nsorle … ", &terms), " … nsorle … ");
        // Both ends are clipped, but the leading word is a whole one and happens to be
        // the term: only the trailing fragment may go.
        let terms = ["sensorless".to_string(), "crossings".to_string()];
        assert_eq!(
            trim_snippet(" … sensorless case. back cri … ", &terms),
            " … sensorless case. back … ",
            "trimming the leading word would have dropped the match"
        );
    }

    #[test]
    fn a_query_that_matches_nothing_returns_an_empty_list() {
        let conn = db();
        add(
            &conn,
            1,
            "Notes",
            "Something entirely unrelated about sourdough.",
            "https://example.org/x",
            "note",
            "2026-11-01T00:00:00.000Z",
        );
        let out = search(&conn, DEFAULT_USER_ID, &req("hydraulic turbines"), None).unwrap();
        assert_eq!(out.total, 0);
        assert!(out.results.is_empty());
    }

    #[test]
    fn a_query_of_only_short_terms_says_why_it_found_nothing() {
        let conn = db();
        let out = search(&conn, DEFAULT_USER_ID, &req("ab cd"), None).unwrap();
        assert_eq!(out.total, 0);
        assert!(
            out.notes.iter().any(|n| n.contains("3 characters")),
            "{:?}",
            out.notes
        );
    }

    #[test]
    fn domain_and_source_type_filters_apply_to_text_search() {
        let conn = db();
        add(
            &conn,
            1,
            "One",
            "shared phrase here",
            "https://a.example/p",
            "web",
            "2026-11-01T00:00:00.000Z",
        );
        add(
            &conn,
            2,
            "Two",
            "shared phrase here",
            "https://b.example/p",
            "note",
            "2026-11-02T00:00:00.000Z",
        );

        let mut query = SearchQuery {
            q: "shared phrase".into(),
            filters: FilterQuery {
                domain: Some("a.example".into()),
                ..FilterQuery::default()
            },
            ..SearchQuery::default()
        };
        let request = SearchRequest::parse(query.clone(), MAX_QUERY_CHARS).unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 1, "only a.example");
        assert_eq!(out.results[0].seq, 1);

        query.filters.domain = None;
        query.filters.source_type = Some("NOTE".into());
        let request = SearchRequest::parse(query, MAX_QUERY_CHARS).unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 1);
        assert_eq!(out.results[0].seq, 2);
    }

    #[test]
    fn category_filters_apply_to_text_search_and_parse() {
        let conn = db();
        let tech = add(
            &conn,
            1,
            "Motors",
            "shared phrase here",
            "https://a.example/m",
            "web",
            "2026-11-01T00:00:00.000Z",
        );
        let news = add(
            &conn,
            2,
            "News",
            "shared phrase here",
            "https://b.example/n",
            "web",
            "2026-11-02T00:00:00.000Z",
        );
        for (id, kind, label) in [
            (tech.as_str(), "topic", "technology"),
            (tech.as_str(), "durability", "evergreen"),
            (news.as_str(), "durability", "ephemeral"),
        ] {
            conn.lock()
                .unwrap()
                .execute(
                    "INSERT INTO document_category (document_id, kind, label) VALUES (?1, ?2, ?3)",
                    params![id, kind, label],
                )
                .unwrap();
        }

        let request = SearchRequest::parse(
            SearchQuery {
                q: "shared phrase".into(),
                filters: FilterQuery {
                    category: vec!["topic:technology,Durability:Evergreen".into()],
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 1, "only the technology/evergreen document");
        assert_eq!(out.results[0].seq, 1);
        assert_eq!(out.results[0].categories.len(), 2);
        assert!(
            out.results[0]
                .categories
                .iter()
                .any(|c| c.kind == "topic" && c.label == "technology")
        );

        // Ephemeral alone selects the other document; unknown labels match
        // nothing instead of erroring, unknown kinds do error.
        let request = SearchRequest::parse(
            SearchQuery {
                q: "shared phrase".into(),
                filters: FilterQuery {
                    category: vec!["durability:ephemeral".into()],
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 1);
        assert_eq!(out.results[0].seq, 2);

        // OR within a kind: evergreen OR ephemeral matches both documents
        // (AND-ing them could never match — one label per kind per document).
        let request = SearchRequest::parse(
            SearchQuery {
                q: "shared phrase".into(),
                filters: FilterQuery {
                    category: vec!["durability:evergreen".into(), "durability:ephemeral".into()],
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 2, "either durability matches");

        // ...but AND across kinds still narrows: technology AND ephemeral
        // matches neither document here.
        let request = SearchRequest::parse(
            SearchQuery {
                q: "shared phrase".into(),
                filters: FilterQuery {
                    category: vec!["topic:technology".into(), "durability:ephemeral".into()],
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 0, "cross-kind filters intersect");

        let bad_kind = SearchRequest::parse(
            SearchQuery {
                q: "shared phrase".into(),
                filters: FilterQuery {
                    category: vec!["mood:calm".into()],
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        );
        assert!(bad_kind.is_err(), "unknown category kinds are rejected");
        let malformed = SearchRequest::parse(
            SearchQuery {
                q: "shared phrase".into(),
                filters: FilterQuery {
                    category: vec!["technology".into()],
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        );
        assert!(malformed.is_err(), "entries must be kind:label");
    }

    #[test]
    fn a_single_category_string_deserializes_like_a_list() {
        // A lone `?category=topic:technology` (or a JSON string) must not fail
        // with "expected a sequence"; repeated/array forms keep working.
        let single: FilterQuery =
            serde_json::from_str(r#"{"category":"topic:technology"}"#).unwrap();
        assert_eq!(single.category, vec!["topic:technology".to_string()]);
        let lowered = Filters::parse(&single).unwrap();
        assert_eq!(
            lowered.categories,
            vec![Category {
                kind: "topic".into(),
                label: "technology".into(),
            }]
        );

        let listed: FilterQuery =
            serde_json::from_str(r#"{"category":["topic:technology","durability:evergreen"]}"#)
                .unwrap();
        assert_eq!(
            Filters::parse(&listed).unwrap().categories.len(),
            2,
            "the array form still parses every entry"
        );
    }

    #[test]
    fn a_bare_until_includes_the_whole_day() {
        let conn = db();
        add(
            &conn,
            1,
            "Late on 1 November",
            "recorded at 23:30 on the last day of the filter",
            "https://a.example/p",
            "note",
            "2026-11-01T23:30:00.000Z",
        );
        let request = SearchRequest::parse(
            SearchQuery {
                q: "recorded".into(),
                filters: FilterQuery {
                    until: Some("2026-11-01".into()),
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        assert_eq!(
            request.filters.until.as_deref(),
            Some("2026-11-01T23:59:59.999Z")
        );
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 1, "the end of the day must be inside the filter");
    }

    #[test]
    fn since_excludes_older_captures() {
        let conn = db();
        add(
            &conn,
            1,
            "Old",
            "shared phrase old",
            "https://a.example/1",
            "note",
            "2026-01-01T00:00:00.000Z",
        );
        add(
            &conn,
            2,
            "New",
            "shared phrase new",
            "https://a.example/2",
            "note",
            "2026-11-01T00:00:00.000Z",
        );

        let request = SearchRequest::parse(
            SearchQuery {
                q: "shared phrase".into(),
                filters: FilterQuery {
                    since: Some("2026-11-01".into()),
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 1);
        assert_eq!(out.results[0].seq, 2);
    }

    #[test]
    fn semantic_search_ranks_by_distance_and_groups_by_document() {
        let conn = db();
        // Two chunks of one document, and one chunk of another.
        for (seq, id) in [(1i64, "doc-1"), (2, "doc-2")] {
            conn.lock().unwrap().execute(
                "INSERT INTO document (id, seq, user_id, body, body_hash, source_type, captured_at, updated_at, chunk_count)
                 VALUES (?1, ?2, 1, ?3, ?4, 'note', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z', 1)",
                params![id, seq, format!("body {seq}"), format!("hash-{seq}")],
            )
            .unwrap();
            conn.lock().unwrap().execute(
                "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length, status)
                 VALUES (?1, ?2, 0, ?3, 0, 8, 'embedded')",
                params![id, seq, format!("chunk text {seq}")],
            )
            .unwrap();
        }
        vec::upsert(
            &conn.lock().unwrap(),
            DEFAULT_USER_ID,
            1,
            1,
            &unit([1.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();
        vec::upsert(
            &conn.lock().unwrap(),
            DEFAULT_USER_ID,
            2,
            2,
            &unit([0.9, 0.1, 0.0, 0.0]),
        )
        .unwrap();
        vec::upsert(
            &conn.lock().unwrap(),
            DEFAULT_USER_ID,
            3,
            1,
            &unit([0.8, 0.2, 0.0, 0.0]),
        )
        .unwrap();

        let request = SearchRequest::parse(
            SearchQuery {
                q: "anything".into(),
                mode: Some("semantic".into()),
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(
            &conn,
            DEFAULT_USER_ID,
            &request,
            Some(&unit([1.0, 0.0, 0.0, 0.0])),
        )
        .unwrap();

        assert_eq!(out.mode, Mode::Semantic);
        // Three vectors, two documents: chunk 1 and chunk 3 belong to doc-1.
        assert_eq!(out.total, 2, "one row per document, not per chunk");
        assert_eq!(out.results[0].document_id, "doc-1");
        assert_eq!(out.results[0].matched, MatchKind::Semantic);
        assert_eq!(out.results[0].chunk_ordinal, Some(0));
        assert!(
            out.results[0].snippet.contains("chunk text 1"),
            "{:?}",
            out.results[0]
        );
        assert!(out.results[0].distance.unwrap() < out.results[1].distance.unwrap());
    }

    #[test]
    fn a_tier_without_text_returns_the_summary_separately() {
        let conn = db();
        // A semantic-tier document: body and chunk text are gone, the vector and
        // the stored summary are not.
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO document (id, seq, user_id, body, body_hash, title, source_type,
                                       captured_at, updated_at, chunk_count, embedded_count,
                                       storage_tier, summary)
                 VALUES ('doc-1', 1, 1, '', 'hash-1', 'Cold note', 'note',
                         '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z', 1, 1,
                         'semantic', 'A note about magnets.')",
                [],
            )
            .unwrap();
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length, status)
                 VALUES ('doc-1', 1, 0, '', 0, 0, 'embedded')",
                [],
            )
            .unwrap();
        vec::upsert(
            &conn.lock().unwrap(),
            DEFAULT_USER_ID,
            1,
            1,
            &unit([1.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();

        let request = SearchRequest::parse(
            SearchQuery {
                q: "anything".into(),
                mode: Some("semantic".into()),
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(
            &conn,
            DEFAULT_USER_ID,
            &request,
            Some(&unit([1.0, 0.0, 0.0, 0.0])),
        )
        .unwrap();

        assert_eq!(out.total, 1);
        assert_eq!(out.results[0].snippet, "", "there is no text to excerpt");
        assert_eq!(
            out.results[0].summary.as_deref(),
            Some("A note about magnets."),
            "the summary is the client's fallback, not the server's snippet"
        );
    }

    #[test]
    fn hybrid_scores_a_document_found_by_both_legs_higher() {
        let conn = db();
        add(
            &conn,
            1,
            "Motors",
            "a brushless motor with a permanent magnet",
            "https://a.example/m",
            "web",
            "2026-11-01T00:00:00.000Z",
        );
        add(
            &conn,
            2,
            "Bread",
            "a sourdough with a long ferment",
            "https://b.example/b",
            "note",
            "2026-11-02T00:00:00.000Z",
        );
        vec::upsert(
            &conn.lock().unwrap(),
            DEFAULT_USER_ID,
            1,
            1,
            &unit([1.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();
        vec::upsert(
            &conn.lock().unwrap(),
            DEFAULT_USER_ID,
            2,
            2,
            &unit([0.0, 1.0, 0.0, 0.0]),
        )
        .unwrap();

        let out = search(
            &conn,
            DEFAULT_USER_ID,
            &req("brushless motor"),
            Some(&unit([1.0, 0.0, 0.0, 0.0])),
        )
        .unwrap();
        assert_eq!(out.results.len(), 2);
        assert_eq!(out.results[0].matched, MatchKind::Both);
        assert_eq!(out.results[1].matched, MatchKind::Semantic);
        assert_eq!(out.results[1].document_id, "doc-2");
        // Reciprocal rank fusion of two first places beats one first place.
        assert!(out.results[0].score > out.results[1].score);
        assert_eq!(
            out.counts,
            MatchCounts {
                text: 0,
                semantic: 1,
                both: 1,
            }
        );
    }

    #[test]
    fn hybrid_without_a_query_vector_still_answers_and_says_so() {
        let conn = db();
        add(
            &conn,
            1,
            "Motors",
            "a brushless motor",
            "https://a.example/m",
            "web",
            "2026-11-01T00:00:00.000Z",
        );
        let out = search(&conn, DEFAULT_USER_ID, &req("brushless"), None).unwrap();
        assert_eq!(out.total, 1);
        assert!(!out.notes.is_empty(), "the missing leg must be reported");
    }

    #[test]
    fn semantic_search_without_a_query_vector_returns_nothing() {
        let conn = db();
        add(
            &conn,
            1,
            "Motors",
            "a brushless motor",
            "https://a.example/m",
            "web",
            "2026-11-01T00:00:00.000Z",
        );
        let request = SearchRequest::parse(
            SearchQuery {
                q: "brushless".into(),
                mode: Some("semantic".into()),
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
        assert_eq!(out.total, 0);
    }

    #[test]
    fn offset_pages_through_results() {
        let conn = db();
        for seq in 1..=5 {
            add(
                &conn,
                seq,
                "Note",
                "shared searchable phrase",
                "https://a.example/n",
                "note",
                "2026-11-01T00:00:00.000Z",
            );
        }

        let page = |offset: u32| {
            let request = SearchRequest::parse(
                SearchQuery {
                    q: "searchable".into(),
                    limit: Some(2),
                    offset: Some(offset),
                    ..SearchQuery::default()
                },
                MAX_QUERY_CHARS,
            )
            .unwrap();
            let out = search(&conn, DEFAULT_USER_ID, &request, None).unwrap();
            assert_eq!(out.total, 5, "total is the answer set, not the page");
            assert_eq!(out.offset as u32, offset);
            out.results.iter().map(|h| h.seq).collect::<Vec<_>>()
        };

        let mut seen: Vec<i64> = Vec::new();
        for (offset, want) in [(0u32, 2), (2, 2), (4, 1)] {
            let ids = page(offset);
            assert_eq!(ids.len(), want, "limit 2 at offset {offset}");
            for id in ids {
                assert!(!seen.contains(&id), "{id} appeared on two pages");
                seen.push(id);
            }
        }
        assert_eq!(page(6), Vec::<i64>::new(), "past the end is empty");

        seen.sort_unstable();
        assert_eq!(
            seen,
            vec![1, 2, 3, 4, 5],
            "paging must cover the answer set"
        );
    }

    #[test]
    fn a_deleted_document_disappears_from_search() {
        let conn = db();
        let id = add(
            &conn,
            1,
            "Gone",
            "an searchable phrase",
            "https://a.example/g",
            "note",
            "2026-11-01T00:00:00.000Z",
        );
        assert_eq!(
            search(&conn, DEFAULT_USER_ID, &req("searchable"), None)
                .unwrap()
                .total,
            1
        );
        store::delete_document(&conn.lock().unwrap(), DEFAULT_USER_ID, &id, None).unwrap();
        assert_eq!(
            search(&conn, DEFAULT_USER_ID, &req("searchable"), None)
                .unwrap()
                .total,
            0
        );
    }

    #[test]
    fn an_unparseable_time_filter_is_a_bad_request() {
        let err = SearchRequest::parse(
            SearchQuery {
                q: "x".into(),
                filters: FilterQuery {
                    since: Some("last tuesday".into()),
                    ..FilterQuery::default()
                },
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap_err();
        assert!(err.to_string().contains("since"), "{err}");
    }

    #[test]
    fn an_unknown_mode_is_rejected_with_the_list_of_modes() {
        let err = SearchRequest::parse(
            SearchQuery {
                q: "x".into(),
                mode: Some("fuzzy".into()),
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap_err();
        assert!(err.to_string().contains("hybrid"), "{err}");
    }

    #[test]
    fn limit_and_query_length_are_bounded() {
        for limit in [0u32, 201] {
            let err = SearchRequest::parse(
                SearchQuery {
                    q: "word".into(),
                    limit: Some(limit),
                    ..SearchQuery::default()
                },
                MAX_QUERY_CHARS,
            )
            .unwrap_err();
            assert!(err.to_string().contains("limit"), "{limit}: {err}");
        }

        let long = "a".repeat(MAX_QUERY_CHARS + 1);
        let err = SearchRequest::parse(
            SearchQuery {
                q: long,
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap_err();
        assert!(err.to_string().contains("MEM2_MAX_QUERY_CHARS"), "{err}");
    }

    #[test]
    fn an_empty_query_is_rejected() {
        let err = SearchRequest::parse(
            SearchQuery {
                q: "   ".into(),
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap_err();
        assert!(err.to_string().contains("q is required"), "{err}");
    }

    /// Runs the related-documents lookup on a current-thread runtime, like
    /// `search` above.
    fn related_docs(db: &Shared, seq: i64, limit: usize) -> Result<Vec<Hit>> {
        let store = SqliteStore::new(db.clone());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(related(&store, DEFAULT_USER_ID, seq, limit))
    }

    #[test]
    fn related_groups_by_document_excludes_self_and_the_distant() {
        // Source doc-1; doc-2 close twice (the second chunk closest of all);
        // doc-4 also close; doc-3 orthogonal; doc-5 identical but another
        // user's.
        let conn = db();
        conn.lock()
            .unwrap()
            .execute(
                "INSERT INTO user (id, issuer, subject, display_name, created_at)
             VALUES (2, 'test', 'bob', 'Bob', '2026-11-01T00:00:00.000Z')",
                [],
            )
            .unwrap();
        let docs: [(i64, i64, &str, &str, [f32; 4]); 6] = [
            (1, 1, "doc-1", "source chunk", [1.0, 0.0, 0.0, 0.0]),
            (2, 1, "doc-2", "a close motor chunk", [0.9, 0.1, 0.0, 0.0]),
            (3, 2, "doc-3", "unrelated bread chunk", [0.0, 1.0, 0.0, 0.0]),
            (4, 1, "doc-4", "another close chunk", [0.8, 0.2, 0.0, 0.0]),
            (
                5,
                2,
                "doc-5",
                "someone else's identical chunk",
                [1.0, 0.0, 0.0, 0.0],
            ),
            (
                6,
                1,
                "doc-2",
                "the closest chunk of all",
                [0.99, 0.05, 0.0, 0.0],
            ),
        ];
        let mut inserted: std::collections::HashSet<i64> = std::collections::HashSet::new();
        for (chunk_id, user_id, doc_id, text, direction) in docs {
            let seq: i64 = doc_id.strip_prefix("doc-").unwrap().parse().unwrap();
            if inserted.insert(seq) {
                conn.lock()
                    .unwrap()
                    .execute(
                        "INSERT INTO document (id, seq, user_id, body, body_hash, source_type,
                                            captured_at, updated_at, chunk_count)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'note', '2026-11-01T00:00:00.000Z',
                             '2026-11-01T00:00:00.000Z', 1)",
                        params![doc_id, seq, user_id, text, format!("hash-{seq}")],
                    )
                    .unwrap();
            }
            let ordinal = if chunk_id == 6 { 1 } else { 0 };
            conn.lock().unwrap().execute(
                "INSERT INTO chunk (id, document_id, document_seq, ordinal, text, start, length, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, 8, 'embedded')",
                params![chunk_id, doc_id, seq, ordinal, text],
            )
            .unwrap();
            vec::upsert(
                &conn.lock().unwrap(),
                user_id,
                chunk_id,
                seq,
                &unit(direction),
            )
            .unwrap();
        }

        let out = related_docs(&conn, 1, 5).unwrap();
        let ids: Vec<&str> = out.iter().map(|h| h.document_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["doc-2", "doc-4"],
            "closest document first; self, orthogonal and another user's are absent: {out:?}"
        );
        // Grouped by document, scored by the closest chunk pair.
        assert_eq!(out[0].chunk_ordinal, Some(1));
        assert!(
            out[0].snippet.contains("the closest chunk of all"),
            "{out:?}"
        );
        assert_eq!(out[0].matched, MatchKind::Semantic);
        let distance = out[0].distance.expect("a related hit carries its distance");
        assert!(distance < MAX_RELATED_DISTANCE, "{distance}");
        assert!(
            (out[0].score - (1.0 - distance)).abs() < 1e-9,
            "score is the pair's similarity"
        );

        let one = related_docs(&conn, 1, 1).unwrap();
        assert_eq!(one.len(), 1, "the limit caps the list");
        assert_eq!(one[0].document_id, "doc-2");
    }

    #[test]
    fn related_without_vectors_is_empty_not_an_error() {
        // Captured but not yet embedded (and, by the same token, `verbatim`
        // and `stub` documents): nothing to query with, so nothing related.
        let conn = db();
        add(
            &conn,
            1,
            "Pending",
            "waiting for its embedding",
            "https://example.org/p",
            "note",
            "2026-11-01T00:00:00.000Z",
        );
        assert!(related_docs(&conn, 1, 5).unwrap().is_empty());
        assert!(
            related_docs(&conn, 999, 5).unwrap().is_empty(),
            "an unknown seq has no vectors and relates to nothing"
        );
    }

    #[test]
    fn a_semantic_snippet_is_the_full_chunk_without_a_truncation_marker() {
        // Well over the old 320-character preview cut: the snippet is the
        // chunk's whole text, with no trailing "…" appended. Shortening for
        // display is the client's job (CSS line-clamp), not the server's.
        let conn = db();
        let text = format!("{}tail-marker", "filler words here. ".repeat(60));
        conn.lock().unwrap().execute(
            "INSERT INTO document (id, seq, user_id, body, body_hash, source_type, captured_at, updated_at, chunk_count)
             VALUES ('doc-1', 1, 1, ?1, 'hash-1', 'note', '2026-11-01T00:00:00.000Z', '2026-11-01T00:00:00.000Z', 1)",
            params![text],
        )
        .unwrap();
        conn.lock().unwrap().execute(
            "INSERT INTO chunk (document_id, document_seq, ordinal, text, start, length, status)
             VALUES ('doc-1', 1, 0, ?1, 0, 8, 'embedded')",
            params![text],
        )
        .unwrap();
        vec::upsert(
            &conn.lock().unwrap(),
            DEFAULT_USER_ID,
            1,
            1,
            &unit([1.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();

        let request = SearchRequest::parse(
            SearchQuery {
                q: "anything".into(),
                mode: Some("semantic".into()),
                ..SearchQuery::default()
            },
            MAX_QUERY_CHARS,
        )
        .unwrap();
        let out = search(
            &conn,
            DEFAULT_USER_ID,
            &request,
            Some(&unit([1.0, 0.0, 0.0, 0.0])),
        )
        .unwrap();

        assert_eq!(out.total, 1);
        assert_eq!(
            out.results[0].snippet,
            text.trim(),
            "the full chunk text, not a 320-character preview"
        );
        assert!(!out.results[0].snippet.ends_with('…'));
    }

    #[test]
    fn sampling_spreads_queries_over_the_whole_document() {
        let many: Vec<i32> = (0..100).collect();
        let picked = sample_vectors(&many, MAX_RELATED_QUERY_CHUNKS);
        assert_eq!(picked.len(), MAX_RELATED_QUERY_CHUNKS);
        assert_eq!(picked.first(), Some(&0), "the opening chunk is a query");
        assert_eq!(picked.last(), Some(&99), "the closing chunk is one too");
        assert!(
            picked.windows(2).all(|pair| pair[1] > pair[0]),
            "picks advance through the document: {picked:?}"
        );
        assert_eq!(
            sample_vectors(&[1, 2, 3], MAX_RELATED_QUERY_CHUNKS),
            vec![1, 2, 3],
            "short documents keep every chunk"
        );
    }

    // Keeps the helper honest: CaptureInput is what capture.rs builds, and this
    // test only exists to make that visible if the shapes ever drift.
    #[test]
    fn chunk_shape_is_the_one_store_accepts() {
        let chunk = Chunk {
            ordinal: 0,
            start: 0,
            length: 3,
            text: "abc".into(),
        };
        let input = CaptureInput {
            body: "abc".into(),
            title: None,
            url: None,
            source_type: None,
            external_id: None,
            processing: None,
            idempotency_key: None,
            quality: None,
        };
        assert_eq!(chunk.text, input.body);
    }
}
