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
use mem2::search::{Filters, MAX_RELATED_DISTANCE, SearchQuery, SearchRequest, related};
use mem2::sqlite::{self, SqliteStore, open_in_memory};
use mem2::store::{Category, CategoryCount, JOB_CATEGORIZE, JOB_SUMMARY, MatchedBy};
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
            quality: None,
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
            quality: None,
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

    // Consolidation policy is per user and seeded at creation: both users
    // start from the built-in default, stored as a real row.
    let seeded = serde_json::to_string(&mem2::policy::default_pipeline())?;
    assert_eq!(
        store.consolidation_pipeline(alice.id).await?.as_deref(),
        Some(seeded.as_str())
    );
    assert_eq!(
        store.consolidation_pipeline(bob.id).await?.as_deref(),
        Some(seeded.as_str())
    );
    store
        .save_consolidation_pipeline(alice.id, seeded.clone())
        .await?;
    assert_eq!(
        store.consolidation_pipeline(alice.id).await?.as_deref(),
        Some(seeded.as_str())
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

    // Summaries use the same queue under their own kind, with the same body-hash
    // guard, and the accepted answer lands on the document row.
    let summary_claim = store.claim_jobs(JOB_SUMMARY.to_string(), 1).await?;
    let pending = summary_claim.first().expect("one unsummarised document");
    assert!(
        !store
            .finish_summary(
                pending.document_id.clone(),
                "not-the-claimed-hash".into(),
                "Wrong summary.".into(),
            )
            .await?
    );
    store.reset_running_jobs().await?;
    let summary_claim = store.claim_jobs(JOB_SUMMARY.to_string(), 1).await?;
    let pending = summary_claim.first().expect("the failed claim is retried");
    assert!(
        store
            .finish_summary(
                pending.document_id.clone(),
                pending.body_hash.clone(),
                "A note about sensorless motor control.".into(),
            )
            .await?
    );
    let doc = store
        .get_document(alice.id, first.result.id.clone())
        .await?
        .expect("the summarised document");
    assert_eq!(
        doc.summary.as_deref(),
        Some("A note about sensorless motor control.")
    );

    // Categories ride the same queue under their own kind, with the same
    // body-hash guard, and the accepted labels land on document reads and
    // narrow listings alike.
    let cat_claim = store.claim_jobs(JOB_CATEGORIZE.to_string(), 1).await?;
    let pending = cat_claim.first().expect("one uncategorized document");
    assert!(
        !store
            .finish_categories(
                pending.document_id.clone(),
                "not-the-claimed-hash".into(),
                vec![Category {
                    kind: "topic".into(),
                    label: "technology".into(),
                }],
            )
            .await?
    );
    store.reset_running_jobs().await?;
    let cat_claim = store.claim_jobs(JOB_CATEGORIZE.to_string(), 1).await?;
    let pending = cat_claim.first().expect("the failed claim is retried");
    let labels = vec![
        Category {
            kind: "topic".into(),
            label: "technology".into(),
        },
        Category {
            kind: "durability".into(),
            label: "evergreen".into(),
        },
    ];
    assert!(
        store
            .finish_categories(
                pending.document_id.clone(),
                pending.body_hash.clone(),
                labels.clone(),
            )
            .await?
    );
    let doc = store
        .get_document(alice.id, first.result.id.clone())
        .await?
        .expect("the categorized document");
    let mut stored = doc.categories.clone();
    stored.sort_by(|a, b| a.kind.cmp(&b.kind));
    let mut wanted = labels;
    wanted.sort_by(|a, b| a.kind.cmp(&b.kind));
    assert_eq!(stored, wanted);
    let matching = store
        .list_documents(
            alice.id,
            10,
            0,
            Filters {
                categories: vec![Category {
                    kind: "durability".into(),
                    label: "evergreen".into(),
                }],
                ..Filters::default()
            },
        )
        .await?;
    assert_eq!(
        matching.len(),
        1,
        "the category filter selects the document"
    );
    let excluding = store
        .list_documents(
            alice.id,
            10,
            0,
            Filters {
                categories: vec![Category {
                    kind: "durability".into(),
                    label: "ephemeral".into(),
                }],
                ..Filters::default()
            },
        )
        .await?;
    assert!(excluding.is_empty(), "an unmatched label selects nothing");
    let counts = store.category_counts(alice.id).await?;
    assert_eq!(
        counts,
        vec![
            CategoryCount {
                kind: "durability".into(),
                label: "evergreen".into(),
                count: 1,
            },
            CategoryCount {
                kind: "topic".into(),
                label: "technology".into(),
                count: 1,
            },
        ],
        "counts list exactly the used labels"
    );
    assert!(
        store.category_counts(bob.id).await?.is_empty(),
        "counts are scoped to the owner"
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
    assert_eq!(
        store
            .get_document(alice.id, first.result.id.clone())
            .await?
            .expect("the refreshed document")
            .summary,
        None,
        "a recapture clears the summary of the old body"
    );
    assert!(
        store
            .get_document(alice.id, first.result.id.clone())
            .await?
            .expect("the refreshed document")
            .categories
            .is_empty(),
        "a recapture clears the categories of the old body"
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

    // A stale expected seq (a re-capture superseded the claimed row) deletes
    // nothing, while the row's current seq deletes it (the worker's guard).
    assert!(
        store
            .delete_document(
                alice.id,
                first.result.id.clone(),
                Some(refreshed.result.seq + 1),
            )
            .await?
            .is_none()
    );
    assert!(
        store
            .get_document(alice.id, first.result.id.clone())
            .await?
            .is_some()
    );

    // Delete removes the document and its queue work for that user only.
    assert!(
        store
            .delete_document(
                alice.id,
                first.result.id.clone(),
                Some(refreshed.result.seq)
            )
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

    // Related documents: a document's stored chunk vectors are the queries,
    // so the lookup needs no embedding call and stays scoped to the owner.
    // Alice's close pair relates; her orthogonal third document does not,
    // and Bob's identical-direction document never crosses over.
    let alice_close = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "Alice on brushless motor commutation timing.",
                "https://example.test/related-a",
                Some("page:related-a"),
                None,
            ),
        )
        .await?;
    embed_pending(&*store, vec::quantize(&[1.0, 0.0, 0.0, 0.0])).await?;
    let alice_near = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "Alice again on motor controllers and halls.",
                "https://example.test/related-b",
                Some("page:related-b"),
                None,
            ),
        )
        .await?;
    embed_pending(&*store, vec::quantize(&[0.9, 0.1, 0.0, 0.0])).await?;
    let alice_far = store
        .capture(
            cfg.clone(),
            alice.id,
            prepared(
                "Alice on sourdough ferment schedules.",
                "https://example.test/related-c",
                Some("page:related-c"),
                None,
            ),
        )
        .await?;
    embed_pending(&*store, vec::quantize(&[0.0, 1.0, 0.0, 0.0])).await?;
    let bob_twin = store
        .capture(
            cfg.clone(),
            bob.id,
            prepared(
                "Bob on the same motor topic.",
                "https://example.test/related-d",
                Some("page:related-d"),
                None,
            ),
        )
        .await?;
    embed_pending(&*store, vec::quantize(&[1.0, 0.0, 0.0, 0.0])).await?;

    let stored_vectors = store
        .document_vectors(alice.id, alice_close.result.seq)
        .await?;
    assert_eq!(
        stored_vectors.len(),
        alice_close.chunks.len(),
        "every embedded chunk contributes its vector"
    );
    assert!(
        stored_vectors
            .iter()
            .all(|vector| vector == &vec::quantize(&[1.0, 0.0, 0.0, 0.0])),
        "stored vectors round-trip on both backends: {stored_vectors:?}"
    );

    let neighbours = related(&*store, alice.id, alice_close.result.seq, 5).await?;
    assert_eq!(
        neighbours.len(),
        1,
        "only the close document relates: {neighbours:?}"
    );
    assert_eq!(neighbours[0].document_id, alice_near.result.id);
    assert!(
        neighbours[0].distance.unwrap_or(f64::INFINITY) < MAX_RELATED_DISTANCE,
        "within the related threshold: {neighbours:?}"
    );
    assert!(
        related(&*store, alice.id, alice_far.result.seq, 5)
            .await?
            .is_empty(),
        "an orthogonal document relates to nothing"
    );
    assert!(
        related(&*store, bob.id, bob_twin.result.seq, 5)
            .await?
            .is_empty(),
        "related lookup is scoped to the owner"
    );
    store.delete_all_documents(alice.id).await?;
    store.delete_all_documents(bob.id).await?;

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
    assert_eq!(stored.body.as_deref(), Some(settings_body));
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
    assert_eq!(stored.body.as_deref(), Some(changed));

    // Encounter review surface: a capture is claimable with its quality
    // numbers, settling is a CAS on the claimed snapshot, and a duplicate
    // re-encounter bumps the count, re-due-dates the row, and refreshes
    // the quality numbers.
    let quality = mem2::store::CaptureQuality {
        root: Some("article".into()),
        chars: Some(1234),
        link_density: Some(0.12),
        paragraphs: Some(9),
    };
    let encounter = |chars: u64| {
        let mut quality = quality.clone();
        quality.chars = Some(chars);
        capture::prepare(
            &cfg,
            &Request {
                body: "Encounter quality memory about basalt columns.".into(),
                title: Some("Encounter".into()),
                url: Some("https://example.test/encounter".into()),
                source_type: Some("web".into()),
                external_id: Some("page:encounter".into()),
                processing: None,
                idempotency_key: None,
                quality: Some(quality),
            },
        )
        .unwrap()
    };
    let enc = store
        .capture(cfg.clone(), alice.id, encounter(1234))
        .await?;
    let far_future = "2999-01-01T00:00:00.000Z";
    let claimed: Vec<_> = store
        .claim_consolidation(100, far_future.into())
        .await?
        .into_iter()
        .filter(|doc| doc.id == enc.result.id)
        .collect();
    assert_eq!(claimed.len(), 1, "the fresh capture is due for review");
    let claimed = claimed.into_iter().next().unwrap();
    assert_eq!(claimed.seq, enc.result.seq);
    assert_eq!(claimed.seen_count, 1);
    assert_eq!(claimed.quality_root.as_deref(), Some("article"));
    assert_eq!(claimed.quality_chars, Some(1234));
    assert_eq!(claimed.quality_link_density, Some(0.12));
    assert_eq!(claimed.quality_paragraphs, Some(9));
    assert!(claimed.consolidate_after.is_some());
    // A stale CAS (wrong seq) must not settle; the claimed snapshot does.
    assert!(
        !store
            .schedule_consolidation(
                enc.result.id.clone(),
                None,
                claimed.consolidate_after.clone(),
                claimed.seq + 999,
            )
            .await?
    );
    // Defer it far into the future, then reset deferred reviews: only the
    // deferred row is pulled back to the reset instant and becomes due again.
    assert!(
        store
            .schedule_consolidation(
                enc.result.id.clone(),
                Some("2999-06-01T00:00:00.000Z".into()),
                claimed.consolidate_after.clone(),
                claimed.seq,
            )
            .await?
    );
    assert_eq!(
        store
            .reset_deferred_reviews(alice.id, "2999-01-01T00:00:00.000Z".into())
            .await?,
        1
    );
    let resurrected: Vec<_> = store
        .claim_consolidation(100, "2999-02-01T00:00:00.000Z".into())
        .await?
        .into_iter()
        .filter(|doc| doc.id == enc.result.id)
        .collect();
    assert_eq!(resurrected.len(), 1, "a reset deferred review is due again");
    let resurrected = resurrected.into_iter().next().unwrap();
    assert_eq!(
        resurrected.consolidate_after.as_deref(),
        Some("2999-01-01T00:00:00.000Z")
    );
    assert!(
        store
            .schedule_consolidation(
                enc.result.id.clone(),
                None,
                resurrected.consolidate_after.clone(),
                resurrected.seq,
            )
            .await?
    );
    let still_due: Vec<_> = store
        .claim_consolidation(100, far_future.into())
        .await?
        .into_iter()
        .filter(|doc| doc.id == enc.result.id)
        .collect();
    assert!(still_due.is_empty(), "settled rows leave the review queue");

    // Re-encounter: same key and body, fresher quality numbers.
    let again = store
        .capture(cfg.clone(), alice.id, encounter(2222))
        .await?;
    assert_eq!(again.result.status, "duplicate");
    let claimed: Vec<_> = store
        .claim_consolidation(100, far_future.into())
        .await?
        .into_iter()
        .filter(|doc| doc.id == enc.result.id)
        .collect();
    assert_eq!(claimed.len(), 1, "a re-encounter re-due-dates the row");
    assert_eq!(claimed[0].seen_count, 2);
    assert_eq!(claimed[0].quality_chars, Some(2222));

    // Per-user isolation with a *different* graph: Alice's edit must not
    // leak into Bob's stored policy.
    let mut custom = serde_json::to_value(mem2::policy::default_pipeline())?;
    for node in custom["nodes"].as_array_mut().unwrap() {
        if node["id"] == "defer" {
            node["deferDays"] = serde_json::json!(3);
        }
    }
    store
        .save_consolidation_pipeline(
            alice.id,
            serde_json::to_string(&mem2::policy::Pipeline {
                version: custom["version"].as_u64().unwrap() as u32,
                nodes: serde_json::from_value(custom["nodes"].clone())?,
                edges: serde_json::from_value(custom["edges"].clone())?,
            })?,
        )
        .await?;
    assert_eq!(
        store.consolidation_pipeline(bob.id).await?.as_deref(),
        Some(seeded.as_str()),
        "bob's policy is untouched by alice's edit"
    );
    tier_conformance(store.clone(), alice.id, cfg.clone()).await?;

    Ok(())
}

