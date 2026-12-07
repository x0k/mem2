//! Tag taxonomy: the kinds the tagging worker asks about and the variants it may
//! choose from.
//!
//! Each user owns a list. The defaults are seeded on first read: `topic` comes
//! from `MEM2_TOPICS`, and `durability`/`language` are the fixed questions the
//! worker has always asked. After that the list is editable, so existing
//! `document_tag` rows are never rewritten by a taxonomy change — they keep the
//! kind and label they were produced with.

use crate::config::{MAX_TOPICS, Topic};

/// Prompt limits. Keeping the taxonomy small keeps the decisions request small
/// and every answer inside a closed set.
pub const MAX_KINDS: usize = 8;
pub const MIN_VARIANTS: usize = 2;
pub const MAX_VARIANTS: usize = MAX_TOPICS;
pub const MAX_KIND_CHARS: usize = 32;
pub const MAX_TITLE_CHARS: usize = 40;
pub const MAX_INSTRUCTIONS_CHARS: usize = 200;
pub const MAX_DESCRIPTION_CHARS: usize = 100;

pub const TOPIC_KIND: &str = "topic";
pub const DURABILITY_KIND: &str = "durability";
pub const LANGUAGE_KIND: &str = "language";

pub const DURABILITIES: &[(&str, &str)] = &[
    ("evergreen", "reference material worth keeping indefinitely"),
    (
        "ephemeral",
        "news, an announcement, a sale, or a temporary update",
    ),
];

pub const LANGUAGES: &[(&str, &str)] = &[
    ("english", "English"),
    ("german", "German"),
    ("french", "French"),
    ("spanish", "Spanish"),
    ("russian", "Russian"),
    ("chinese", "Chinese"),
    ("other", "any other language"),
];

/// One allowed answer for a kind.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TagVariant {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// One question the tagging worker asks. `kind` is both the slug stored in
/// `document_tag.kind` and the field name in the decisions request.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TagKind {
    pub kind: String,
    pub title: String,
    pub instructions: String,
    #[serde(default)]
    pub required: bool,
    pub variants: Vec<TagVariant>,
}

/// The seed list for a user who has never edited their taxonomy.
pub fn default_tag_kinds(topics: &[Topic]) -> Vec<TagKind> {
    vec![
        TagKind {
            kind: TOPIC_KIND.to_string(),
            title: "Topic".to_string(),
            instructions: if topics.iter().any(|topic| topic.label == "other") {
                "Choose the single main topic of this captured text. Pick the closest label; use `other` only when none of the topics fit."
            } else {
                "Choose the single main topic of this captured text. Pick the closest label."
            }
            .to_string(),
            required: true,
            variants: topics
                .iter()
                .map(|topic| TagVariant {
                    label: topic.label.clone(),
                    description: topic.description.clone(),
                })
                .collect(),
        },
        TagKind {
            kind: DURABILITY_KIND.to_string(),
            title: "Durability".to_string(),
            instructions: "Is this timeless reference material, or a passing update that will be stale soon?"
                .to_string(),
            required: false,
            variants: DURABILITIES
                .iter()
                .map(|(label, description)| TagVariant {
                    label: (*label).to_string(),
                    description: (*description).to_string(),
                })
                .collect(),
        },
        TagKind {
            kind: LANGUAGE_KIND.to_string(),
            title: "Language".to_string(),
            instructions: "Which language is the text mainly written in?".to_string(),
            required: false,
            variants: LANGUAGES
                .iter()
                .map(|(label, description)| TagVariant {
                    label: (*label).to_string(),
                    description: (*description).to_string(),
                })
                .collect(),
        },
    ]
}

