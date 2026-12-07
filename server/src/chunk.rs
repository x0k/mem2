//! Text normalisation and chunking for embedding.
//!
//! Chunk boundaries are recorded as character offsets into the stored body, so a
//! hit can always be quoted back against the source. Paragraph boundaries are
//! preferred; a paragraph longer than the target is cut at a sentence end, and
//! only then at a word end. Consecutive chunks overlap so a fact that straddles a
//! boundary is findable from either side.

/// Target chunk length in characters.
///
/// ~3500 characters is deliberately below bge-m3's ~8192-token window rather than
/// at it: token density varies a lot with language and with code blocks, and an
/// oversized chunk fails the whole embedding batch.
pub const TARGET_CHARS: usize = 3500;

/// Characters the next chunk re-reads from the end of the previous one.
pub const OVERLAP_CHARS: usize = 300;

/// Hard cap on chunks per document. Without it, one pathological paste (a
/// machine-generated log, a single 5 MB line) turns one capture into thousands of
/// embedding requests.
pub const MAX_CHUNKS: usize = 512;

/// Shortest chunk worth storing. Below this a cut would produce index rows that
/// are mostly overlap.
const MIN_CHUNK_CHARS: usize = 64;

/// A cut is only worth taking this far into the window: a sentence end 5
/// characters in would spend a whole window on 5 characters of text. Expressed as
/// a fraction of the target so it scales with `MEM2_CHUNK_TARGET`.
const MIN_WINDOW_PART: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// 0-based ordinal within the document.
    pub ordinal: usize,
    /// Char offset (not byte offset) into the normalized body.
    pub start: usize,
    /// Char length of `text`.
    pub length: usize,
    pub text: String,
}

impl Chunk {
    pub fn end(&self) -> usize {
        self.start + self.length
    }
}

/// Collapses whitespace while keeping paragraph structure.
///
/// A page capture drags in indentation, soft wraps and runs of blank spaces, all
/// of which waste chunk budget and pollute the trigram index. Inner whitespace
/// runs become one space; blank lines become exactly one paragraph break (`\n\n`);
/// leading and trailing blank lines disappear.
pub fn normalize_body(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut break_pending = false;

    for line in raw.lines() {
        let compact = collapse_line(line);
        if compact.is_empty() {
            // Only a break inside content counts; leading blank lines are dropped.
            if !out.is_empty() {
                break_pending = true;
            }
            continue;
        }
        if !out.is_empty() {
            out.push_str(if break_pending { "\n\n" } else { " " });
        }
        break_pending = false;
        out.push_str(&compact);
    }
    out
}

fn collapse_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut pending_space = false;
    for c in line.chars() {
        if c.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(c);
    }
    out
}

/// Splits `body` into overlapping chunks. `body` should already be normalized.
pub fn chunk(body: &str, target: usize, overlap: usize) -> Vec<Chunk> {
    let target = target.clamp(MIN_CHUNK_CHARS * 2, 8192);
    // An overlap of half the window means chunks barely advance and the index
    // fills with near-duplicates.
    let overlap = overlap.min(target / 2);

    let chars: Vec<char> = body.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    if chars.len() <= target {
        return vec![chunk_of(&chars, 0, chars.len(), 0)];
    }

    let paragraphs = paragraph_boundaries(&chars);
    let min_window = target / MIN_WINDOW_PART;
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut start = 0usize;

    while start < chars.len() {
        let hard_end = (start + target).min(chars.len());
        let last = hard_end >= chars.len();
        let from = start + min_window;

        // End the chunk at the last paragraph boundary that still fits; failing
        // that, the last sentence end. Both only when the cut is far enough into
        // the window to be worth taking, and past where the previous chunk ended:
        // with overlap, a window can start inside a paragraph break's shadow and
        // the only boundary in range would reproduce the previous chunk exactly.
        // The final chunk of a document is never cut short — there is nothing
        // after it to overlap with.
        let prev_end = chunks.last().map_or(0, |c| c.end());
        let mut end = hard_end;
        if !last {
            let idx = paragraphs.partition_point(|b| *b <= hard_end);
            if idx > 0 && paragraphs[idx - 1] >= from && paragraphs[idx - 1] > prev_end {
                end = paragraphs[idx - 1];
            } else if let Some(s) = sentence_end(&chars, start, from, hard_end) {
                end = s;
            }
        }

        chunks.push(chunk_of(&chars, start, end, chunks.len()));
        if last {
            break;
        }

        if chunks.len() == MAX_CHUNKS {
            // Stop taking new windows, but do not silently discard the rest of the
            // document: extend the final chunk to the end so the whole body stays
            // at least full-text searchable. This is the only chunk allowed to be
            // longer than the target.
            let tail = chunks.len() - 1;
            chunks[tail].length = chars.len() - chunks[tail].start;
            chunks[tail].text = chars[chunks[tail].start..].iter().collect();
            break;
        }

        let next = end.saturating_sub(overlap);
        start = if next > start { next } else { end };
    }

    // Drop a final chunk that lies entirely inside the previous one: pure overlap
    // adds index weight and duplicate hits without adding content.
    while chunks.len() >= 2 {
        let (last_end, prev_end) = {
            let last = &chunks[chunks.len() - 1];
            let prev = &chunks[chunks.len() - 2];
            (last.end(), prev.end())
        };
        if last_end <= prev_end {
            chunks.pop();
        } else {
            break;
        }
    }

    for (i, c) in chunks.iter_mut().enumerate() {
        c.ordinal = i;
    }
    chunks
}

