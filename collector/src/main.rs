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
use std::time::Duration;

use anyhow::{Context as _, Result};
use mem2_collect::client::Client;
use mem2_collect::config::{Config, RuleConfig, SourceConfig, SourceKind};
use mem2_collect::sources::{Ctx, run_source};
use mem2_collect::state::State;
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

    let loaded =
        Config::load(&args.config).with_context(|| format!("load {}", args.config.display()))?;
    let mut config = loaded.config;
    if let Some(import_path) = &args.import {
        let path = if import_path.is_dir() || import_path.is_file() {
            import_path.clone()
        } else {
            anyhow::bail!("--import path {} does not exist", import_path.display());
        };
        let import_is_file = path.is_file();
        config.sources = vec![SourceConfig {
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

    let tools = Tools::resolve(&config.tools);
    tracing::info!(
        server = %loaded.server_url,
        sources = config.sources.len(),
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
        let code = run_checks(&loaded.server_url, &loaded.token, &config).await;
        std::process::exit(code);
    }

    if config.sources.is_empty() && args.import.is_none() {
        tracing::warn!(
            "no sources configured under `sources:`; nothing to poll (try --import <path> for a one-shot import)"
        );
    }
    let client = if args.dry_run {
        Client::DryRun
    } else {
        Client::new(&loaded.server_url, &loaded.token)?
    };
    let feed_http = reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .user_agent("mem2-collect")
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .context("build feed HTTP client")?;

    let ctx = Ctx {
        client: &client,
        tools: &tools,
        http: &feed_http,
        config: &config,
    };
    let mut state = State::load(&loaded.state_path)?;

    if args.once {
        let mut failed_sources = 0usize;
        for (i, src) in config.sources.iter().enumerate() {
            let stats = run_source(src, i, &ctx, &mut state).await;
            if stats.failed > 0 {
                failed_sources += 1;
            }
            state
                .save(&loaded.state_path)
                .context("save collector state")?;
        }
        if failed_sources > 0 {
            tracing::warn!(failed_sources, "finished with failures (see log)");
        }
        return Ok(());
    }

    let mut next_due: Vec<std::time::Instant> = config
        .sources
        .iter()
        .map(|_| std::time::Instant::now())
        .collect();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            sig = wait_for_signal() => {
                tracing::info!(signal = sig, "shutdown signal received");
                break;
            }
        }
        let now = std::time::Instant::now();
        for (i, src) in config.sources.iter().enumerate() {
            if now >= next_due[i] {
                run_source(src, i, &ctx, &mut state).await;
                if let Err(e) = state.save(&loaded.state_path) {
                    tracing::error!(error = %e, "save collector state failed");
                }
                next_due[i] = std::time::Instant::now() + src.interval(config.interval_secs);
            }
        }
    }
    state
        .save(&loaded.state_path)
        .context("save collector state")?;
    tracing::info!("stopped");
    Ok(())
}

/// `--check`: config already parsed and validated by `Config::load`;
/// probe every configured connection and report per-check results.
async fn run_checks(server_url: &str, token: &str, config: &Config) -> i32 {
    let mut failures = 0usize;
    let mut report = |label: String, result: Result<String>| match result {
        Ok(msg) => println!("ok   {label}: {msg}"),
        Err(e) => {
            failures += 1;
            println!("FAIL {label}: {e:#}");
        }
    };

    let names: Vec<String> = config
        .sources
        .iter()
        .enumerate()
        .map(|(i, s)| s.name(i))
        .collect();
    println!(
        "ok   config: {} source(s) [{}]",
        config.sources.len(),
        names.join(", ")
    );

    report(
        format!("mem2 server {server_url}"),
        mem2_collect::client::check_server(server_url, token).await,
    );

    let http = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("mem2-collect")
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("FAIL build HTTP client: {e:#}");
            return 1;
        }
    };

    if let Some(url) = &config.tools.stt.url {
        let result = async {
            let resp = http.get(url).send().await.context("GET stt endpoint")?;
            Ok(format!("reachable (HTTP {})", resp.status()))
        };
        report(
            "stt api".to_string(),
            tokio::time::timeout(Duration::from_secs(15), result)
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 15s"))),
        );
    }

    for (i, src) in config.sources.iter().enumerate() {
        let name = src.name(i);
        match src.kind {
            SourceKind::Rss => {
                let Some(url) = &src.url else { continue };
                let result = async {
                    let resp = http.get(url).send().await.context("GET feed")?;
                    if resp.status().is_success() {
                        Ok(format!("HTTP {}", resp.status()))
                    } else {
                        anyhow::bail!("HTTP {}", resp.status())
                    }
                };
                report(
                    format!("feed {name:?} {url}"),
                    tokio::time::timeout(Duration::from_secs(15), result)
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 15s"))),
                );
            }
            SourceKind::Imap => {
                let result = async {
                    let host = src.host.clone().unwrap_or_default();
                    let port = src.port.unwrap_or(993);
                    let mut client = mem2_collect::imap::ImapClient::connect(
                        &host,
                        port,
                        src.tls.unwrap_or(true),
                    )
                    .await
                    .context("IMAP connect")?;
                    client
                        .login(
                            src.username.as_deref().unwrap_or(""),
                            src.password.as_deref().unwrap_or(""),
                        )
                        .await
                        .context("IMAP login")?;
                    let mailbox = src.mailbox.clone().unwrap_or_else(|| "INBOX".to_string());
                    client.select(&mailbox).await.context("IMAP select")?;
                    client.logout().await;
                    Ok(format!("login + select {mailbox} OK"))
                };
                report(
                    format!("imap {name:?}"),
                    tokio::time::timeout(Duration::from_secs(20), result)
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 20s"))),
                );
            }
            SourceKind::YoutubeApi => {
                let (Some(channel), Some(key)) = (&src.channel_id, &src.api_key) else {
                    continue;
                };
                let result = async {
                    let resp = http
                        .get("https://www.googleapis.com/youtube/v3/channels")
                        .query(&[
                            ("part", "snippet"),
                            ("id", channel.as_str()),
                            ("key", key.as_str()),
                        ])
                        .send()
                        .await
                        .context("GET YouTube Data API")?;
                    let status = resp.status();
                    let text = resp.text().await.unwrap_or_default();
                    if status.is_success() {
                        Ok(format!("HTTP {status}"))
                    } else {
                        let detail = serde_json::from_str::<serde_json::Value>(&text)
                            .ok()
                            .and_then(|v| {
                                v.get("error")
                                    .and_then(|e| e.get("message"))
                                    .and_then(|m| m.as_str())
                                    .map(str::to_string)
                            })
                            .unwrap_or_else(|| text.chars().take(200).collect());
                        anyhow::bail!("HTTP {status}: {detail}")
                    }
                };
                report(
                    format!("youtube api {name:?}"),
                    tokio::time::timeout(Duration::from_secs(15), result)
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 15s"))),
                );
            }
            _ => {}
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

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,mem2_collect=info,reqwest=warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}
