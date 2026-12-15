//! Source runners: one poll of one configured source.
//!
//! Identity scheme (the server updates in place under a repeated
//! `external_id`, so re-imports never duplicate):
//!
//! - files: `file:<source>:<relative path>` (vault notes:
//!   `vault:<source>:<relative path>`) — edits update, moves re-import.
//! - mail: `mail:<Message-ID>` (hash/IMAP-UID fallback).
//! - feeds: `rss:<feed>:<GUID>` (link/hash fallback).
//! - bookmarks: the bookmark URL itself.
//!
//! The local state file gates re-extraction: unchanged size+mtime skips
//! the file outright, and a changed mtime with an unchanged content hash
//! (touch, editor rewrite) skips extraction too — OCR and Whisper only
//! ever run on genuinely new bytes.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context as _, Result};
use walkdir::WalkDir;

use crate::chats::{JsonExport, parse_json_export, parse_netscape_bookmarks, parse_whatsapp};
use crate::client::{CapturedDoc, Client, Stats, sha256_hex};
use crate::config::{Config, SourceConfig, SourceKind, TranscriptErrorPolicy};
use crate::extract::{self, ext_of};
use crate::feeds::{FeedItem, parse_feed};
use crate::mail::parse_message;
use crate::state::State;
use crate::text::{glob_match, html_to_text, markdown_title};
use crate::tools::Tools;

pub struct Ctx<'a> {
    pub client: &'a Client,
    pub tools: &'a Tools,
    pub http: &'a reqwest::Client,
    pub config: &'a Config,
    /// Collector state file destination for mid-run checkpoints:
    /// long loops persist periodically so a kill/upgrade loses at
    /// most one checkpoint window of recorded entries instead of
    /// the whole run (the service still saves at source completion).
    pub state_path: &'a Path,
    /// Cooperative cancel signal, honoured between items by source
    /// loops (the item in flight finishes; state recorded so far is
    /// kept, everything after it is retried on the next run).
    pub cancel: Option<&'a tokio::sync::watch::Receiver<bool>>,
}

impl Ctx<'_> {
    pub fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|rx| *rx.borrow())
    }
}

/// Persist collector state mid-run. A failed checkpoint is logged
/// and tolerated — the end-of-run save still applies.
fn checkpoint_state(state: &State, path: &Path, source: &str) {
    if let Err(e) = state.save(path) {
        tracing::warn!(source, error = %e, "checkpoint state save failed; continuing");
    }
}

pub async fn run_source(
    src: &SourceConfig,
    index: usize,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Stats {
    let name = src.name(index);
    let started = std::time::Instant::now();
    let result = match src.kind {
        SourceKind::Folder => run_folder(src, &name, ctx, state).await,
        SourceKind::Maildir => run_maildir(src, &name, ctx, state).await,
        SourceKind::Rss => run_feed(src, &name, ctx, state).await,
        SourceKind::Imap => run_imap(src, &name, ctx, state).await,
        SourceKind::YoutubeTakeout => run_youtube_takeout(src, &name, ctx, state).await,
        SourceKind::YoutubeApi => run_youtube_api(src, &name, ctx, state).await,
    };
    let mut stats = Stats::default();
    match result {
        Ok(s) => {
            stats = s;
            tracing::info!(
                source = %name,
                kind = src.kind.as_str(),
                created = stats.created,
                updated = stats.updated,
                duplicate = stats.duplicate,
                skipped = stats.skipped,
                failed = stats.failed,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "source poll done"
            );
        }
        Err(e) => {
            tracing::error!(source = %name, kind = src.kind.as_str(), error = %format!("{e:#}"), "source poll failed");
            stats.failed += 1;
        }
    }
    stats
}

/// Post one document. Returns true when it is safe to mark the source item
/// processed: captured successfully, or nothing to send. The caller must
/// only record state / advance cursors on true — otherwise the next poll
/// would skip an item the server never received. (This mirrors the
/// Paperless-ngx warning about mail actions firing before consumption
/// actually succeeds; we gate strictly on the POST result.)
async fn send(ctx: &Ctx<'_>, doc: CapturedDoc, stats: &mut Stats) -> bool {
    if doc.body.trim().is_empty() {
        stats.skipped += 1;
        return true;
    }
    match ctx.client.capture(&doc).await {
        Ok(one) => {
            stats.add(one);
            true
        }
        Err(e) => {
            tracing::warn!(external_id = %doc.external_id, error = %format!("{e:#}"), "capture failed (will retry next poll)");
            stats.failed += 1;
            false
        }
    }
}

fn mtime_ns(meta: &std::fs::Metadata) -> i128 {
    match meta.modified() {
        Ok(t) => match t.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        },
        Err(_) => 0,
    }
}

fn rel_slashes(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn folder_prefix(src: &SourceConfig) -> String {
    match src
        .id_prefix
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        Some(p) => p.to_string(),
        None => "file".to_string(),
    }
}

async fn run_folder(
    src: &SourceConfig,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Result<Stats> {
    let root = src.path.clone().context("folder source without path")?;
    let mut stats = Stats::default();
    let machine = crate::config::local_machine_name();
    let prefix = folder_prefix(src);
    tracing::debug!(
        source = %name,
        path = %root.display(),
        rules = src.rules.len(),
        "folder scope: files under path matching a defined rule"
    );
    if root.is_file() {
        let fake_src = root.clone();
        let rel = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let external_id = format!("{machine}:{prefix}:{name}:{rel}");
        pass_single_file(src, &fake_src, &external_id, name, ctx, state, &mut stats).await;
        return Ok(stats);
    }
    if src.rules.is_empty() {
        tracing::warn!(
            source = %name,
            path = %root.display(),
            "folder source defines no rules; importing nothing"
        );
        return Ok(stats);
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let walker = WalkDir::new(&root).max_depth(if src.recursive() { usize::MAX } else { 1 });
    for entry in walker {
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let rel_components: Vec<String> = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        if rel_components
            .iter()
            .any(|c| c.starts_with('.') && c.len() > 1)
        {
            continue;
        }
        let ext = ext_of(path);
        if !extract::is_supported(&ext) {
            continue;
        }
        files.push(path.to_path_buf());
    }
    files.sort();

    let total = files.len();
    for (index, path) in files.into_iter().enumerate() {
        if ctx.cancelled() {
            tracing::info!(source = %name, done = index, total, "cancelled; remaining files will retry next run");
            break;
        }
        if (index + 1) % 25 == 0 || index + 1 == total {
            tracing::info!(source = %name, done = index + 1, total, "folder progress");
            checkpoint_state(state, ctx.state_path, name);
        }
        let rel = rel_slashes(&root, &path);
        let external_id = format!("{machine}:{prefix}:{name}:{rel}");
        process_file(src, &path, &rel, &external_id, name, ctx, state, &mut stats).await;
    }
    Ok(stats)
}

#[allow(clippy::too_many_arguments)]
async fn pass_single_file(
    src: &SourceConfig,
    path: &Path,
    external_id: &str,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
    stats: &mut Stats,
) {
    let rel = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    process_file(src, path, &rel, external_id, name, ctx, state, stats).await;
}

/// State-gated import of one file: skip unchanged, extract, capture, record
/// — but only record (and only fire the post-capture hook) when every
/// capture succeeded. A failed capture leaves no state entry, so the next
/// poll retries the file; the server dedupes whatever already landed.
#[allow(clippy::too_many_arguments)]
async fn process_file(
    src: &SourceConfig,
    path: &Path,
    rel: &str,
    external_id: &str,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
    stats: &mut Stats,
) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let (size, mtime) = (meta.len(), mtime_ns(&meta));
    if state.source(name).file_unchanged(external_id, size, mtime) {
        stats.skipped += 1;
        return;
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "cannot read file");
            stats.failed += 1;
            return;
        }
    };
    let hash = combine_fingerprint(ctx, src, &sha256_hex(&bytes));
    {
        let src_state = state.source(name);
        if src_state.seen(external_id, &hash) {
            src_state.touch_file(external_id, size, mtime);
            stats.skipped += 1;
            return;
        }
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string());
    let ext = ext_of(path);
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let early_doc = CapturedDoc {
        title: None,
        url: None,
        source_type: "other",
        external_id: external_id.to_string(),
        body: String::new(),
    };
    let early_ctx = RuleContext {
        relpath: rel.to_string(),
        filename: filename.clone(),
        ext: ext.clone(),
        from: None,
        subject: None,
    };
    let skip_hit = src.rules.iter().any(|rule| {
        rule.skip && rule_is_pre_extract(rule) && rule_matches(rule, &early_doc, &early_ctx)
    });
    let scope_blocked = !src.rules.is_empty()
        && src.rules.iter().all(rule_is_pre_extract)
        && !src
            .rules
            .iter()
            .any(|r| rule_matches(r, &early_doc, &early_ctx));
    if skip_hit || scope_blocked {
        tracing::debug!(path = %path.display(), "skipped by rule");
        state
            .source(name)
            .record_file(external_id, size, mtime, hash);
        stats.skipped += 1;
        return;
    }
    let (record_ok, captured_any) = match import_file(
        src,
        path,
        &bytes,
        &ext,
        &stem,
        rel,
        external_id,
        ctx,
        stats,
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %format!("{e:#}"), "import failed (will retry next poll)");
            stats.failed += 1;
            return;
        }
    };
    if !record_ok {
        tracing::warn!(path = %path.display(), "capture failed; state not recorded (will retry next poll)");
        return;
    }
    state
        .source(name)
        .record_file(external_id, size, mtime, hash);
    if captured_any
        && let Some(template) = src
            .post_capture
            .as_deref()
            .or(ctx.tools.command("post_capture"))
    {
        let dir = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Err(e) = ctx
            .tools
            .run_template_map(
                template,
                &[
                    ("file", &path.to_string_lossy()),
                    ("dir", &dir),
                    ("stem", &stem),
                    ("external_id", external_id),
                ],
            )
            .await
        {
            tracing::warn!(path = %path.display(), error = %format!("{e:#}"), "post_capture hook failed (capture already stored)");
        }
    }
}

