//! Offline benchmark: how much does a million characters of memory cost?
//!
//! Runs the real code paths — `capture::capture`, `store::claim_chunks`,
//! `vec::upsert`, `search::run` — against a temporary SQLite file, with no
//! network and no API key. That is deliberate: the point is to measure mem2's
//! own plumbing (chunking, FTS5 trigram writes, int8 quantisation, `vec0`
//! inserts and KNN, RRF fusion, the single-connection lock) on a corpus big
//! enough to matter, repeatably, in a sandbox with no credentials.
//!
//! Embeddings here are a deterministic bag-of-words hash: each distinct word in
//! a chunk contributes a pseudo-random unit vector, and the chunk vector is the
//! average. A real `bge-m3` vector cannot be produced offline. What this does
//! reproduce is the geometry the storage layer cares about — same words give a
//! close vector, different words give a distant one, 1024 int8 components, the
//! same quantisation and the same `vec0` queries the worker performs. Search
//! *quality* against a real model is not measured here and cannot be.
//!
//! Everything is seeded, so two runs are comparable. The corpus is synthetic;
//! the numbers about storage and latency are not.
//!
//! ```text
//! nix develop 'path:.' -c cargo run --release --bin bench -- --docs 20000
//! ```

use anyhow::{Context as _, Result, bail};
use mem2::Shared;
use mem2::capture::{self, Request};
use mem2::config::Config;
use mem2::schema::Expect;
use mem2::search::{self, FilterQuery, SearchQuery, SearchRequest};
use mem2::sqlite::{self, SqliteStore};
use mem2::store::{self, PendingChunk};
use mem2::vec;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Splitmix64: three multipliers, no dependency, and `cargo test` does not need
/// a random crate. Deterministic across runs and platforms.
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in `0..n`. The modulo bias for `n < 2^32` is around 2^-32, which
    /// does not matter here.
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }
}

/// A token that cannot collide with the generated prose: it always contains
/// digits, and the corpus never does. Fixed width, so no marker is a substring of
/// another (which, with a trigram index, would make it match too).
fn marker(n: usize) -> String {
    format!("q9{n:06}7z")
}

/// One searchable subject: the label (also the document title), a phrase that
/// appears verbatim in the body so an exact-phrase query has something to hit,
/// and the vocabulary only this topic uses.
struct Topic {
    label: &'static str,
    title: &'static str,
    words: &'static [&'static str],
}

const TOPICS: [Topic; 24] = [
    Topic {
        label: "brushless motor commutation",
        title: "Brushless motor commutation",
        words: &[
            "commutation",
            "stator windings",
            "hall sensor",
            "esc timing",
            "back emf",
            "kv rating",
        ],
    },
    Topic {
        label: "sourdough starter hydration",
        title: "Sourdough starter hydration",
        words: &[
            "levain",
            "autolyse",
            "starter hydration",
            "bulk fermentation",
            "proofing basket",
            "cornicione",
        ],
    },
    Topic {
        label: "tcp congestion control",
        title: "TCP congestion control",
        words: &[
            "congestion window",
            "slow start",
            "rapid recovery",
            "rtt smoothing",
            "packet loss recovery",
            "cubic algorithm",
        ],
    },
    Topic {
        label: "tint2 panel configuration",
        title: "tint2 panel configuration",
        words: &[
            "panel launcher",
            "tasklist icons",
            "tint2 configuration",
            "battery percentage",
            "statusbar tray",
        ],
    },
    Topic {
        label: "deterministic rebuilding",
        title: "Deterministic rebuilding",
        words: &[
            "content defined hash",
            "reproducible build",
            "source date epoch",
            "toolchain pinning",
            "hermetic sandbox",
        ],
    },
    Topic {
        label: "trigram full text search",
        title: "Trigram full text search",
        words: &[
            "trigram tokenizer",
            "substring matching",
            "bm25 ranking",
            "fts index",
            "snippet function",
            "phrase query",
        ],
    },
    Topic {
        label: "cold brew extraction ratio",
        title: "Cold brew extraction ratio",
        words: &[
            "coarse grind",
            "steeping time",
            "extraction ratio",
            "concentrate dilution",
            "sediment layer",
        ],
    },
    Topic {
        label: "sqlite write ahead logging",
        title: "SQLite write ahead logging",
        words: &[
            "wal file",
            "checkpoint starvation",
            "busy timeout",
            "page frame",
            "synchronous pragma",
            "reader lock",
        ],
    },
    Topic {
        label: "vector quantisation error",
        title: "Vector quantisation error",
        words: &[
            "int8 quantization",
            "cosine distance",
            "unit normalisation",
            "quantization noise",
            "recall degradation",
            "dimensionality",
        ],
    },
    Topic {
        label: "bicycle wheel truing",
        title: "Bicycle wheel truing",
        words: &[
            "spoke tension",
            "lateral runout",
            "dish gauge",
            "braking surface",
            "spoke nipple",
            "radial balance",
        ],
    },
    Topic {
        label: "systemd service hardening",
        title: "systemd service hardening",
        words: &[
            "protect system",
            "capability bounding set",
            "private tmp",
            "no new privileges",
            "sandboxing",
            "unit dependencies",
        ],
    },
    Topic {
        label: "monstera propagation",
        title: "Monstera propagation",
        words: &[
            "aerial root",
            "node cutting",
            "sphagnum moss",
            "root rot",
            "propagation water",
            "cataphyll",
        ],
    },
    Topic {
        label: "recsys embedding recall",
        title: "Recommendation embedding recall",
        words: &[
            "candidate generation",
            "embedding recall",
            "ann search",
            "feature cache",
            "click prediction",
            "ranking model",
        ],
    },
    Topic {
        label: "battery charging curves",
        title: "Battery charging curves",
        words: &[
            "constant current",
            "constant voltage",
            "cutoff current",
            "cell balancing",
            "charge termination",
            "cycle life",
        ],
    },
    Topic {
        label: "dns resolver caching",
        title: "DNS resolver caching",
        words: &[
            "ttl expiry",
            "resolver cache",
            "edns client subnet",
            "negative caching",
            "zone transfer",
            "record rrtype",
        ],
    },
    Topic {
        label: "film exposure latitude",
        title: "Film exposure latitude",
        words: &[
            "zone system",
            "film latitude",
            "push processing",
            "incident light",
            "density range",
            "mid tone",
        ],
    },
    Topic {
        label: "keyboard firmware matrix scan",
        title: "Keyboard firmware matrix scan",
        words: &[
            "key matrix",
            "debounce interval",
            "diode matrix",
            "matrix scan",
            "mousekeys layer",
            "firmware flashing",
        ],
    },
    Topic {
        label: "compost pile temperature",
        title: "Compost pile temperature",
        words: &[
            "thermophilic stage",
            "carbon nitrogen",
            "pile aeration",
            "mesophilic phase",
            "moisture content",
            "compost turning",
        ],
    },
    Topic {
        label: "http caching semantics",
        title: "HTTP caching semantics",
        words: &[
            "cache control",
            "etag validation",
            "stale while revalidate",
            "vary header",
            "origin server",
            "freshness lifetime",
        ],
    },
    Topic {
        label: "espresso dialing in",
        title: "Espresso dialing in",
        words: &[
            "dose ratio",
            "grind calibration",
            "pre infusion",
            "channeling",
            "shot yield",
            "puck preparation",
        ],
    },
    Topic {
        label: "cgit index performance",
        title: "cgit index performance",
        words: &[
            "commit cache",
            "tree objects",
            "ref advertisement",
            "repo listing",
            "blob history walk",
            "pack file reuse",
        ],
    },
    Topic {
        label: "water column stratification",
        title: "Water column stratification",
        words: &[
            "thermocline layer",
            "mixing depth",
            "salinity gradient",
            "oxycline depth",
            "thermal stability",
            "holomictic lake",
        ],
    },
    Topic {
        label: "nix garbage collection",
        title: "Nix garbage collection",
        words: &[
            "gc roots",
            "store path",
            "deriver file",
            "auto delete",
            "content address",
            "profile generation",
        ],
    },
    Topic {
        label: "running cadence drills",
        title: "Running cadence drills",
        words: &[
            "stride cadence",
            "ground contact",
            "vertical oscillation",
            "metronome tempo",
            "heel strike",
            "ground reaction",
        ],
    },
];

