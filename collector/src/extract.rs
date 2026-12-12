//! File extraction: bytes (or a path, for the external tools) -> text.
//!
//! EPUB and DOCX are zip archives parsed directly; HTML is stripped; PDF
//! text comes from `pdftotext` when installed (best layout/CMap handling),
//! else the pure-Rust `lopdf` extractor, else OCR for scans. Images OCR and
//! audio transcribes when the corresponding tool is configured.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::client::sha256_hex;
use crate::text::html_to_text;
use crate::tools::Tools;

pub const PDF_EXTS: [&str; 1] = ["pdf"];
pub const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "tif"];
pub const AUDIO_EXTS: [&str; 7] = ["mp3", "m4a", "wav", "flac", "ogg", "opus", "aac"];
pub const VIDEO_EXTS: [&str; 8] = ["mp4", "mkv", "webm", "mov", "m4v", "avi", "mpg", "mpeg"];
pub const GLYPH_EXTS: [&str; 8] = [
    "md", "markdown", "txt", "html", "htm", "epub", "docx", "odt",
];

/// Is this extension one the folder source can import at all?
pub fn is_supported(ext: &str) -> bool {
    let e = ext.to_ascii_lowercase();
    PDF_EXTS.contains(&e.as_str())
        || IMAGE_EXTS.contains(&e.as_str())
        || AUDIO_EXTS.contains(&e.as_str())
        || VIDEO_EXTS.contains(&e.as_str())
        || GLYPH_EXTS.contains(&e.as_str())
        || matches!(e.as_str(), "json" | "eml" | "tiff")
}

pub fn is_video(ext: &str) -> bool {
    VIDEO_EXTS.contains(&ext.to_ascii_lowercase().as_str())
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Extract text from a file on disk.
pub async fn extract_path(path: &Path, tools: &Tools, pdf_passwords: &[String]) -> Result<String> {
    let ext = ext_of(path);
    match ext.as_str() {
        "pdf" => extract_pdf_path(path, tools, pdf_passwords).await,
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" => {
            if tools.command("ocr_image").is_none() {
                bail!(
                    "image OCR needs tesseract (tools.commands.ocr_image): {}",
                    path.display()
                );
            }
            let text = tools.ocr_image(path).await?;
            Ok(text.trim().to_string())
        }
        "mp4" | "mkv" | "webm" | "mov" | "m4v" | "avi" | "mpg" | "mpeg" => {
            let text = tools.transcribe_video(path).await?;
            Ok(text.trim().to_string())
        }
        "mp3" | "m4a" | "wav" | "flac" | "ogg" | "opus" | "aac" => {
            if !tools.has_transcription() {
                bail!(
                    "audio transcription needs whisper (tools.commands.transcribe) or an STT API (tools.stt.url): {}",
                    path.display()
                );
            }
            let text = tools.transcribe(path).await?;
            Ok(text.trim().to_string())
        }
        "epub" => {
            let bytes = std::fs::read(path).context("read epub")?;
            extract_epub(&bytes)
        }
        "docx" => {
            let bytes = std::fs::read(path).context("read docx")?;
            extract_docx(&bytes)
        }
        "odt" => {
            let bytes = std::fs::read(path).context("read odt")?;
            extract_odt(&bytes)
        }
        "html" | "htm" => {
            let text = read_text_file(path)?;
            Ok(html_to_text(&text))
        }
        "md" | "markdown" | "txt" => read_text_file(path),
        "eml" => {
            let bytes = std::fs::read(path).context("read mail")?;
            let mail = crate::mail::parse_message(&bytes);
            let owned: Vec<String> = pdf_passwords.to_vec();
            mail.body_text(tools, &|_| owned.clone()).await
        }
        other => bail!("unsupported file type .{other}"),
    }
}

