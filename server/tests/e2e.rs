//! End-to-end test of the built binary over real HTTP.
//!
//! SQLite always runs against a temporary file. Postgres runs when
//! `MEM2_E2E_DATABASE_URL` points at a disposable database; the test truncates
//! the document tables first and skips cleanly when the variable is absent.
//!
//! By default the service is started without embeddings, so the whole run is
//! offline and deterministic. Set `MEM2_E2E_EMBEDDINGS=1` together with
//! `OPENAI_API_KEY` to exercise semantic search, discovery and tagging against
//! a real OpenAI-compatible endpoint. The model and width are taken from the
//! same environment the server reads (`EMBED_MODEL`, `EMBED_DIM`).
//!
//! No `curl`, `jq` or shell arithmetic. It does still test the process boundary,
//! which the in-process handler tests do not: startup, migrations, graceful
//! SIGTERM shutdown and the served UI.

use std::fs::{self, File};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{Context as _, Result, bail, ensure};
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use mem2::config::{DEFAULT_DIM, DEFAULT_MODEL};
use mem2::postgres::PostgresStore;
use mem2::schema::Expect;

const TITLE: &str = "How brushless motors control commutation";
const SOURCE_URL: &str = "https://example.org/brushless-motor-commutation";
const IDEMPOTENCY_KEY: &str = "mem2-e2e-brushless-motor-commutation";
const MODEL: &str = "mem2-e2e-model";
const DIM: usize = 8;

const BODY: &str = r#"A brushless DC motor has no brushes: the rotor is a permanent magnet and the
stator windings are energised in sequence by electronic commutation. Three
hall-effect sensors report rotor position, and the controller energises two of
the three windings at a time so the magnetic field leads the rotor by roughly
sixty electrical degrees. Each of the six steps of the trapezoidal sequence
switches which pair of windings carries current; this is what replaces the
mechanical commutator of a brushed motor. Sensorless drives estimate the same
commutation instant from back-EMF zero crossings instead."#;

enum Backend {
    Sqlite,
    Postgres(String),
}

impl Backend {
    fn name(&self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres(_) => "postgres",
        }
    }
}

struct Reply {
    status: StatusCode,
    body: Value,
}

struct TextReply {
    status: StatusCode,
    body: String,
}

struct Service {
    child: Child,
    client: Client,
    base: String,
    dir: PathBuf,
    log: PathBuf,
    db: PathBuf,
    backend: &'static str,
    token: String,
}