/// Import one file. Returns `(record_ok, captured_any)`: record_ok is
/// false when any capture failed (caller must not record state), and
/// captured_any says at least one document was accepted (for hooks).
#[allow(clippy::too_many_arguments)]
async fn import_file(
    src: &SourceConfig,
    path: &Path,
    bytes: &[u8],
    ext: &str,
    stem: &str,
    relpath: &str,
    external_id: &str,
    ctx: &Ctx<'_>,
    stats: &mut Stats,
) -> Result<(bool, bool)> {
    let mut rctx = RuleContext {
        relpath: relpath.to_string(),
        filename: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        ext: ext.to_string(),
        from: None,
        subject: None,
    };
    let mut record_ok = true;
    let mut captured = false;
    macro_rules! note {
        ($sent:expr) => {
            match $sent {
                Sent::Yes => captured = true,
                Sent::Failed => record_ok = false,
                Sent::SkippedByRule => {}
            }
        };
    }

    if ext == "json"
        && let Some(entries) = crate::youtube::parse_watch_history_json(bytes)
    {
        for entry in &entries {
            rctx.subject = Some(entry.title.clone());
            note!(
                send_ruled(
                    ctx,
                    src,
                    &rctx,
                    crate::youtube::entry_doc(entry, None),
                    stats
                )
                .await
            );
        }
        return Ok((record_ok, captured));
    }

    if ext == "json" {
        match parse_json_export(bytes, external_id, stem) {
            Ok(JsonExport::Telegram(doc)) => {
                if doc.body.trim().is_empty() {
                    return Ok((true, false));
                }
                note!(send_ruled(ctx, src, &rctx, doc, stats).await);
                return Ok((record_ok, captured));
            }
            Ok(JsonExport::Bookmarks(docs)) => {
                for doc in docs {
                    rctx.subject = doc.title.clone();
                    note!(send_ruled(ctx, src, &rctx, doc, stats).await);
                }
                return Ok((record_ok, captured));
            }
            Err(e) => {
                tracing::debug!(path = %path.display(), error = %e, "not a telegram/bookmark JSON export; importing as plain text");
            }
        }
    }

    if ext == "txt" {
        let text = String::from_utf8_lossy(bytes);
        if text
            .lines()
            .next()
            .is_some_and(crate::chats::first_line_is_whatsapp)
        {
            let doc = parse_whatsapp(&text, external_id, &format!("{stem} — WhatsApp"));
            note!(send_ruled(ctx, src, &rctx, doc, stats).await);
            return Ok((record_ok, captured));
        }
    }
    if ext == "html" || ext == "htm" {
        let text = String::from_utf8_lossy(bytes);
        if text.contains("NETSCAPE-Bookmark-file-1") {
            let docs = parse_netscape_bookmarks(&text);
            for doc in docs {
                rctx.subject = doc.title.clone();
                note!(send_ruled(ctx, src, &rctx, doc, stats).await);
            }
            return Ok((record_ok, captured));
        }
    }

    if ext == "md" || ext == "markdown" {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let (title, body) = markdown_title(&text, stem);
        if body.trim().is_empty() {
            return Ok((true, false));
        }
        rctx.subject = Some(title.clone());
        note!(
            send_ruled(
                ctx,
                src,
                &rctx,
                CapturedDoc {
                    title: Some(title),
                    url: None,
                    source_type: "document",
                    external_id: external_id.to_string(),
                    body,
                },
                stats
            )
            .await
        );
        return Ok((record_ok, captured));
    }

    if ext == "eml" {
        let mail = parse_message(bytes);
        rctx.from = mail.from.clone();
        rctx.subject = mail.title();
    }
    let pdf_passwords = src.pdf_passwords_for(relpath);
    let text = match src
        .pre_extract
        .as_deref()
        .or(ctx.tools.command("pre_extract"))
    {
        Some(template) => {
            let dir =
                crate::tools::temp_dir(format!("mem2-preextract-{}", &sha256_hex(bytes)[..12]))?;
            let copy = dir.join(&rctx.filename);
            std::fs::write(&copy, bytes).context("write pre-extract copy")?;
            let dir_s = dir.to_string_lossy().into_owned();
            let outcome = async {
                ctx.tools
                    .run_template_map(
                        template,
                        &[
                            ("file", &copy.to_string_lossy()),
                            ("dir", &dir_s),
                            ("stem", stem),
                        ],
                    )
                    .await
                    .context("run pre_extract hook")?;
                extract::extract_path(&copy, ctx.tools, &pdf_passwords).await
            }
            .await;
            let _ = std::fs::remove_dir_all(&dir);
            outcome?
        }
        None => extract::extract_path(path, ctx.tools, &pdf_passwords).await?,
    };
    if text.trim().is_empty() {
        return Ok((true, false));
    }
    note!(
        send_ruled(
            ctx,
            src,
            &rctx,
            CapturedDoc {
                title: Some(stem.to_string()),
                url: None,
                source_type: if ext == "eml" {
                    "other"
                } else if extract::is_video(ext) {
                    "video"
                } else {
                    "document"
                },
                external_id: external_id.to_string(),
                body: text,
            },
            stats
        )
        .await
    );
    Ok((record_ok, captured))
}

async fn send_doc(ctx: &Ctx<'_>, doc: CapturedDoc, stats: &mut Stats) -> bool {
    if doc.body.trim().is_empty() {
        stats.skipped += 1;
        return true;
    }
    send(ctx, doc, stats).await
}

/// What a rule match found for one document, beyond the document itself.
#[derive(Debug, Clone, Default)]
pub struct RuleContext {
    pub relpath: String,
    pub filename: String,
    pub ext: String,
    pub from: Option<String>,
    pub subject: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Yes,
    SkippedByRule,
    Failed,
}

/// Apply the source's rules to `doc`, then send it. `SkippedByRule` counts
/// as processed-ok for state purposes (the rules fingerprint is mixed into
/// state hashes, so editing a rule re-evaluates the item).
async fn send_ruled(
    ctx: &Ctx<'_>,
    src: &SourceConfig,
    rctx: &RuleContext,
    doc: CapturedDoc,
    stats: &mut Stats,
) -> Sent {
    match apply_rules(doc, src, rctx) {
        None => {
            stats.skipped += 1;
            Sent::SkippedByRule
        }
        Some(doc) => {
            if send_doc(ctx, doc, stats).await {
                Sent::Yes
            } else {
                Sent::Failed
            }
        }
    }
}

/// Combine a content hash with the source/tools fingerprint (rules, hooks,
/// OCR mode). Empty fingerprint = plain content hash, as before.
fn combine_fingerprint(ctx: &Ctx<'_>, src: &SourceConfig, base_hash: &str) -> String {
    let fp = src.state_fingerprint(&ctx.config.tools);
    if fp.is_empty() {
        base_hash.to_string()
    } else {
        sha256_hex(format!("{base_hash}|{fp}").as_bytes())
    }
}

/// Folder scope comes from the rules themselves: a folder document is in
/// scope only when at least one rule matches it. Matching `skip` rules
/// then exclude it; other matching rules transform it in order. Non-folder
/// sources (mail, feeds) have their scope defined by the mailbox/feed, so
/// rules there only transform/skip.
pub fn apply_rules(
    mut doc: CapturedDoc,
    src: &SourceConfig,
    rctx: &RuleContext,
) -> Option<CapturedDoc> {
    if src.kind == crate::config::SourceKind::Folder
        && !src.rules.iter().any(|r| rule_matches(r, &doc, rctx))
    {
        return None;
    }
    for rule in &src.rules {
        if !rule_matches(rule, &doc, rctx) {
            continue;
        }
        if rule.skip {
            return None;
        }
        if let Some(tpl) = &rule.title_template {
            let title = subst_template(tpl, &doc, rctx);
            if !title.trim().is_empty() {
                doc.title = Some(title);
            }
        }
        if let Some(prefix) = &rule.body_prefix {
            let prefix = subst_template(prefix, &doc, rctx);
            if !prefix.trim().is_empty() {
                doc.body = format!("{}\n\n{}", prefix.trim(), doc.body.trim());
            }
        }
        if let Some(suffix) = &rule.body_suffix {
            let suffix = subst_template(suffix, &doc, rctx);
            if !suffix.trim().is_empty() {
                doc.body = format!("{}\n\n{}", doc.body.trim(), suffix.trim());
            }
        }
        if let Some(st) = &rule.source_type {
            doc.source_type = match st.trim().to_ascii_lowercase().as_str() {
                "note" => "note",
                "web" => "web",
                "video" => "video",
                "document" => "document",
                _ => "other",
            };
        }
    }
    Some(doc)
}

fn subst_template(tpl: &str, doc: &CapturedDoc, rctx: &RuleContext) -> String {
    let stem = rctx
        .filename
        .rsplit_once('.')
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| rctx.filename.clone());
    tpl.replace("{title}", doc.title.as_deref().unwrap_or(""))
        .replace("{stem}", &stem)
        .replace("{filename}", &rctx.filename)
        .replace("{relpath}", &rctx.relpath)
        .replace("{ext}", &rctx.ext)
}

/// All specified matchers must match (AND). A rule with no matchers matches
/// everything in the source.
pub fn rule_matches(
    rule: &crate::config::RuleConfig,
    doc: &CapturedDoc,
    rctx: &RuleContext,
) -> bool {
    if let Some(glob) = &rule.path_glob
        && !glob_match(glob, &rctx.relpath)
    {
        return false;
    }
    if let Some(glob) = &rule.filename_glob
        && !glob_match(glob, &rctx.filename)
    {
        return false;
    }
    if !rule.ext.is_empty()
        && !rule.ext.iter().any(|e| {
            e.trim()
                .trim_start_matches('.')
                .eq_ignore_ascii_case(&rctx.ext)
        })
    {
        return false;
    }
    if let Some(needle) = &rule.from_contains {
        match &rctx.from {
            Some(from)
                if from
                    .to_ascii_lowercase()
                    .contains(&needle.to_ascii_lowercase()) => {}
            _ => return false,
        }
    }
    if let Some(needle) = &rule.subject_contains {
        match &rctx.subject {
            Some(subject)
                if subject
                    .to_ascii_lowercase()
                    .contains(&needle.to_ascii_lowercase()) => {}
            _ => return false,
        }
    }
    if let Some(needle) = &rule.content_contains
        && !doc.body.contains(needle.as_str())
    {
        return false;
    }
    if let Some(re) = &rule.content_regex {
        match regex::Regex::new(re) {
            Ok(re) if re.is_match(&doc.body) => {}
            _ => return false,
        }
    }
    true
}

/// Does this rule only look at pre-extraction facts (path/name/ext), so it
/// can be evaluated before any expensive extraction runs?
fn rule_is_pre_extract(rule: &crate::config::RuleConfig) -> bool {
    rule.from_contains.is_none()
        && rule.subject_contains.is_none()
        && rule.content_contains.is_none()
        && rule.content_regex.is_none()
}

