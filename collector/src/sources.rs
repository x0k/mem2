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
use crate::config::{Config, SourceConfig, SourceKind};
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
        let external_id = format!("{prefix}:{name}:{rel}");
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

    for path in files {
        let rel = rel_slashes(&root, &path);
        let external_id = format!("{prefix}:{name}:{rel}");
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
    if captured_any {
        if let Some(template) = src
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

    if ext == "json" {
        if let Some(entries) = crate::youtube::parse_watch_history_json(bytes) {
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
        if text.contains("youtube.com/watch?v=") && text.contains("mdl-typography--body-1") {
            let entries = crate::youtube::parse_watch_history_html(&text);
            if !entries.is_empty() {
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
        }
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
    if let Some(glob) = &rule.path_glob {
        if !glob_match(glob, &rctx.relpath) {
            return false;
        }
    }
    if let Some(glob) = &rule.filename_glob {
        if !glob_match(glob, &rctx.filename) {
            return false;
        }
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
    if let Some(needle) = &rule.content_contains {
        if !doc.body.contains(needle.as_str()) {
            return false;
        }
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

    for path in messages {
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
            relpath: path.to_string_lossy().into_owned(),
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

async fn maybe_youtube_transcript(
    src: &SourceConfig,
    ctx: &Ctx<'_>,
    url: &str,
    video_id: &str,
) -> Option<String> {
    if src.fetch_transcripts.unwrap_or(false) && ctx.tools.has_youtube_transcripts() {
        match ctx.tools.youtube_transcript(url, video_id).await {
            Ok(text) if !text.trim().is_empty() => return Some(text),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(video_id, error = %format!("{e:#}"), "subtitle fetch failed; falling back");
            }
        }
    }
    if src.transcribe.unwrap_or(false) && ctx.tools.has_transcription() {
        match ctx.tools.youtube_audio_transcript(url, video_id).await {
            Ok(text) if !text.trim().is_empty() => return Some(text),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(video_id, error = %format!("{e:#}"), "audio transcription failed; keeping metadata");
            }
        }
    }
    None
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
        let entries = crate::youtube::parse_watch_history_json(&bytes).unwrap_or_else(|| {
            crate::youtube::parse_watch_history_html(&String::from_utf8_lossy(&bytes))
        });
        if entries.is_empty() {
            tracing::warn!(path = %path.display(), "no watch-history entries parsed from Takeout file");
            stats.failed += 1;
            continue;
        }
        for entry in &entries {
            let external_id = format!("youtube:{}", entry.video_id);
            let hash = combine_fingerprint(
                ctx,
                src,
                &sha256_hex(
                    format!(
                        "{}|{}|{}|{}|{}|{}",
                        entry.title,
                        entry.url,
                        entry.channel,
                        entry.watched_at,
                        fetch_tx as u8,
                        src.transcribe.unwrap_or(false) as u8
                    )
                    .as_bytes(),
                ),
            );
            if state.source(name).seen(&external_id, &hash) {
                stats.skipped += 1;
                continue;
            }
            let transcript = maybe_youtube_transcript(src, ctx, &entry.url, &entry.video_id).await;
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
        let external_id = format!("youtube:{}", entry.video_id);
        let hash = combine_fingerprint(
            ctx,
            src,
            &sha256_hex(
                format!(
                    "{}|{}|{}|{}|{}|{}",
                    entry.title,
                    entry.description,
                    entry.published_at,
                    entry.channel,
                    fetch_tx as u8,
                    src.transcribe.unwrap_or(false) as u8
                )
                .as_bytes(),
            ),
        );
        if state.source(name).seen(&external_id, &hash) {
            stats.skipped += 1;
            continue;
        }
        let transcript = maybe_youtube_transcript(src, ctx, &entry.url, &entry.video_id).await;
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
}