impl Service {
    async fn start(backend: Backend, embeddings: bool) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("mem2-e2e-{}", Uuid::now_v7()));
        fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        let db = dir.join("mem2.db");
        let log = dir.join("mem2.log");

        let model = if embeddings {
            std::env::var("EMBED_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string())
        } else {
            MODEL.to_string()
        };
        let dim = if embeddings {
            std::env::var("EMBED_DIM")
                .ok()
                .and_then(|raw| raw.parse::<usize>().ok())
                .unwrap_or(DEFAULT_DIM)
        } else {
            DIM
        };
        let expect = Expect::new(model.clone(), dim as i64);

        match &backend {
            Backend::Sqlite => {}
            Backend::Postgres(url) => prepare_postgres(url, &expect).await?,
        }

        let listener = TcpListener::bind("127.0.0.1:0").context("reserve a loopback port")?;
        let addr = listener.local_addr().context("read the reserved port")?;
        drop(listener);
        let base = format!("http://{addr}");

        // A fixed-width token is enough; static auth compares it directly.
        let token = format!("e2e-{}", Uuid::now_v7().simple());
        let bin = std::env::var("MEM2_E2E_BIN")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_mem2").to_string());

        let log_file = File::create(&log).with_context(|| format!("create {}", log.display()))?;
        let stderr = Stdio::from(log_file.try_clone()?);
        let stdout = Stdio::from(log_file);

        let mut command = Command::new(&bin);
        command
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("MEM2_ADDR", addr.to_string())
            .env("MEM2_TOKEN", &token)
            .env("MEM2_AUTH_MODE", "static")
            .env("MEM2_DB", &db)
            .env("MEM2_DB_BACKEND", backend.name())
            .env("MEM2_DATABASE_URL", "")
            .env("EMBED_MODEL", &model)
            .env("EMBED_DIM", dim.to_string())
            .env("MEM2_TAGGING", if embeddings { "1" } else { "0" })
            .env(
                "MEM2_CAPTURE_DECISIONS",
                if embeddings { "ambiguous" } else { "off" },
            )
            .env("MEM2_CORS_ORIGINS", "")
            .env("MEM2_TRUSTED_PROXIES", "")
            // An empty RUST_LOG means "log nothing" to tracing, and Nix's build
            // environment exports exactly that. The shutdown assertion reads the
            // log, so fall back to `info` unless the caller asked for a filter.
            .env(
                "RUST_LOG",
                std::env::var("RUST_LOG")
                    .ok()
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| "info".into()),
            )
            .stdout(stdout)
            .stderr(stderr);

        if embeddings {
            // `.env` was loaded by the test before this point; pass the values
            // explicitly so a smaller test database cannot be paired with the
            // production model by accident.
            if let Ok(value) = std::env::var("OPENAI_API_KEY") {
                command.env("OPENAI_API_KEY", value);
            }
            if let Ok(value) = std::env::var("OPENAI_BASE_URL") {
                command.env("OPENAI_BASE_URL", value);
            }
        } else {
            // dotenvy does not override an existing variable, including an empty
            // one, so this keeps a developer's real key away from the test.
            command.env("OPENAI_API_KEY", "");
        }

        if let Backend::Postgres(url) = &backend {
            command.env("MEM2_DATABASE_URL", url);
        }

        let child = command
            .spawn()
            .with_context(|| format!("start {bin} (pass MEM2_E2E_BIN to use another binary)"))?;

        let service = Self {
            child,
            client: Client::builder()
                .timeout(Duration::from_secs(60))
                .build()
                .context("build the HTTP client")?,
            base,
            dir,
            log,
            db,
            backend: backend.name(),
            token,
        };
        service.wait_until_healthy().await?;
        Ok(service)
    }

    async fn wait_until_healthy(&self) -> Result<()> {
        for _ in 0..80 {
            if self.child_exited() {
                bail!("service exited during startup\n{}", self.log_tail());
            }
            if let Ok(response) = self
                .client
                .get(format!("{}/health", self.base))
                .send()
                .await
                && response.status().is_success()
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        bail!("no /health answer on {}\n{}", self.base, self.log_tail())
    }

    fn child_exited(&self) -> bool {
        // `try_wait` needs &mut self; the child is only inspected, never reaped
        // here except by the final shutdown, so a raw kill(0) check is enough.
        #[cfg(unix)]
        {
            Command::new("kill")
                .arg("-0")
                .arg(self.child.id().to_string())
                .status()
                .map(|status| !status.success())
                .unwrap_or(false)
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        idempotency: Option<&str>,
        auth: bool,
    ) -> Result<Reply> {
        let bearer = auth.then_some(self.token.as_str());
        self.call_with(method, path, body, bearer, None, None, idempotency)
            .await
    }

    /// The general request helper: a bearer credential, a session cookie, the
    /// session-bound CSRF header and an idempotency key are all optional.
    #[allow(clippy::too_many_arguments)]
    async fn call_with(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        bearer: Option<&str>,
        cookie: Option<&str>,
        csrf: Option<&str>,
        idempotency: Option<&str>,
    ) -> Result<Reply> {
        let mut request = self.client.request(method, format!("{}{path}", self.base));
        if let Some(token) = bearer {
            request = request.bearer_auth(token);
        }
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        if let Some(csrf) = csrf {
            request = request.header("x-mem2-csrf", csrf);
        }
        if let Some(key) = idempotency {
            request = request.header("idempotency-key", key);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .await
            .with_context(|| format!("request {path}"))?;
        let status = response.status();
        let bytes = response.bytes().await.context("read the response body")?;
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        Ok(Reply { status, body })
    }

    /// Creates a browser session with `MEM2_TOKEN`, as the web UI would, and
    /// returns the cookie header and CSRF token.
    async fn session(&self) -> Result<(String, String)> {
        let response = self
            .client
            .post(format!("{}/api/session", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .context("POST /api/session")?;
        ensure!(
            response.status() == StatusCode::OK,
            "POST /api/session -> {}",
            response.status()
        );
        let cookie = response
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            // A Cookie request header carries `name=value`, not the attributes
            // that came with Set-Cookie.
            .map(|value| value.split(';').next().unwrap_or(value))
            .collect::<Vec<_>>()
            .join("; ");
        ensure!(!cookie.is_empty(), "POST /api/session set no cookie");
        let body: Value = response.json().await.context("decode the session")?;
        let csrf = body["csrf_token"]
            .as_str()
            .context("the session has no csrf_token")?
            .to_string();
        Ok((cookie, csrf))
    }

    /// Mints an API key through a browser session. `/api/keys` is session-only,
    /// which is also why a collector key cannot mint another key.
    async fn create_key(&self, cookie: &str, csrf: &str, name: &str) -> Result<(String, String)> {
        let body = json!({ "name": name });
        let reply = self
            .call_with(
                Method::POST,
                "/api/keys",
                Some(&body),
                None,
                Some(cookie),
                Some(csrf),
                None,
            )
            .await?;
        ensure!(
            reply.status == StatusCode::CREATED,
            "POST /api/keys -> {}: {}",
            reply.status,
            reply.body
        );
        let id = reply.body["key"]["id"]
            .as_str()
            .context("the created key has no id")?
            .to_string();
        let secret = reply.body["secret"]
            .as_str()
            .context("the created key has no secret")?
            .to_string();
        Ok((id, secret))
    }

    async fn revoke_key(&self, cookie: &str, csrf: &str, id: &str) -> Result<()> {
        let path = format!("/api/keys/{id}");
        let reply = self
            .call_with(
                Method::DELETE,
                &path,
                None,
                None,
                Some(cookie),
                Some(csrf),
                None,
            )
            .await?;
        ensure!(
            reply.status == StatusCode::NO_CONTENT,
            "DELETE /api/keys/{{id}} -> {}: {}",
            reply.status,
            reply.body
        );
        Ok(())
    }

    async fn capture_with_key(&self, key: &str, payload: &Value) -> Result<Reply> {
        self.call_with(
            Method::POST,
            "/documents",
            Some(payload),
            Some(key),
            None,
            None,
            None,
        )
        .await
    }

    async fn get(&self, path: &str) -> Result<Reply> {
        self.call(Method::GET, path, None, None, true).await
    }

    async fn post(&self, path: &str, body: Value, idempotency: Option<&str>) -> Result<Reply> {
        self.call(Method::POST, path, Some(&body), idempotency, true)
            .await
    }

    async fn post_without_auth(&self, path: &str, body: Value) -> Result<Reply> {
        self.call(Method::POST, path, Some(&body), None, false)
            .await
    }

    async fn delete(&self, path: &str) -> Result<Reply> {
        self.call(Method::DELETE, path, None, None, true).await
    }

    async fn get_text(&self, path: &str) -> Result<TextReply> {
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .with_context(|| format!("request {path}"))?;
        let status = response.status();
        let body = response.text().await.context("read the response body")?;
        Ok(TextReply { status, body })
    }

    async fn health(&self) -> Result<Value> {
        let reply = self
            .client
            .get(format!("{}/health", self.base))
            .send()
            .await
            .context("GET /health")?;
        ensure!(
            reply.status().is_success(),
            "GET /health -> {}",
            reply.status()
        );
        reply.json().await.context("decode /health")
    }

    async fn shutdown(&mut self) -> Result<()> {
        #[cfg(unix)]
        {
            let status = Command::new("kill")
                .arg("-TERM")
                .arg(self.child.id().to_string())
                .status()
                .context("send SIGTERM")?;
            ensure!(status.success(), "kill -TERM failed");
        }
        #[cfg(not(unix))]
        self.child.kill().context("kill the service")?;

        let mut exited = false;
        for _ in 0..100 {
            if self.child.try_wait()?.is_some() {
                exited = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        ensure!(
            exited,
            "the service did not exit after SIGTERM\n{}",
            self.log_tail()
        );
        let log = fs::read_to_string(&self.log).context("read the service log")?;
        ensure!(
            log.contains("stopped"),
            "the service did not shut down cleanly\n{log}"
        );
        if self.backend == "sqlite" {
            ensure!(self.db.is_file(), "the SQLite file disappeared");
        }
        Ok(())
    }

    fn log_tail(&self) -> String {
        let log = fs::read_to_string(&self.log).unwrap_or_default();
        let lines: Vec<&str> = log.lines().rev().take(40).collect();
        lines.into_iter().rev().collect::<Vec<_>>().join("\n")
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn results(body: &Value) -> &[Value] {
    body["results"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn results_for(body: &Value, id: &str) -> usize {
    results(body)
        .iter()
        .filter(|hit| hit["document_id"].as_str() == Some(id))
        .count()
}

fn capture_payload(body: &str, key: &str) -> Value {
    json!({
        "title": TITLE,
        "url": SOURCE_URL,
        "source_type": "web",
        "body": body,
        "external_id": SOURCE_URL,
        "idempotency_key": key,
    })
}

async fn wait_for_embeddings(service: &Service) -> Result<(i64, i64)> {
    for _ in 0..120 {
        let health = service.health().await?;
        let embedded = health["counts"]["embedded"].as_i64().unwrap_or(0);
        let chunks = health["counts"]["chunks"].as_i64().unwrap_or(0);
        if chunks > 0 && embedded == chunks {
            return Ok((embedded, chunks));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let health = service.health().await?;
    bail!("chunks were not embedded in time: {health}")
}

async fn prepare_postgres(url: &str, expect: &Expect) -> Result<()> {
    let store = PostgresStore::connect(url, expect)
        .await
        .context("connect to MEM2_E2E_DATABASE_URL")?;
    sqlx::query(
        "TRUNCATE document_tag, chunk_vec, chunk, idempotency, api_key, web_session, document,
                  retention_rule
         RESTART IDENTITY CASCADE",
    )
    .execute(store.pool())
    .await
    .context("truncate the e2e document tables")?;
    sqlx::query("DELETE FROM \"user\" WHERE id <> 1")
        .execute(store.pool())
        .await
        .context("remove e2e users")?;
    sqlx::query("UPDATE \"user\" SET retention_seeded = false")
        .execute(store.pool())
        .await
        .context("reset the starter retention policy")?;
    sqlx::query(
        "INSERT INTO \"sequence\" (name, value) VALUES ('doc', 0)
         ON CONFLICT (name) DO UPDATE SET value = 0",
    )
    .execute(store.pool())
    .await
    .context("reset the document sequence")?;
    Ok(())
}

async fn run_e2e(backend: Backend, embeddings: bool) -> Result<()> {
    let mut service = Service::start(backend, embeddings).await?;

    let health = service.health().await?;
    ensure!(
        health["db_backend"] == service.backend,
        "service reports db_backend={}, expected {}",
        health["db_backend"],
        service.backend
    );
    ensure!(
        health["counts"]["documents"].as_i64().unwrap_or(-1) == 0,
        "the {} database is not empty; e2e needs a fresh database ({health})",
        service.backend
    );
    eprintln!(
        "health: {} answers (backend {})",
        service.base, service.backend
    );

    // ---- auth -------------------------------------------------------------
    let reply = service
        .post_without_auth("/documents", json!({"body": "no token here"}))
        .await?;
    ensure!(
        reply.status == StatusCode::UNAUTHORIZED,
        "unauthenticated POST /documents returned {}, expected 401",
        reply.status
    );
    eprintln!("auth: 401 without a token");

    // ---- API keys ---------------------------------------------------------
    // The browser extension authenticates with a key minted in the web UI. The
    // key is a bearer credential, not a session: it can capture, but it cannot
    // manage keys, and revoking it takes effect on the next request.
    let (cookie, csrf) = service.session().await?;
    let (key_id, key_secret) = service.create_key(&cookie, &csrf, "e2e collector").await?;
    ensure!(
        key_secret.starts_with("mem2_"),
        "the minted key has an unexpected shape: {key_secret}"
    );
    let keyed_payload = json!({
        "title": "Collector key check",
        "url": "https://example.com/collector-key",
        "source_type": "web",
        "body": "A page captured with an API key before the key is revoked.",
    });
    let reply = service
        .capture_with_key(&key_secret, &keyed_payload)
        .await?;
    ensure!(
        reply.status == StatusCode::CREATED,
        "API-key capture returned {}, expected 201: {}",
        reply.status,
        reply.body
    );
    let keyed_id = reply.body["id"]
        .as_str()
        .context("API-key capture returned no id")?
        .to_string();

    let reply = service
        .call_with(
            Method::GET,
            "/api/keys",
            None,
            Some(&key_secret),
            None,
            None,
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::FORBIDDEN,
        "an API key must not list keys: {}",
        reply.status
    );

    // Keep the listing below at one document.
    let reply = service.delete(&format!("/documents/{keyed_id}")).await?;
    ensure!(
        reply.status == StatusCode::NO_CONTENT,
        "deleting the API-key document returned {}",
        reply.status
    );
    service.revoke_key(&cookie, &csrf, &key_id).await?;
    let reply = service
        .capture_with_key(&key_secret, &keyed_payload)
        .await?;
    ensure!(
        reply.status == StatusCode::UNAUTHORIZED,
        "a revoked API key returned {}, expected 401: {}",
        reply.status,
        reply.body
    );
    eprintln!("auth: API key captured, could not manage keys, then 401 after revocation");

    // ---- capture ----------------------------------------------------------
    let reply = service
        .post("/documents", capture_payload(BODY, IDEMPOTENCY_KEY), None)
        .await?;
    ensure!(
        reply.status == StatusCode::CREATED,
        "POST /documents returned {}: {}",
        reply.status,
        reply.body
    );
    let id = reply.body["id"]
        .as_str()
        .context("capture returned no id")?
        .to_string();
    let seq = reply.body["seq"]
        .as_i64()
        .context("capture returned no seq")?;
    ensure!(
        reply.body["status"] == "created",
        "first capture: status={}, expected created",
        reply.body["status"]
    );
    ensure!(
        reply.body["matched_by"] == "none",
        "first capture: matched_by={}, expected none",
        reply.body["matched_by"]
    );
    eprintln!(
        "capture: {id} seq={seq} chunks={} words={}",
        reply.body["chunk_count"], reply.body["word_count"]
    );

    // ---- idempotent replay ------------------------------------------------
    let reply = service
        .post("/documents", capture_payload(BODY, IDEMPOTENCY_KEY), None)
        .await?;
    ensure!(
        reply.status == StatusCode::CREATED,
        "replay returned {}, expected 201: {}",
        reply.status,
        reply.body
    );
    ensure!(
        reply.body["id"] == id,
        "idempotency: replay returned id {}, expected {id}",
        reply.body["id"]
    );
    ensure!(
        reply.body["seq"].as_i64() == Some(seq),
        "idempotency: replay allocated a new seq ({})",
        reply.body["seq"]
    );
    ensure!(
        reply.body["matched_by"] == "idempotency_key",
        "replay: matched_by={}, expected idempotency_key",
        reply.body["matched_by"]
    );
    eprintln!("capture: replay under the same Idempotency-Key returned {id}");

    // ---- identity dedupe -------------------------------------------------
    let reply = service
        .post(
            "/documents",
            json!({"body": BODY, "source_type": "note", "external_id": SOURCE_URL}),
            Some("mem2-e2e-second-key"),
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK,
        "duplicate capture returned {}, expected 200: {}",
        reply.status,
        reply.body
    );
    ensure!(
        reply.body["duplicate"] == true,
        "expected duplicate=true, got {}",
        reply.body
    );
    ensure!(
        reply.body["matched_by"] == "external_id",
        "expected matched_by=external_id, got {}",
        reply.body["matched_by"]
    );
    ensure!(
        reply.body["id"] == id,
        "identity dedupe returned a different id: {}",
        reply.body["id"]
    );
    eprintln!("capture: identical identity deduped by external_id");

    // ---- URL refresh in place --------------------------------------------
    let revised = "The same page, revised: trapezoidal commutation now uses block \
                   commutation with six steps and back-EMF zero crossings for the \
                   sensorless case.";
    let reply = service
        .post(
            "/documents",
            json!({"url": SOURCE_URL, "source_type": "web", "body": revised,
                   "external_id": SOURCE_URL}),
            Some("mem2-e2e-refresh"),
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK,
        "refresh returned {}, expected 200: {}",
        reply.status,
        reply.body
    );
    ensure!(
        reply.body["id"] == id,
        "refresh must keep the id: got {}, expected {id}",
        reply.body["id"]
    );
    ensure!(
        reply.body["status"] == "updated",
        "refresh: status={}, expected updated",
        reply.body["status"]
    );
    ensure!(
        reply.body["matched_by"] == "external_id",
        "refresh: matched_by={}, expected external_id",
        reply.body["matched_by"]
    );
    let seq_second = reply.body["seq"]
        .as_i64()
        .context("refresh returned no seq")?;
    ensure!(
        seq_second != seq,
        "refresh must allocate a new seq: both are {seq}"
    );
    eprintln!("capture: {id} refreshed in place (seq {seq} -> {seq_second})");

    // ---- validation -------------------------------------------------------
    let reply = service
        .post(
            "/documents",
            json!({"body": "some body", "source_type": "telepathy"}),
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::BAD_REQUEST,
        "bad source_type returned {}, expected 400",
        reply.status
    );
    ensure!(
        reply.body["error"] == "bad_request",
        "expected error=bad_request, got {}",
        reply.body
    );
    let reply = service
        .post("/documents", json!({"body": "   \n  "}), None)
        .await?;
    ensure!(
        reply.status == StatusCode::BAD_REQUEST,
        "empty body returned {}, expected 400",
        reply.status
    );

    // ---- text search ------------------------------------------------------
    let reply = service.get("/search?q=brushless+motor&mode=text").await?;
    ensure!(
        reply.status == StatusCode::OK,
        "text search returned {}: {}",
        reply.status,
        reply.body
    );
    ensure!(
        reply.body["mode"] == "text",
        "mode={}, expected text",
        reply.body["mode"]
    );
    ensure!(
        reply.body["degraded"] == false,
        "text search reported degraded=true"
    );
    ensure!(
        results(&reply.body).is_empty(),
        "the replaced body is still searchable: {}",
        reply.body
    );

    let reply = service.get("/search?q=commutation&mode=text").await?;
    ensure!(
        reply.status == StatusCode::OK,
        "text search returned {}: {}",
        reply.status,
        reply.body
    );
    ensure!(
        results_for(&reply.body, &id) == 1,
        "text search: expected 1 hit for {id}, got {}",
        results_for(&reply.body, &id)
    );
    let snippet = results(&reply.body)
        .iter()
        .find(|hit| hit["document_id"].as_str() == Some(&id))
        .and_then(|hit| hit["snippet"].as_str())
        .context("text hit has no snippet")?;
    ensure!(
        snippet.to_lowercase().contains("commutation"),
        "snippet does not contain the match: {snippet}"
    );
    eprintln!(
        "search: text mode found {id} ({} ms)",
        reply.body["took_ms"]
    );

    // ---- optional live embeddings ----------------------------------------
    if embeddings {
        let (embedded, chunks) = wait_for_embeddings(&service).await?;
        eprintln!("embeddings: {embedded}/{chunks} chunks embedded");

        let reply = service
            .get("/search?q=how+does+a+motor+switch+its+windings&mode=semantic")
            .await?;
        ensure!(
            reply.status == StatusCode::OK,
            "semantic search returned {}: {}",
            reply.status,
            reply.body
        );
        ensure!(
            reply.body["degraded"] == false,
            "semantic search reported degraded=true: {}",
            reply.body
        );
        ensure!(
            results_for(&reply.body, &id) >= 1,
            "semantic search did not find {id}: {}",
            reply.body
        );
        let distance = results(&reply.body)
            .iter()
            .find(|hit| hit["document_id"].as_str() == Some(&id))
            .and_then(|hit| hit["distance"].as_f64())
            .context("semantic hit has no cosine distance")?;
        eprintln!("search: semantic mode found {id} (cosine distance {distance})");
    } else {
        let reply = service
            .get("/search?q=how+does+a+motor+switch+its+windings&mode=semantic")
            .await?;
        ensure!(
            reply.status == StatusCode::SERVICE_UNAVAILABLE,
            "semantic search without a key returned {}, expected 503",
            reply.status
        );
        eprintln!("search: semantic mode answers 503 without an API key, as designed");
    }

    // ---- hybrid search ----------------------------------------------------
    let reply = service
        .get("/search?q=commutation&mode=hybrid&limit=5")
        .await?;
    ensure!(
        reply.status == StatusCode::OK,
        "hybrid search returned {}: {}",
        reply.status,
        reply.body
    );
    ensure!(
        results_for(&reply.body, &id) >= 1,
        "hybrid search did not find {id}: {}",
        reply.body
    );
    if embeddings {
        ensure!(
            reply.body["degraded"] == false,
            "hybrid search degraded with a working endpoint: {}",
            reply.body
        );
    } else {
        ensure!(
            reply.body["degraded"] == true,
            "hybrid search should be degraded without a key"
        );
        ensure!(
            reply.body["notes"]
                .as_array()
                .is_some_and(|notes| !notes.is_empty()),
            "a degraded search must explain itself in .notes"
        );
    }
    eprintln!(
        "search: hybrid mode found {id} (degraded={})",
        reply.body["degraded"]
    );

    // ---- filters ----------------------------------------------------------
    let reply = service
        .get("/search?q=commutation&mode=text&source_type=note")
        .await?;
    ensure!(
        results_for(&reply.body, &id) == 0,
        "source_type=note should exclude the web document"
    );
    let reply = service
        .get("/search?q=commutation&mode=text&source_type=web")
        .await?;
    ensure!(
        results_for(&reply.body, &id) == 1,
        "source_type=web should include the document"
    );
    let reply = service
        .get("/search?q=commutation&mode=text&since=2020-01-01&until=2020-12-31")
        .await?;
    ensure!(
        results(&reply.body).is_empty(),
        "a 2020 window must exclude today's capture: {}",
        reply.body
    );
    let reply = service.get("/search?q=qqzplvb+wmotxjk&mode=text").await?;
    ensure!(
        results(&reply.body).is_empty(),
        "a nonsense query must find nothing"
    );
    eprintln!("filters: source_type and since/until behave");

    // ---- discover ---------------------------------------------------------
    let mut discovered = None;
    if embeddings {
        let reply = service
            .post(
                "/discover",
                json!({"query": "brushless motor commutation", "max_results": 2}),
                None,
            )
            .await?;
        ensure!(
            reply.status == StatusCode::OK,
            "POST /discover returned {}: {}",
            reply.status,
            reply.body
        );
        ensure!(
            reply.body["query"] == "brushless motor commutation",
            "discover echoed query={}",
            reply.body["query"]
        );
        let found = reply.body["results"]
            .as_array()
            .context("discover results is not an array")?;
        ensure!(
            !found.is_empty(),
            "discover returned no results: {}",
            reply.body
        );
        let first = &found[0];
        let body = first["content"]
            .as_str()
            .filter(|value| !value.is_empty())
            .context("the first discover result has no content to capture")?;
        let title = first["title"].as_str().unwrap_or("discovered result");
        let url = first["url"].as_str().unwrap_or("");
        let reply = service
            .post(
                "/documents",
                json!({"body": body, "title": title, "url": url, "source_type": "web"}),
                None,
            )
            .await?;
        ensure!(
            reply.status == StatusCode::CREATED || reply.status == StatusCode::OK,
            "capturing a discover result returned {}: {}",
            reply.status,
            reply.body
        );
        let id_discovered = reply.body["id"]
            .as_str()
            .context("the discovered capture returned no id")?
            .to_string();
        eprintln!(
            "discover: {} result(s); captured {id_discovered}",
            found.len()
        );
        discovered = Some(id_discovered);
    } else {
        let reply = service
            .post(
                "/discover",
                json!({"query": "anything", "max_results": 1}),
                None,
            )
            .await?;
        ensure!(
            reply.status == StatusCode::SERVICE_UNAVAILABLE,
            "discover without a key returned {}, expected 503",
            reply.status
        );
        eprintln!("discover: answers 503 without an API key, as designed");
    }

    // ---- tagging and the tag filter --------------------------------------
    if embeddings {
        let mut tagged = None;
        for _ in 0..60 {
            let reply = service.get(&format!("/documents/{id}")).await?;
            if reply.status == StatusCode::OK
                && let Some(tag) = reply.body["tags"]
                    .as_array()
                    .and_then(|tags| tags.iter().find(|tag| tag["kind"] == "topic"))
                    .and_then(|tag| tag["label"].as_str())
            {
                tagged = Some(tag.to_string());
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if let Some(topic) = tagged {
            let reply = service.get("/tags").await?;
            ensure!(
                reply.status == StatusCode::OK,
                "GET /tags returned {}: {}",
                reply.status,
                reply.body
            );
            ensure!(
                reply.body["tags"]
                    .as_array()
                    .is_some_and(|tags| tags.iter().any(|tag| tag["label"] == topic)),
                "GET /tags does not list {topic}: {}",
                reply.body
            );
            let reply = service
                .get(&format!("/search?q=commutation&mode=text&tag={topic}"))
                .await?;
            ensure!(
                results_for(&reply.body, &id) == 1,
                "?tag={topic} did not return {id}: {}",
                reply.body
            );
            let reply = service
                .get("/search?q=commutation&mode=text&tag=definitely-not-a-tag")
                .await?;
            ensure!(
                results(&reply.body).is_empty(),
                "an unknown tag must match nothing: {}",
                reply.body
            );
            eprintln!("tagging: topic={topic}; the tag filter works");
        } else {
            eprintln!(
                "tagging: skipped (no tags within 30s; decisions endpoint may be unavailable)"
            );
        }
    }

    // Remove the discovered document so the listing describes one memory. If it
    // refreshed the fixture instead, it is the same id and there is nothing to
    // delete.
    if let Some(id_discovered) = discovered.filter(|discovered| discovered != &id) {
        let reply = service
            .delete(&format!("/documents/{id_discovered}"))
            .await?;
        ensure!(
            reply.status == StatusCode::NO_CONTENT,
            "deleting the discovered document returned {}",
            reply.status
        );
    }

    // ---- list, get, delete ------------------------------------------------
    let reply = service.get("/documents?limit=10").await?;
    let listed = reply.body["documents"]
        .as_array()
        .context("documents is not an array")?;
    ensure!(
        listed.len() == 1,
        "expected exactly 1 document in the listing: {}",
        reply.body
    );
    ensure!(
        listed[0]["id"].as_str() == Some(&id),
        "listing returned {}, expected {id}",
        listed[0]["id"]
    );

    // A query string carries tag lists as a comma-separated value; the mode is a
    // separate field. Parsing must succeed even when nothing matches.
    let reply = service
        .get("/documents?limit=10&tags=alpha,beta&tag_mode=all")
        .await?;
    ensure!(
        reply.status == StatusCode::OK,
        "GET /documents with tags returned {}: {}",
        reply.status,
        reply.body
    );

    let reply = service.get(&format!("/documents/{id}")).await?;
    ensure!(
        reply.status == StatusCode::OK,
        "GET /documents/{{id}} returned {}",
        reply.status
    );
    ensure!(
        reply.body["source_type"] == "web",
        "document source_type={}",
        reply.body["source_type"]
    );
    ensure!(
        reply.body["url"] == SOURCE_URL,
        "document url={}, expected {SOURCE_URL}",
        reply.body["url"]
    );
    ensure!(
        reply.body["body"]
            .as_str()
            .is_some_and(|body| body.chars().count() > 100),
        "GET /documents/{{id}} must include the body"
    );

    let reply = service.delete(&format!("/documents/{id}")).await?;
    ensure!(
        reply.status == StatusCode::NO_CONTENT,
        "DELETE returned {}, expected 204: {}",
        reply.status,
        reply.body
    );
    let reply = service.get(&format!("/documents/{id}")).await?;
    ensure!(
        reply.status == StatusCode::NOT_FOUND,
        "GET after delete returned {}, expected 404",
        reply.status
    );
    let health = service.health().await?;
    ensure!(
        health["counts"]["documents"].as_i64() == Some(0),
        "document still counted after delete: {health}"
    );
    let reply = service.get("/search?q=commutation&mode=text").await?;
    ensure!(
        results(&reply.body).is_empty(),
        "deleted document is still searchable: {}",
        reply.body
    );
    eprintln!("documents: list, get, delete (and the delete removed it from the index)");

    // ---- requeue ----------------------------------------------------------
    let reply = service.post("/admin/requeue", json!({}), None).await?;
    ensure!(
        reply.status == StatusCode::OK,
        "POST /admin/requeue returned {}: {}",
        reply.status,
        reply.body
    );
    eprintln!("admin: requeued {} chunks", reply.body["requeued_chunks"]);

    // ---- storage tiers ----------------------------------------------------
    let reply = service
        .post(
            "/documents",
            json!({
                "title": "Tier check",
                "url": "https://example.com/tier-check",
                "source_type": "web",
                "body": "A quickly forgotten note about a replaced bicycle chain.",
            }),
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::CREATED,
        "the tier fixture returned {}, expected 201: {}",
        reply.status,
        reply.body
    );
    let tier_id = reply.body["id"]
        .as_str()
        .context("the tier fixture returned no id")?
        .to_string();
    let tier_path = format!("/documents/{tier_id}/tier");

    let reply = service
        .call(
            Method::POST,
            &tier_path,
            Some(&json!({"tier": "stub"})),
            None,
            true,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK && reply.body["storage_tier"] == "stub",
        "moving to stub returned {}: {}",
        reply.status,
        reply.body
    );
    let reply = service.get(&format!("/documents/{tier_id}")).await?;
    ensure!(
        reply.status == StatusCode::OK
            && reply.body["storage_tier"] == "stub"
            && reply.body["body"].is_null(),
        "a stub document still exposes its body: {}",
        reply.body
    );

    let reply = service
        .call(
            Method::POST,
            &tier_path,
            Some(&json!({"tier": "full"})),
            None,
            true,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::BAD_REQUEST,
        "restoring a stub returned {}, expected 400",
        reply.status
    );
    let reply = service
        .call(
            Method::POST,
            &tier_path,
            Some(&json!({"tier": "warm"})),
            None,
            true,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::BAD_REQUEST,
        "an unknown tier returned {}, expected 400",
        reply.status
    );
    eprintln!("tiers: ladder moves and refusals enforced");

    // ---- retention rules --------------------------------------------------
    // Session-only, like key management: a leaked collector key must not be able
    // to rewrite archive-wide retention.
    let reply = service
        .call_with(
            Method::GET,
            "/api/retention",
            None,
            None,
            Some(&cookie),
            None,
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK
            && reply.body["rules"]
                .as_array()
                .is_some_and(|rules| rules.len() == 3),
        "a new account should start with the ephemeral policy, got {}: {}",
        reply.status,
        reply.body
    );
    ensure!(
        reply.body["rules"][0]["filters"]["tags"] == json!(["ephemeral"]),
        "the default policy should match the ephemeral tag: {}",
        reply.body
    );
    let rules = json!({
        "rules": [{
            "name": "a year of reference",
            "after_days": 365,
            "target_tier": "archived",
            "filters": {"tags": ["reference", "manual"], "tag_mode": "all"},
            "enabled": true
        }]
    });
    let reply = service
        .call_with(
            Method::PUT,
            "/api/retention",
            Some(&rules),
            None,
            Some(&cookie),
            Some(&csrf),
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK,
        "PUT /api/retention returned {}: {}",
        reply.status,
        reply.body
    );
    ensure!(
        reply.body["rules"][0]["target_tier"] == "archived"
            && reply.body["rules"][0]["filters"]["tags"] == json!(["reference", "manual"])
            && reply.body["rules"][0]["filters"]["tag_mode"] == "all",
        "the stored rule does not round-trip: {}",
        reply.body
    );
    let reply = service
        .call_with(
            Method::GET,
            "/api/retention",
            None,
            None,
            Some(&cookie),
            None,
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK
            && reply.body["rules"]
                .as_array()
                .is_some_and(|r| !r.is_empty()),
        "GET /api/retention returned {}: {}",
        reply.status,
        reply.body
    );
    let reply = service
        .call_with(
            Method::POST,
            "/api/retention/apply?dry_run=1",
            Some(&json!({})),
            None,
            Some(&cookie),
            Some(&csrf),
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK && reply.body["dry_run"] == true,
        "a dry run returned {}: {}",
        reply.status,
        reply.body
    );
    let reply = service
        .call_with(
            Method::PUT,
            "/api/retention",
            Some(&json!({"rules": []})),
            None,
            Some(&cookie),
            Some(&csrf),
            None,
        )
        .await?;
    ensure!(
        reply.status == StatusCode::OK
            && reply.body["rules"].as_array().is_some_and(|r| r.is_empty()),
        "clearing the rule list returned {}: {}",
        reply.status,
        reply.body
    );
    eprintln!("retention: rules round-trip and a dry run leaves the archive alone");

    // ---- the UI -----------------------------------------------------------
    let index = service.get_text("/").await?;
    ensure!(
        index.status == StatusCode::OK,
        "GET / returned {}",
        index.status
    );
    ensure!(
        index.body.contains("content=\"true\""),
        "index.html did not get the token-required flag injected"
    );
    ensure!(
        !index.body.contains("__TOKEN_REQUIRED__"),
        "the placeholder survived into the response"
    );
    // A client-side route is served the SPA shell, so a reload or deep link works.
    let deep = service.get_text("/document/some-id").await?;
    ensure!(
        deep.status == StatusCode::OK,
        "/document/some-id returned {}",
        deep.status
    );
    ensure!(
        deep.body.contains("MEM2_TOKEN_REQUIRED"),
        "the SPA shell on a deep link did not get the token flag"
    );
    eprintln!("ui: SPA shell served for the index and client-side routes");

    // ---- unknown route ----------------------------------------------------
    let reply = service.get("/api/nope").await?;
    ensure!(
        reply.status == StatusCode::NOT_FOUND,
        "unknown API route returned {}, expected 404",
        reply.status
    );
    let reply = service.get("/_app/nope.js").await?;
    ensure!(
        reply.status == StatusCode::NOT_FOUND,
        "missing asset returned {}, expected 404",
        reply.status
    );

    service.shutdown().await?;
    eprintln!(
        "shutdown: clean; {} backend, {} listen line(s)",
        service.backend,
        fs::read_to_string(&service.log)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("listening"))
            .count()
    );
    Ok(())
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("build a Tokio runtime")
}

fn live_embeddings() -> Result<bool> {
    // The binary loads `.env` itself; loading it here too makes an explicit
    // `MEM2_E2E_EMBEDDINGS=1` behave the same for the test harness. Cargo runs
    // the SQLite and Postgres tests in parallel, so load it exactly once:
    // mutating the process environment from two threads at once is not safe.
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = dotenvy::dotenv();
    });
    if std::env::var("MEM2_E2E_EMBEDDINGS")
        .map(|value| value != "1")
        .unwrap_or(true)
    {
        return Ok(false);
    }
    ensure!(
        std::env::var("OPENAI_API_KEY").is_ok_and(|value| !value.trim().is_empty()),
        "MEM2_E2E_EMBEDDINGS=1 requires OPENAI_API_KEY"
    );
    Ok(true)
}

#[test]
fn the_binary_satisfies_the_api_contract_on_sqlite() -> Result<()> {
    let embeddings = live_embeddings()?;
    runtime()?.block_on(run_e2e(Backend::Sqlite, embeddings))
}

#[test]
fn the_binary_satisfies_the_api_contract_on_postgres() -> Result<()> {
    let Ok(url) = std::env::var("MEM2_E2E_DATABASE_URL") else {
        eprintln!("MEM2_E2E_DATABASE_URL is not set; skipping the Postgres e2e run");
        return Ok(());
    };
    let embeddings = live_embeddings()?;
    runtime()?.block_on(run_e2e(Backend::Postgres(url), embeddings))
}