async fn run_maildir(
    src: &SourceConfig,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Result<Stats> {
    let root = src.path.clone().context("maildir source without path")?;
    let mut stats = Stats::default();
    let mut messages: Vec<PathBuf> = Vec::new();
    let mut found_dirs = false;
    for entry in WalkDir::new(&root).max_depth(3) {
        let Ok(entry) = entry else { continue };
        let p = entry.path();
        if entry.file_type().is_dir()
            && matches!(
                p.file_name().and_then(|n| n.to_str()),
                Some("cur") | Some("new")
            )
        {
            found_dirs = true;
            for e in WalkDir::new(p).max_depth(1).into_iter().flatten() {
                if e.file_type().is_file() {
                    messages.push(e.path().to_path_buf());
                }
            }
        }
    }
    if !found_dirs {
        for entry in WalkDir::new(&root).into_iter().flatten() {
            if entry.file_type().is_file() && ext_of(entry.path()) == "eml" {
                messages.push(entry.path().to_path_buf());
            }
        }
    }
    messages.sort();
    messages.dedup();

    let total = messages.len();
    for (index, path) in messages.into_iter().enumerate() {
        if ctx.cancelled() {
            tracing::info!(source = %name, done = index, total, "cancelled; remaining messages will retry next run");
            break;
        }
        if (index + 1) % 25 == 0 || index + 1 == total {
            tracing::info!(source = %name, done = index + 1, total, "maildir progress");
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let mail = parse_message(&bytes);
        let raw_hash = sha256_hex(&bytes);
        let hash = combine_fingerprint(ctx, src, &raw_hash);
        let external_id = match &mail.message_id {
            Some(id) => format!("mail:{id}"),
            None => format!("mail:sha256:{raw_hash}"),
        };
        if state.source(name).seen(&external_id, &hash) {
            stats.skipped += 1;
            continue;
        }
        if mail.body.trim().is_empty() && mail.attachments.is_empty() {
            state
                .source(name)
                .record_file(&external_id, bytes.len() as u64, 0, hash);
            stats.skipped += 1;
            continue;
        }
        let body = match mail
            .body_text(ctx.tools, &|name| src.pdf_passwords_for(name))
            .await
        {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(external_id = %external_id, error = %e, "mail body failed");
                stats.failed += 1;
                continue;
            }
        };
        let rctx = RuleContext {
            // Slash-normalized like folder relpaths, so `path_glob`
            // rules behave the same on Windows.
            relpath: path.to_string_lossy().replace('\\', "/"),
            filename: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ext: "eml".to_string(),
            from: mail.from.clone(),
            subject: mail.title(),
        };
        if send_ruled(
            ctx,
            src,
            &rctx,
            CapturedDoc {
                title: mail.title(),
                url: None,
                source_type: "other",
                external_id: external_id.clone(),
                body,
            },
            &mut stats,
        )
        .await
            != Sent::Failed
        {
            state
                .source(name)
                .record_file(&external_id, bytes.len() as u64, 0, hash);
        }
    }
    Ok(stats)
}

async fn run_feed(
    src: &SourceConfig,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Result<Stats> {
    let mut stats = Stats::default();
    let feed_id = src.url.clone().unwrap_or_else(|| name.to_string());
    let xml = fetch_feed_document(src, name, ctx, state).await?;
    let Some(xml) = xml else {
        return Ok(stats);
    };
    let items = parse_feed(&xml).context("parse feed document")?;
    for item in items {
        if ctx.cancelled() {
            tracing::info!(source = %name, "cancelled; remaining items will retry next run");
            break;
        }
        let identity = if !item.guid.trim().is_empty() {
            item.guid.trim().to_string()
        } else if !item.link.trim().is_empty() {
            item.link.trim().to_string()
        } else {
            sha256_hex(format!("{}|{}", item.title, item.published).as_bytes())
        };
        let external_id = format!("rss:{feed_id}:{identity}");
        let item_hash = combine_fingerprint(
            ctx,
            src,
            &sha256_hex(
                format!(
                    "{}|{}|{}|{}|{}",
                    item.title, item.link, item.body_html, item.enclosure_url, item.transcript_url
                )
                .as_bytes(),
            ),
        );
        if state.source(name).seen(&external_id, &item_hash) {
            stats.skipped += 1;
            continue;
        }
        let subject = item.title.clone();
        let doc = build_feed_doc(src, item, &external_id, ctx).await;
        match doc {
            Ok(doc) => {
                let rctx = RuleContext {
                    relpath: String::new(),
                    filename: String::new(),
                    ext: String::new(),
                    from: None,
                    subject: Some(subject),
                };
                if send_ruled(ctx, src, &rctx, doc, &mut stats).await != Sent::Failed {
                    state.source(name).record_file(
                        &external_id,
                        item_hash.len() as u64,
                        0,
                        item_hash,
                    );
                }
            }
            Err(e) => {
                tracing::warn!(external_id = %external_id, error = %format!("{e:#}"), "feed item failed (will retry next poll)");
                stats.failed += 1;
            }
        }
    }
    Ok(stats)
}

async fn fetch_feed_document(
    src: &SourceConfig,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Result<Option<Vec<u8>>> {
    if let Some(path) = &src.path {
        return Ok(Some(std::fs::read(path).context("read local feed file")?));
    }
    let url = src.url.clone().context("rss source without url")?;
    let mut req = ctx.http.get(&url);
    {
        let kv = &state.source(name).kv;
        if let Some(etag) = kv.get("etag") {
            req = req.header("if-none-match", etag);
        }
        if let Some(lm) = kv.get("last_modified") {
            req = req.header("if-modified-since", lm);
        }
    }
    let resp = req.send().await.context("fetch feed")?;
    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(None);
    }
    if !resp.status().is_success() {
        anyhow::bail!("fetch feed {url}: HTTP {}", resp.status());
    }
    let headers = resp.headers().clone();
    let bytes = resp.bytes().await.context("read feed body")?;
    let kv = &mut state.source(name).kv;
    if let Some(etag) = headers.get("etag").and_then(|v| v.to_str().ok()) {
        kv.insert("etag".into(), etag.to_string());
    }
    if let Some(lm) = headers.get("last-modified").and_then(|v| v.to_str().ok()) {
        kv.insert("last_modified".into(), lm.to_string());
    }
    Ok(Some(bytes.to_vec()))
}

async fn build_feed_doc(
    src: &SourceConfig,
    item: FeedItem,
    external_id: &str,
    ctx: &Ctx<'_>,
) -> Result<CapturedDoc> {
    let shownotes = html_to_text(&item.body_html);
    let mut body = shownotes.clone();
    let mut is_audio = false;

    if !item.transcript_url.is_empty() {
        match fetch_transcript(ctx, &item).await {
            Ok(Some(text)) if !text.trim().is_empty() => {
                body = format!("{shownotes}\n\n--- Transcript ---\n{text}");
                is_audio = true;
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(url = %item.transcript_url, error = %e, "published transcript fetch failed; falling back");
            }
        }
    }

    if body == shownotes
        && !item.enclosure_url.is_empty()
        && is_audio_enclosure(&item)
        && src.transcribe.unwrap_or(false)
    {
        is_audio = true;
        match transcribe_enclosure(ctx, &item.enclosure_url).await {
            Ok(text) if !text.trim().is_empty() => {
                body = format!("{shownotes}\n\n--- Transcript (local Whisper) ---\n{text}");
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(url = %item.enclosure_url, error = %e, "local transcription failed; keeping shownotes");
            }
        }
    }

    if src.fetch_article.unwrap_or(false) && !item.link.is_empty() {
        match ctx.http.get(&item.link).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(article) = resp.text().await {
                    let article_text = html_to_text(&article);
                    if article_text.len() > body.len() + 200 {
                        body = article_text;
                    }
                }
            }
            _ => {}
        }
    }

    if body.trim().is_empty() {
        body = item.title.clone();
    }
    let dated = if item.published.is_empty() {
        body
    } else {
        format!("{}\n\nPublished: {}", body.trim(), item.published)
    };
    Ok(CapturedDoc {
        title: Some(if item.title.is_empty() {
            item.link.clone()
        } else {
            item.title.clone()
        }),
        url: Some(item.link.clone()).filter(|u| !u.is_empty()),
        source_type: if is_audio || is_audio_enclosure(&item) {
            "video"
        } else {
            "web"
        },
        external_id: external_id.to_string(),
        body: dated,
    })
}

fn is_audio_enclosure(item: &FeedItem) -> bool {
    let ty = item.enclosure_type.to_ascii_lowercase();
    ty.starts_with("audio/")
        || [".mp3", ".m4a", ".wav", ".flac", ".ogg", ".opus", ".aac"]
            .iter()
            .any(|ext| item.enclosure_url.to_ascii_lowercase().contains(ext))
}

async fn fetch_transcript(ctx: &Ctx<'_>, item: &FeedItem) -> Result<Option<String>> {
    let resp = ctx
        .http
        .get(&item.transcript_url)
        .send()
        .await
        .context("fetch published transcript")?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let text = resp.text().await.context("read transcript")?;
    let ty = item.transcript_type.to_ascii_lowercase();
    let url = item.transcript_url.to_ascii_lowercase();
    let plain = if ty.contains("json") || url.ends_with(".json") {
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(v) => v
                .get("text")
                .and_then(|t| t.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| extract_json_transcript_text(&v)),
            Err(_) => html_to_text(&text),
        }
    } else if ty.contains("vtt")
        || ty.contains("srt")
        || url.ends_with(".vtt")
        || url.ends_with(".srt")
    {
        strip_cue_timings(&text)
    } else if ty.contains("html") {
        html_to_text(&text)
    } else {
        text
    };
    Ok(Some(plain.trim().to_string()))
}

fn extract_json_transcript_text(_v: &serde_json::Value) -> String {
    String::new()
}

fn strip_cue_timings(text: &str) -> String {
    crate::text::strip_cue_timings(text)
}

async fn transcribe_enclosure(ctx: &Ctx<'_>, url: &str) -> Result<String> {
    if !ctx.tools.has_transcription() {
        anyhow::bail!(
            "no transcription tool configured (tools.commands.transcribe or tools.stt.url)"
        );
    }
    let resp = ctx
        .http
        .get(url)
        .send()
        .await
        .context("download enclosure")?;
    if !resp.status().is_success() {
        anyhow::bail!("download enclosure {url}: HTTP {}", resp.status());
    }
    let bytes = resp.bytes().await.context("read enclosure")?;
    if bytes.len() > 500 * 1024 * 1024 {
        anyhow::bail!(
            "enclosure is {} bytes, over the 500 MiB transcription cap",
            bytes.len()
        );
    }
    let ext = url
        .split(['?', '#'])
        .next()
        .and_then(|u| u.rsplit('.').next())
        .filter(|e| e.len() <= 5)
        .unwrap_or("mp3");
    let dir = std::env::temp_dir().join("mem2-collect-audio");
    std::fs::create_dir_all(&dir).context("create audio temp dir")?;
    let tmp = dir.join(format!(
        "episode-{}.{}",
        &sha256_hex(url.as_bytes())[..16],
        ext
    ));
    std::fs::write(&tmp, &bytes).context("write enclosure temp file")?;
    let result = ctx.tools.transcribe(&tmp).await;
    let _ = std::fs::remove_file(&tmp);
    result
}

