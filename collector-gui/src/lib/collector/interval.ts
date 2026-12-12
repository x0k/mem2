// Check-interval presets shared by the per-source interval select
// (SourcesTab) and the default-interval select (SettingsDialog). Values
// are seconds, matching `interval_secs` in the config (the backend
// clamps the effective interval to a 5s minimum).
export const INTERVAL_PRESETS: { value: number; label: string }[] = [
  { value: 300, label: "Every 5 minutes" },
  { value: 900, label: "Every 15 minutes" },
  { value: 1800, label: "Every 30 minutes" },
  { value: 3600, label: "Every hour" },
  { value: 21600, label: "Every 6 hours" },
  { value: 86400, label: "Every day" },
];

export function isPresetInterval(seconds: number | null | undefined): boolean {
  return typeof seconds === "number" && INTERVAL_PRESETS.some((p) => p.value === seconds);
}

/** Lowercase preset label ("every 5 minutes"), or a plain "every N seconds". */
export function humanInterval(seconds: number): string {
  const preset = INTERVAL_PRESETS.find((p) => p.value === seconds);
  if (preset) return preset.label.charAt(0).toLowerCase() + preset.label.slice(1);
  return `every ${seconds} second${seconds === 1 ? "" : "s"}`;
}