/// Extract text from in-memory bytes (mail attachments). Tools that need a
/// path get a short-lived temp file named `<hash>.<ext>`.
pub async fn extract_bytes(
    name_hint: &str,
    bytes: &[u8],
    tools: &Tools,
    pdf_passwords: &[String],
) -> Result<String> {
    let ext = name_hint
        .rsplit('.')
        .next()
        .filter(|e| e.len() <= 5 && *e != name_hint)
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" | "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" | "mp3" | "m4a"
        | "wav" | "flac" | "ogg" | "opus" | "aac" | "mp4" | "mkv" | "webm" | "mov" | "m4v"
        | "avi" | "mpg" | "mpeg" => {
            let dir = std::env::temp_dir().join("mem2-collect-extract");
            std::fs::create_dir_all(&dir).context("create temp dir")?;
            let tmp: PathBuf = dir.join(format!("{}{}", &sha256_hex(bytes)[..16], ext_dot(&ext)));
            std::fs::write(&tmp, bytes).context("write temp extraction file")?;
            let result = extract_path(&tmp, tools, pdf_passwords).await;
            let _ = std::fs::remove_file(&tmp);
            result
        }
        "epub" => extract_epub(bytes),
        "docx" => extract_docx(bytes),
        "odt" => extract_odt(bytes),
        "html" | "htm" => Ok(html_to_text(&String::from_utf8_lossy(bytes))),
        "md" | "markdown" | "txt" | "text" => Ok(String::from_utf8_lossy(bytes).into_owned()),
        _ => bail!("unsupported attachment type .{ext}"),
    }
}

fn ext_dot(ext: &str) -> String {
    if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    }
}

fn read_text_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn extract_pdf_path(path: &Path, tools: &Tools, pdf_passwords: &[String]) -> Result<String> {
    let mut work_dirs: Vec<PathBuf> = Vec::new();
    let result = extract_pdf_inner(path, tools, pdf_passwords, &mut work_dirs).await;
    for dir in &work_dirs {
        let _ = std::fs::remove_dir_all(dir);
    }
    result
}

async fn extract_pdf_inner(
    path: &Path,
    tools: &Tools,
    pdf_passwords: &[String],
    work_dirs: &mut Vec<PathBuf>,
) -> Result<String> {
    let mut working = path.to_path_buf();
    let mut text = pdf_text_of(&working, tools).await;

    if text.trim().is_empty()
        && let Some(prepared) = try_prepare_pdf(path, tools, pdf_passwords, work_dirs).await
    {
        let prepared_text = pdf_text_of(&prepared, tools).await;
        if !prepared_text.trim().is_empty() {
            text = prepared_text;
            working = prepared;
        }
    }

    let sparse_pages = has_sparse_pages(&text);
    let needs_ocr = tools.ocr_allowed()
        && (tools.ocr_mode == "force"
            || text.chars().count() < tools.ocr_below_chars
            || sparse_pages);
    if needs_ocr {
        if tools.command("ocr_pdf").is_some() {
            if let Ok(ocr) = tools.ocr_pdf_sidecar(&working).await
                && !ocr.trim().is_empty()
            {
                return Ok(clean_pdf_text(&ocr));
            }
        } else if tools.command("ocr_image").is_some()
            && let Ok(ocr) = tools.ocr_pdf(&working).await
            && !ocr.trim().is_empty()
        {
            return Ok(clean_pdf_text(&ocr));
        }
    }
    if text.trim().is_empty() {
        bail!(
            "no text could be extracted from {} (scanned PDF? install tesseract/poppler or ocrmypdf for OCR; \
             encrypted PDF? set pdf_passwords on the source; invalid PDF? install qpdf)",
            path.display()
        );
    }
    Ok(clean_pdf_text(&text))
}

