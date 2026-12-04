//! End-to-end `migrate-db`: populate SQLite through the normal `Store` API,
//! copy it, and read the result back through the Postgres backend.
//!
//! Gated on `MEM2_TEST_POSTGRES_MIGRATE`, which must point at a disposable
//! database (the test forces a clean target). Kept separate from
//! `MEM2_TEST_POSTGRES` so the conformance and migration runs cannot truncate
//! each other's tables when Cargo runs test binaries in parallel.

use std::sync::Arc;

use anyhow::Result;
use mem2::capture::{self, Request};
use mem2::config::Config;
use mem2::migrate::{self, Expect};
use mem2::migrate_db::{self, Options};
use mem2::persistence::{SqliteStore, Store, TextIndex};
use mem2::postgres::PostgresStore;
use mem2::store::Tag;

const MODEL: &str = "migrate-test-model";
const DIM: usize = 4;

fn config() -> Arc<Config> {
    Arc::new(
        Config::from_lookup(|key| {
            [
                ("MEM2_TOKEN", "migrate-test-token-1234"),
                ("EMBED_MODEL", MODEL),
                ("EMBED_DIM", "4"),
            ]
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| (*value).to_string())
        })
        .unwrap(),
    )
}

fn prepared(body: &str, url: &str, key: Option<&str>) -> capture::Prepared {
    capture::prepare(
        &config(),
        &Request {
            body: body.to_string(),
            title: Some("Migration fixture".into()),
            url: Some(url.to_string()),
            source_type: Some("web".into()),
            idempotency_key: key.map(str::to_string),
        },
    )
    .unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn sqlite_rows_survive_a_copy_to_postgres() -> Result<()> {
    let Ok(url) = std::env::var("MEM2_TEST_POSTGRES_MIGRATE") else {
        eprintln!("MEM2_TEST_POSTGRES_MIGRATE is not set; skipping migrate-db");
        return Ok(());
    };
    let expect = Expect::new(MODEL, DIM as i64);
    let path = std::env::temp_dir().join(format!("mem2-migrate-{}.db", uuid::Uuid::now_v7()));
    let cfg = config();

    // Populate SQLite through the same `Store` calls production uses, including
    // the tables that only exist after a replay/tag/key operation.
    {
        let sqlite = migrate::shared(migrate::open(path.to_str().unwrap(), &expect)?);
        let store = SqliteStore::new(sqlite);
        let alice = store
            .ensure_user("test".into(), "alice".into(), "Alice".into())
            .await?;
        let first = store
            .capture(
                cfg.clone(),
                alice.id,
                prepared(
                    "A brushless motor uses electronic commutation instead of brushes.",
                    "https://example.test/motor",
                    Some("migrate-key-1"),
                ),
            )
            .await?;
        // Replay so there is an idempotency row to copy.
        store
            .capture(
                cfg.clone(),
                alice.id,
                prepared(
                    "A brushless motor uses electronic commutation instead of brushes.",
                    "https://example.test/motor",
                    Some("migrate-key-1"),
                ),
            )
            .await?;

        let claimed = store.claim_chunks(100).await?;
        store.mark_running(claimed.clone()).await?;
        for chunk in &claimed {
            store
                .finish_chunk(chunk.clone(), mem2::vec::quantize(&[1.0, 0.0, 0.0, 0.0]))
                .await?;
        }
        let tag = store.claim_tags(1).await?.remove(0);
        assert!(
            store
                .finish_tags(
                    tag.document_id.clone(),
                    tag.body_hash.clone(),
                    vec![Tag {
                        kind: "topic".into(),
                        label: "technology".into(),
                    }],
                )
                .await?
        );
        let key = store.create_api_key(alice.id, "laptop".into()).await?;
        assert!(key.secret.starts_with("mem2_"));
        assert_eq!(store.list_api_keys(alice.id).await?.len(), 1);
        assert!(
            store
                .get_document(alice.id, first.result.id)
                .await?
                .is_some()
        );
    }

    let report = migrate_db::run(&Options {
        from: path.clone(),
        to: url,
        expect: expect.clone(),
        force: true,
    })
    .await?;
    assert_eq!(report.documents, 1);
    assert_eq!(report.chunks, 1);
    assert_eq!(report.vectors, 1);
    assert_eq!(report.tags, 1);
    assert_eq!(report.api_keys, 1);
    assert_eq!(report.idempotency, 1);

    // Read back through the target backend, not through SQL.
    let postgres =
        PostgresStore::connect(&std::env::var("MEM2_TEST_POSTGRES_MIGRATE")?, &expect).await?;
    let alice = postgres
        .ensure_user("test".into(), "alice".into(), "Alice".into())
        .await?;
    let docs = postgres.list_documents(alice.id, 10, 0, None, None).await?;
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].tags.len(), 1);
    assert_eq!(postgres.list_api_keys(alice.id).await?.len(), 1);
    assert_eq!(postgres.counts().await?.embedded, 1);
    let hits = postgres
        .text_search(
            alice.id,
            mem2::search::SearchRequest::parse(
                mem2::search::SearchQuery {
                    q: "commutation".into(),
                    ..Default::default()
                },
                cfg.max_query_chars,
            )
            .unwrap(),
        )
        .await?
        .unwrap();
    assert_eq!(hits.len(), 1);

    let _ = std::fs::remove_file(path);
    Ok(())
}
