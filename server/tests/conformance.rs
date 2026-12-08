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
use mem2::retention;
use mem2::schema::Expect;
use mem2::search::{FilterQuery, Filters, SearchQuery, SearchRequest, TagList, TagMode};
use mem2::sqlite::{self, SqliteStore, open_in_memory};
use mem2::store::{JOB_SUMMARY, JOB_TAG, MatchedBy, RetentionRuleDraft, Tag};
use mem2::taxonomy::{self, TagVariant};
use mem2::tier::StorageTier;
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
    let tag_claim = store.claim_jobs(JOB_TAG.to_string(), 1).await?;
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
    store.reset_running_jobs().await?;
    let tag_claim = store.claim_jobs(JOB_TAG.to_string(), 1).await?;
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
    assert_eq!(
        store
            .get_document(alice.id, first.result.id.clone())
            .await?
            .expect("the refreshed document")
            .summary,
        None,
        "a recapture clears the summary of the old body"
    );

    // The next tagging pass writes the new labels.
    let tag_claim = store.claim_jobs(JOB_TAG.to_string(), 1).await?;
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

    tier_conformance(store.clone(), alice.id, cfg.clone()).await?;
    tag_filter_conformance(store.clone(), alice.id, cfg.clone()).await?;
    retention_conformance(store, alice.id, cfg).await?;

    Ok(())
}

