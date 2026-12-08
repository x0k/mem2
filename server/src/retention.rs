//! Age-based retention: applying the user's rules to their archive.
//!
//! A rule says "documents matching these filters and older than N days belong in
//! tier T". The filter is the same one `/search` and `/documents` already accept
//! (`tags`, `tag_mode`, `domain`, `source_type`, `since`, `until`, `external_id`,
//! `url`), so there is one query vocabulary rather than two.
//!
//! Two properties matter:
//!
//! - **Forward only.** A document that already sits at or beyond the target tier
//!   is skipped, so running the rules again is cheap and idempotent. Rules are
//!   ordered most-aggressive-first, so when several match an old document the one
//!   that keeps the least wins and the others do not have to undo it.
//! - **Never make a document invisible.** `archived`/`semantic` require every
//!   chunk to have a vector; without one the document would lose its text index
//!   and have no semantic coverage either. `set_tier` rejects that move, and the
//!   report counts it as skipped rather than a failure.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use serde::Serialize;
use tokio::sync::watch;

use crate::persistence::Store;
use crate::search::{FilterQuery, Filters, TagList};
use crate::store::{RetentionRule, RetentionRuleDraft};
use crate::tier::{StorageTier, TierError};
use crate::time;

/// Documents read per page while walking one rule's candidates.
const PAGE: i64 = 200;

/// Stop after this many pages even if a backend keeps returning a full page, so a
/// bug cannot spin the worker forever.
const MAX_PAGES: usize = 10_000;

/// What one apply pass did.
#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub dry_run: bool,
    /// Documents that matched a rule and were not already at its tier.
    pub matched: usize,
    /// Documents moved (or, in a dry run, that would be moved).
    pub moved: usize,
    /// Documents left alone because they could not safely leave their current
    /// tier (missing embeddings, or a chunkless document asked to become
    /// semantic).
    pub skipped: usize,
    pub rules: Vec<RuleReport>,
}

#[derive(Debug, Default, Serialize)]
pub struct RuleReport {
    pub id: String,
    pub name: String,
    pub target_tier: Option<StorageTier>,
    pub matched: usize,
    pub moved: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
}

/// Applies every enabled rule for one user, oldest-first within each rule.
///
/// `dry_run` counts the moves without writing anything.
pub async fn apply(store: &dyn Store, user_id: i64, dry_run: bool) -> Result<Report> {
    let mut rules: Vec<RetentionRule> = store.list_retention_rules(user_id).await?;
    rules.retain(|rule| rule.enabled);
    // Most aggressive first: if a document matches both "one year -> semantic"
    // and "two years -> stub", the stub rule wins and the semantic rule sees a
    // document already past its target.
    rules.sort_by(|a, b| {
        b.target_tier
            .cmp(&a.target_tier)
            .then(a.after_days.cmp(&b.after_days))
    });

    let mut report = Report {
        dry_run,
        ..Report::default()
    };
    for rule in rules {
        let mut rule_report = RuleReport {
            id: rule.id.clone(),
            name: rule.name.clone(),
            target_tier: Some(rule.target_tier),
            ..RuleReport::default()
        };

        if rule.target_tier == StorageTier::Full {
            rule_report
                .errors
                .push("a rule cannot target the full tier".to_string());
            report.rules.push(rule_report);
            continue;
        }

        let parsed = match Filters::parse(&rule.filters) {
            Ok(filters) => filters,
            Err(error) => {
                rule_report.errors.push(error.to_string());
                report.rules.push(rule_report);
                continue;
            }
        };
        // The age cutoff and the rule's own `until` both narrow the set; keep the
        // earlier of the two.
        let cutoff = time::in_secs(-rule.after_days.saturating_mul(86_400));
        let until = match parsed.until {
            Some(existing) if existing < cutoff => existing,
            _ => cutoff,
        };
        let filters = Filters {
            until: Some(until),
            ..parsed
        };

        let mut offset = 0i64;
        let mut pages = 0usize;
        loop {
            let docs = store
                .list_documents(user_id, PAGE, offset, filters.clone())
                .await
                .with_context(|| format!("list candidates for rule {}", rule.name))?;
            let page_len = docs.len();
            for doc in docs {
                if doc.storage_tier >= rule.target_tier {
                    continue;
                }
                rule_report.matched += 1;
                if dry_run {
                    rule_report.moved += 1;
                    continue;
                }
                match store
                    .set_tier(user_id, doc.id.clone(), rule.target_tier)
                    .await
                {
                    Ok(Some(_)) => rule_report.moved += 1,
                    Ok(None) => {}
                    Err(error) => {
                        if matches!(
                            error.downcast_ref::<TierError>(),
                            Some(TierError::NotEmbedded { .. } | TierError::NoChunks)
                        ) {
                            rule_report.skipped += 1;
                        } else {
                            rule_report.errors.push(format!("{}: {error:#}", doc.id));
                        }
                    }
                }
            }
            pages += 1;
            if page_len < PAGE as usize || pages >= MAX_PAGES {
                break;
            }
            offset += page_len as i64;
        }

        report.matched += rule_report.matched;
        report.moved += rule_report.moved;
        report.skipped += rule_report.skipped;
        report.rules.push(rule_report);
    }
    Ok(report)
}