fn chunk_of(chars: &[char], start: usize, end: usize, ordinal: usize) -> Chunk {
    let text: String = chars[start..end].iter().collect();
    Chunk {
        ordinal,
        start,
        length: end - start,
        text,
    }
}

/// Offsets that begin a new paragraph, i.e. just past each run of newlines.
/// Cutting here never splits a sentence.
fn paragraph_boundaries(chars: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\n' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j] == '\n' || chars[j] == ' ') {
                j += 1;
            }
            if j < chars.len() {
                out.push(j);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// A cut point after the last sentence terminator in `from..limit`, or after the
/// last word in `start..limit`, or `None` if there is no word boundary at all.
///
/// A terminator is judged against the whole body, not against the window: `.` only
/// ends a sentence when the next character in the body is whitespace, so "1.5",
/// "git.config" and "e.g. x" never cut mid-token even when the window happens to
/// end right after the dot. `from` is the earliest cut worth taking (see
/// `MIN_WINDOW_PART`); the word fallback still looks back to `start`, because a
/// word boundary is always better than cutting inside a word.
fn sentence_end(chars: &[char], start: usize, from: usize, limit: usize) -> Option<usize> {
    let mut sentence = None;
    let mut word = None;
    let mut i = start;
    while i < limit {
        let c = chars[i];
        if c == ' ' {
            word = Some(i + 1);
        } else if c == '.' || c == '!' || c == '?' || c == '\n' {
            let ends_a_sentence = match chars.get(i + 1) {
                None => true,
                Some(&next) => next.is_whitespace(),
            };
            if ends_a_sentence && i + 1 >= from {
                sentence = Some(i + 1);
            }
        }
        i += 1;
    }
    sentence.or(word)
}

/// Word count for the document listing: runs of non-whitespace.
pub fn word_count(body: &str) -> usize {
    let mut count = 0usize;
    let mut in_word = false;
    for c in body.chars() {
        if c.is_whitespace() {
            in_word = false;
        } else if !in_word {
            in_word = true;
            count += 1;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_whitespace_and_keeps_paragraphs() {
        let raw = "\n\n  the   quick\n  brown fox  \n\n\nsecond  paragraph\t\tthere \n";
        assert_eq!(
            normalize_body(raw),
            "the quick brown fox\n\nsecond paragraph there"
        );
    }

    #[test]
    fn normalization_is_idempotent_and_hash_stable() {
        let once = normalize_body("a  b\n\nc   d");
        let twice = normalize_body(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn empty_and_whitespace_only_bodies_produce_nothing() {
        assert_eq!(normalize_body("   \n\t \n  "), "");
        assert!(chunk("", TARGET_CHARS, OVERLAP_CHARS).is_empty());
        assert_eq!(word_count("   \n "), 0);
    }

    #[test]
    fn short_bodies_are_one_chunk() {
        let body = "a short note about nothing in particular";
        let chunks = chunk(body, TARGET_CHARS, OVERLAP_CHARS);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, body);
        assert_eq!(chunks[0].start, 0);
        assert_eq!(chunks[0].length, body.chars().count());
    }

    /// Helper: `n` paragraphs of roughly `size` characters each.
    fn paragraphs(count: usize, size: usize) -> String {
        let mut out = String::new();
        for p in 0..count {
            if p > 0 {
                out.push_str("\n\n");
            }
            // Sentence-shaped so the fallback path is realistic.
            while out.chars().count() < p * (size + 2) + size {
                out.push_str("word series that keeps going until the paragraph is long enough. ");
            }
        }
        normalize_body(&out)
    }

    /// Every character of the body lands in at least one chunk.
    fn assert_covered(body: &str, chunks: &[Chunk]) {
        let total = body.chars().count();
        let mut covered = vec![false; total];
        for c in chunks {
            for slot in &mut covered[c.start..c.end()] {
                *slot = true;
            }
        }
        assert!(covered.iter().all(|x| *x), "gap in coverage");
    }

    #[test]
    fn chunks_stay_within_the_target_and_cover_everything() {
        let body = paragraphs(8, 900);
        let chunks = chunk(&body, 1000, 200);
        assert!(chunks.len() >= 2);
        for c in &chunks {
            assert!(c.length <= 1000, "chunk {} is {}", c.ordinal, c.length);
            assert!(!c.text.trim().is_empty());
        }
        assert_covered(&body, &chunks);
    }

    #[test]
    fn chunk_text_matches_the_body_at_its_offsets() {
        let body = paragraphs(4, 900);
        for c in &chunk(&body, 1000, 200) {
            let slice: String = body.chars().skip(c.start).take(c.length).collect();
            assert_eq!(
                slice, c.text,
                "offset/text mismatch at ordinal {}",
                c.ordinal
            );
        }
    }

    #[test]
    fn cuts_land_on_paragraph_boundaries_when_possible() {
        // Paragraphs a little shorter than the window: every cut should land exactly
        // on a paragraph break, and no chunk should swallow a break it could have
        // cut at. Overlap is 0 so a chunk start is the previous cut.
        let para = "one two three four five six seven eight nine ten. "
            .repeat(3)
            .trim_end()
            .to_string();
        let body = vec![para; 4].join("\n\n");
        let chunks = chunk(&body, 160, 0);
        assert_eq!(chunks.len(), 4, "{chunks:?}");
        assert_covered(&body, &chunks);

        let chars: Vec<char> = body.chars().collect();
        let starts = paragraph_boundaries(&chars);
        for c in &chunks[1..] {
            assert!(
                starts.contains(&c.start),
                "chunk {} starts mid-paragraph: {:?}",
                c.ordinal,
                &c.text[..15.min(c.text.len())]
            );
        }
    }

    #[test]
    fn overlap_repeats_the_tail_of_the_previous_chunk() {
        let body = paragraphs(3, 900);
        let chunks = chunk(&body, 500, 120);
        assert!(chunks.len() >= 3, "{chunks:?}");
        let prev = &chunks[0];
        let next = &chunks[1];
        assert!(next.start < prev.end(), "chunks must overlap");
        let shared = prev.end() - next.start;
        assert!(shared > 0 && shared <= 120, "shared {shared}");
    }

    #[test]
    fn a_single_giant_line_is_split_progressively_and_capped() {
        // No paragraphs, no sentences: 40000 characters of one word, which is just
        // past what `MAX_CHUNKS` windows of the default size cover.
        let body = "abcdefghij".repeat(4000);
        let chunks = chunk(&body, TARGET_CHARS, OVERLAP_CHARS);
        assert!(chunks.len() <= MAX_CHUNKS, "{} chunks", chunks.len());
        assert!(chunks.len() >= 2);
        assert_eq!(chunks[0].start, 0);
        assert_eq!(chunks.last().unwrap().end(), body.chars().count());
        for w in chunks.windows(2) {
            assert!(w[1].start > w[0].start, "chunks must advance");
        }
        assert_covered(&body, &chunks);
    }

    #[test]
    fn long_document_is_fully_covered_even_at_the_chunk_cap() {
        // 2 MB of text needs ~625 windows of 3200 net characters, so the cap binds
        // and the final chunk has to be stretched to the end of the body.
        let body = "word ".repeat(500_000);
        let chunks = chunk(&body, TARGET_CHARS, OVERLAP_CHARS);
        assert_eq!(chunks.len(), MAX_CHUNKS, "{} chunks", chunks.len());
        assert_eq!(chunks.last().unwrap().end(), body.chars().count());
        assert_covered(&body, &chunks);
    }

    #[test]
    fn sentences_are_preferred_over_hard_cuts() {
        // `chunk` clamps the window to at least `MIN_CHUNK_CHARS * 2`, so 128 here.
        // A sentence repeats every 20 characters, so a hard cut at the window edge
        // would land inside a word; every cut but the last must land right after a
        // terminator instead.
        let body = "sentence text here. ".repeat(30);
        let total = body.chars().count();
        let chunks = chunk(&body, MIN_CHUNK_CHARS * 2, 0);
        assert!(chunks.len() >= 2, "{chunks:?}");
        assert_covered(&body, &chunks);
        assert_eq!(chunks[0].end(), 119, "{:?}", chunks[0].text);
        for c in &chunks {
            if c.end() == total {
                continue;
            }
            assert!(
                c.text.ends_with('.'),
                "chunk {} ends {:?}",
                c.ordinal,
                c.text
            );
            assert_eq!(body.chars().nth(c.end()), Some(' '));
            assert!(
                c.end() < c.start + MIN_CHUNK_CHARS * 2,
                "chunk {} is a hard cut",
                c.ordinal
            );
        }
    }

    #[test]
    fn a_numeric_dot_at_the_window_edge_is_not_a_sentence_end() {
        let chars: Vec<char> = "alpha beta gamma delta 1.5 2.5 x".chars().collect();
        // The window ends immediately after the dot of "2.5", but the body carries
        // on with a digit, so that dot does not end a sentence and the cut falls
        // back to a word boundary.
        assert_eq!(sentence_end(&chars, 0, 20, 29), Some(27));
        assert_eq!(sentence_end(&chars, 0, 20, chars.len()), Some(31));
        // A real terminator is accepted once it is far enough into the window.
        let tail: Vec<char> = "short run. next sentence here".chars().collect();
        assert_eq!(sentence_end(&tail, 0, 10, tail.len()), Some(10));
        assert_eq!(sentence_end(&tail, 0, 11, tail.len()), Some(25));
    }

    #[test]
    fn a_cut_far_inside_the_window_beats_a_hard_cut() {
        // One paragraph, no breaks, so only the sentence path can cut. It must land
        // on the last terminator inside the window (179 characters in) rather than
        // on the window edge at 500.
        let body = format!("{}{}", "alpha beta gamma. ".repeat(10), "z".repeat(400));
        let chunks = chunk(&body, 500, 0);
        assert!(chunks.len() >= 2, "{chunks:?}");
        assert!(!chunks[0].text.ends_with('z'), "{:?}", chunks[0].text);
        assert_eq!(chunks[0].end(), 179, "{:?}", chunks[0].text);
        assert!(chunks[0].text.ends_with('.'));
        assert_eq!(body.chars().nth(chunks[0].end()), Some(' '));
    }

    #[test]
    fn ordinals_are_contiguous_from_zero() {
        let body = paragraphs(5, 900);
        for (i, c) in chunk(&body, 700, 100).iter().enumerate() {
            assert_eq!(c.ordinal, i);
        }
    }

    #[test]
    fn word_count_counts_words_not_characters() {
        assert_eq!(word_count("one  two\nthree\tfour"), 4);
        assert_eq!(word_count("hyphenated-word another_word"), 2);
    }

    #[test]
    fn overlap_can_never_exceed_half_the_window() {
        // Overlap larger than the target would make `start` go backwards.
        let body = paragraphs(3, 900);
        let chunks = chunk(&body, 600, 5000);
        assert!(chunks.len() >= 2);
        for w in chunks.windows(2) {
            assert!(w[1].start > w[0].start);
        }
        assert_covered(&body, &chunks);
    }

    #[test]
    fn no_chunk_is_pure_overlap() {
        let body = paragraphs(6, 900);
        let chunks = chunk(&body, 400, 200);
        for w in chunks.windows(2) {
            assert!(w[1].end() > w[0].end(), "a chunk added nothing new");
        }
    }
}