/// Merges the seed list into whatever a pre-taxonomy database already holds.
///
/// Topic variants may have been copied from `user_topic`. When that list was
/// explicitly saved (`topics_seeded`), the defaults are not appended; a list that
/// was never saved keeps the old behaviour of topping up from `MEM2_TOPICS`.
pub fn seed_kinds(
    existing: Vec<TagKind>,
    defaults: &[TagKind],
    topics_seeded: bool,
) -> Vec<TagKind> {
    let mut out: Vec<TagKind> = Vec::with_capacity(existing.len().max(defaults.len()));

    for mut kind in existing {
        if let Some(default) = defaults.iter().find(|default| default.kind == kind.kind) {
            // These fields did not exist before this schema, so the default is the
            // only sensible value; the variants are the part that may be old data.
            kind.title = default.title.clone();
            kind.instructions = default.instructions.clone();
            kind.required = default.required;

            let add_defaults = !(kind.kind == TOPIC_KIND && topics_seeded);
            if add_defaults {
                for variant in &default.variants {
                    if kind.variants.len() >= MAX_VARIANTS {
                        break;
                    }
                    if !kind.variants.iter().any(|have| have.label == variant.label) {
                        kind.variants.push(variant.clone());
                    }
                }
            }
            // A saved list is expected to be valid, but a half-applied migration
            // should not leave a required kind with nothing to choose.
            if kind.kind == TOPIC_KIND && kind.variants.len() < MIN_VARIANTS {
                for variant in &default.variants {
                    if kind.variants.len() >= MIN_VARIANTS {
                        break;
                    }
                    if !kind.variants.iter().any(|have| have.label == variant.label) {
                        kind.variants.push(variant.clone());
                    }
                }
            }
        }
        out.push(kind);
    }

    for default in defaults {
        if out.len() >= MAX_KINDS {
            break;
        }
        if !out.iter().any(|kind| kind.kind == default.kind) {
            out.push(default.clone());
        }
    }
    out
}