/// The background worker. One tick per interval; the first tick runs at startup
/// so a rule that became due while the process was down is applied immediately.
pub struct Worker {
    store: Arc<dyn Store>,
    interval: Duration,
    shutdown: watch::Receiver<bool>,
}

impl Worker {
    pub fn new(store: Arc<dyn Store>, interval: Duration, shutdown: watch::Receiver<bool>) -> Self {
        Self {
            store,
            interval,
            shutdown,
        }
    }

    pub async fn run(mut self) {
        loop {
            if *self.shutdown.borrow() {
                return;
            }
            match self.tick().await {
                Ok(0) => {}
                Ok(moved) => tracing::info!(documents = moved, "retention moved documents"),
                Err(error) => tracing::warn!(error = format!("{error:#}"), "retention tick failed"),
            }
            tokio::select! {
                _ = tokio::time::sleep(self.interval) => {}
                changed = self.shutdown.changed() => {
                    if changed.is_err() || *self.shutdown.borrow() {
                        return;
                    }
                }
            }
        }
    }

    async fn tick(&self) -> Result<usize> {
        let users = self.store.retention_users().await?;
        let mut moved = 0;
        for user_id in users {
            match apply(self.store.as_ref(), user_id, false).await {
                Ok(report) => moved += report.moved,
                Err(error) => {
                    tracing::warn!(
                        user_id,
                        error = format!("{error:#}"),
                        "retention pass failed for one user"
                    );
                }
            }
        }
        Ok(moved)
    }
}

/// The policy every new archive starts with: captures the tagger marked
/// `ephemeral` are cheap to read from a compressed body within a week, lose
/// their text after a year, and keep only their metadata after two.
///
/// One policy is several rows because a rule is one age/tier step. The web UI
/// groups rules that share a filter back into one card, so these keep a common
/// base name and only the age suffix differs.
pub fn default_rules() -> Vec<RetentionRuleDraft> {
    let filters = FilterQuery {
        tags: TagList::Many(vec!["ephemeral".to_string()]),
        ..FilterQuery::default()
    };
    [
        (7, StorageTier::Archived),
        (365, StorageTier::Semantic),
        (730, StorageTier::Stub),
    ]
    .into_iter()
    .map(|(days, target_tier)| RetentionRuleDraft {
        id: None,
        name: format!("ephemeral · {days}d → {}", target_tier.as_str()),
        after_days: days,
        target_tier,
        filters: filters.clone(),
        enabled: true,
    })
    .collect()
}

/// Validates and converts one submitted rule list. Kept here so the HTTP layer and
/// tests share the same limits.
pub fn clean_drafts(
    input: Vec<crate::store::RetentionRuleDraft>,
) -> Result<Vec<RetentionRuleDraft>, String> {
    if input.len() > 100 {
        return Err("at most 100 retention rules are allowed".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    for rule in &input {
        if rule.name.trim().is_empty() || rule.name.chars().count() > 200 {
            return Err("each rule needs a name of at most 200 characters".to_string());
        }
        if !seen.insert(rule.name.trim().to_lowercase()) {
            return Err(format!("duplicate rule name {:?}", rule.name));
        }
        if !(0..=36_500).contains(&rule.after_days) {
            return Err("after_days must be between 0 and 36500".to_string());
        }
        if rule.target_tier == StorageTier::Full {
            return Err("a rule cannot target the full tier".to_string());
        }
        Filters::parse(&rule.filters).map_err(|error| error.to_string())?;
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str, target: StorageTier) -> RetentionRuleDraft {
        RetentionRuleDraft {
            id: None,
            name: name.to_string(),
            after_days: 30,
            target_tier: target,
            filters: Default::default(),
            enabled: true,
        }
    }

    #[test]
    fn the_default_policy_is_one_ephemeral_ladder() {
        let rules = default_rules();
        assert_eq!(
            rules
                .iter()
                .map(|r| (r.after_days, r.target_tier))
                .collect::<Vec<_>>(),
            vec![
                (7, StorageTier::Archived),
                (365, StorageTier::Semantic),
                (730, StorageTier::Stub),
            ]
        );
        assert!(rules.iter().all(|rule| rule.enabled));
        assert!(
            rules
                .iter()
                .all(|rule| { rule.filters.tags == TagList::Many(vec!["ephemeral".to_string()]) })
        );
        assert!(clean_drafts(default_rules()).is_ok());
    }

    #[test]
    fn a_rule_list_is_validated_before_it_is_stored() {
        assert!(clean_drafts(vec![draft("old", StorageTier::Archived)]).is_ok());
        assert!(clean_drafts(vec![draft("", StorageTier::Archived)]).is_err());
        assert!(clean_drafts(vec![draft("full", StorageTier::Full)]).is_err());
        assert!(
            clean_drafts(vec![
                draft("same", StorageTier::Archived),
                draft("SAME", StorageTier::Semantic),
            ])
            .is_err()
        );
        let mut too_old = draft("old", StorageTier::Stub);
        too_old.after_days = 40_000;
        assert!(clean_drafts(vec![too_old]).is_err());
    }
}