async fn run_imap(
    src: &SourceConfig,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Result<Stats> {
    let mut stats = Stats::default();
    let host = src.host.clone().context("imap source without host")?;
    let port = src.port.unwrap_or(993);
    let tls = src.tls.unwrap_or(true);
    let mailbox = src.mailbox.clone().unwrap_or_else(|| "INBOX".into());
    let mut client = crate::imap::ImapClient::connect(&host, port, tls)
        .await
        .context("connect IMAP")?;
    let password = src
        .password
        .clone()
        .context("imap source without password")?;
    client
        .login(src.username.as_deref().unwrap_or(""), &password)
        .await
        .context("IMAP login")?;
    let uidvalidity = client.select(&mailbox).await.context("IMAP select")?;

    let (mut last_uid, first_run) = {
        let kv = &state.source(name).kv;
        let stored_validity = kv.get("uidvalidity").and_then(|v| v.parse::<u64>().ok());
        let stored_uid = kv.get("last_uid").and_then(|v| v.parse::<u64>().ok());
        match (uidvalidity, stored_validity, stored_uid) {
            (Some(now), Some(stored), Some(uid)) if now == stored => (uid, false),
            (Some(now), Some(_), _) => {
                tracing::warn!(source = %name, "IMAP UIDVALIDITY changed; restarting UID cursor");
                let _ = now;
                (0, true)
            }
            (_, _, Some(uid)) => (uid, false),
            _ => (0, true),
        }
    };
    if let Some(v) = uidvalidity {
        state
            .source(name)
            .kv
            .insert("uidvalidity".into(), v.to_string());
    }

    let all = client.uid_search_all().await.context("IMAP UID SEARCH")?;
    let cap = src.max_per_poll.unwrap_or(50).max(1);
    let mut todo: Vec<u64> = all.iter().copied().filter(|u| *u > last_uid).collect();
    if first_run && todo.len() > cap {
        todo = todo[todo.len() - cap..].to_vec();
    } else if todo.len() > cap {
        todo.truncate(cap);
    }
    tracing::info!(source = %name, mailbox = %mailbox, to_fetch = todo.len(), last_uid, "IMAP poll");

    for uid in todo {
        if ctx.cancelled() {
            tracing::info!(source = %name, "cancelled; remaining messages will retry next run");
            break;
        }
        let raw = match client.fetch(uid).await {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(source = %name, uid, error = %e, "IMAP fetch failed; stopping batch");
                break;
            }
        };
        let mail = parse_message(&raw);
        let hash = combine_fingerprint(ctx, src, &sha256_hex(&raw));
        let external_id = match &mail.message_id {
            Some(id) => format!("mail:{id}"),
            None => format!(
                "mail:imap:{}:{}:{}",
                mailbox,
                uidvalidity.map(|v| v.to_string()).unwrap_or_default(),
                uid
            ),
        };
        let mut processed_ok = true;
        if state.source(name).seen(&external_id, &hash)
            || (mail.body.trim().is_empty() && mail.attachments.is_empty())
        {
            stats.skipped += 1;
        } else {
            match mail
                .body_text(ctx.tools, &|name| src.pdf_passwords_for(name))
                .await
            {
                Ok(body) => {
                    let rctx = RuleContext {
                        relpath: String::new(),
                        filename: String::new(),
                        ext: "eml".to_string(),
                        from: mail.from.clone(),
                        subject: mail.title(),
                    };
                    if send_ruled(
                        ctx,
                        src,
                        &rctx,
                        CapturedDoc {
                            title: mail.title(),
                            url: None,
                            source_type: "other",
                            external_id: external_id.clone(),
                            body,
                        },
                        &mut stats,
                    )
                    .await
                        == Sent::Failed
                    {
                        processed_ok = false;
                    }
                }
                Err(e) => {
                    tracing::warn!(external_id = %external_id, error = %e, "mail body failed");
                    stats.failed += 1;
                    processed_ok = false;
                }
            }
        }
        if !processed_ok {
            tracing::warn!(source = %name, uid, "stopping IMAP batch at failed message; cursor not advanced");
            break;
        }
        state
            .source(name)
            .record_file(&external_id, raw.len() as u64, 0, hash);
        last_uid = uid;
        state
            .source(name)
            .kv
            .insert("last_uid".into(), last_uid.to_string());
    }
    let _ = first_run;
    client.logout().await;
    Ok(stats)
}

/// Why a wanted transcript could not be obtained, as far as retry
/// policy is concerned. The two classes have opposite semantics: a
/// permanent failure (no caption track in the requested languages,
/// or the video itself gone) will fail identically on every future
/// run until the fetch settings change, while a transient one
/// (HTTP 429, a bot-wall challenge, a network error, a generic
/// `yt-dlp` exit) may succeed later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TranscriptFailureKind {
    /// Definitive for the current fingerprint: the caller records it
    /// as seen so later polls skip the entry without re-running
    /// `yt-dlp`; a fetch-settings change alters the fingerprint and
    /// the entry is attempted again.
    Permanent,
    /// May succeed later: the entry stays unrecorded, but attempts
    /// back off across runs (see `record_transcript_failure`) instead
    /// of re-hammering the extractor on every poll.
    Transient,
}

#[derive(Debug)]
struct TranscriptFailure {
    error: anyhow::Error,
    kind: TranscriptFailureKind,
}

/// `yt-dlp` stderr fragments meaning the video itself is gone for
/// good (removed, private, terminated), as opposed to a failed
/// attempt. Matched against the flattened error chain, lowercased.
const PERMANENT_TRANSCRIPT_ERRORS: &[&str] = &[
    "video unavailable",
    "private video",
    "no longer available",
    "is not available",
    "has been removed",
    "removed following a copyright",
    "terminated",
];

fn classify_transcript_error(error: &anyhow::Error) -> TranscriptFailureKind {
    let text = format!("{error:#}").to_lowercase();
    if PERMANENT_TRANSCRIPT_ERRORS
        .iter()
        .any(|pattern| text.contains(pattern))
    {
        TranscriptFailureKind::Permanent
    } else {
        TranscriptFailureKind::Transient
    }
}