/// pdftotext when available, else lopdf. Empty string on any failure.
async fn pdf_text_of(path: &Path, tools: &Tools) -> String {
    if let Some(template) = tools.command("extract_pdf_text")
        && let Ok(t) = tools.run_template(template, path).await
        && !t.trim().is_empty()
    {
        return t;
    }
    match std::fs::read(path) {
        Ok(bytes) => lopdf_text(&bytes).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// Page separators (form feeds from pdftotext, or lopdf's join) become
/// blank lines in the stored text.
fn clean_pdf_text(text: &str) -> String {
    text.replace('\x0c', "\n\n").trim().to_string()
}

/// True when a multi-page document has a page with almost no embedded text
/// — the signature of a scanned page inside a born-digital PDF.
fn has_sparse_pages(text: &str) -> bool {
    if !text.contains('\x0c') {
        return false;
    }
    let mut pages: Vec<&str> = text.split('\x0c').collect();
    if pages.last().is_some_and(|p| p.trim().is_empty()) {
        pages.pop();
    }
    pages.len() > 1 && pages.iter().any(|p| p.trim().chars().count() < 20)
}

fn produced_pdf(dir: &Path, stem: &str) -> Option<PathBuf> {
    for suffix in [
        "-prepared.pdf",
        "-repaired.pdf",
        "-decrypted.pdf",
        "-ocr.pdf",
        ".pdf",
    ] {
        let candidate = dir.join(format!("{stem}{suffix}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn any_pdf_in(dir: &Path) -> Option<PathBuf> {
    let mut pdfs: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .map(|e| e.eq_ignore_ascii_case("pdf"))
                .unwrap_or(false)
            {
                pdfs.push(p);
            }
        }
    }
    pdfs.sort();
    pdfs.into_iter().next()
}

/// Produce a readable copy of an unreadable PDF (encrypted and/or
/// invalid) via the `prepare_pdf` capability: tries each selected
/// password, then no password.
async fn try_prepare_pdf(
    path: &Path,
    tools: &Tools,
    pdf_passwords: &[String],
    work_dirs: &mut Vec<PathBuf>,
) -> Option<PathBuf> {
    let template = tools.command("prepare_pdf")?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "doc".to_string());
    let mut candidates: Vec<String> = pdf_passwords.to_vec();
    candidates.push(String::new());
    for password in &candidates {
        let dir = crate::tools::temp_dir(format!(
            "mem2-pdfprep-{}-{}",
            std::process::id(),
            &sha256_hex(password.as_bytes())[..8]
        ))
        .ok()?;
        let run = tools
            .run_template_map(
                template,
                &[
                    ("file", &path.to_string_lossy()),
                    ("dir", &dir.to_string_lossy()),
                    ("stem", &stem),
                    ("password", password),
                ],
            )
            .await;
        work_dirs.push(dir.clone());
        if run.is_ok()
            && let Some(out) = produced_pdf(&dir, &stem).or_else(|| any_pdf_in(&dir))
            && !pdf_text_of(&out, tools).await.trim().is_empty()
        {
            return Some(out);
        }
    }
    None
}

/// lopdf text extraction, page by page.
pub fn lopdf_text(bytes: &[u8]) -> Result<String> {
    use lopdf::Document;
    let doc = Document::load_mem(bytes).context("parse PDF")?;
    let mut pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    pages.sort_unstable();
    let mut out = String::new();
    for page in pages {
        if let Ok(t) = doc.extract_text(&[page])
            && !t.trim().is_empty()
        {
            if !out.is_empty() {
                out.push('\x0c');
            }
            out.push_str(t.trim());
        }
    }
    Ok(out)
}

/// Read every file in a zip archive into memory (EPUBs/DOCXs are books:
/// tens of MB at most, and skipping a decompression bomb matters more than
/// streaming here — entries over 64 MiB are skipped).
fn read_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    use std::io::Read as _;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("open zip archive")?;
    let mut files = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).context("read zip entry")?;
        if entry.is_dir() || entry.size() > 64 * 1024 * 1024 {
            continue;
        }
        let name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(_) => format!("entry-{i}"),
        };
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut buf).context("inflate zip entry")?;
        files.push((name, buf));
    }
    Ok(files)
}

/// EPUB: follow container.xml -> package.opf -> spine, in reading order.
pub fn extract_epub(bytes: &[u8]) -> Result<String> {
    let files = read_zip(bytes)?;
    let get = |name: &str| -> Option<Vec<u8>> {
        files
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, b)| b.clone())
    };

    let opf_path = get("META-INF/container.xml")
        .and_then(|xml| find_attr(&String::from_utf8_lossy(&xml), "full-path"));
    let mut chapters: Vec<String> = Vec::new();
    if let Some(opf_path) = &opf_path
        && let Some(opf_bytes) = get(opf_path)
    {
        let opf = String::from_utf8_lossy(&opf_bytes);
        let base = opf_path
            .rsplit_once('/')
            .map(|(d, _)| format!("{d}/"))
            .unwrap_or_default();
        let mut manifest: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for (id, href) in xml_items(&opf, "item") {
            if let (Some(id), Some(href)) = (id, href) {
                manifest.insert(id, href);
            }
        }
        for idref in xml_attr_values(&opf, "itemref", "idref") {
            if let Some(href) = manifest.get(&idref) {
                let full = format!("{base}{href}");
                let content = get(&full).or_else(|| {
                    let decoded = percent_decode(&full);
                    get(&decoded)
                });
                if let Some(bytes) = content {
                    chapters.push(html_to_text(&String::from_utf8_lossy(&bytes)));
                }
            }
        }
    }
    if chapters.iter().all(|c| c.trim().is_empty()) {
        chapters.clear();
        let mut names: Vec<&(String, Vec<u8>)> = files
            .iter()
            .filter(|(n, _)| {
                let l = n.to_ascii_lowercase();
                l.ends_with(".xhtml") || l.ends_with(".html") || l.ends_with(".htm")
            })
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, bytes) in names {
            chapters.push(html_to_text(&String::from_utf8_lossy(bytes)));
        }
    }
    let text = chapters
        .into_iter()
        .filter(|c| !c.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    if text.trim().is_empty() {
        bail!("no readable chapters found in EPUB");
    }
    Ok(text)
}