/// Fillers that every topic shares. They make the corpus readable and, more
/// importantly, they make the vocabulary overlap realistic: bm25 has to work
/// against words that appear in every document.
const FILLER: [&str; 55] = [
    "the",
    "note",
    "about",
    "because",
    "which",
    "when",
    "instead",
    "practice",
    "result",
    "reason",
    "detail",
    "however",
    "before",
    "after",
    "simple",
    "common",
    "useful",
    "careful",
    "always",
    "sometimes",
    "worth",
    "problem",
    "approach",
    "example",
    "another",
    "without",
    "within",
    "measure",
    "compare",
    "adjust",
    "repeat",
    "remember",
    "understand",
    "explain",
    "describe",
    "important",
    "different",
    "possible",
    "specific",
    "general",
    "testing",
    "initial",
    "final",
    "expected",
    "unexpected",
    "observed",
    "improves",
    "reduces",
    "avoids",
    "keeps",
    "starts",
    "stops",
    "fails",
    "works",
    "takes",
];

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

const DEFAULT_DOCS: usize = 20_000;
const DEFAULT_DIM: usize = mem2::config::DEFAULT_DIM;
const DEFAULT_SEED: u64 = 0x005e_ed20_26c0_ffee;
const DEFAULT_MIN_CHARS: usize = 1_200;
const DEFAULT_MAX_CHARS: usize = 6_000;
const DEFAULT_QUERIES: usize = 40;

struct Options {
    docs: usize,
    dim: usize,
    seed: u64,
    min_chars: usize,
    max_chars: usize,
    chunk_target: usize,
    chunk_overlap: usize,
    queries: usize,
    estimate: bool,
    keep: bool,
    quiet: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            docs: DEFAULT_DOCS,
            dim: DEFAULT_DIM,
            seed: DEFAULT_SEED,
            min_chars: DEFAULT_MIN_CHARS,
            max_chars: DEFAULT_MAX_CHARS,
            chunk_target: mem2::chunk::TARGET_CHARS,
            chunk_overlap: mem2::chunk::OVERLAP_CHARS,
            queries: DEFAULT_QUERIES,
            estimate: false,
            keep: false,
            quiet: false,
        }
    }
}

