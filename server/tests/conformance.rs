//! The same storage contract, exercised against every backend.
//!
//! SQLite always runs. Postgres runs when `MEM2_TEST_POSTGRES` points at a
//! disposable database; it truncates the document tables first. Keeping the body
//! shared is the point: a backend that drifts from the contract fails the same
//! assertions, not a private copy of them.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use mem2::capture::{self, Request};
use mem2::config::Config;
use mem2::persistence::Store;
use mem2::postgres::PostgresStore;
use mem2::schema::Expect;
use mem2::search::{Filters, SearchQuery, SearchRequest};
use mem2::sqlite::{self, SqliteStore, open_in_memory};
use mem2::store::{MatchedBy, Tag};
use mem2::taxonomy::{self, TagVariant};
use mem2::vec;

const MODEL: &str = "test-model";
const DIM: usize = 4;

fn config() -> Arc<Config> {
    Arc::new(
        Config::from_lookup(|key| {
            [
                ("MEM2_TOKEN", "conformance-token-1234"),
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

fn prepared(
    body: &str,
    url: &str,
    external_id: Option<&str>,
    key: Option<&str>,
) -> capture::Prepared {
    capture::prepare(
        &config(),
        &Request {
            body: body.to_string(),
            title: Some("Conformance".into()),
            url: Some(url.to_string()),
            source_type: Some("web".into()),
            external_id: external_id.map(str::to_string),
            processing: None,
            idempotency_key: key.map(str::to_string),
        },
    )
    .unwrap()
}

fn request(q: &str) -> SearchRequest {
    SearchRequest::parse(
        SearchQuery {
            q: q.to_string(),
            ..SearchQuery::default()
        },
        config().max_query_chars,
    )
    .unwrap()
}

fn prepared_verbatim(body: &str, external_id: &str, url: &str) -> capture::Prepared {
    capture::prepare(
        &config(),
        &Request {
            body: body.to_string(),
            title: Some("Conformance settings".into()),
            url: Some(url.to_string()),
            source_type: Some("other".into()),
            external_id: Some(external_id.to_string()),
            processing: Some("verbatim".into()),
            idempotency_key: None,
        },
    )
    .unwrap()
}

/// The contract every backend has to satisfy.
async fn conformance(store: Arc<dyn Store>) -> Result<()> {
    let cfg = config();
    let alice = store
        .ensure_user("test".into(), "alice".into(), "Alice".into())
        .await?;
    let bob = store
        .ensure_user("test".into(), "bob".into(), "Bob".into())
        .await?;
    assert_ne!(alice.id, bob.id);

    let first = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "A brushless motor uses electronic commutation instead of brushes.",
                "https://example.test/motor",
                Some("page:motor"),
                Some("conformance-key-1"),
            ),
        )
        .await?;
    assert_eq!(first.result.status, "created");
    assert_eq!(first.result.matched_by, MatchedBy::None);
    assert!(!first.chunks.is_empty());

    // Idempotency replay returns the same document and does no new work.
    let replay = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "A brushless motor uses electronic commutation instead of brushes.",
                "https://example.test/motor",
                Some("page:motor"),
                Some("conformance-key-1"),
            ),
        )
        .await?;
    assert_eq!(replay.result.id, first.result.id);
    assert_eq!(replay.result.matched_by, MatchedBy::IdempotencyKey);
    assert!(replay.chunks.is_empty());

    // Re-capturing under the same key without an idempotency key is a duplicate,
    // matched by the client identity rather than a replay.
    let duplicate = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "A brushless motor uses electronic commutation instead of brushes.",
                "https://example.test/motor",
                Some("page:motor"),
                None,
            ),
        )
        .await?;
    assert_eq!(duplicate.result.id, first.result.id);
    assert_eq!(duplicate.result.matched_by, MatchedBy::ExternalId);
    assert_eq!(duplicate.result.status, "duplicate");

    // Tenant isolation.
    assert!(
        store
            .get_document(bob.id, first.result.id.clone())
            .await?
            .is_none()
    );
    assert_eq!(
        store
            .list_documents(alice.id, 50, 0, Default::default())
            .await?
            .len(),
        1
    );
    assert!(
        store
            .list_documents(bob.id, 50, 0, Default::default())
            .await?
            .is_empty()
    );

    // Text search sees the chunk, and search is scoped to the owner.
    let hits = store.text_search(alice.id, request("commutation")).await?;
    let hits = hits.expect("a usable text query");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].seq, first.result.seq);
    assert!(hits[0].snippet.to_lowercase().contains("commutation"));
    assert!(
        store
            .text_search(bob.id, request("commutation"))
            .await?
            .unwrap_or_default()
            .is_empty()
    );

    // Queue: a claim is exclusive, and every claimed chunk can be embedded once.
    let claimed = store.claim_chunks(100).await?;
    assert_eq!(claimed.len(), first.chunks.len());
    store.mark_running(claimed.clone()).await?;
    assert!(
        store.claim_chunks(100).await?.is_empty(),
        "running chunks cannot be claimed twice"
    );
    let vector = vec::quantize(&[1.0, 0.0, 0.0, 0.0]);
    for chunk in &claimed {
        assert!(store.finish_chunk(chunk.clone(), vector.clone()).await?);
    }
    let vectors = store
        .vector_search(alice.id, vector.clone(), 100, None)
        .await?;
    assert_eq!(vectors.len(), claimed.len());
    assert!(
        store
            .vector_search(bob.id, vector, 100, None)
            .await?
            .is_empty()
    );

    let counts = store.counts().await?;
    assert_eq!(counts.documents, 1);
    assert_eq!(counts.chunks as usize, first.chunks.len());
    assert_eq!(counts.embedded as usize, claimed.len());
    assert_eq!(counts.pending, 0);

    // Tags: the body-hash guard rejects a write for a document that changed
    // underneath the worker, and a requeue lets the next attempt succeed.
    let tag_claim = store.claim_tags(1).await?;
    let pending = tag_claim.first().expect("one untagged document");
    assert!(
        !store
            .finish_tags(
                pending.document_id.clone(),
                "not-the-claimed-hash".into(),
                vec![Tag {
                    kind: "topic".into(),
                    label: "technology".into(),
                }],
            )
            .await?
    );
    store.reset_running_tags().await?;
    let tag_claim = store.claim_tags(1).await?;
    let pending = tag_claim.first().expect("the failed claim is retried");
    assert!(
        store
            .finish_tags(
                pending.document_id.clone(),
                pending.body_hash.clone(),
                vec![Tag {
                    kind: "topic".into(),
                    label: "technology".into(),
                }],
            )
            .await?
    );
    let tags = store
        .tags_for(alice.id, vec![first.result.id.clone()])
        .await?;
    assert_eq!(
        tags.get(&first.result.id).map(Vec::as_slice),
        Some(
            [Tag {
                kind: "topic".into(),
                label: "technology".into()
            }]
            .as_slice()
        )
    );
    assert_eq!(store.list_tags(alice.id).await?.len(), 1);

    // The taxonomy is per user: both start from the configured defaults, and
    // one user's edits do not leak into the other's list.
    let defaults = taxonomy::default_tag_kinds(&cfg.topics);
    let alice_kinds = store.list_tag_kinds(alice.id, defaults.clone()).await?;
    assert!(alice_kinds.len() >= 2);
    let bob_kinds = store.list_tag_kinds(bob.id, defaults.clone()).await?;
    assert_eq!(alice_kinds, bob_kinds);
    let mut custom = defaults.clone();
    custom[0].variants = vec![
        TagVariant {
            label: "rust".into(),
            description: "systems".into(),
        },
        TagVariant {
            label: "cooking".into(),
            description: "food".into(),
        },
    ];
    let replaced = store.replace_tag_kinds(alice.id, custom).await?;
    assert_eq!(replaced[0].variants[0].label, "rust");
    let bob_kinds = store.list_tag_kinds(bob.id, defaults).await?;
    assert!(
        bob_kinds[0]
            .variants
            .iter()
            .any(|variant| variant.label == "technology")
    );
    assert!(
        !bob_kinds[0]
            .variants
            .iter()
            .any(|variant| variant.label == "rust")
    );

    // A keyed refresh replaces the body and allocates a new `seq`.
    let refreshed = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "The revision explains sensorless commutation with a different sentence.",
                "https://example.test/motor",
                Some("page:motor"),
                None,
            ),
        )
        .await?;
    assert_eq!(refreshed.result.id, first.result.id);
    assert_eq!(refreshed.result.status, "updated");
    assert_eq!(refreshed.result.matched_by, MatchedBy::ExternalId);
    assert!(refreshed.result.seq > first.result.seq);
    assert!(
        !store
            .tags_for(alice.id, vec![first.result.id.clone()])
            .await?
            .contains_key(&first.result.id),
        "a recapture clears every label from the old body"
    );

    // The next tagging pass writes the new labels.
    let tag_claim = store.claim_tags(1).await?;
    let pending = tag_claim
        .first()
        .expect("the refreshed document needs tags");
    assert!(
        store
            .finish_tags(
                pending.document_id.clone(),
                pending.body_hash.clone(),
                vec![Tag {
                    kind: "topic".into(),
                    label: "engineering".into(),
                }],
            )
            .await?
    );
    let tags = store
        .tags_for(alice.id, vec![first.result.id.clone()])
        .await?
        .remove(&first.result.id)
        .expect("the document still has tags");
    assert_eq!(
        tags,
        vec![Tag {
            kind: "topic".into(),
            label: "engineering".into()
        }]
    );

    let old = store.text_search(alice.id, request("brushless")).await?;
    assert!(old.unwrap_or_default().is_empty(), "old text is gone");
    let new = store
        .text_search(alice.id, request("sensorless"))
        .await?
        .expect("a usable text query");
    assert_eq!(new[0].seq, refreshed.result.seq);

    // Embed the refreshed chunks, then requeue clears their vectors and returns
    // them to the pending queue.
    let refreshed_claimed = store.claim_chunks(100).await?;
    assert_eq!(refreshed_claimed.len(), refreshed.chunks.len());
    store.mark_running(refreshed_claimed.clone()).await?;
    for chunk in &refreshed_claimed {
        store
            .finish_chunk(chunk.clone(), vec::quantize(&[0.0, 1.0, 0.0, 0.0]))
            .await?;
    }
    assert_eq!(
        store.counts().await?.embedded as usize,
        refreshed_claimed.len()
    );
    let requeued = store.requeue_user(alice.id).await?;
    assert_eq!(requeued, refreshed.chunks.len());
    assert_eq!(store.counts().await?.embedded, 0);
    assert!(
        store
            .vector_search(alice.id, vec::quantize(&[1.0, 0.0, 0.0, 0.0]), 10, None)
            .await?
            .is_empty()
    );

    // Delete removes the document and its queue work for that user only.
    assert!(
        store
            .delete_document(alice.id, first.result.id.clone())
            .await?
            .is_some()
    );
    assert!(
        store
            .get_document(alice.id, first.result.id)
            .await?
            .is_none()
    );
    assert_eq!(store.counts().await?.documents, 0);

    // Bulk delete empties only the caller's archive, including its derived rows.
    let alice_second = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "A second memory that belongs to Alice alone.",
                "https://example.test/alice",
                None,
                None,
            ),
        )
        .await?;
    let bob_first = store
        .capture(
            cfg.clone(),
            bob.id,
            prepared(
                "Bob keeps his own memory when Alice clears hers.",
                "https://example.test/bob",
                None,
                None,
            ),
        )
        .await?;
    assert_eq!(store.delete_all_documents(alice.id).await?, 1);
    assert!(
        store
            .get_document(alice.id, alice_second.result.id)
            .await?
            .is_none()
    );
    assert!(
        store
            .get_document(bob.id, bob_first.result.id.clone())
            .await?
            .is_some()
    );
    assert_eq!(store.counts().await?.documents, 1);
    assert!(
        store
            .text_search(alice.id, request("Alice"))
            .await?
            .unwrap_or_default()
            .is_empty(),
        "bulk delete removes the FTS row too"
    );
    assert_eq!(store.delete_all_documents(bob.id).await?, 1);
    assert_eq!(store.counts().await?.documents, 0);

    // Sessions are opaque, hashed at rest, bound to one user, and deletable.
    let session = store
        .create_session(
            alice.id,
            Duration::from_secs(3_600),
            Duration::from_secs(7_200),
            "credential-fingerprint".to_string(),
        )
        .await?;
    assert_eq!(session.id.len(), 64);
    assert_eq!(session.csrf.len(), 64);
    let live = store
        .session_record(session.id.clone(), Duration::from_secs(3_600))
        .await?
        .expect("the new session is live");
    assert_eq!(live.user.id, alice.id);
    assert_eq!(live.csrf_hash, mem2::store::hash_secret(&session.csrf));
    assert_eq!(live.auth_fingerprint, "credential-fingerprint");

    let rotated = store
        .rotate_session_csrf(session.id.clone())
        .await?
        .expect("a live session rotates");
    assert_ne!(rotated, session.csrf);
    let live = store
        .session_record(session.id.clone(), Duration::from_secs(3_600))
        .await?
        .expect("the session survives rotation");
    assert_eq!(live.csrf_hash, mem2::store::hash_secret(&rotated));

    assert!(store.delete_session(session.id.clone()).await?);
    assert!(
        store
            .session_record(session.id, Duration::from_secs(3_600))
            .await?
            .is_none()
    );

    // Verbatim captures store exact bytes and derive no search surface. Both
    // backends must agree, because a settings client relies on this.
    let settings_body = "{\n  \"theme\":   \"dark\",\n  \"sync\": true\n}\n";
    let verbatim = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared_verbatim(
                settings_body,
                "conformance/settings",
                "chrome-extension://abc/options.html",
            ),
        )
        .await?;
    assert_eq!(verbatim.result.status, "created");
    assert_eq!(verbatim.result.chunk_count, 0);
    assert_eq!(verbatim.result.word_count, 0);
    assert!(verbatim.result.embedded, "0 of 0 chunks is embedded");
    assert!(verbatim.chunks.is_empty());

    let stored = store
        .get_document(alice.id, verbatim.result.id.clone())
        .await?
        .expect("the verbatim document is stored");
    assert_eq!(stored.body, settings_body);
    assert_eq!(stored.external_id.as_deref(), Some("conformance/settings"));
    assert_eq!(stored.domain, None);

    let by_key = store
        .list_documents(
            alice.id,
            10,
            0,
            Filters {
                external_id: Some("conformance/settings".into()),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(by_key.len(), 1);
    assert_eq!(by_key[0].id, verbatim.result.id);
    assert!(
        store
            .text_search(alice.id, request("theme"))
            .await?
            .unwrap_or_default()
            .is_empty(),
        "verbatim text must not enter full-text search"
    );

    let changed = "{\"theme\":\"light\"}";
    let updated = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared_verbatim(
                changed,
                "conformance/settings",
                "chrome-extension://abc/options.html",
            ),
        )
        .await?;
    assert_eq!(updated.result.id, verbatim.result.id);
    assert_eq!(updated.result.status, "updated");
    assert_eq!(updated.result.matched_by, MatchedBy::ExternalId);
    assert_eq!(updated.result.chunk_count, 0);
    let stored = store
        .get_document(alice.id, verbatim.result.id)
        .await?
        .expect("the refreshed verbatim document is stored");
    assert_eq!(stored.body, changed);

    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn sqlite_satisfies_the_store_contract() {
    let expect = Expect::new(MODEL, DIM as i64);
    let db = sqlite::shared(open_in_memory(&expect).unwrap());
    conformance(Arc::new(SqliteStore::new(db)))
        .await
        .expect("sqlite conformance");
}

#[tokio::test(flavor = "current_thread")]
async fn postgres_satisfies_the_store_contract() {
    let Ok(url) = std::env::var("MEM2_TEST_POSTGRES") else {
        eprintln!("MEM2_TEST_POSTGRES is not set; skipping the Postgres conformance run");
        return;
    };
    let expect = Expect::new(MODEL, DIM as i64);
    let store = PostgresStore::connect(&url, &expect)
        .await
        .expect("connect to MEM2_TEST_POSTGRES");
    // Leave the migrations, `meta`, the default user and the `sequence` row in
    // place; only the document data is disposable.
    sqlx::query(
        "TRUNCATE document_tag, chunk_vec, chunk, idempotency, api_key, web_session, document
         RESTART IDENTITY CASCADE",
    )
    .execute(store.pool())
    .await
    .expect("truncate document tables");
    sqlx::query("DELETE FROM \"user\" WHERE id <> 1")
        .execute(store.pool())
        .await
        .expect("remove test users");
    sqlx::query("UPDATE \"sequence\" SET value = 0 WHERE name = 'doc'")
        .execute(store.pool())
        .await
        .expect("reset the document sequence");
    conformance(Arc::new(store))
        .await
        .expect("postgres conformance");
}
