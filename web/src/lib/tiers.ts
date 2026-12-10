import type { StorageTier } from "./types";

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
    tier: "semantic",
    label: "Semantic only",
    description: "Text is gone; vectors still answer meaning-based searches. Irreversible.",
    badge: "border-line text-muted",
  },
  {
    tier: "stub",
    label: "Stub",
    description: "Only the row and hashes remain. Nothing about the content is searchable.",
    badge: "border-line text-muted",
  },
] as const;

const BY_TIER = new Map<StorageTier, TierInfo>(TIERS.map((info) => [info.tier, info]));

export function tierInfo(tier: StorageTier): TierInfo {
  return BY_TIER.get(tier) ?? TIERS[0];
}