impl Options {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self> {
        let mut o = Options::default();
        let args: Vec<String> = args.collect();

        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_str();
            let at = |idx: usize| args.get(idx + 1).cloned().unwrap_or_default();
            let take = |name: &str, idx: usize| -> Result<usize> {
                let raw = at(idx);
                raw.parse::<usize>()
                    .with_context(|| format!("{name} needs a number, got {raw:?}"))
            };
            // Seeds are printed in hex, so they are accepted in hex too.
            let take_seed = |name: &str, idx: usize| -> Result<u64> {
                let raw = at(idx);
                let digits = raw.trim();
                let parsed = match digits.to_ascii_lowercase().strip_prefix("0x") {
                    Some(hex) => u64::from_str_radix(hex, 16),
                    None => digits.parse::<u64>(),
                };
                parsed.with_context(|| format!("{name} needs a number, got {raw:?}"))
            };
            // Every option that takes a value consumes the next argument, so the
            // loop never mistakes `500` for an unknown flag.
            let consumed_value = match arg {
                "--docs" => {
                    o.docs = take("--docs", i)?;
                    true
                }
                "--dim" => {
                    o.dim = take("--dim", i)?;
                    true
                }
                "--seed" => {
                    o.seed = take_seed("--seed", i)?;
                    true
                }
                "--min-chars" => {
                    o.min_chars = take("--min-chars", i)?;
                    true
                }
                "--max-chars" => {
                    o.max_chars = take("--max-chars", i)?;
                    true
                }
                "--chunk-target" => {
                    o.chunk_target = take("--chunk-target", i)?;
                    true
                }
                "--chunk-overlap" => {
                    o.chunk_overlap = take("--chunk-overlap", i)?;
                    true
                }
                "--queries" => {
                    o.queries = take("--queries", i)?;
                    true
                }
                "--estimate" => {
                    o.estimate = true;
                    false
                }
                "--keep" => {
                    o.keep = true;
                    false
                }
                "--quiet" => {
                    o.quiet = true;
                    false
                }
                "--help" | "-h" => {
                    print_help();
                    std::process::exit(0);
                }
                other => bail!("unknown argument {other:?} (try --help)"),
            };
            i += if consumed_value { 2 } else { 1 };
        }

        if o.docs == 0 {
            bail!("--docs must be at least 1");
        }
        if !(1..=2048).contains(&o.dim) {
            bail!("--dim must be between 1 and 2048");
        }
        if o.min_chars < 64 || o.max_chars < o.min_chars {
            bail!("--min-chars must be at least 64 and --max-chars must not be smaller");
        }
        if o.chunk_target < 256 || o.chunk_overlap >= o.chunk_target / 2 {
            bail!("chunk geometry is invalid (see MEM2_CHUNK_TARGET / MEM2_CHUNK_OVERLAP)");
        }
        Ok(o)
    }

    fn config(&self) -> Config {
        Config::from_lookup(|k| match k {
            "MEM2_TOKEN" => Some("benchmark-token-not-a-secret".to_string()),
            "EMBED_MODEL" => Some(mem2::config::DEFAULT_MODEL.to_string()),
            "EMBED_DIM" => Some(self.dim.to_string()),
            "MEM2_CHUNK_TARGET" => Some(self.chunk_target.to_string()),
            "MEM2_CHUNK_OVERLAP" => Some(self.chunk_overlap.to_string()),
            _ => None,
        })
        .expect("the benchmark configuration is valid by construction")
    }
}

fn print_help() {
    println!(
        "mem2 bench — offline corpus benchmark (no network, no API key)\n\n\
         usage: bench [options]\n\n\
         --docs N          documents to capture (default {DEFAULT_DOCS})\n\
         --dim N           vector width (default {DEFAULT_DIM}, matches bge-m3)\n\
         --seed N          corpus seed (default 0x5eed2026c0ffee)\n\
         --min-chars N     shortest body (default {DEFAULT_MIN_CHARS})\n\
         --max-chars N     longest body (default {DEFAULT_MAX_CHARS})\n\
         --chunk-target N  chunk size (default 3500)\n\
         --chunk-overlap N chunk overlap (default 300)\n\
         --queries N       searches to time (default {DEFAULT_QUERIES})\n\
         --estimate        generate the corpus, report chunk counts, touch no database\n\
         --keep            leave the temporary database behind and print its path\n\
         --quiet           only print the final JSON line\n\n\
         Embeddings are a deterministic bag-of-words hash, not bge-m3: the storage\n\
         and ranking plumbing is measured, embedding quality is not."
    );
}

// ---------------------------------------------------------------------------
// Corpus generation
// ---------------------------------------------------------------------------

const SOURCE_TYPES: [&str; 4] = ["note", "web", "video", "document"];

struct Sample {
    topic: usize,
    title: String,
    url: String,
    source_type: &'static str,
    body: String,
    /// A token unique to this document, for the exact-match queries.
    marker: String,
}

fn generate(rng: &mut Lcg, opts: &Options) -> Vec<Sample> {
    let mut out = Vec::with_capacity(opts.docs);

    for n in 0..opts.docs {
        let topic = rng.below(TOPICS.len());
        let want = opts.min_chars + rng.below(opts.max_chars - opts.min_chars + 1);

        // Every real capture carries something unique — a URL, a timestamp, a
        // sentence nobody else has. Without it an exact-match query would have
        // hundreds of equally correct answers and prove nothing.
        let unique = marker(n);
        let mut body = format!("Capture log {unique} records the following observation.");

        while body.chars().count() < want {
            // One paragraph in five drifts to a different subject, so the corpus
            // has realistic cross-topic noise instead of 24 perfectly clean piles.
            let words = if rng.chance(20) {
                TOPICS[rng.below(TOPICS.len())].words
            } else {
                TOPICS[topic].words
            };

            body.push_str("\n\n");
            body.push_str(&paragraph(rng, words));
        }

        out.push(Sample {
            topic,
            title: format!("{} #{}", TOPICS[topic].title, n),
            url: format!("https://bench.example/{topic}/{n}"),
            source_type: SOURCE_TYPES[n % SOURCE_TYPES.len()],
            marker: unique,
            body,
        });
    }

    out
}

