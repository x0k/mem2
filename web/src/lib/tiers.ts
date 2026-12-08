import type { RetentionTier, StorageTier } from "./types";

export interface TierInfo {
  tier: StorageTier;
  label: string;
  description: string;
  /** Classes for the small badge on the document page. */
  badge: string;
}

export const TIERS: readonly TierInfo[] = [
  {
    tier: "full",
    label: "Full",
    description: "Original text, word index and vectors. Search finds it both ways.",
    badge: "border-line text-muted",
  },
  {
    tier: "archived",
    label: "Archived",
    description:
      "Text is gzipped and leaves the word index; vectors stay. Reading restores it without re-embedding.",
    badge: "border-accent/40 text-accent",
  },
  {
    tier: "semantic",
    label: "Semantic only",
    description: "Text is gone; vectors still answer meaning-based searches. Irreversible.",
    badge: "border-warn/40 text-warn",
  },
  {
    tier: "stub",
    label: "Stub",
    description: "Only the row, tags and hashes remain. Nothing about the content is searchable.",
    badge: "border-err/40 text-err",
  },
] as const;

const BY_TIER = new Map<StorageTier, TierInfo>(TIERS.map((info) => [info.tier, info]));

export function tierInfo(tier: StorageTier): TierInfo {
  return BY_TIER.get(tier) ?? TIERS[0];
}

/** Tiers a rule can target, in ladder order. */
export const RETENTION_TIERS: readonly (TierInfo & { tier: RetentionTier })[] = TIERS.filter(
  (info): info is TierInfo & { tier: RetentionTier } => info.tier !== "full",
);