/// DOCX: `word/document.xml`, paragraph text (`w:t`) joined by newlines.
pub fn extract_docx(bytes: &[u8]) -> Result<String> {
    let files = read_zip(bytes)?;
    let xml = files
        .iter()
        .find(|(n, _)| n == "word/document.xml")
        .map(|(_, b)| b.clone())
        .context("DOCX has no word/document.xml")?;
    let mut reader = Reader::from_reader(Cursor::new(xml.as_slice()));
    reader.config_mut().trim_text(false);
    let mut out = String::new();
    let mut buf = Vec::new();
    let mut in_text = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.name().as_ref() == "w:t" => {
                in_text = true;
            }
            Ok(Event::End(e)) if e.name().as_ref() == "w:t" => {
                in_text = false;
            }
            Ok(Event::End(e)) if e.name().as_ref() == "w:p" => {
                out.push('\n');
            }
            Ok(Event::Empty(e)) if e.name().as_ref() == "w:tab" => {
                out.push(' ');
            }
            Ok(Event::Empty(e)) if e.name().as_ref() == "w:br" => {
                out.push('\n');
            }
            Ok(Event::Text(e)) if in_text => {
                out.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(e)) if in_text => {
                if let Some(resolved) = crate::text::resolve_entity_ref(e.as_ref()) {
                    out.push_str(&resolved);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(anyhow::anyhow!("parse document.xml: {e}")),
            _ => {}
        }
        buf.clear();
    }
    let text = crate::text::normalize_lines(&out);
    if text.trim().is_empty() {
        bail!("no readable text found in DOCX");
    }
    Ok(text)
}

/// ODT: zip archive whose `content.xml` holds `text:p`/`text:h`
/// paragraphs; text runs (including inside `text:span`) in document
/// order, paragraphs separated by newlines.
pub fn extract_odt(bytes: &[u8]) -> Result<String> {
    let files = read_zip(bytes)?;
    let xml = files
        .iter()
        .find(|(n, _)| n == "content.xml")
        .map(|(_, b)| b.clone())
        .context("ODT has no content.xml")?;
    let mut reader = Reader::from_reader(Cursor::new(xml.as_slice()));
    reader.config_mut().trim_text(false);
    let mut out = String::new();
    let mut buf = Vec::new();
    let mut in_text = false;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if matches!(e.name().as_ref(), "text:p" | "text:h") => {
                in_text = true;
            }
            Ok(Event::End(e)) if matches!(e.name().as_ref(), "text:p" | "text:h") => {
                out.push('\n');
                in_text = false;
            }
            Ok(Event::Empty(e)) if e.name().as_ref() == "text:tab" => {
                out.push(' ');
            }
            Ok(Event::Empty(e)) if e.name().as_ref() == "text:line-break" => {
                out.push('\n');
            }
            Ok(Event::Text(e)) if in_text => {
                out.push_str(&e.xml10_content());
            }
            Ok(Event::GeneralRef(e)) if in_text => {
                if let Some(resolved) = crate::text::resolve_entity_ref(e.as_ref()) {
                    out.push_str(&resolved);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(anyhow::anyhow!("parse content.xml: {e}")),
            _ => {}
        }
        buf.clear();
    }
    let text = crate::text::normalize_lines(&out);
    if text.trim().is_empty() {
        bail!("no readable text found in ODT");
    }
    Ok(text)
}

