import { m } from "#lib/paraglide/messages.js";

import type { StorageTier } from "./types";

export interface TierInfo {
  tier: StorageTier;
  label: string;
  description: string;
  /** Classes for the small badge on the document page. */
  badge: string;
}

function tierEntry(
  tier: StorageTier,
  badge: string,
  label: () => string,
  description: () => string,
): TierInfo {
  return {
    tier,
    badge,
    get label() {
      return label();
    },
    get description() {
      return description();
    },
  };
}

export const TIERS: readonly TierInfo[] = [
  tierEntry("full", "border-line text-muted", m.tier_full_label, m.tier_full_description),
  tierEntry(
    "semantic",
    "border-line text-muted",
    m.tier_semantic_label,
    m.tier_semantic_description,
  ),
  tierEntry("stub", "border-line text-muted", m.tier_stub_label, m.tier_stub_description),
];

const BY_TIER = new Map<StorageTier, TierInfo>(TIERS.map((info) => [info.tier, info]));

export function tierInfo(tier: StorageTier): TierInfo {
  return BY_TIER.get(tier) ?? TIERS[0];
}