/// The storage ladder: what each tier keeps, what search sees, and which moves
/// are refused.
async fn tier_conformance(store: Arc<dyn Store>, user_id: i64, cfg: Arc<Config>) -> Result<()> {
    use mem2::tier::{StorageTier, TierError};

    let body = "A unique quartz oscillator keeps the clock stable across temperature.";
    let captured = store
        .capture(
            cfg.clone(),
            user_id,
            prepared(body, "https://example.test/tier", Some("page:tier"), None),
        )
        .await?;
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

    // archived: the body is still readable, the text index is gone, the vector
    // still answers.
    assert_eq!(
        store
            .set_tier(user_id, id.clone(), StorageTier::Archived)
            .await?,
        Some(StorageTier::Archived)
    );
    let archived = store.get_document(user_id, id.clone()).await?.unwrap();
    assert_eq!(archived.storage_tier, StorageTier::Archived);
    assert_eq!(archived.body.as_deref(), Some(body));
    assert!(!text_has(store.as_ref(), user_id, seq, "quartz").await?);
    assert!(vector_has(store.as_ref(), user_id, seq, &vector).await?);

    // archived -> full is the reversible step: body, chunk text and FTS row all
    // come back without re-embedding.
    assert_eq!(
        store
            .set_tier(user_id, id.clone(), StorageTier::Full)
            .await?,
        Some(StorageTier::Full)
    );
    let restored = store.get_document(user_id, id.clone()).await?.unwrap();
    assert_eq!(restored.storage_tier, StorageTier::Full);
    assert_eq!(restored.body.as_deref(), Some(body));
    assert!(text_has(store.as_ref(), user_id, seq, "quartz").await?);
    assert!(vector_has(store.as_ref(), user_id, seq, &vector).await?);

    // semantic: text gone, vector kept.
    assert_eq!(
        store
            .set_tier(user_id, id.clone(), StorageTier::Semantic)
            .await?,
        Some(StorageTier::Semantic)
    );
    let semantic = store.get_document(user_id, id.clone()).await?.unwrap();
    assert_eq!(semantic.storage_tier, StorageTier::Semantic);
    assert_eq!(semantic.body, None);
    assert!(!text_has(store.as_ref(), user_id, seq, "quartz").await?);
    assert!(vector_has(store.as_ref(), user_id, seq, &vector).await?);

    // stub: the row and its tags survive, the vectors do not.
    assert_eq!(
        store
            .set_tier(user_id, id.clone(), StorageTier::Stub)
            .await?,
        Some(StorageTier::Stub)
    );
    let stub = store.get_document(user_id, id.clone()).await?.unwrap();
    assert_eq!(stub.storage_tier, StorageTier::Stub);
    assert_eq!(stub.body, None);
    assert!(!vector_has(store.as_ref(), user_id, seq, &vector).await?);

    // The ladder only moves forward once the text is gone.
    let refused = store
        .set_tier(user_id, id.clone(), StorageTier::Full)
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
        .set_tier(user_id, unembedded.result.id.clone(), StorageTier::Archived)
        .await
        .expect_err("an unembedded document must not be archived");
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

    // A verbatim document has no chunks and no FTS row. Archiving keeps the
    // bytes; restoring them must not make it text-searchable, and there is no
    // semantic leg to fall back on.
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
    assert_eq!(
        store
            .set_tier(user_id, verbatim.result.id.clone(), StorageTier::Archived)
            .await?,
        Some(StorageTier::Archived)
    );
    let archived = store
        .get_document(user_id, verbatim.result.id.clone())
        .await?
        .unwrap();
    assert_eq!(
        archived.body.as_deref(),
        Some("zirconium settings payload"),
        "archiving a verbatim body must keep the exact bytes"
    );
    assert_eq!(
        store
            .set_tier(user_id, verbatim.result.id.clone(), StorageTier::Full)
            .await?,
        Some(StorageTier::Full)
    );
    assert!(
        !text_has(store.as_ref(), user_id, verbatim_seq, "zirconium").await?,
        "restoring a verbatim body must not create an FTS row"
    );
    let refused = store
        .set_tier(user_id, verbatim.result.id.clone(), StorageTier::Semantic)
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

/// Tag filters on `/documents`: one label still works, several work with either
/// `any` or `all`, and an empty match is empty rather than unfiltered.
async fn tag_filter_conformance(
    store: Arc<dyn Store>,
    user_id: i64,
    cfg: Arc<Config>,
) -> Result<()> {
    let one = store
        .capture(
            cfg.clone(),
            user_id,
            prepared(
                "Alpha beta notes for the tag filter.",
                "https://example.test/tags/one",
                Some("page:tags-one"),
                None,
            ),
        )
        .await?;
    let two = store
        .capture(
            cfg,
            user_id,
            prepared(
                "Alpha only notes for the tag filter.",
                "https://example.test/tags/two",
                Some("page:tags-two"),
                None,
            ),
        )
        .await?;
    let ours = [one.result.id.clone(), two.result.id.clone()];

    // Tag the two fixtures through the normal queue, and release any other
    // pending documents this test happened to claim.
    for claim in store.claim_jobs(JOB_TAG.to_string(), 100).await? {
        let Some(index) = ours.iter().position(|id| id == &claim.document_id) else {
            continue;
        };
        let tags = if index == 0 {
            vec![
                Tag {
                    kind: "topic".into(),
                    label: "alpha".into(),
                },
                Tag {
                    kind: "topic".into(),
                    label: "beta".into(),
                },
            ]
        } else {
            vec![Tag {
                kind: "topic".into(),
                label: "alpha".into(),
            }]
        };
        assert!(
            store
                .finish_tags(claim.document_id, claim.body_hash, tags)
                .await?
        );
    }
    store.reset_running_jobs().await?;

    let ids = |filters: Filters| {
        let store = store.clone();
        let ours = ours.clone();
        async move {
            let docs = store.list_documents(user_id, 100, 0, filters).await?;
            let mut ids: Vec<String> = docs
                .into_iter()
                .map(|doc| doc.id)
                .filter(|id| ours.contains(id))
                .collect();
            ids.sort();
            Ok::<_, anyhow::Error>(ids)
        }
    };

    let mut expected = ours.clone();
    expected.sort();
    assert_eq!(
        ids(Filters {
            tags: vec!["alpha".into()],
            ..Default::default()
        })
        .await?,
        expected,
        "a single label matches both fixtures"
    );

    let any = ids(Filters {
        tags: vec!["alpha".into(), "beta".into()],
        tag_mode: TagMode::Any,
        ..Default::default()
    })
    .await?;
    assert_eq!(any, expected, "any matches both fixtures");

    let all = ids(Filters {
        tags: vec!["alpha".into(), "beta".into()],
        tag_mode: TagMode::All,
        ..Default::default()
    })
    .await?;
    assert_eq!(all, vec![one.result.id.clone()], "all needs every label");

    let none = ids(Filters {
        tags: vec!["alpha".into(), "gamma".into()],
        tag_mode: TagMode::All,
        ..Default::default()
    })
    .await?;
    assert!(none.is_empty(), "a missing label must not match");

    // The wire form is normalised the same way for one label as for many.
    let parsed = Filters::parse(&FilterQuery {
        tags: TagList::One("ALPHA".into()),
        ..FilterQuery::default()
    })?;
    assert_eq!(
        ids(parsed).await?,
        expected,
        "a single label is matched case-insensitively"
    );

    Ok(())
}

/// Retention rules: stored, listed, applied once, and idempotent afterwards.
async fn retention_conformance(
    store: Arc<dyn Store>,
    user_id: i64,
    cfg: Arc<Config>,
) -> Result<()> {
    let captured = store
        .capture(
            cfg,
            user_id,
            prepared(
                "A note about a retired soldering station.",
                "https://example.test/retention",
                Some("page:retention"),
                None,
            ),
        )
        .await?;
    let id = captured.result.id;

    let rules = store
        .replace_retention_rules(
            user_id,
            vec![RetentionRuleDraft {
                id: None,
                name: "forget the cold stuff".into(),
                after_days: 0,
                target_tier: StorageTier::Stub,
                filters: FilterQuery::default(),
                enabled: true,
            }],
        )
        .await?;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].target_tier, StorageTier::Stub);
    assert_eq!(rules[0].after_days, 0);
    assert!(rules[0].enabled);
    let owners = store.retention_users().await?;
    assert!(
        owners.contains(&user_id),
        "the worker should visit a user with an enabled rule"
    );

    let dry = retention::apply(store.as_ref(), user_id, true).await?;
    assert!(dry.dry_run);
    assert!(dry.moved >= 1, "the dry run should count the move");
    assert_eq!(
        store
            .get_document(user_id, id.clone())
            .await?
            .unwrap()
            .storage_tier,
        StorageTier::Full,
        "a dry run must not write"
    );

    let first = retention::apply(store.as_ref(), user_id, false).await?;
    assert!(!first.dry_run);
    assert!(first.moved >= 1);
    assert_eq!(
        store
            .get_document(user_id, id.clone())
            .await?
            .unwrap()
            .storage_tier,
        StorageTier::Stub
    );

    // Every candidate is already at the target, so a second pass is a no-op.
    let second = retention::apply(store.as_ref(), user_id, false).await?;
    assert_eq!(second.matched, 0);
    assert_eq!(second.moved, 0);

    // Replacing the list replaces it completely.
    let emptied = store.replace_retention_rules(user_id, Vec::new()).await?;
    assert!(emptied.is_empty());
    let owners = store.retention_users().await?;
    assert!(
        !owners.contains(&user_id),
        "a user with no rules should drop out of the worker set"
    );

    Ok(())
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
        "TRUNCATE retention_rule, document_tag, chunk_vec, chunk, idempotency, api_key,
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