fn paragraph(rng: &mut Lcg, words: &[&'static str]) -> String {
    let sentences = 3 + rng.below(5);
    let mut text = String::new();

    for i in 0..sentences {
        if i > 0 {
            text.push(' ');
        }
        text.push_str(&sentence(rng, words));
    }

    text
}

/// Four to nine words, at least one from the topic vocabulary every other slot.
fn sentence(rng: &mut Lcg, words: &[&'static str]) -> String {
    let count = 4 + rng.below(6);
    let mut parts: Vec<String> = Vec::with_capacity(count);

    for i in 0..count {
        let raw = if i % 2 == 0 {
            words[rng.below(words.len())]
        } else {
            FILLER[rng.below(FILLER.len())]
        };
        let word = raw.to_string();
        parts.push(if i == 0 {
            word.to_ascii_uppercase()
        } else {
            word
        });
    }

    parts.join(" ") + "."
}

// ---------------------------------------------------------------------------
// Offline stand-in for the embedding model
// ---------------------------------------------------------------------------

/// Components each word contributes. A word touches a handful of dimensions out
/// of 1024, so unrelated documents are close to orthogonal, which is the property
/// the vector index is built around.
const WORD_HOPS: usize = 4;

/// Dimensions each topic biases, giving same-topic documents a shared direction
/// even when they share no words. Without this there is no "meaning" to measure.
const BIAS_HOPS: usize = 96;

fn word_seed(word: &str) -> u64 {
    // FNV-1a: stable across runs and platforms, which is what makes the corpus and
    // its vectors reproducible.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in word.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x1000_0000_01b3);
    }
    h
}

fn mix(mut h: u64) -> u64 {
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

fn add_word(vector: &mut [f32], word: &str, dim: usize) {
    let mut h = word_seed(word);
    for _ in 0..WORD_HOPS {
        h = mix(h);
        let slot = (h >> 8) as usize % dim;
        let sign = if h & 1 == 1 { 1.0 } else { -1.0 };
        vector[slot] += sign;
    }
}

/// The shared direction of one topic.
fn topic_bias(topic: usize, dim: usize) -> Vec<f32> {
    let mut rng = Lcg::new(0x0b1a_0000_0000_0000 ^ (topic as u64));
    let mut v = vec![0.0f32; dim];
    for _ in 0..BIAS_HOPS {
        let slot = rng.below(dim);
        let sign = if rng.next_u64() & 1 == 1 { 1.0 } else { -1.0 };
        v[slot] += sign;
    }
    v
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

/// Vector for one chunk of stored text.
fn chunk_vector(text: &str, dim: usize, bias: &[f32]) -> Vec<f32> {
    let mut v = bias.to_vec();
    for word in tokenize(text) {
        add_word(&mut v, &word, dim);
    }
    v
}

/// Vector for a query: same construction, so a query about a topic lands near the
/// documents about that topic.
fn query_vector(query: &str, dim: usize, bias: Option<&[f32]>) -> Vec<f32> {
    let mut v = vec![0.0f32; dim];
    if let Some(bias) = bias {
        v = bias.to_vec();
    }
    for word in tokenize(query) {
        add_word(&mut v, &word, dim);
    }
    v
}

// ---------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------

/// What a correct answer looks like for one query.
enum GroundTruth {
    /// Any result whose URL is under `/{topic}/` counts.
    Topic(usize),
    /// Only this document's unique marker should match, so the answer must be it.
    Marker(usize),
    /// Nothing in the corpus matches; measures the empty-result path.
    Nothing,
}

struct Query {
    text: String,
    mode: &'static str,
    source_type: Option<&'static str>,
    /// Topic whose synthetic bias should be applied to the query vector. `None`
    /// means "a person typing words, with no shared context".
    topic: Option<usize>,
    truth: GroundTruth,
}

fn build_queries(opts: &Options, corpus: &[Sample]) -> Vec<Query> {
    let mut out: Vec<Query> = Vec::new();

    // Topical: "what I half remember", which is the whole product.
    for (t, topic) in TOPICS.iter().enumerate() {
        out.push(Query {
            text: topic.label.to_string(),
            mode: "hybrid",
            source_type: None,
            topic: Some(t),
            truth: GroundTruth::Topic(t),
        });
    }

    // The same questions with the text leg off, which isolates the vector index.
    for (t, topic) in TOPICS.iter().enumerate() {
        out.push(Query {
            text: topic.words[0].to_string(),
            mode: "semantic",
            source_type: None,
            topic: Some(t),
            truth: GroundTruth::Topic(t),
        });
    }

    // Exact recall: `--queries` markers, each present in exactly one document, so
    // the answer is either that document or nothing.
    let mut rng = Lcg::new(opts.seed ^ 0x9e37_79b9_7f4a_7c15);
    for _ in 0..opts.queries {
        let i = rng.below(corpus.len());
        out.push(Query {
            text: corpus[i].marker.clone(),
            mode: "text",
            source_type: None,
            topic: None,
            truth: GroundTruth::Marker(i),
        });
    }

    // Filters, and a query that must find nothing.
    out.push(Query {
        text: "congestion window".into(),
        mode: "hybrid",
        source_type: Some("note"),
        topic: Some(2),
        truth: GroundTruth::Topic(2),
    });
    out.push(Query {
        text: "starter hydration".into(),
        mode: "hybrid",
        source_type: Some("video"),
        topic: Some(1),
        truth: GroundTruth::Topic(1),
    });
    out.push(Query {
        text: "qqzplvb wmotxjk".into(),
        mode: "hybrid",
        source_type: None,
        topic: None,
        truth: GroundTruth::Nothing,
    });

    out
}

// ---------------------------------------------------------------------------
// Measurement
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Timing {
    n: usize,
    total_ms: f64,
    mean_ms: f64,
    min_ms: f64,
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    max_ms: f64,
}

fn timing(samples: &[f64]) -> Timing {
    if samples.is_empty() {
        return Timing {
            n: 0,
            total_ms: 0.0,
            mean_ms: 0.0,
            min_ms: 0.0,
            p50_ms: 0.0,
            p95_ms: 0.0,
            p99_ms: 0.0,
            max_ms: 0.0,
        };
    }
    let mut v = samples.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let at = |q: f64| v[((q * (v.len() - 1) as f64).round() as usize).min(v.len() - 1)];
    let total: f64 = v.iter().sum();
    Timing {
        n: v.len(),
        total_ms: total,
        mean_ms: total / v.len() as f64,
        min_ms: v[0],
        p50_ms: at(0.50),
        p95_ms: at(0.95),
        p99_ms: at(0.99),
        max_ms: *v.last().unwrap(),
    }
}

/// Peak resident set size of this process, from its own `/proc` entry. VmHWM is
/// the high-water mark; VmRSS is the current value, which after a 20k-document
/// corpus is the number that matters for the 1 GB host.
fn memory() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let find = |key: &str| -> u64 {
        status
            .lines()
            .find_map(|line| {
                let rest = line.strip_prefix(key)?;
                rest.trim()
                    .trim_end_matches(" kB")
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
            .map(|kb| kb * 1024)
            .unwrap_or(0)
    };
    (find("VmHWM:"), find("VmRSS:"))
}

fn bytes(n: f64) -> String {
    if n >= 1024.0 * 1024.0 {
        format!("{:.1} MiB", n / (1024.0 * 1024.0))
    } else if n >= 1024.0 {
        format!("{:.1} KiB", n / 1024.0)
    } else {
        format!("{:.0} B", n)
    }
}

fn group(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

fn main() -> Result<()> {
    let opts = Options::parse(std::env::args().skip(1))?;
    let cfg = opts.config();
    let dim = opts.dim;

    // Corpus first, so --estimate can answer without touching SQLite at all.
    let gen_started = Instant::now();
    let corpus = generate(&mut Lcg::new(opts.seed), &opts);
    let gen_ms = gen_started.elapsed().as_secs_f64() * 1000.0;

    let chars_total: usize = corpus.iter().map(|s| s.body.chars().count()).sum();
    let words_total: usize = corpus
        .iter()
        .map(|s| mem2::chunk::word_count(&s.body))
        .sum();

    if opts.estimate {
        let chunks: usize = corpus
            .iter()
            .map(|s| mem2::chunk::chunk(&s.body, opts.chunk_target, opts.chunk_overlap).len())
            .sum();
        println!(
            "estimate: {} documents, {} chars, ~{} chunks, vectors {:.1} MiB",
            group(corpus.len() as i64),
            group(chars_total as i64),
            group(chunks as i64),
            chunks as f64 * dim as f64 / (1024.0 * 1024.0)
        );
        return Ok(());
    }

    let dir = std::env::temp_dir().join(format!("mem2-bench-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let path: PathBuf = dir.join("bench.db");
    let result = run_bench(&opts, &cfg, &path, corpus, gen_ms, chars_total, words_total);

    if !opts.keep {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            eprintln!("warning: could not remove {}: {e}", dir.display());
        }
    } else if !opts.quiet {
        println!("\ndatabase kept at {}", path.display());
    }
    result
}

fn run_bench(
    opts: &Options,
    cfg: &Config,
    path: &Path,
    corpus: Vec<Sample>,
    gen_ms: f64,
    chars_total: usize,
    words_total: usize,
) -> Result<()> {
    let dim = opts.dim;
    let report = |line: &str| {
        if !opts.quiet {
            println!("{line}");
        }
    };

    report(&format!(
        "mem2 bench · {} documents · {} dims · seed 0x{:x}",
        group(corpus.len() as i64),
        dim,
        opts.seed
    ));
    report(&format!(
        "corpus     {} chars · {} words · generated in {:.0} ms",
        group(chars_total as i64),
        group(words_total as i64),
        gen_ms
    ));

    let opened = Instant::now();
    let db = sqlite::shared(
        sqlite::open(
            path.to_str().unwrap(),
            &Expect::new(cfg.model.clone(), dim as i64),
        )
        .context("open the benchmark database")?,
    );
    let open_ms = opened.elapsed().as_secs_f64() * 1000.0;
    report(&format!(
        "open         migration + vec0 probe in {:.1} ms",
        open_ms
    ));

    // --- capture ---------------------------------------------------------
    let mut capture_ms: Vec<f64> = Vec::with_capacity(corpus.len());
    let chunk_counts: Vec<usize> = corpus
        .iter()
        .map(|s| mem2::chunk::chunk(&s.body, cfg.chunk_target, cfg.chunk_overlap).len())
        .collect();
    let planned_chunks: usize = chunk_counts.iter().sum();

    // `document_seq` is the only thing linking a chunk back to its document, and
    // the synthetic vector needs the document's topic. `capture` returns the seq it
    // allocated, so the mapping is built as the corpus goes in.
    let mut seq_to_topic: HashMap<i64, usize> = HashMap::with_capacity(corpus.len());

    for sample in &corpus {
        let request = Request {
            body: sample.body.clone(),
            title: Some(sample.title.clone()),
            url: Some(sample.url.clone()),
            source_type: Some(sample.source_type.to_string()),
            external_id: None,
            processing: None,
            idempotency_key: None,
            quality: None,
        };
        let started = Instant::now();
        let prepared = capture::prepare(cfg, &request)
            .with_context(|| format!("preparing {}", sample.title))?;
        let outcome = with_db(&db, |conn| {
            capture::capture(conn, cfg, store::DEFAULT_USER_ID, &prepared)
        })
        .with_context(|| format!("capturing {}", sample.title))?;
        capture_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        seq_to_topic.insert(outcome.result.seq, sample.topic);
    }

    let capture_total: f64 = capture_ms.iter().sum();
    report(&format!(
        "capture      {} documents in {:.1} s (one transaction each)",
        group(corpus.len() as i64),
        capture_total / 1000.0
    ));
    counts_line(&db, opts, "after capture")?;
    let (hwm_capture, _) = memory();

    // --- embeddings ------------------------------------------------------
    // Quantisation and the vec0 write are timed together (that is what a chunk
    // costs the worker), and separately, because the API call is the part the
    // benchmark cannot stand in for and must not be charged for.
    let biases: Vec<Vec<f32>> = (0..TOPICS.len()).map(|t| topic_bias(t, dim)).collect();

    let mut embed_ms: Vec<f64> = Vec::new();
    let mut quant_ms: Vec<f64> = Vec::new();
    let mut stored_chunks: i64 = 0;

    loop {
        let claimed: Vec<PendingChunk> = with_db(&db, |conn| store::claim_chunks(conn, 64))?;
        if claimed.is_empty() {
            break;
        }
        with_db(&db, |conn| store::mark_running(conn, &claimed))?;

        for chunk in &claimed {
            let bias = biases
                .get(seq_to_topic.get(&chunk.document_seq).copied().unwrap_or(0))
                .map(Vec::as_slice)
                .unwrap_or(&biases[0]);

            let started = Instant::now();
            let raw = chunk_vector(&chunk.text, dim, bias);
            quant_ms.push(started.elapsed().as_secs_f64() * 1000.0);

            let started = Instant::now();
            let vector = vec::quantize(&raw);
            with_db(&db, |conn| store::finish_chunk(conn, chunk, &vector))
                .with_context(|| format!("finishing chunk {}", chunk.id))?;
            embed_ms.push(started.elapsed().as_secs_f64() * 1000.0);
            stored_chunks += 1;
        }
    }

    let embed_total: f64 = embed_ms.iter().sum();
    report(&format!(
        "embed        {}/{} chunks quantised + written to vec0 in {:.1} s",
        group(stored_chunks),
        group(planned_chunks as i64),
        embed_total / 1000.0
    ));
    let after_embed = counts_line(&db, opts, "after embed")?;
    let (hwm_embed, _) = memory();

    // --- search ----------------------------------------------------------
    let queries = build_queries(opts, &corpus);
    let mut search_ms: Vec<f64> = Vec::with_capacity(queries.len());
    let mut vector_ms: Vec<f64> = Vec::with_capacity(queries.len());
    let mut hits_total: usize = 0;
    let mut marker_found: usize = 0;
    let mut marker_checked: usize = 0;
    let mut topic_relevant: usize = 0;
    let mut topic_slots: usize = 0;

    for query in &queries {
        let started = Instant::now();
        let raw = query_vector(&query.text, dim, query.topic.map(|t| biases[t].as_slice()));
        let qvec = vec::quantize(&raw);
        vector_ms.push(started.elapsed().as_secs_f64() * 1000.0);

        let request = SearchRequest::parse(
            SearchQuery {
                q: query.text.clone(),
                mode: Some(query.mode.to_string()),
                limit: Some(10),
                offset: Some(0),
                filters: FilterQuery {
                    source_type: query.source_type.map(|s| s.to_string()),
                    ..FilterQuery::default()
                },
            },
            cfg.max_query_chars,
        )
        .map_err(|e| anyhow::anyhow!("bad benchmark query {:?}: {e}", query.text))?;

        let started = Instant::now();
        let response = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(search::run(
                &SqliteStore::new(db.clone()),
                store::DEFAULT_USER_ID,
                &request,
                Some(&qvec),
            ))
            .with_context(|| format!("searching {:?}", query.text))?;
        search_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        hits_total += response.results.len();

        match query.truth {
            GroundTruth::Topic(topic) => {
                let needle = format!("/{topic}/");
                topic_slots += response.results.len().min(10);
                topic_relevant += response
                    .results
                    .iter()
                    .filter(|h| h.url.as_deref().is_some_and(|u| u.contains(&needle)))
                    .count();
            }
            GroundTruth::Marker(sample) => {
                marker_checked += 1;
                let want = corpus[sample].url.clone();
                if response
                    .results
                    .iter()
                    .any(|h| h.url.as_deref() == Some(want.as_str()))
                {
                    marker_found += 1;
                }
            }
            GroundTruth::Nothing => {}
        }
    }

    let search = timing(&search_ms);
    let vector = timing(&vector_ms);
    let capture = timing(&capture_ms);
    let embed = timing(&embed_ms);
    let quant = timing(&quant_ms);

    let db_bytes = with_db(&db, |conn| sqlite::approx_bytes(conn))?;
    let wal_bytes = wal_bytes(path);
    let (hwm_final, rss_final) = memory();
    with_db(&db, |conn| sqlite::checkpoint(conn))?;
    let db_bytes_after = with_db(&db, |conn| sqlite::approx_bytes(conn))?;

    let documents = corpus.len();
    let bytes_per_doc = db_bytes_after as f64 / documents as f64;
    let vectors_bytes = planned_chunks as f64 * dim as f64;

    if !opts.quiet {
        report_latency("capture", &capture);
        report_latency("chunk hash", &quant);
        report_latency("vec0 write", &embed);
        report_latency("search", &search);
        report_latency("query vector", &vector);

        println!(
            "\nstorage    db {} + wal {} · {:.1} KiB per document · vectors {:.1} MiB raw",
            bytes(db_bytes as f64),
            bytes(wal_bytes as f64),
            bytes_per_doc / 1024.0,
            vectors_bytes / (1024.0 * 1024.0)
        );
        println!(
            "memory     peak {} · current {} (this process, whole benchmark)",
            bytes(hwm_final.max(hwm_embed.max(hwm_capture)) as f64),
            bytes(rss_final as f64)
        );
        println!(
            "relevance  marker recall {marker_found}/{marker_checked} · topic recall@10 {:.0}%",
            if topic_slots == 0 {
                0.0
            } else {
                100.0 * topic_relevant as f64 / topic_slots as f64
            }
        );
        println!(
            "counts     {} documents · {} chunks · {} embedded · {} dead",
            group(after_embed.documents),
            group(after_embed.chunks),
            group(after_embed.embedded),
            group(after_embed.dead)
        );
    }

    // One machine-readable line, last, so `bench | jq` works.
    println!(
        "{}",
        serde_json::json!({
            "version": mem2::VERSION,
            "docs": documents,
            "chars": chars_total,
            "words": words_total,
            "dim": dim,
            "chunk_target": cfg.chunk_target,
            "chunk_overlap": cfg.chunk_overlap,
            "chunks": {
                "planned": planned_chunks,
                "stored": stored_chunks,
                "embedded": after_embed.embedded,
                "dead": after_embed.dead,
            },
            "open_ms": round(open_ms),
            "capture": timing_json(&capture),
            "quantize_ms_mean": round(quant.mean_ms),
            "vec0_write": timing_json(&embed),
            "search": timing_json(&search),
            "query_vector": timing_json(&vector),
            "searches": search.n,
            "hits_total": hits_total,
            "marker_recall": { "found": marker_found, "checked": marker_checked },
            "topic_recall_at_10": {
                "relevant": topic_relevant,
                "slots": topic_slots,
                "pct": if topic_slots == 0 { 0.0 } else { round(100.0 * topic_relevant as f64 / topic_slots as f64) },
            },
            "db_bytes": db_bytes_after,
            "wal_bytes": wal_bytes,
            "bytes_per_doc": round(bytes_per_doc),
            "vector_bytes_raw": vectors_bytes as i64,
            "peak_rss_bytes": hwm_final.max(hwm_embed.max(hwm_capture)),
            "rss_bytes": rss_final,
            "seed": opts.seed,
        })
    );
    Ok(())
}

/// Runs one synchronous database operation under the connection mutex. The
/// benchmark is single-threaded, so this is just the borrow bookkeeping that
/// `with_conn` does for the async code paths.
fn with_db<T>(db: &Shared, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
    let mut conn = db.lock().unwrap();
    f(&mut conn)
}

fn counts_line(db: &Shared, opts: &Options, label: &str) -> Result<store::Counts> {
    let c = with_db(db, |conn| store::counts(conn))?;
    if !opts.quiet {
        println!(
            "{label:<12} {} documents · {} chunks · {} pending · {} embedded",
            group(c.documents),
            group(c.chunks),
            group(c.pending),
            group(c.embedded)
        );
    }
    Ok(c)
}

fn report_latency(label: &str, t: &Timing) {
    println!(
        "{label:<12} n={} mean {:.2} ms · p50 {:.2} · p95 {:.2} · p99 {:.2} · max {:.2}",
        t.n, t.mean_ms, t.p50_ms, t.p95_ms, t.p99_ms, t.max_ms
    );
}

fn timing_json(t: &Timing) -> serde_json::Value {
    serde_json::json!({
        "n": t.n,
        "mean_ms": round(t.mean_ms),
        "min_ms": round(t.min_ms),
        "p50_ms": round(t.p50_ms),
        "p95_ms": round(t.p95_ms),
        "p99_ms": round(t.p99_ms),
        "max_ms": round(t.max_ms),
        "total_ms": round(t.total_ms),
    })
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// `-wal` is where a WAL-mode database hides its uncheckpointed writes; the file
/// size is what shows up in `du`, so it is reported next to the page count.
fn wal_bytes(path: &Path) -> i64 {
    let mut total = 0i64;
    for suffix in ["-wal", "-shm"] {
        let p = PathBuf::from(format!("{}{suffix}", path.display()));
        if let Ok(meta) = std::fs::metadata(&p) {
            total += meta.len() as i64;
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Tests: the measuring instrument is measured too
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_parse_flags_and_values() {
        let args = [
            "--docs",
            "1234",
            "--quiet",
            "--dim",
            "8",
            "--seed",
            "0x10",
            "--min-chars",
            "100",
            "--max-chars",
            "200",
            "--chunk-target",
            "600",
            "--chunk-overlap",
            "50",
            "--queries",
            "3",
            "--keep",
            "--estimate",
        ];
        let o = Options::parse(args.iter().map(|s| s.to_string())).unwrap();
        assert_eq!(o.docs, 1234);
        assert_eq!(o.dim, 8);
        assert_eq!(o.seed, 16);
        assert_eq!(o.min_chars, 100);
        assert_eq!(o.max_chars, 200);
        assert_eq!(o.chunk_target, 600);
        assert_eq!(o.chunk_overlap, 50);
        assert_eq!(o.queries, 3);
        assert!(o.keep);
        assert!(o.estimate);
        assert!(o.quiet);
    }

    #[test]
    fn options_reject_bad_arguments() {
        let parse = |args: &[&str]| Options::parse(args.iter().map(|s| s.to_string()));
        assert!(parse(&["--docs", "zero"]).is_err());
        assert!(parse(&["--docs"]).is_err());
        assert!(parse(&["--nope"]).is_err());
        assert!(parse(&["--docs", "0"]).is_err());
        assert!(parse(&["--dim", "4096"]).is_err());
        assert!(parse(&["--min-chars", "500", "--max-chars", "100"]).is_err());
        assert!(parse(&["--chunk-target", "300", "--chunk-overlap", "200"]).is_err());
    }

    #[test]
    fn corpus_is_deterministic_and_within_the_size_window() {
        let opts = Options {
            docs: 40,
            min_chars: 400,
            max_chars: 900,
            ..Options::default()
        };
        let a = generate(&mut Lcg::new(7), &opts);
        let b = generate(&mut Lcg::new(7), &opts);

        assert_eq!(a.len(), 40);
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.body, y.body);
            assert_eq!(x.title, y.title);
            assert_eq!(x.url, y.url);
        }
        for s in &a {
            let chars = s.body.chars().count();
            // The window is a floor: a paragraph is appended while the body is
            // short, so a body can overshoot...
            assert!(chars >= 400, "{chars} is under the floor");
            // ...but the body minus its final paragraph must have been under the
            // ceiling, which bounds the overshoot at exactly one paragraph.
            let without_last = match s.body.rfind("\n\n") {
                Some(at) => s.body[..at].chars().count(),
                None => 0,
            };
            assert!(
                without_last <= 900,
                "body overshot by more than one paragraph: {chars} chars, \
                 {without_last} before the last break"
            );
        }
    }

    #[test]
    fn markers_are_unique_and_short_enough_for_the_trigram_index() {
        let opts = Options {
            docs: 2000,
            min_chars: 64,
            max_chars: 80,
            ..Options::default()
        };
        let corpus = generate(&mut Lcg::new(11), &opts);
        let mut seen = std::collections::HashSet::new();
        for s in &corpus {
            assert!(
                seen.insert(s.marker.clone()),
                "duplicate marker {}",
                s.marker
            );
            assert!(s.marker.len() >= 3);
            assert!(s.body.contains(&s.marker));
        }
    }

    fn cosine(a: &[f32], b: &[f32]) -> f32 {
        let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        let na: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
        let nb: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
        if na == 0.0 || nb == 0.0 {
            0.0
        } else {
            dot / (na * nb)
        }
    }

    #[test]
    fn word_vectors_rank_same_topic_above_different_topic() {
        let dim = 64;
        let biases: Vec<Vec<f32>> = (0..4).map(|t| topic_bias(t, dim)).collect();

        let a = chunk_vector("commutation stator windings hall sensor", dim, &biases[0]);
        let b = chunk_vector("commutation stator windings esc timing", dim, &biases[0]);
        let c = chunk_vector(
            "levain autolyse proofing basket cornicione",
            dim,
            &biases[1],
        );
        let q = query_vector("commutation", dim, Some(&biases[0]));

        let close = cosine(&q, &b);
        let far = cosine(&q, &c);
        assert!(
            close > far,
            "same topic {close} should beat a different one {far}"
        );
        assert!(cosine(&q, &a) > far);
    }

    #[test]
    fn timings_are_ordered_and_percentiles_land_on_samples() {
        let t = timing(&[5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!(t.n, 5);
        assert_eq!(t.min_ms, 1.0);
        assert_eq!(t.max_ms, 5.0);
        assert_eq!(t.p50_ms, 3.0);
        assert_eq!(t.mean_ms, 3.0);
        assert_eq!(t.total_ms, 15.0);
        assert!(t.p95_ms <= t.max_ms && t.p50_ms <= t.p95_ms);

        let empty = timing(&[]);
        assert_eq!(empty.n, 0);
        assert_eq!(empty.max_ms, 0.0);
    }

    #[test]
    fn grouping_inserts_separators() {
        assert_eq!(group(0), "0");
        assert_eq!(group(999), "999");
        assert_eq!(group(1000), "1,000");
        assert_eq!(group(12_345_678), "12,345,678");
    }
}