/// The storage ladder: what each tier keeps, what search sees, and which moves
/// are refused.
async fn tier_conformance(store: Arc<dyn Store>, user_id: i64, cfg: Arc<Config>) -> Result<()> {
    use mem2::tier::{StorageTier, TierError};

    let body = "A unique quartz oscillator keeps the clock stable across temperature.";
    let tier_prepared = prepared(body, "https://example.test/tier", Some("page:tier"), None);
    let tier_hash = tier_prepared.body_hash.clone();
    let captured = store.capture(cfg.clone(), user_id, tier_prepared).await?;
    let seq = captured.result.seq;
    let id = captured.result.id.clone();

    // Embed every chunk so the document is allowed to leave `full`.
    let vector = vec::quantize(&[1.0, 0.0, 0.0, 0.0]);
    let mine: Vec<_> = store
        .claim_chunks(10_000)
        .await?
        .into_iter()
        .filter(|chunk| chunk.document_id == id)
        .collect();
    assert!(!mine.is_empty(), "a prose capture must produce chunks");
    for chunk in &mine {
        store.mark_running(vec![chunk.clone()]).await?;
        assert!(
            store.finish_chunk(chunk.clone(), vector.clone()).await?,
            "finishing a claimed chunk must store its vector"
        );
    }

    assert!(text_has(store.as_ref(), user_id, seq, "quartz").await?);
    assert!(vector_has(store.as_ref(), user_id, seq, &vector).await?);

    // A summary must exist before semantic: refuse rather than strand the
    // document without a findable pointer.
    let refused = store
        .set_tier(user_id, id.clone(), StorageTier::Semantic, None)
        .await
        .expect_err("semantic without a summary must be refused");
    assert!(
        matches!(
            refused.downcast_ref::<TierError>(),
            Some(TierError::NoSummary)
        ),
        "expected NoSummary, got {refused:#}"
    );
    let job = store
        .claim_jobs("summary".into(), 100)
        .await?
        .into_iter()
        .find(|job| job.document_id == id)
        .expect("tier document has a pending summary job");
    assert_eq!(job.body_hash, tier_hash);
    assert!(
        store
            .finish_summary(
                job.document_id,
                job.body_hash,
                "A quartz oscillator.".into()
            )
            .await?
    );

    // semantic: text gone, vector kept.
    assert_eq!(
        store
            .set_tier(user_id, id.clone(), StorageTier::Semantic, None)
            .await?,
        Some(StorageTier::Semantic)
    );
    let semantic = store.get_document(user_id, id.clone()).await?.unwrap();
    assert_eq!(semantic.storage_tier, StorageTier::Semantic);
    assert_eq!(semantic.body, None);
    assert!(!text_has(store.as_ref(), user_id, seq, "quartz").await?);
    assert!(vector_has(store.as_ref(), user_id, seq, &vector).await?);

    // stub: the row and its gist survive, the vectors do not.
    assert_eq!(
        store
            .set_tier(user_id, id.clone(), StorageTier::Stub, None)
            .await?,
        Some(StorageTier::Stub)
    );
    let stub = store.get_document(user_id, id.clone()).await?.unwrap();
    assert_eq!(stub.storage_tier, StorageTier::Stub);
    assert_eq!(stub.body, None);
    assert!(!vector_has(store.as_ref(), user_id, seq, &vector).await?);

    // The ladder only moves forward once the text is gone.
    let refused = store
        .set_tier(user_id, id.clone(), StorageTier::Full, None)
        .await
        .expect_err("a stub cannot be restored");
    assert!(
        refused.downcast_ref::<TierError>().is_some(),
        "expected a TierError, got {refused:#}"
    );

    // A document whose chunks are not all embedded may not drop its text index:
    // it would become invisible to both legs.
    let unembedded = store
        .capture(
            cfg.clone(),
            user_id,
            prepared(
                "A second memory mentioning tourmaline but not yet embedded.",
                "https://example.test/unembedded",
                Some("page:unembedded"),
                None,
            ),
        )
        .await?;
    let refused = store
        .set_tier(
            user_id,
            unembedded.result.id.clone(),
            StorageTier::Semantic,
            None,
        )
        .await
        .expect_err("an unembedded document must not drop its text index");
    assert!(
        matches!(
            refused.downcast_ref::<TierError>(),
            Some(TierError::NotEmbedded { .. })
        ),
        "expected NotEmbedded, got {refused:#}"
    );
    assert_eq!(
        store
            .get_document(user_id, unembedded.result.id)
            .await?
            .unwrap()
            .storage_tier,
        StorageTier::Full
    );

    // A verbatim document has no chunks and no FTS row. There is no semantic
    // leg to fall back on, so a tier that drops the text is refused.
    let verbatim = store
        .capture(
            cfg,
            user_id,
            prepared_verbatim(
                "zirconium settings payload",
                "conformance/verbatim-tier",
                "chrome-extension://abc/tier.json",
            ),
        )
        .await?;
    let verbatim_seq = verbatim.result.seq;
    assert!(!text_has(store.as_ref(), user_id, verbatim_seq, "zirconium").await?);
    let refused = store
        .set_tier(
            user_id,
            verbatim.result.id.clone(),
            StorageTier::Semantic,
            None,
        )
        .await
        .expect_err("a chunkless document has no semantic leg");
    assert!(
        matches!(
            refused.downcast_ref::<TierError>(),
            Some(TierError::NoChunks)
        ),
        "expected NoChunks, got {refused:#}"
    );

    Ok(())
}

/// Claims every pending chunk and finishes it with `vector`. Returns how
/// many chunks were embedded. Captures are made one at a time around this,
/// so the claim contains exactly the newest capture's chunks.
async fn embed_pending(store: &dyn Store, vector: Vec<i8>) -> Result<usize> {
    let claimed = store.claim_chunks(100).await?;
    let n = claimed.len();
    store.mark_running(claimed.clone()).await?;
    for chunk in &claimed {
        store.finish_chunk(chunk.clone(), vector.clone()).await?;
    }
    Ok(n)
}

async fn text_has(store: &dyn Store, user_id: i64, seq: i64, term: &str) -> Result<bool> {
    let rows = store
        .text_search(user_id, request(term))
        .await?
        .unwrap_or_default();
    Ok(rows.iter().any(|row| row.seq == seq))
}

async fn vector_has(store: &dyn Store, user_id: i64, seq: i64, vector: &[i8]) -> Result<bool> {
    let hits = store
        .vector_search(user_id, vector.to_vec(), 100, None)
        .await?;
    Ok(hits.iter().any(|hit| hit.document_seq == seq))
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
        "TRUNCATE chunk_vec, chunk, idempotency, api_key,
                  web_session, document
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
