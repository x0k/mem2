//! mem2-collect: the user-hosted collector daemon.
//!
//! One process polls every configured source on its own interval — folder
//! and vault scans, maildir/IMAP mail, RSS/podcast feeds — extracts text
//! locally (OCR/Whisper via configured tools) and posts captures to a mem2
//! server. It runs on the machine that owns the files and credentials; the
//! server itself never fetches anything.
//!
//! Polling rather than filesystem events: watchers miss changes over
//! Docker volumes, NFS and editor atomic-saves, and chats/feeds/mail need
//! polling anyway. The state file makes a poll of an unchanged vault a
//! directory walk, not a re-extraction.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use mem2_collect::config::{Config, RuleConfig, SourceConfig, SourceKind};
use mem2_collect::service::{CheckResult, CollectorService};
use mem2_collect::tools::Tools;

struct Args {
    config: PathBuf,
    once: bool,
    dry_run: bool,
    check: bool,
    import: Option<PathBuf>,
}

fn parse_args() -> Result<Args> {
    let mut config: Option<PathBuf> = std::env::var_os("MEM2_COLLECT_CONFIG").map(PathBuf::from);
    let mut once = false;
    let mut dry_run = false;
    let mut check = false;
    let mut import: Option<PathBuf> = None;
    let mut argv = std::env::args().skip(1).peekable();
    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!(
                    "mem2-collect — import local files, mail and feeds into mem2\n\n\
                     USAGE:\n  mem2-collect [--config PATH] [--once] [--dry-run]\n  \
                     mem2-collect --config PATH --import PATH\n\n\
                     OPTIONS:\n  --config PATH   YAML config (default $MEM2_COLLECT_CONFIG or ./mem2-collect.yaml)\n  \
                     --print-schema    print the JSON Schema for the config file and exit\n  \
                     --check           validate config and test connections, then exit\n  \
                     --once            run every source once, then exit\n  \
                     --dry-run         extract and log, but post nothing to the server\n  \
                     --import PATH     one-shot import of a file or folder (sources in config are ignored)\n  \
                     --version         print version"
                );
                std::process::exit(0);
            }
            "--version" | "-V" => {
                println!("mem2-collect {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--print-schema" => {
                match mem2_collect::config::json_schema() {
                    Ok(schema) => print!("{schema}"),
                    Err(e) => {
                        eprintln!("mem2-collect: {e:#}");
                        std::process::exit(1);
                    }
                }
                std::process::exit(0);
            }
            "--once" => once = true,
            "--check" => check = true,
            "--dry-run" => dry_run = true,
            "--config" => {
                let v = argv.next().context("--config needs a path")?;
                config = Some(PathBuf::from(v));
            }
            "--import" => {
                let v = argv.next().context("--import needs a path")?;
                import = Some(PathBuf::from(v));
            }
            other if other.starts_with("--config=") => {
                config = Some(PathBuf::from(&other["--config=".len()..]));
            }
            other if other.starts_with("--import=") => {
                import = Some(PathBuf::from(&other["--import=".len()..]));
            }
            other if !other.starts_with('-') && import.is_none() => {
                import = Some(PathBuf::from(other));
            }
            other => anyhow::bail!("unknown argument {other} (try --help)"),
        }
    }
    Ok(Args {
        config: config.unwrap_or_else(|| PathBuf::from("mem2-collect.yaml")),
        once: once || import.is_some(),
        dry_run,
        check,
        import,
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = parse_args()?;
    init_tracing();

    let mut loaded =
        Config::load(&args.config).with_context(|| format!("load {}", args.config.display()))?;
    if let Some(import_path) = &args.import {
        let path = if import_path.is_dir() || import_path.is_file() {
            import_path.clone()
        } else {
            anyhow::bail!("--import path {} does not exist", import_path.display());
        };
        let import_is_file = path.is_file();
        loaded.config.sources = vec![SourceConfig {
            name: Some("import".into()),
            kind: SourceKind::Folder,
            path: Some(path.clone()),
            url: None,
            host: None,
            port: None,
            tls: None,
            username: None,
            password: None,
            password_env: None,
            mailbox: None,
            recursive: Some(true),
            interval_secs: None,
            max_per_poll: None,
            fetch_article: None,
            transcribe: None,
            fetch_transcripts: None,
            on_transcript_error: None,
            channel_id: None,
            api_key_env: None,
            api_key: None,
            // `--import` is itself the explicit scope declaration:
            // one catch-all rule (no matchers = matches everything).
            rules: vec![RuleConfig::default()],
            pre_extract: None,
            post_capture: None,
            id_prefix: None,
            pdf_passwords: std::collections::BTreeMap::new(),
        }];
        let _ = import_is_file;
    }

    let tools = Tools::resolve(&loaded.config.tools);
    tracing::info!(
        server = %loaded.server_url,
        sources = loaded.config.sources.len(),
        state = %loaded.state_path.display(),
        pdf_text = tools.command("extract_pdf_text").is_some(),
        ocr = tools.has_ocr(),
        transcribe = tools.has_transcribe_command(),
        stt_api = tools.has_stt_api(),
        yt_dlp = tools.has_youtube_transcripts(),
        dry_run = args.dry_run,
        "starting mem2-collect"
    );

    if args.check {
        let results = CollectorService::run_checks(&loaded).await;
        std::process::exit(format_check(&results));
    }

    if loaded.config.sources.is_empty() && args.import.is_none() {
        tracing::warn!(
            "no sources configured under `sources:`; nothing to poll (try --import <path> for a one-shot import)"
        );
    }
    let mut service = CollectorService::new(loaded, args.dry_run)?;

    if args.once {
        let outcomes = service.run_once(&mut |_| {}).await?;
        let failed_sources = outcomes.iter().filter(|o| o.stats.failed > 0).count();
        if failed_sources > 0 {
            tracing::warn!(failed_sources, "finished with failures (see log)");
        }
        return Ok(());
    }

    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
    let _signal_task = tokio::spawn(async move {
        let sig = wait_for_signal().await;
        tracing::info!(signal = sig, "shutdown signal received");
        let _ = shutdown_tx.send(true);
    });
    service.run_daemon(&mut shutdown_rx, &mut |_| {}).await?;
    tracing::info!("stopped");
    Ok(())
}

/// Print structured `--check` results in the CLI's line format and
/// return the process exit code (0 = all probes passed).
fn format_check(results: &[CheckResult]) -> i32 {
    let mut failures = 0usize;
    for result in results {
        if result.ok {
            println!("ok   {}: {}", result.label, result.message);
        } else {
            failures += 1;
            println!("FAIL {}: {}", result.label, result.message);
        }
    }
    if failures == 0 {
        println!("check: PASS");
        0
    } else {
        println!("check: FAIL ({failures} failing check(s))");
        1
    }
}

#[cfg(unix)]
async fn wait_for_signal() -> &'static str {
    let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
        .expect("install SIGINT handler");
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("install SIGTERM handler");
    tokio::select! {
        _ = sigint.recv() => "SIGINT",
        _ = sigterm.recv() => "SIGTERM",
    }
}

/// Windows has no SIGTERM; Ctrl+C in the console is the shutdown signal
/// a foreground daemon can receive.
#[cfg(not(unix))]
async fn wait_for_signal() -> &'static str {
    tokio::signal::ctrl_c()
        .await
        .expect("install Ctrl+C handler");
    "Ctrl+C"
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,mem2_collect=info,reqwest=warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}