/// First `attr="…"` value in an XML fragment (container.xml is tiny).
fn find_attr(xml: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = xml.find(&needle)? + needle.len();
    let end = xml[start..].find('"')? + start;
    Some(xml[start..end].to_string())
}

/// `(id, href)` pairs from every `<item …>` manifest element.
fn xml_items(xml: &str, tag: &str) -> Vec<(Option<String>, Option<String>)> {
    let mut out = Vec::new();
    let mut rest = xml;
    let open = format!("<{tag}");
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find('>') else { break };
        let attrs = &after[..end];
        out.push((find_attr(attrs, "id"), find_attr(attrs, "href")));
        rest = &after[end..];
    }
    out
}

fn xml_attr_values(xml: &str, tag: &str, attr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    let open = format!("<{tag}");
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        let Some(end) = after.find('>') else { break };
        if let Some(v) = find_attr(&after[..end], attr) {
            out.push(v);
        }
        rest = &after[end..];
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn make_zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, content) in entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(content.as_bytes()).unwrap();
            }
            writer.finish().unwrap();
        }
        buf
    }

    #[test]
    fn epub_follows_the_spine() {
        let epub = make_zip(&[
            (
                "META-INF/container.xml",
                r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
            ),
            (
                "OEBPS/content.opf",
                r#"<package><manifest><item id="c2" href="ch2.xhtml"/><item id="c1" href="ch1.xhtml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
            ),
            (
                "OEBPS/ch1.xhtml",
                "<html><body><p>First chapter.</p></body></html>",
            ),
            (
                "OEBPS/ch2.xhtml",
                "<html><body><p>Second &amp; final.</p></body></html>",
            ),
        ]);
        let text = extract_epub(&epub).unwrap();
        assert!(text.starts_with("First chapter."), "{text}");
        assert!(text.contains("Second & final."), "{text}");
        assert!(text.find("First").unwrap() < text.find("Second").unwrap());
    }

    #[test]
    fn docx_paragraphs_join() {
        let docx = make_zip(&[(
            "word/document.xml",
            r#"<w:document><w:body><w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t> world</w:t></w:r></w:p><w:p><w:r><w:t>Next &amp; para</w:t></w:r></w:p></w:body></w:document>"#,
        )]);
        let text = extract_docx(&docx).unwrap();
        assert_eq!(text, "Hello world\nNext & para");
    }

    #[test]
    fn odt_paragraphs_join() {
        assert!(is_supported("odt"));
        let odt = make_zip(&[(
            "content.xml",
            r#"<office:document-content><office:body><office:text><text:h>Hello</text:h><text:p>First <text:span>world</text:span></text:p><text:p>Next &amp; para</text:p></office:text></office:body></office:document-content>"#,
        )]);
        let text = extract_odt(&odt).unwrap();
        assert_eq!(text, "Hello\nFirst world\nNext & para");
    }

    #[test]
    fn video_extensions_are_supported() {
        for ext in ["mp4", "mkv", "webm", "mov", "m4v", "avi", "mpg", "mpeg"] {
            assert!(is_supported(ext), "{ext}");
            assert!(is_video(ext), "{ext}");
        }
        assert!(!is_video("pdf"));
    }

    #[test]
    fn sparse_pages_detect_mixed_documents() {
        assert!(has_sparse_pages("plenty of born digital text here\x0ctiny"));
        assert!(!has_sparse_pages(
            "page one has plenty of text\x0cpage two also plenty"
        ));
        assert!(!has_sparse_pages("tiny"));
        assert!(!has_sparse_pages("page one has plenty of text\x0c"));
        assert!(!has_sparse_pages("no separators tiny"));
    }

    #[test]
    fn minimal_pdf_text_extracts_with_lopdf() {
        let content = "BT /F1 24 Tf 72 720 Td (Hello PDF world) Tj ET";
        let objects: Vec<String> = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, obj) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{}\nendobj\n", i + 1, obj));
        }
        let xref_start = pdf.len();
        pdf.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
        pdf.push_str("0000000000 65535 f \n");
        for off in &offsets {
            pdf.push_str(&format!("{off:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            xref_start
        ));
        let text = lopdf_text(pdf.as_bytes()).unwrap();
        assert!(text.contains("Hello PDF world"), "{text}");
    }
}
