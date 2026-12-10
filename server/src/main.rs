//! mem2 binary: open the database, start the embedding worker, serve the API.
//!
//! One process, one current-thread runtime, one SQLite connection. The runtime is
//! deliberately single-threaded: the only real concurrency in this service is the
//! blocking-pool handoff for SQLite, and a 1 vCPU host gains nothing from more
//! runtime threads while paying for their stacks.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use mem2::Shared;
use mem2::categorize::Worker as CategorizeWorker;
use mem2::config::{CaptureDecisions, Config, DbBackend};
use mem2::consolidate::Worker as ConsolidationWorker;
use mem2::decide::{DecisionSource, DecisionsClient};
use mem2::discover::{self, HttpSearch, SearchSource};
use mem2::embed::{EmbedSource, HttpEmbedder, Worker};
use mem2::http::{self, AppState};
use mem2::persistence::Store;
use mem2::postgres::PostgresStore;
use mem2::sqlite::{self, SqliteStore};
use mem2::summary::{ChatClient, Worker as SummaryWorker};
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
        db_backend = cfg.db_backend.as_str(),
        db = %cfg.database_label(),
        model = %cfg.model,
        dim = cfg.dim,
        batch = cfg.batch,
        auth_mode = cfg.auth_mode.as_str(),
        embeddings = cfg.embeddings_available(),
        "starting mem2"
    );

    let store = open_database(&cfg).await?;

    // A chunk left `running` by the previous process would otherwise never be
    // picked up again: `claim_chunks` only takes `pending` and `failed`.
    let requeued = store
        .reset_running()
        .await
        .context("requeue interrupted chunks")?;
    if requeued > 0 {
        tracing::info!(
            chunks = requeued,
            "requeued chunks left running by the previous process"
        );
    }

    // Same reasoning for document jobs: a job claimed before a crash would
    // otherwise stay `running` and never be picked up again.
    let requeued_jobs = store
        .reset_running_jobs()
        .await
        .context("requeue interrupted jobs")?;
    if requeued_jobs > 0 {
        tracing::info!(
            jobs = requeued_jobs,
            "requeued document jobs left running by the previous process"
        );
    }

    let counts = store.counts().await?;
    tracing::info!(
        documents = counts.documents,
        chunks = counts.chunks,
        pending = counts.queued(),
        "database ready"
    );

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let wake = Arc::new(Notify::new());

    let embedder = match HttpEmbedder::new(&cfg) {
        Ok(embedder) if cfg.embeddings_available() => {
            // The worker only runs when it can actually produce vectors. Starting it
            // without a key would spend `MAX_ATTEMPTS` on every chunk and mark the
            // whole corpus `dead` for nothing.
            let worker = Worker::new(
                embedder.clone(),
                store.clone(),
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

    // The decisions endpoint serves two callers: `/decide` for capture and a
    // `model` node in a user's consolidation policy. Build it once whenever a
    // key exists, then let each caller decide whether it is enabled.
    let decision_client: Option<Arc<dyn DecisionSource>> = if cfg.embeddings_available() {
        match DecisionsClient::with_timeout(&cfg, cfg.decide_timeout) {
            Ok(client) => Some(Arc::new(client)),
            Err(e) => {
                tracing::warn!(error = %e, "could not build the decisions client");
                None
            }
        }
    } else {
        None
    };

    let decide: Option<Arc<dyn DecisionSource>> = if cfg.capture_decisions != CaptureDecisions::Off
    {
        if decision_client.is_none() {
            tracing::warn!("OPENAI_API_KEY is not set: capture decisions are disabled");
        }
        decision_client.clone()
    } else {
        tracing::info!("capture decisions disabled by MEM2_CAPTURE_DECISIONS");
        None
    };
    if decision_client.is_some() {
        tracing::info!("decision model available for capture and consolidation");
    }

    // Summaries share the key and go through the proxy's chat-completions
    // endpoint. They are a convenience: without a key the service still captures
    // and searches, and the summary jobs stay pending.
    if cfg.summary && cfg.embeddings_available() {
        match ChatClient::new(&cfg) {
            Ok(source) => {
                let worker =
                    SummaryWorker::new(source, store.clone(), cfg.clone(), shutdown_rx.clone());
                tokio::spawn(worker.run());
                tracing::info!("summary worker started");
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not build the summary client; summaries are disabled");
            }
        }
    } else if !cfg.summary {
        tracing::info!("summaries disabled by MEM2_SUMMARY");
    } else {
        tracing::warn!("OPENAI_API_KEY is not set: summaries are disabled");
    }

    // Categorization shares the decisions endpoint but not its budget: the
    // capture/consolidation client uses the short interactive timeout, this
    // background job gets the longer one. Like summaries it is a convenience:
    // without a key jobs stay pending and documents simply have no labels
    // (a `category` retention node then only ever sees its `else` edge).
    if cfg.categorize && cfg.embeddings_available() {
        match DecisionsClient::with_timeout(&cfg, cfg.categorize_timeout) {
            Ok(source) => {
                let worker =
                    CategorizeWorker::new(source, store.clone(), cfg.clone(), shutdown_rx.clone());
                tokio::spawn(worker.run());
                tracing::info!("categorize worker started");
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not build the categorize client; categorization is disabled");
            }
        }
    } else if !cfg.categorize {
        tracing::info!("categorization disabled by MEM2_CATEGORIZE");
    } else {
        tracing::warn!("OPENAI_API_KEY is not set: categorization is disabled");
    }

    // Consolidation is the retention decision: keep the text or reduce the row
    // to a pointer. The default policy needs no key; a model node with no
    // model configured (or a failed call) keeps the text rather than
    // following any edge — only a genuine `unsure` answer takes that edge.
    if cfg.consolidation {
        let worker = ConsolidationWorker::new(
            store.clone(),
            decision_client,
            cfg.consolidate_interval,
            cfg.consolidate_retry,
            cfg.categorize,
            shutdown_rx.clone(),
        );
        tokio::spawn(worker.run());
        tracing::info!(
            interval_secs = cfg.consolidate_interval.as_secs(),
            "consolidation worker started"
        );
    } else {
        tracing::info!("consolidation disabled by MEM2_CONSOLIDATION");
    }

    let mut state =
        AppState::new(store.clone(), cfg.clone(), embedder, wake).with_discover(discover);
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
    if let Err(e) = store.checkpoint().await {
        tracing::warn!(error = %e, "database checkpoint failed");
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

/// Opens the configured backend and returns the port plus, for SQLite, the shared
/// connection the process keeps alive until shutdown.
async fn open_database(cfg: &Config) -> Result<Arc<dyn Store>> {
    match cfg.db_backend {
        DbBackend::Sqlite => {
            let db: Shared = sqlite::open(&cfg.db_path, &cfg.expect())
                .map(sqlite::shared)
                .context("open SQLite database")?;
            Ok(Arc::new(SqliteStore::new(db)))
        }
        DbBackend::Postgres => {
            let url = cfg
                .database_url
                .as_deref()
                .context("MEM2_DATABASE_URL is required for the Postgres backend")?;
            let store = PostgresStore::connect(url, &cfg.expect())
                .await
                .context("open Postgres database")?;
            Ok(Arc::new(store))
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