/// Delay before the next transcript attempt after `attempts`
/// consecutive transient failures: 1m, 5m, 15m, then hourly.
fn transcript_backoff_secs(attempts: u32) -> u64 {
    match attempts {
        0 | 1 => 60,
        2 => 300,
        3 => 900,
        _ => 3600,
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `kv` key prefix for per-entry transcript retry state; the value is
/// `{attempts} {next_retry_unix_secs} {fingerprint}`.
const TRANSCRIPT_RETRY_KEY_PREFIX: &str = "yt-retry:";

fn transcript_retry_key(external_id: &str) -> String {
    format!("{TRANSCRIPT_RETRY_KEY_PREFIX}{external_id}")
}

/// True when a transiently failed entry is still inside its backoff
/// window for the current fingerprint. Settings changes alter the
/// fingerprint and make the entry eligible again immediately.
fn transcript_retry_deferred(
    state: &State,
    source: &str,
    external_id: &str,
    hash: &str,
    now_secs: u64,
) -> bool {
    let Some(src) = state.sources.get(source) else {
        return false;
    };
    let Some(raw) = src.kv.get(&transcript_retry_key(external_id)) else {
        return false;
    };
    let mut parts = raw.splitn(3, ' ');
    let _attempts = parts.next();
    let next = parts.next().and_then(|v| v.parse::<u64>().ok());
    let stored_hash = parts.next();
    matches!((next, stored_hash), (Some(next), Some(h)) if h == hash && now_secs < next)
}

/// Persist a transcript failure's retry consequence: permanent
/// failures are recorded like a capture (fingerprint-gated, so a
/// settings change re-attempts); transient ones advance the backoff
/// counter. Dry runs record nothing, like every other state write.
fn record_transcript_failure(
    state: &mut State,
    source: &str,
    external_id: &str,
    hash: &str,
    failure: &TranscriptFailure,
    now_secs: u64,
) {
    if state.dry_run {
        return;
    }
    let key = transcript_retry_key(external_id);
    match failure.kind {
        TranscriptFailureKind::Permanent => {
            state
                .source(source)
                .record_file(external_id, hash.len() as u64, 0, hash.to_string());
            state.source(source).kv.remove(&key);
        }
        TranscriptFailureKind::Transient => {
            let attempts = state
                .source(source)
                .kv
                .get(&key)
                .and_then(|raw| {
                    let mut parts = raw.splitn(3, ' ');
                    let attempts = parts.next()?.parse::<u32>().ok()?;
                    let stored_hash = parts.nth(1)?;
                    (stored_hash == hash).then_some(attempts)
                })
                .unwrap_or(0)
                + 1;
            let next = now_secs + transcript_backoff_secs(attempts);
            state
                .source(source)
                .kv
                .insert(key, format!("{attempts} {next} {hash}"));
        }
    }
}

fn clear_transcript_retry(state: &mut State, source: &str, external_id: &str) {
    if state.dry_run {
        return;
    }
    state
        .source(source)
        .kv
        .remove(&transcript_retry_key(external_id));
}

/// The entry's transcript, when one was requested (`fetch_transcripts`
/// and/or `transcribe`, with the corresponding tool configured).
/// Subs are tried first, then the audio-transcription fallback.
/// When everything requested fails or comes back empty, the error
/// policy decides: `Fail` (default) propagates a classified failure
/// so the caller can record permanent outcomes (no retry until the
/// fetch settings change) and back off transient ones, instead of a
/// metadata-only entry sealing the video forever; `Fallback` keeps
/// the metadata-only entry.
async fn maybe_youtube_transcript(
    src: &SourceConfig,
    ctx: &Ctx<'_>,
    url: &str,
    video_id: &str,
) -> Result<Option<String>, TranscriptFailure> {
    let want_subs = src.fetch_transcripts.unwrap_or(false) && ctx.tools.has_youtube_transcripts();
    let want_audio = src.transcribe.unwrap_or(false) && ctx.tools.has_transcription();
    if !want_subs && !want_audio {
        return Ok(None);
    }
    let mut failure: Option<(anyhow::Error, TranscriptFailureKind)> = None;
    if want_subs {
        match ctx.tools.youtube_transcript(url, video_id).await {
            Ok(text) if !text.trim().is_empty() => return Ok(Some(text)),
            Ok(_) => {
                // Definitive only when nothing else will be tried:
                // with the audio fallback enabled, an empty subtitle
                // result is transient overall (audio decides).
                let kind = if want_audio {
                    TranscriptFailureKind::Transient
                } else {
                    TranscriptFailureKind::Permanent
                };
                failure = Some((
                    anyhow::anyhow!("no subtitles returned (no track fetched)"),
                    kind,
                ));
            }
            Err(e) => {
                let kind = classify_transcript_error(&e);
                failure = Some((e, kind));
            }
        }
    }
    if want_audio {
        match ctx.tools.youtube_audio_transcript(url, video_id).await {
            Ok(text) if !text.trim().is_empty() => return Ok(Some(text)),
            Ok(_) => {
                failure.get_or_insert_with(|| {
                    (
                        anyhow::anyhow!("audio transcription returned no text"),
                        TranscriptFailureKind::Permanent,
                    )
                });
            }
            Err(e) => {
                tracing::warn!(video_id, error = %format!("{e:#}"), "audio transcription failed");
                let kind = classify_transcript_error(&e);
                failure.get_or_insert((e, kind));
            }
        }
    }
    let (error, kind) = failure.expect("a wanted transcript source was attempted");
    match src.on_transcript_error.unwrap_or_default() {
        TranscriptErrorPolicy::Fail => Err(TranscriptFailure {
            error: error.context(format!("no transcript obtained for {video_id}")),
            kind,
        }),
        TranscriptErrorPolicy::Fallback => {
            tracing::warn!(video_id, error = %format!("{error:#}"), "transcript fetch failed; falling back to metadata");
            Ok(None)
        }
    }
}

async fn run_youtube_takeout(
    src: &SourceConfig,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Result<Stats> {
    let mut stats = Stats::default();
    let root = src
        .path
        .clone()
        .context("youtube_takeout source without path")?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    if root.is_file() {
        candidates.push(root.clone());
    } else {
        for entry in WalkDir::new(&root).max_depth(4) {
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if fname.contains("watch-history") || fname.contains("watch_history") {
                candidates.push(entry.path().to_path_buf());
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    if candidates.is_empty() {
        anyhow::bail!(
            "no watch-history file found under {} (expected a Takeout watch-history.json/.html)",
            root.display()
        );
    }
    let fetch_tx = src.fetch_transcripts.unwrap_or(false);
    for path in candidates {
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "cannot read watch history");
                stats.failed += 1;
                continue;
            }
        };
        let Some(entries) = crate::youtube::parse_watch_history_json(&bytes) else {
            let is_html = path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
            });
            if is_html {
                tracing::warn!(
                    path = %path.display(),
                    "watch-history.html is no longer supported; re-export from Google Takeout in JSON format (watch-history.json)"
                );
            } else {
                tracing::warn!(path = %path.display(), "no watch-history entries parsed from Takeout file");
            }
            stats.failed += 1;
            continue;
        };
        let total = entries.len();
        for (index, entry) in entries.iter().enumerate() {
            if ctx.cancelled() {
                tracing::info!(source = %name, done = index, total, "cancelled; remaining entries will retry next run");
                break;
            }
            if (index + 1) % 25 == 0 || index + 1 == total {
                tracing::info!(source = %name, done = index + 1, total, "watch-history progress");
                checkpoint_state(state, ctx.state_path, name);
            }
            let external_id = format!("youtube:{}", entry.video_id);
            let policy = src.on_transcript_error.unwrap_or_default();
            let hash = combine_fingerprint(
                ctx,
                src,
                &sha256_hex(
                    format!(
                        "{}|{}|{}|{}|{}|{}|{}",
                        entry.title,
                        entry.url,
                        entry.channel,
                        entry.watched_at,
                        fetch_tx as u8,
                        src.transcribe.unwrap_or(false) as u8,
                        policy as u8
                    )
                    .as_bytes(),
                ),
            );
            if state.source(name).seen(&external_id, &hash) {
                stats.skipped += 1;
                continue;
            }
            if transcript_retry_deferred(state, name, &external_id, &hash, unix_now_secs()) {
                tracing::debug!(source = %name, video_id = entry.video_id.as_str(), "transcript retry deferred by backoff");
                stats.skipped += 1;
                continue;
            }
            let transcript = match maybe_youtube_transcript(src, ctx, &entry.url, &entry.video_id)
                .await
            {
                Ok(transcript) => {
                    clear_transcript_retry(state, name, &external_id);
                    transcript
                }
                Err(failure) => {
                    record_transcript_failure(
                        state,
                        name,
                        &external_id,
                        &hash,
                        &failure,
                        unix_now_secs(),
                    );
                    match failure.kind {
                        TranscriptFailureKind::Permanent => tracing::warn!(
                            video_id = entry.video_id.as_str(),
                            error = %format!("{:#}", failure.error),
                            "skipping entry without transcript; recorded as unavailable for these fetch settings (retried only if they change)"
                        ),
                        TranscriptFailureKind::Transient => tracing::warn!(
                            video_id = entry.video_id.as_str(),
                            error = %format!("{:#}", failure.error),
                            "skipping entry without transcript; will retry on a later run"
                        ),
                    }
                    stats.failed += 1;
                    continue;
                }
            };
            let rctx = RuleContext {
                subject: Some(entry.title.clone()),
                ..Default::default()
            };
            if send_ruled(
                ctx,
                src,
                &rctx,
                crate::youtube::entry_doc(entry, transcript.as_deref()),
                &mut stats,
            )
            .await
                != Sent::Failed
            {
                state
                    .source(name)
                    .record_file(&external_id, hash.len() as u64, 0, hash);
            }
        }
    }
    Ok(stats)
}

async fn run_youtube_api(
    src: &SourceConfig,
    name: &str,
    ctx: &Ctx<'_>,
    state: &mut State,
) -> Result<Stats> {
    let mut stats = Stats::default();
    let channel_id = src
        .channel_id
        .clone()
        .context("youtube_api without channel_id")?;
    let api_key = src
        .api_key
        .clone()
        .or_else(|| std::env::var("YOUTUBE_API_KEY").ok())
        .context("youtube_api: no API key resolved (set api_key_env)")?;
    let cap = src.max_per_poll.unwrap_or(25).clamp(1, 50);

    let channels: serde_json::Value = youtube_api_get(
        ctx,
        "https://www.googleapis.com/youtube/v3/channels",
        &[
            ("part", "contentDetails"),
            ("id", &channel_id),
            ("key", &api_key),
        ],
    )
    .await?;
    let uploads = crate::youtube::uploads_playlist_id(&channels)?;
    let playlist: serde_json::Value = youtube_api_get(
        ctx,
        "https://www.googleapis.com/youtube/v3/playlistItems",
        &[
            ("part", "snippet"),
            ("playlistId", &uploads),
            ("maxResults", &cap.to_string()),
            ("key", &api_key),
        ],
    )
    .await?;
    let entries = crate::youtube::parse_playlist_items(&playlist, &channel_id);
    let fetch_tx = src.fetch_transcripts.unwrap_or(false);
    for entry in &entries {
        if ctx.cancelled() {
            tracing::info!(source = %name, "cancelled; remaining entries will retry next run");
            break;
        }
        let external_id = format!("youtube:{}", entry.video_id);
        let policy = src.on_transcript_error.unwrap_or_default();
        let hash = combine_fingerprint(
            ctx,
            src,
            &sha256_hex(
                format!(
                    "{}|{}|{}|{}|{}|{}|{}",
                    entry.title,
                    entry.description,
                    entry.published_at,
                    entry.channel,
                    fetch_tx as u8,
                    src.transcribe.unwrap_or(false) as u8,
                    policy as u8
                )
                .as_bytes(),
            ),
        );
        if state.source(name).seen(&external_id, &hash) {
            stats.skipped += 1;
            continue;
        }
        if transcript_retry_deferred(state, name, &external_id, &hash, unix_now_secs()) {
            tracing::debug!(source = %name, video_id = entry.video_id.as_str(), "transcript retry deferred by backoff");
            stats.skipped += 1;
            continue;
        }
        let transcript = match maybe_youtube_transcript(src, ctx, &entry.url, &entry.video_id).await
        {
            Ok(transcript) => {
                clear_transcript_retry(state, name, &external_id);
                transcript
            }
            Err(failure) => {
                record_transcript_failure(
                    state,
                    name,
                    &external_id,
                    &hash,
                    &failure,
                    unix_now_secs(),
                );
                match failure.kind {
                    TranscriptFailureKind::Permanent => tracing::warn!(
                        video_id = entry.video_id.as_str(),
                        error = %format!("{:#}", failure.error),
                        "skipping entry without transcript; recorded as unavailable for these fetch settings (retried only if they change)"
                    ),
                    TranscriptFailureKind::Transient => tracing::warn!(
                        video_id = entry.video_id.as_str(),
                        error = %format!("{:#}", failure.error),
                        "skipping entry without transcript; will retry on a later run"
                    ),
                }
                stats.failed += 1;
                continue;
            }
        };
        let rctx = RuleContext {
            subject: Some(entry.title.clone()),
            ..Default::default()
        };
        if send_ruled(
            ctx,
            src,
            &rctx,
            crate::youtube::upload_doc(entry, transcript.as_deref()),
            &mut stats,
        )
        .await
            != Sent::Failed
        {
            state
                .source(name)
                .record_file(&external_id, hash.len() as u64, 0, hash);
        }
    }
    Ok(stats)
}

async fn youtube_api_get(
    ctx: &Ctx<'_>,
    url: &str,
    query: &[(&str, &str)],
) -> Result<serde_json::Value> {
    let resp = ctx
        .http
        .get(url)
        .query(query)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?;
    let status = resp.status();
    let text = resp.text().await.context("read YouTube API response")?;
    if !status.is_success() {
        let detail = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| text.chars().take(300).collect());
        anyhow::bail!("YouTube Data API {url} failed (HTTP {status}): {detail}");
    }
    serde_json::from_str(&text).with_context(|| format!("parse YouTube API response from {url}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use crate::config::Loaded;
    use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
    use tokio::net::TcpListener;

    fn src_from_yaml(extra: &str) -> SourceConfig {
        serde_yaml_ng::from_str(&format!("type: folder\npath: /tmp\n{extra}")).unwrap()
    }

    fn doc(title: &str, body: &str) -> CapturedDoc {
        CapturedDoc {
            title: Some(title.to_string()),
            url: None,
            source_type: "document",
            external_id: "file:t:x.pdf".to_string(),
            body: body.to_string(),
        }
    }

    #[test]
    fn transcript_error_classification() {
        use TranscriptFailureKind::{Permanent, Transient};
        let cases = [
            ("ERROR: [youtube] x: Video unavailable", Permanent),
            (
                "ERROR: Private video. Sign in if you've been granted access",
                Permanent,
            ),
            (
                "This video is no longer available because the uploader has closed their account",
                Permanent,
            ),
            (
                "This video has been removed following a copyright removal request",
                Permanent,
            ),
            ("HTTP Error 429: Too Many Requests", Transient),
            ("Sign in to confirm you're not a bot", Transient),
            ("urlopen error timed out", Transient),
            ("tool yt-dlp failed (exit status: 1)", Transient),
        ];
        for (message, want) in cases {
            assert_eq!(
                classify_transcript_error(&anyhow::anyhow!(message)),
                want,
                "{message}"
            );
        }
    }

    #[test]
    fn transcript_backoff_escalates_and_caps() {
        assert_eq!(transcript_backoff_secs(0), 60);
        assert_eq!(transcript_backoff_secs(1), 60);
        assert_eq!(transcript_backoff_secs(2), 300);
        assert_eq!(transcript_backoff_secs(3), 900);
        assert_eq!(transcript_backoff_secs(4), 3600);
        assert_eq!(transcript_backoff_secs(99), 3600);
    }

    #[test]
    fn transcript_retry_gates_on_backoff_and_fingerprint() {
        let mut state = State::default();
        let transient = TranscriptFailure {
            error: anyhow::anyhow!("boom"),
            kind: TranscriptFailureKind::Transient,
        };
        record_transcript_failure(
            &mut state,
            "capture",
            "youtube:x",
            "hash1",
            &transient,
            1000,
        );
        // Inside the first 60s window: deferred; at its end: eligible.
        assert!(transcript_retry_deferred(
            &state,
            "capture",
            "youtube:x",
            "hash1",
            1000
        ));
        assert!(transcript_retry_deferred(
            &state,
            "capture",
            "youtube:x",
            "hash1",
            1059
        ));
        assert!(!transcript_retry_deferred(
            &state,
            "capture",
            "youtube:x",
            "hash1",
            1060
        ));
        // A fetch-settings change (new fingerprint) is eligible now.
        assert!(!transcript_retry_deferred(
            &state,
            "capture",
            "youtube:x",
            "hash2",
            1000
        ));
        // The second failure escalates: next attempt at +300s.
        record_transcript_failure(
            &mut state,
            "capture",
            "youtube:x",
            "hash1",
            &transient,
            1060,
        );
        assert!(transcript_retry_deferred(
            &state,
            "capture",
            "youtube:x",
            "hash1",
            1359
        ));
        assert!(!transcript_retry_deferred(
            &state,
            "capture",
            "youtube:x",
            "hash1",
            1360
        ));
        // Permanent: recorded as seen, retry state cleared.
        let permanent = TranscriptFailure {
            error: anyhow::anyhow!("gone"),
            kind: TranscriptFailureKind::Permanent,
        };
        record_transcript_failure(
            &mut state,
            "capture",
            "youtube:x",
            "hash1",
            &permanent,
            2000,
        );
        assert!(state.source("capture").seen("youtube:x", "hash1"));
        assert!(!transcript_retry_deferred(
            &state,
            "capture",
            "youtube:x",
            "hash1",
            2000
        ));
    }

    static TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn glob_matching() {
        assert!(glob_match("*.pdf", "a/b/report.pdf"));
        assert!(glob_match("scans/*.pdf", "scans/report.pdf"));
        assert!(glob_match("**/report.pdf", "a/b/report.pdf"));
        assert!(glob_match("report-?.pdf", "report-1.pdf"));
        assert!(!glob_match("*.pdf", "report.docx"));
        assert!(!glob_match("scans/*.pdf", "other/report.pdf"));
        assert!(glob_match("", ""));
        assert!(!glob_match("", "x"));
    }

    #[test]
    fn rules_skip_transform_and_assert() {
        let src = src_from_yaml(
            "rules:\n  - path_glob: \"junk/**\"\n    skip: true\n  - filename_glob: \"*.pdf\"\n    title_template: \"Doc: {title} ({ext})\"\n    body_prefix: \"From scans.\"\n    source_type: note\n  - content_contains: \"secret\"\n    skip: true\n",
        );
        let rctx = RuleContext {
            relpath: "scans/a.pdf".to_string(),
            filename: "a.pdf".to_string(),
            ext: "pdf".to_string(),
            ..Default::default()
        };
        let out = apply_rules(doc("Hello", "body text"), &src, &rctx).unwrap();
        assert_eq!(out.title.as_deref(), Some("Doc: Hello (pdf)"));
        assert!(
            out.body.starts_with("From scans.\n\nbody text"),
            "{}",
            out.body
        );
        assert_eq!(out.source_type, "note");

        assert!(apply_rules(doc("Hello", "a secret body"), &src, &rctx).is_none());
        let junk_ctx = RuleContext {
            relpath: "junk/x.pdf".to_string(),
            ..rctx.clone()
        };
        assert!(apply_rules(doc("Hello", "body"), &src, &junk_ctx).is_none());
        let txt_ctx = RuleContext {
            relpath: "notes/a.txt".to_string(),
            filename: "a.txt".to_string(),
            ext: "txt".to_string(),
            ..Default::default()
        };
        assert!(apply_rules(doc("Hello", "body"), &src, &txt_ctx).is_none());
    }

    #[test]
    fn folder_scope_is_rule_defined() {
        let src = src_from_yaml(
            "rules:\n  - filename_glob: \"*.md\"\n    source_type: note\n  - filename_glob: \"*.markdown\"\n    source_type: note\n",
        );
        let md_ctx = RuleContext {
            filename: "note.md".to_string(),
            ext: "md".to_string(),
            ..Default::default()
        };
        let out = apply_rules(doc("N", "body"), &src, &md_ctx).unwrap();
        assert_eq!(out.source_type, "note");
        let pdf_ctx = RuleContext {
            filename: "scan.pdf".to_string(),
            ext: "pdf".to_string(),
            ..Default::default()
        };
        assert!(apply_rules(doc("S", "body"), &src, &pdf_ctx).is_none());
        let md2_ctx = RuleContext {
            filename: "note.markdown".to_string(),
            ext: "markdown".to_string(),
            ..Default::default()
        };
        assert!(apply_rules(doc("N2", "body"), &src, &md2_ctx).is_some());

        let src2 = src_from_yaml(
            "rules:\n  - filename_glob: \"*.pdf\"\n    title_template: \"PDF: {title}\"\n",
        );
        let out = apply_rules(doc("T", "body"), &src2, &pdf_ctx).unwrap();
        assert_eq!(out.title.as_deref(), Some("PDF: T"));
        assert!(apply_rules(doc("T", "body"), &src2, &md_ctx).is_none());

        let src3 = src_from_yaml("rules:\n  - filename_glob: \"*.md\"\n    source_type: note\n");
        assert!(apply_rules(doc("S", "body"), &src3, &pdf_ctx).is_none());
        let out = apply_rules(doc("N", "body"), &src3, &md_ctx).unwrap();
        assert_eq!(out.source_type, "note");

        let src_none = src_from_yaml("");
        assert!(apply_rules(doc("N", "body"), &src_none, &md_ctx).is_none());
    }

    #[test]
    fn mail_matchers_use_from_and_subject() {
        let src = src_from_yaml(
            "rules:\n  - from_contains: \"Bank\"\n    subject_contains: \"statement\"\n    body_prefix: \"Bank statement.\"\n",
        );
        let rctx = RuleContext {
            from: Some("My Bank <noreply@bank.example>".to_string()),
            subject: Some("Your statement is ready".to_string()),
            ..Default::default()
        };
        let out = apply_rules(doc("Stmt", "numbers"), &src, &rctx).unwrap();
        assert!(out.body.starts_with("Bank statement."), "{}", out.body);
        let other = RuleContext {
            from: Some("alice@example.org".to_string()),
            ..rctx
        };
        assert!(apply_rules(doc("Stmt", "numbers"), &src, &other).is_none());
    }

    /// A request the mock server received. For captures (`POST`), every field
    /// comes from the JSON body the collector sent.
    #[derive(Debug, Clone)]
    struct Captured {
        method: String,
        path: String,
        external_id: String,
        title: Option<String>,
        url: Option<String>,
        source_type: String,
        body: String,
        idempotency_key: String,
        bearer: Option<String>,
    }

    /// A mock answer to a request that is not a capture: a published
    /// transcript fetched by `fetch_transcript`.
    #[derive(Clone)]
    struct MockReply {
        status: &'static str,
        content_type: &'static str,
        body: String,
    }

    impl MockReply {
        fn text(body: impl Into<String>) -> MockReply {
            MockReply {
                status: "200 OK",
                content_type: "text/plain; charset=utf-8",
                body: body.into(),
            }
        }
    }

    type Routes = Arc<dyn Fn(&Captured) -> Option<MockReply> + Send + Sync>;

    /// In-memory stand-in for the mem2 server on 127.0.0.1. It answers the
    /// capture endpoint the way the real one does (the first body for an
    /// `external_id` is created, the same body again is a duplicate, a new body
    /// for the same id is an update), records every request it read so a test
    /// can assert what was sent *and* what was not, and serves `GET` routes so
    /// feed sources poll with no network at all. Statuses are always parseable
    /// JSON, so a capture never enters the client's retry/backoff path.
    struct MockMem2 {
        base: String,
        captures: Arc<Mutex<Vec<Captured>>>,
        posts: Arc<AtomicUsize>,
        shutdown: Option<tokio::sync::watch::Sender<bool>>,
        handle: Option<tokio::task::JoinHandle<()>>,
    }

    impl MockMem2 {
        /// Capture endpoint only; any other request 404s.
        async fn start() -> MockMem2 {
            Self::with_routes(|_| None).await
        }

        /// Reserves the port up front, so a fixture can write a config (and a
        /// feed document) whose URLs point at the mock before it serves.
        async fn reserve() -> (String, TcpListener) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            (base, listener)
        }

        async fn with_routes(
            routes: impl Fn(&Captured) -> Option<MockReply> + Send + Sync + 'static,
        ) -> MockMem2 {
            let (_, listener) = Self::reserve().await;
            Self::serving(listener, routes).await
        }

        async fn serving(
            listener: TcpListener,
            routes: impl Fn(&Captured) -> Option<MockReply> + Send + Sync + 'static,
        ) -> MockMem2 {
            let base = format!("http://{}", listener.local_addr().unwrap());
            let captures = Arc::new(Mutex::new(Vec::new()));
            // external_id -> bodies already accepted for it (created /
            // duplicate / updated answers, like the real server).
            let accepted = Arc::new(Mutex::new(BTreeMap::new()));
            let posts = Arc::new(AtomicUsize::new(0));
            let routes: Routes = Arc::new(routes);
            let (tx, mut rx) = tokio::sync::watch::channel(false);
            let (captures2, accepted2, posts2) =
                (captures.clone(), accepted.clone(), posts.clone());
            let handle = tokio::spawn(async move {
                loop {
                    tokio::select! {
                        accepted = listener.accept() => {
                            let Ok((stream, _)) = accepted else { return };
                            let (captures3, accepted3, posts3, routes3) = (
                                captures2.clone(),
                                accepted2.clone(),
                                posts2.clone(),
                                routes.clone(),
                            );
                            tokio::spawn(async move {
                                let mut reader = BufReader::new(stream);
                                loop {
                                    let Some(req) = read_request(&mut reader).await else {
                                        return;
                                    };
                                    if req.method == "POST" {
                                        posts3.fetch_add(1, Ordering::AcqRel);
                                        let status = {
                                            let mut guard = accepted3.lock().unwrap();
                                            let bodies: &mut Vec<String> =
                                                guard.entry(req.external_id.clone()).or_default();
                                            if bodies.contains(&req.body) {
                                                "duplicate"
                                            } else {
                                                bodies.push(req.body.clone());
                                                if bodies.len() == 1 {
                                                    "created"
                                                } else {
                                                    "updated"
                                                }
                                            }
                                        };
                                        captures3.lock().unwrap().push(req);
                                        let payload = format!(r#"{{"status":"{status}"}}"#);
                                        if !write_response(
                                            &mut reader,
                                            "200 OK",
                                            "application/json",
                                            &payload,
                                        )
                                        .await
                                        {
                                            return;
                                        }
                                    } else {
                                        let Some(reply) =
                                            (routes3)(&req).or_else(feed_not_found)
                                        else {
                                            return;
                                        };
                                        if !write_response(
                                            &mut reader,
                                            reply.status,
                                            reply.content_type,
                                            &reply.body,
                                        )
                                        .await
                                        {
                                            return;
                                        }
                                    }
                                }
                            });
                        }
                        _ = rx.changed() => return,
                    }
                }
            });
            MockMem2 {
                base,
                captures,
                posts,
                shutdown: Some(tx),
                handle: Some(handle),
            }
        }

        /// Every capture body the mock was sent, oldest first.
        fn captures(&self) -> Vec<Captured> {
            self.captures.lock().unwrap().clone()
        }

        fn ids(&self) -> Vec<String> {
            self.captures()
                .iter()
                .map(|c| c.external_id.clone())
                .collect()
        }

        fn capture_for(&self, external_id: &str) -> Captured {
            self.captures()
                .into_iter()
                .find(|c| c.external_id == external_id)
                .unwrap_or_else(|| panic!("no capture for {external_id}: {:?}", self.ids()))
        }

        /// Bodies captured under one `external_id`, oldest first: more than one
        /// means the source re-sent the item.
        fn bodies_for(&self, external_id: &str) -> Vec<String> {
            self.captures()
                .into_iter()
                .filter(|c| c.external_id == external_id)
                .map(|c| c.body)
                .collect()
        }

        /// Captures read off the wire. Because a source awaits every POST
        /// before the poll returns, this count is final the moment `poll` is
        /// done: asserting it stayed put proves nothing was re-sent.
        fn posts(&self) -> usize {
            self.posts.load(Ordering::Acquire)
        }

        fn stop(&mut self) {
            if let Some(tx) = self.shutdown.take() {
                let _ = tx.send(true);
            }
            if let Some(handle) = self.handle.take() {
                handle.abort();
            }
        }
    }

    impl Drop for MockMem2 {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn feed_not_found() -> Option<MockReply> {
        Some(MockReply {
            status: "404 Not Found",
            content_type: "application/json",
            body: r#"{"error":"no such route"}"#.to_string(),
        })
    }

    async fn read_request(reader: &mut BufReader<tokio::net::TcpStream>) -> Option<Captured> {
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).await.ok()? == 0 {
            return None;
        }
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut content_length: Option<usize> = None;
        let mut chunked = false;
        loop {
            let mut line = String::new();
            let Ok(n) = reader.read_line(&mut line).await else {
                return None;
            };
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let v = v.trim();
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.parse().ok();
            } else if k.eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
            headers.push((k.trim().to_string(), v.to_string()));
        }
        let bytes = if chunked {
            read_chunked(reader).await?
        } else if let Some(len) = content_length {
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf).await.ok()?;
            buf
        } else {
            Vec::new()
        };
        let target = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_string();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let field = |name: &str| {
            json.get(name)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_default()
        };
        Some(Captured {
            method: request_line
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string(),
            path: target,
            external_id: field("external_id"),
            title: json
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            url: json
                .get("url")
                .and_then(|v| v.as_str())
                .filter(|u| !u.is_empty())
                .map(str::to_string),
            source_type: field("source_type"),
            body: field("body"),
            idempotency_key: headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("idempotency-key"))
                .map(|(_, v)| v.clone())
                .unwrap_or_default(),
            bearer: headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
                .map(|(_, v)| v.clone()),
        })
    }

    async fn read_chunked(reader: &mut BufReader<tokio::net::TcpStream>) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let mut size_line = String::new();
            if reader.read_line(&mut size_line).await.ok()? == 0 {
                return Some(out);
            }
            let Ok(size) = usize::from_str_radix(size_line.trim(), 16) else {
                return Some(out);
            };
            if size == 0 {
                let mut trailer = String::new();
                let _ = reader.read_line(&mut trailer).await;
                return Some(out);
            }
            let mut buf = vec![0u8; size];
            reader.read_exact(&mut buf).await.ok()?;
            out.extend_from_slice(&buf);
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf).await;
        }
    }

    async fn write_response(
        reader: &mut BufReader<tokio::net::TcpStream>,
        status: &str,
        content_type: &str,
        body: &str,
    ) -> bool {
        let head = format!(
            "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        let stream = reader.get_mut();
        stream.write_all(head.as_bytes()).await.is_ok()
            && stream.write_all(body.as_bytes()).await.is_ok()
            && stream.flush().await.is_ok()
    }

    /// Source tree for a poll test. Files are written *before* any config is
    /// loaded (validation requires folder and maildir paths to exist), and the
    /// state file lives in the same directory, so a later poll sees exactly what
    /// an earlier one recorded.
    struct Tree {
        dir: PathBuf,
    }

    /// Fixed file timestamps: a test decides what "changed" means instead of
    /// racing the clock.
    const MTIME_ONE: u64 = 1_770_000_000;
    const MTIME_TWO: u64 = 1_770_003_600;

    impl Tree {
        fn new() -> Tree {
            let dir = std::env::temp_dir().join(format!(
                "mem2-collect-sources-{}-{}",
                std::process::id(),
                TEST_SEQ.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Tree { dir }
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.dir.join(rel)
        }

        fn mkdir(&self, rel: &str) -> PathBuf {
            let path = self.path(rel);
            std::fs::create_dir_all(&path).unwrap();
            path
        }

        /// Writes `rel` (parents included) with a fixed mtime, so a test decides
        /// what "changed" means instead of racing the clock.
        fn write(&self, rel: &str, contents: impl AsRef<[u8]>) -> PathBuf {
            self.write_at(rel, contents, MTIME_ONE)
        }

        fn write_at(&self, rel: &str, contents: impl AsRef<[u8]>, mtime: u64) -> PathBuf {
            let path = self.path(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, contents).unwrap();
            let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime);
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(when)
                .unwrap();
            path
        }

        /// Parses the fixture config the way a daemon start does: `{dir}`
        /// becomes this tree, `{mock}` the mock server's base URL.
        fn load(&self, mock: &MockMem2, sources: &str) -> Loaded {
            let yaml = format!(
                "server:\n  url: {base}\n  token: test-token-123456\nstate_file: state.json\nsources:\n{sources}\n",
                base = mock.base,
                sources = sources
                    .replace("{dir}", &self.dir.display().to_string())
                    .replace("{mock}", &mock.base)
            );
            Config::load_from_str(&yaml, &self.path("collect.yaml")).expect("fixture config")
        }

        /// One poll of one source, from a fresh config and a state reloaded from
        /// disk, then saved again: the same shape `CollectorService::run_once`
        /// has, which is what makes "the next poll remembers" observable.
        async fn poll(&self, mock: &MockMem2, sources: &str, index: usize) -> Stats {
            let loaded = self.load(mock, sources);
            let client = Client::new(&loaded.server_url, &loaded.token).unwrap();
            let tools = Tools::resolve(&loaded.config.tools);
            let http = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .unwrap();
            let mut state = State::load(&loaded.state_path).unwrap();
            let ctx = Ctx {
                client: &client,
                tools: &tools,
                http: &http,
                config: &loaded.config,
                state_path: &loaded.state_path,
                cancel: None,
            };
            let stats = run_source(&loaded.config.sources[index], index, &ctx, &mut state).await;
            state.save(&loaded.state_path).unwrap();
            stats
        }

        /// Source-relative name the state file keys on.
        /// What the last poll recorded for source `name`: external_id ->
        /// size/mtime/hash, read back from the state file on disk.
        fn recorded(&self, name: &str) -> BTreeMap<String, crate::state::FileState> {
            State::load(&self.path("state.json"))
                .unwrap()
                .sources
                .get(name)
                .map(|s| s.files.clone())
                .unwrap_or_default()
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    // ─── Integration tests ──────────────────────────────────────────────

    /// One note file, one vault source: captured on the first poll, skipped
    /// while unchanged, captured again once its bytes change — and a pure touch
    /// (new mtime, same bytes) re-sends nothing.
    #[tokio::test]
    async fn folder_source_captures_then_skips_unchanged() {
        let tree = Tree::new();
        tree.write("vault/note.md", "# My Note\n\nfirst body\n");
        let mock = MockMem2::start().await;

        let yaml = "
  - name: vault
    type: folder
    path: {dir}/vault
    rules:
      - filename_glob: \"*.md\"
        source_type: note
";

        let stats1 = tree.poll(&mock, yaml, 0).await;
        assert_eq!(stats1.created, 1, "{stats1:?}");
        assert_eq!(stats1.updated, 0, "{stats1:?}");
        assert_eq!(stats1.duplicate, 0, "{stats1:?}");
        assert_eq!(stats1.skipped, 0, "{stats1:?}");
        assert_eq!(stats1.failed, 0, "{stats1:?}");

        let machine = crate::config::local_machine_name();
        let id = format!("{machine}:file:vault:note.md");
        assert_eq!(mock.ids(), vec![id.clone()]);

        let c = mock.capture_for(&id);
        assert_eq!(c.title.as_deref(), Some("My Note"));
        assert_eq!(c.source_type, "note");
        assert_eq!(c.method, "POST");
        assert_eq!(c.path, "/api/v1/documents");
        assert_eq!(c.bearer.as_deref(), Some("Bearer test-token-123456"));
        assert!(
            c.idempotency_key.starts_with("mc-"),
            "{}",
            c.idempotency_key
        );
        assert!(c.body.contains("first body"), "{}", c.body);

        // Second poll with unchanged file: size + mtime match the state entry,
        // so the file is skipped before it is even read.
        let stats2 = tree.poll(&mock, yaml, 0).await;
        assert_eq!(stats2.skipped, 1, "{stats2:?}");
        assert_eq!(stats2.created, 0, "{stats2:?}");
        assert_eq!(mock.posts(), 1, "second poll sent nothing");

        // Touched, not edited: new mtime, identical bytes. The content hash
        // still matches, so no extraction and no re-send — only the recorded
        // mtime moves, which the next poll sees as unchanged again.
        tree.write_at("vault/note.md", "# My Note\n\nfirst body\n", MTIME_TWO);
        let stats3 = tree.poll(&mock, yaml, 0).await;
        assert_eq!(stats3.skipped, 1, "{stats3:?}");
        assert_eq!(mock.posts(), 1, "a touch must not re-capture");
        let recorded = tree.recorded("vault");
        let fs = recorded.get(&id).unwrap();
        assert_eq!(
            fs.mtime_ns,
            mtime_ns(&std::fs::metadata(tree.path("vault/note.md")).unwrap()),
            "touch updated the recorded mtime in place"
        );

        // Edited content (new size, new hash): the same external_id is sent
        // again, and the server updates the document instead of duplicating.
        tree.write_at(
            "vault/note.md",
            "# My Note\n\nsecond body here\n",
            MTIME_TWO,
        );
        let stats4 = tree.poll(&mock, yaml, 0).await;
        assert_eq!(stats4.updated, 1, "{stats4:?}");
        assert_eq!(stats4.created, 0, "{stats4:?}");
        assert_eq!(mock.posts(), 2);
        let bodies = mock.bodies_for(&id);
        assert_eq!(bodies.len(), 2, "{bodies:?}");
        assert!(bodies[0].contains("first body"), "{bodies:?}");
        assert!(bodies[1].contains("second body here"), "{bodies:?}");
    }

    /// Non-matching extensions (.pdf, .log), hidden dirs (.git/), and files whose
    /// parent dot-dirs are excluded — all ignored by the default walker filter.
    #[tokio::test]
    async fn folder_source_ignores_non_matching_files() {
        let tree = Tree::new();
        tree.mkdir("vault");
        tree.write("vault/report.pdf", "not a real pdf");
        tree.write("vault/debug.log", "debug output");
        tree.mkdir("vault/.git");
        tree.write("vault/.git/config", "[core]\n...");
        let mock = MockMem2::start().await;

        let yaml = "
  - name: vault
    type: folder
    path: {dir}/vault
    rules:
      - ext: [txt]
        source_type: document
";

        let _ = tree.poll(&mock, yaml, 0).await;
        assert_eq!(mock.posts(), 0);
        assert_eq!(mock.captures().len(), 0);
    }

    /// Changing `id_prefix` on the source changes every capture's `external_id`.
    #[tokio::test]
    async fn folder_id_prefix_changes_external_ids() {
        let tree = Tree::new();
        tree.mkdir("vault");
        tree.write("vault/note.md", "# Note\n\ncontent\n");
        let mock = MockMem2::start().await;

        let yaml1 = "
  - name: vault
    type: folder
    path: {dir}/vault
    rules:
      - filename_glob: \"*.md\"
        source_type: note
";
        let yaml2 = "
  - name: vault
    type: folder
    path: {dir}/vault
    id_prefix: notes
    rules:
      - filename_glob: \"*.md\"
        source_type: note
";

        let _ = tree.poll(&mock, yaml1, 0).await;
        let ids1 = mock.ids();
        assert_eq!(ids1.len(), 1);
        let base = crate::config::local_machine_name();
        assert!(
            ids1[0].starts_with(&format!("{base}:file:vault:")),
            "{ids1:?}"
        );

        // id_prefix changes → external_id changes → the file is re-captured (not skipped).
        let _ = tree.poll(&mock, yaml2, 0).await;
        let ids2 = mock.ids();
        assert_eq!(ids2.len(), 2);
        assert!(
            ids2[1].starts_with(&format!("{base}:notes:vault:")),
            "{ids2:?}"
        );
    }

    /// Two `.eml` files under `cur/`, each captured under `mail:<Message-ID>`,
    /// with no IMAP calls. Also tests a message without Message-ID falls back
    /// to `mail:sha256:<hash>`.
    #[tokio::test]
    async fn maildir_source_captures_each_message_once() {
        let tree = Tree::new();
        tree.mkdir("mymail/cur");

        let msg1 = b"From: alice@example.org\r\nTo: bob@example.org\r\nMessage-ID: <abc-123@mail.example>\r\nSubject: Hello Alice\r\n\r\nHello Bob!";
        let msg2 = b"From: carol@example.org\r\nTo: bob@example.org\r\nSubject: Reminder\r\n\r\nDon't forget.\r\n"; // no Message-ID → sha256 fallback

        tree.write("mymail/cur/msg-1.txt", msg1);
        tree.write("mymail/cur/msg-2.txt", msg2);

        let mock = MockMem2::start().await;

        let yaml = "
  - name: myinbox
    type: maildir
    path: {dir}/mymail
    rules:
      - from_contains: example
        source_type: other
";

        let stats = tree.poll(&mock, yaml, 0).await;
        assert_eq!(stats.created, 2, "{stats:?}");
        assert_eq!(mock.posts(), 2);

        let caps = mock.captures();
        let msgs: Vec<&str> = caps.iter().map(|c| c.external_id.as_str()).collect();
        let has_tagged = msgs.contains(&"mail:abc-123@mail.example");
        assert!(has_tagged, "tagged message found: {:?}", msgs);

        // The second message should fall back to sha256 hash.
        let has_hash = msgs.iter().any(|id| id.starts_with("mail:sha256:"));
        assert!(has_hash, "sha256 fallback found: {:?}", msgs);
    }

    /// A feed served via mock GET routes: assertions on item count, titles,
    /// `rss:{feed}:{guid}` ids, and source_type per enclosure vs article.
    #[tokio::test]
    async fn feed_source_via_mock_http_posts_every_item_once() {
        let tree = Tree::new();
        let mock = MockMem2::start().await;

        let rss = "<?xml version=\"1.0\"?>\n\
            <rss version=\"2.0\" xmlns:podcast=\"http://www.Podbean.com/schema/podcast-1\">\n\
                <channel>\n\
                    <title>Test Feed</title>\n\
                    <item>\n\
                        <guid>item-one</guid>\n\
                        <title>First episode</title>\n\
                        <link>https://example.org/1</link>\n\
                        <description>A simple text post.</description>\n\
                    </item>\n\
                    <item>\n\
                        <guid>item-two</guid>\n\
                        <title>Podcast audio</title>\n\
                        <link>https://example.org/2</link>\n\
                        <description>The show notes.</description>\n\
                        <enclosure url=\"https://example.org/ep.mp3\" type=\"audio/mpeg\"/>\n\
                    </item>\n\
                </channel>\n\
            </rss>";

        // Put the feed document directly in the tree so `path` exists;
        // `fetch_feed_document` reads local files when set.
        tree.write("feed.xml", rss);

        // The feed uses `path`, not `url`, so the mock HTTP server isn't
        // invoked for fetching; we still need the client token to build Ctx.
        let yaml = "
  - name: myfeed
    type: rss
    path: {dir}/feed.xml
    fetch_article: false
";

        let stats = tree.poll(&mock, yaml, 0).await;
        assert_eq!(stats.created, 2, "{stats:?}");
        assert_eq!(mock.posts(), 2);

        let caps = mock.captures();
        assert_eq!(caps.len(), 2);
        let ids: Vec<&str> = caps.iter().map(|c| c.external_id.as_str()).collect();
        assert!(ids.contains(&"rss:myfeed:item-one"), "{ids:?}");
        assert!(ids.contains(&"rss:myfeed:item-two"), "{ids:?}");

        // The podcast item has an audio enclosure → source_type "video".
        let video = caps
            .iter()
            .find(|c| c.external_id.contains("item-two"))
            .unwrap();
        assert_eq!(video.source_type, "video", "audio enclosure → video");

        // The plain-text post → source_type "web".
        let web = caps
            .iter()
            .find(|c| c.external_id.contains("item-one"))
            .unwrap();
        assert_eq!(web.source_type, "web", "plain article → web");

        // URLs were forwarded from the feed items.
        assert_eq!(web.url.as_deref(), Some("https://example.org/1"));
    }

    /// Same feed polled again: if no etag tracking is involved (local feed
    /// via `path`), re-read happens on every poll. But items that already
    /// have state are deduped by `seen()` / content hash.
    #[tokio::test]
    async fn feed_repoll_skips_items_already_seen() {
        let tree = Tree::new();
        tree.write("feed.xml", "<?xml version=\"1.0\"?>\
            <rss version=\"2.0\"><channel>\
            <title>T</title>\
            <item><guid>a</guid><title>A</title><link>http://a</link><description>X</description></item>\
            </channel></rss>");

        let mock = MockMem2::start().await;
        let yaml = "
  - name: f
    type: rss
    path: {dir}/feed.xml
";

        let _ = tree.poll(&mock, yaml, 0).await;
        assert_eq!(mock.posts(), 1);

        let _ = tree.poll(&mock, yaml, 0).await;
        assert_eq!(
            mock.posts(),
            1,
            "second poll of identical local feed: nothing new"
        );
    }

    // ─── Pure-helper tests ──────────────────────────────────────────────

    #[test]
    fn audio_enclosures_are_detected_by_mimetype() {
        use super::is_audio_enclosure;
        use crate::feeds::FeedItem;

        let feed_item = |url: &str, mt: &str| -> FeedItem {
            FeedItem {
                enclosure_url: url.to_string(),
                enclosure_type: mt.to_string(),
                ..Default::default()
            }
        };

        assert!(is_audio_enclosure(&feed_item(
            "http://x/a.mp3",
            "audio/mpeg"
        )));
        assert!(is_audio_enclosure(&feed_item("", "audio/mp4")));
        assert!(is_audio_enclosure(&feed_item("", "audio/wav")));
        assert!(is_audio_enclosure(&feed_item("", "audio/flac")));
        assert!(is_audio_enclosure(&feed_item("", "audio/ogg")));
        assert!(is_audio_enclosure(&feed_item("", "audio/opus")));
        assert!(is_audio_enclosure(&feed_item("", "audio/aac")));
    }

    #[test]
    fn non_audio_types_skip_enclosure_detection() {
        use super::is_audio_enclosure;
        use crate::feeds::FeedItem;

        let feed_item = |url: &str, mt: &str| -> FeedItem {
            FeedItem {
                enclosure_url: url.to_string(),
                enclosure_type: mt.to_string(),
                ..Default::default()
            }
        };

        assert!(!is_audio_enclosure(&feed_item("photo.jpg", "image/jpeg")));
        assert!(!is_audio_enclosure(&feed_item("pic.png", "image/png")));
        assert!(!is_audio_enclosure(&feed_item("video.mp4", "video/mp4")));
        assert!(!is_audio_enclosure(&feed_item(
            "doc.pdf",
            "application/pdf"
        )));
    }

    #[test]
    fn cue_timings_are_stripped() {
        let input = "WEBVTT\n\n1\n00:00:01.000 --> 00:00:04.000\nHello world\n\nThis is a line.";
        let out = super::strip_cue_timings(input);
        // Cue separators collapse to single newlines between cue texts.
        assert_eq!(out.trim(), "Hello world\nThis is a line.");

        // Empty/whitespace-only returns empty.
        assert!(super::strip_cue_timings("").trim().is_empty());
        assert!(super::strip_cue_timings("\n\n").trim().is_empty());
        assert!(super::strip_cue_timings("WEBVTT").is_empty());
    }

    #[tokio::test]
    async fn fetch_transcript_decodes_published_transcripts() {
        let mock = MockMem2::with_routes(|req| match req.path.as_str() {
            "/t.vtt" => Some(MockReply::text(
                "WEBVTT\n\n1\n00:00:01.000 --> 00:00:04.000\nHello world\n",
            )),
            "/t.json" => Some(MockReply::text(r#"{"text":"spoken words"}"#)),
            _ => None,
        })
        .await;
        let yaml = format!(
            "server:\n  url: {}\n  token: test-token-123456\nsources: []\n",
            mock.base
        );
        let loaded = Config::load_from_str(&yaml, Path::new("collect.yaml")).expect("config");
        let client = Client::new(&loaded.server_url, &loaded.token).unwrap();
        let tools = Tools::resolve(&loaded.config.tools);
        let http = reqwest::Client::new();
        let ctx = Ctx {
            client: &client,
            tools: &tools,
            http: &http,
            config: &loaded.config,
            state_path: &loaded.state_path,
            cancel: None,
        };
        let item = |url: String, ty: &str| crate::feeds::FeedItem {
            transcript_url: url,
            transcript_type: ty.to_string(),
            ..Default::default()
        };

        let vtt = fetch_transcript(&ctx, &item(format!("{}/t.vtt", mock.base), "text/vtt"))
            .await
            .unwrap();
        assert_eq!(vtt.as_deref(), Some("Hello world"));

        let json = fetch_transcript(
            &ctx,
            &item(format!("{}/t.json", mock.base), "application/json"),
        )
        .await
        .unwrap();
        assert_eq!(json.as_deref(), Some("spoken words"));

        // An unpublished transcript (404 from the mock) is Ok(None), not an error.
        let missing = fetch_transcript(&ctx, &item(format!("{}/nope.vtt", mock.base), "text/vtt"))
            .await
            .unwrap();
        assert_eq!(missing, None);
    }

    // ─── Group 3: state roundtrip ───────────────────────────────────────

    #[tokio::test]
    async fn state_records_files_and_survives_a_reload() {
        let tree = Tree::new();
        tree.mkdir("vault");
        let mock = MockMem2::start().await;

        let yaml = "
  - name: vault
    type: folder
    path: {dir}/vault
    rules:
      - filename_glob: \"*.md\"
        source_type: note
";

        tree.write("vault/post.md", "# Post\n\ncontent\n");

        let stats = tree.poll(&mock, yaml, 0).await;
        assert_eq!(stats.created, 1);

        let machine = crate::config::local_machine_name();
        let id = format!("{machine}:file:vault:post.md");

        // Check that the file was recorded in the state.
        let recorded = tree.recorded("vault");
        assert!(
            recorded.contains_key(&id),
            "state records external_id {}",
            id
        );

        // Verify the FileState matches.
        let fs = recorded.get(&id).unwrap();
        let meta = std::fs::metadata(tree.path("vault/post.md")).unwrap();
        let expected_size = meta.len();
        assert_eq!(fs.size, expected_size);
        assert_eq!(fs.hash.len(), 64); // sha256 hex

        // seen(id, hash) must return true now.
        let state = State::load(&tree.path("state.json")).unwrap();
        let src_state = state.sources.get("vault").unwrap();
        assert!(src_state.seen(&id, &fs.hash));
        assert!(src_state.file_unchanged(&id, fs.size, fs.mtime_ns));
    }
}