/// Validates and normalizes a submitted taxonomy. The HTTP layer maps the error
/// string; storage assumes the result is already valid.
pub fn clean_kinds(input: Vec<TagKind>) -> Result<Vec<TagKind>, String> {
    if input.is_empty() {
        return Err("keep at least one kind".to_string());
    }
    if input.len() > MAX_KINDS {
        return Err(format!("keep at most {MAX_KINDS} kinds"));
    }

    let mut kinds: Vec<TagKind> = Vec::with_capacity(input.len());
    for (index, raw) in input.into_iter().enumerate() {
        let number = index + 1;
        let kind = raw.kind.trim().to_ascii_lowercase();
        if kind.is_empty() {
            return Err(format!("kind {number} needs a slug"));
        }
        if kind.chars().count() > MAX_KIND_CHARS {
            return Err(format!(
                "kind {number} slug must be at most {MAX_KIND_CHARS} characters"
            ));
        }
        if !kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(format!(
                "kind {number} slug may only contain letters, digits, '-' and '_'"
            ));
        }
        if kinds.iter().any(|have| have.kind == kind) {
            return Err(format!("kind {kind:?} is repeated"));
        }

        let title = raw.title.trim();
        if title.is_empty() {
            return Err(format!("kind {number} needs a title"));
        }
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(format!(
                "kind {number} title must be at most {MAX_TITLE_CHARS} characters"
            ));
        }

        let instructions = raw.instructions.trim();
        if instructions.is_empty() {
            return Err(format!("kind {number} needs instructions"));
        }
        if instructions.chars().count() > MAX_INSTRUCTIONS_CHARS {
            return Err(format!(
                "kind {number} instructions must be at most {MAX_INSTRUCTIONS_CHARS} characters"
            ));
        }

        if !(MIN_VARIANTS..=MAX_VARIANTS).contains(&raw.variants.len()) {
            return Err(format!(
                "kind {number} needs between {MIN_VARIANTS} and {MAX_VARIANTS} variants"
            ));
        }
        let mut variants: Vec<TagVariant> = Vec::with_capacity(raw.variants.len());
        for (variant_index, variant) in raw.variants.into_iter().enumerate() {
            let position = variant_index + 1;
            let label = variant.label.trim().to_ascii_lowercase();
            if label.is_empty() {
                return Err(format!("kind {number} variant {position} needs a label"));
            }
            if label.chars().count() > MAX_KIND_CHARS {
                return Err(format!(
                    "kind {number} variant {position} label must be at most {MAX_KIND_CHARS} characters"
                ));
            }
            if !label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Err(format!(
                    "kind {number} variant {position} label may only contain letters, digits, '-' and '_'"
                ));
            }
            if variants.iter().any(|have| have.label == label) {
                return Err(format!("kind {number} variant label {label:?} is repeated"));
            }
            let description = variant.description.trim();
            let description = if description.is_empty() {
                label.clone()
            } else {
                description.to_string()
            };
            if description.chars().count() > MAX_DESCRIPTION_CHARS {
                return Err(format!(
                    "kind {number} variant {position} description must be at most {MAX_DESCRIPTION_CHARS} characters"
                ));
            }
            variants.push(TagVariant { label, description });
        }

        kinds.push(TagKind {
            kind,
            title: title.to_string(),
            instructions: instructions.to_string(),
            required: raw.required,
            variants,
        });
    }
    Ok(kinds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topic(label: &str) -> Topic {
        Topic {
            label: label.to_string(),
            description: label.to_string(),
        }
    }

    #[test]
    fn defaults_cover_the_historical_questions() {
        let kinds = default_tag_kinds(&[topic("technology"), topic("other")]);
        assert_eq!(kinds.len(), 3);
        assert_eq!(kinds[0].kind, TOPIC_KIND);
        assert!(kinds[0].required);
        assert_eq!(kinds[2].kind, LANGUAGE_KIND);
        assert_eq!(kinds[2].variants.len(), LANGUAGES.len());
    }

    #[test]
    fn saved_topics_are_not_topped_up() {
        let defaults = default_tag_kinds(&[topic("technology"), topic("other")]);
        let existing = vec![TagKind {
            kind: TOPIC_KIND.to_string(),
            title: String::new(),
            instructions: String::new(),
            required: false,
            variants: vec![TagVariant {
                label: "cooking".to_string(),
                description: "cooking".to_string(),
            }],
        }];
        let seeded = seed_kinds(existing, &defaults, true);
        let topic = seeded.iter().find(|kind| kind.kind == TOPIC_KIND).unwrap();
        assert_eq!(topic.title, "Topic");
        assert!(topic.required);
        // One saved variant is below the minimum, so only enough defaults are
        // added to make the question answerable.
        assert_eq!(topic.variants.len(), MIN_VARIANTS);
        assert_eq!(topic.variants[0].label, "cooking");
    }

    #[test]
    fn unsaved_topics_are_topped_up_and_capped() {
        let many: Vec<Topic> = (0..10).map(|i| topic(&format!("t{i}"))).collect();
        let defaults = default_tag_kinds(&many);
        let existing = vec![TagKind {
            kind: TOPIC_KIND.to_string(),
            title: String::new(),
            instructions: String::new(),
            required: false,
            variants: (0..8)
                .map(|i| TagVariant {
                    label: format!("old{i}"),
                    description: String::new(),
                })
                .collect(),
        }];
        let seeded = seed_kinds(existing, &defaults, false);
        let topic = seeded.iter().find(|kind| kind.kind == TOPIC_KIND).unwrap();
        assert_eq!(topic.variants.len(), MAX_VARIANTS);
    }

    #[test]
    fn clean_kinds_rejects_invalid_slugs_and_duplicates() {
        let defaults = default_tag_kinds(&[topic("technology"), topic("other")]);
        assert!(clean_kinds(defaults.clone()).is_ok());
        let mut bad = defaults.clone();
        bad[0].kind = "not ok".to_string();
        assert!(clean_kinds(bad).is_err());
        let mut repeated = defaults;
        repeated.push(repeated[0].clone());
        assert!(clean_kinds(repeated).is_err());
    }
}
