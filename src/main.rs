//! mem2 binary: open the database, start the embedding worker, serve the API.
//!
//! One process, one current-thread runtime, one SQLite connection. The runtime is
//! deliberately single-threaded: the only real concurrency in this service is the
//! blocking-pool handoff for SQLite, and a 1 vCPU host gains nothing from more
//! runtime threads while paying for their stacks.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use mem2::Shared;
use mem2::config::{CaptureDecisions, Config};
use mem2::discover::{self, HttpSearch, SearchSource};
use mem2::embed::{EmbedSource, HttpEmbedder, Worker};
use mem2::http::{self, AppState};
use mem2::migrate::{self, with_conn};
use mem2::store;
use mem2::tag::{DecisionSource, DecisionsClient, Worker as TagWorker};
use tokio::sync::{Notify, watch};

mod health;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("mem2 {}", mem2::VERSION);
        return Ok(());
    }
    // For the distroless image, which has no curl: a container health check is
    // this same binary asking the running service for /health.
    if args.iter().any(|a| a == "--healthcheck") {
        return health::check();
    }

    init_tracing();

    let cfg = Arc::new(Config::load().context("load configuration")?);
    tracing::info!(
        version = mem2::VERSION,
        addr = %cfg.addr,
        db = %cfg.db_path,
        model = %cfg.model,
        dim = cfg.dim,
        batch = cfg.batch,
        auth_mode = cfg.auth_mode.as_str(),
        embeddings = cfg.embeddings_available(),
        "starting mem2"
    );

    let db: Shared = migrate::open(&cfg.db_path, &cfg.expect())
        .map(migrate::shared)
        .context("open database")?;

    // A chunk left `running` by the previous process would otherwise never be
    // picked up again: `claim_chunks` only takes `pending` and `failed`.
    let requeued = with_conn(&db, |conn| store::reset_running(conn))
        .await
        .context("requeue interrupted chunks")?;
    if requeued > 0 {
        tracing::info!(
            chunks = requeued,
            "requeued chunks left running by the previous process"
        );
    }

    // Same reasoning for tags: a document claimed before a crash would otherwise
    // stay `running` and never be picked up again.
    let requeued_tags = with_conn(&db, |conn| store::reset_running_tags(conn))
        .await
        .context("requeue interrupted tags")?;
    if requeued_tags > 0 {
        tracing::info!(
            documents = requeued_tags,
            "requeued documents left running by the previous process"
        );
    }

    let (documents, chunks, pending) = with_conn(&db, |conn| migrate::counts(conn)).await?;
    tracing::info!(documents, chunks, pending, "database ready");

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let wake = Arc::new(Notify::new());

    let embedder = match HttpEmbedder::new(&cfg) {
        Ok(embedder) if cfg.embeddings_available() => {
            // The worker only runs when it can actually produce vectors. Starting it
            // without a key would spend `MAX_ATTEMPTS` on every chunk and mark the
            // whole corpus `dead` for nothing.
            let worker = Worker::new(
                embedder.clone(),
                db.clone(),
                cfg.batch,
                shutdown_rx.clone(),
                wake.clone(),
            );
            tokio::spawn(worker.run());
            Embedder::Http(embedder)
        }
        Ok(_) => {
            tracing::warn!(
                "OPENAI_API_KEY is not set: capture and full text search work, semantic \
                 search is disabled and chunks stay pending"
            );
            Embedder::Unavailable
        }
        Err(e) => {
            tracing::error!(error = %e, "could not build the embeddings client");
            Embedder::Unavailable
        }
    };

    let listener = tokio::net::TcpListener::bind(&cfg.addr)
        .await
        .with_context(|| format!("bind {}", cfg.addr))?;
    tracing::info!(addr = %cfg.addr, "listening");

    // Discover is a proxy call, so it only needs a client. A failure to build one
    // leaves the route answering 503 rather than taking the service down.
    let discover: Arc<dyn SearchSource> = match HttpSearch::new(&cfg) {
        Ok(client) => Arc::new(client),
        Err(e) => {
            tracing::warn!(error = %e, "could not build the discover client; /discover is disabled");
            Arc::new(discover::Unavailable)
        }
    };

    // Capture decisions share the decisions endpoint but have their own, shorter
    // timeout. The route still exists without a client; it answers degraded and the
    // extension falls back to its local policy.
    let decide: Option<Arc<dyn DecisionSource>> = if cfg.capture_decisions != CaptureDecisions::Off
        && cfg.embeddings_available()
    {
        match DecisionsClient::with_timeout(&cfg, cfg.decide_timeout) {
            Ok(client) => Some(Arc::new(client)),
            Err(e) => {
                tracing::warn!(error = %e, "could not build the capture-decision client; /decide will answer degraded");
                None
            }
        }
    } else if cfg.capture_decisions == CaptureDecisions::Off {
        tracing::info!("capture decisions disabled by MEM2_CAPTURE_DECISIONS");
        None
    } else {
        tracing::warn!("OPENAI_API_KEY is not set: capture decisions are disabled");
        None
    };

    // Tagging shares the embeddings key: without one, the decisions endpoint could
    // not be called either. `MEM2_TAGGING=0` is the explicit opt-out.
    if cfg.tagging && cfg.embeddings_available() {
        match DecisionsClient::new(&cfg) {
            Ok(decisions) => {
                let worker =
                    TagWorker::new(decisions, db.clone(), cfg.clone(), shutdown_rx.clone());
                tokio::spawn(worker.run());
                tracing::info!(topics = cfg.topics.len(), "tagging worker started");
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not build the decisions client; tagging is disabled");
            }
        }
    } else if !cfg.tagging {
        tracing::info!("tagging disabled by MEM2_TAGGING");
    } else {
        tracing::warn!("OPENAI_API_KEY is not set: tagging is disabled");
    }

    let mut state = AppState::new(db.clone(), cfg.clone(), embedder, wake).with_discover(discover);
    if let Some(decide) = decide {
        state = state.with_decide(decide);
    }
    let server = http::serve(state, listener, shutdown_rx.clone());

    tokio::select! {
        result = server => result.context("serve")?,
        signal = wait_for_signal() => {
            tracing::info!(signal, "shutdown signal received");
        }
    }

    // Order matters: stop accepting, then let the worker notice, then checkpoint
    // the WAL so the next start does not have to replay it.
    let _ = shutdown_tx.send(true);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    if let Err(e) = with_conn(&db, |conn| migrate::checkpoint(conn)).await {
        tracing::warn!(error = %e, "wal checkpoint failed");
    }
    tracing::info!("stopped");
    Ok(())
}

/// Boxes the two possibilities so `AppState` only has to be generic once.
///
/// `Unavailable` is a real `EmbedSource`: it fails every call, which is exactly how
/// `http` already treats a dead endpoint (hybrid search degrades, semantic search
/// answers 503) and how it recovers when the endpoint comes back.
#[derive(Clone)]
enum Embedder {
    Http(HttpEmbedder),
    Unavailable,
}

impl EmbedSource for Embedder {
    async fn embed(&self, texts: Vec<String>) -> anyhow::Result<Vec<mem2::embed::Embedding>> {
        match self {
            Embedder::Http(embedder) => embedder.embed(texts).await,
            Embedder::Unavailable => Err(anyhow::anyhow!(
                "no OPENAI_API_KEY is configured, so no embeddings can be produced"
            )),
        }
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

/// `RUST_LOG`-driven logging. The default keeps the noise down but still reports
/// anything at `info`, and `mem2=debug` turns on the per-query detail.
fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,mem2=info,tower_http=info,reqwest=warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}
