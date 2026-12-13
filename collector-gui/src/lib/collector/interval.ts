// Check-interval presets shared by the per-source interval select
// (SourcesTab) and the default-interval select (SettingsDialog). Values
// are seconds, matching `interval_secs` in the config (the backend
// clamps the effective interval to a 5s minimum).
//
// Labels are getters over the Paraglide messages so every consumer
// (IntervalSelect options, humanInterval below) localizes and tracks
// locale changes without changing the `{ value, label }` shape.
import { m } from "#lib/paraglide/messages.js";

export const INTERVAL_PRESETS: { value: number; label: string }[] = [
  {
    value: 300,
    get label() {
      return m.interval_preset_5_minutes();
    },
  },
  {
    value: 900,
    get label() {
      return m.interval_preset_15_minutes();
    },
  },
  {
    value: 1800,
    get label() {
      return m.interval_preset_30_minutes();
    },
  },
  {
    value: 3600,
    get label() {
      return m.interval_preset_hour();
    },
  },
  {
    value: 21600,
    get label() {
      return m.interval_preset_6_hours();
    },
  },
  {
    value: 86400,
    get label() {
      return m.interval_preset_day();
    },
  },
];

export function isPresetInterval(seconds: number | null | undefined): boolean {
  return typeof seconds === "number" && INTERVAL_PRESETS.some((p) => p.value === seconds);
}

/** Lowercase preset label ("every 5 minutes"), or a plain "every N seconds". */
export function humanInterval(seconds: number): string {
  const preset = INTERVAL_PRESETS.find((p) => p.value === seconds);
  if (preset) return preset.label.charAt(0).toLowerCase() + preset.label.slice(1);
  return m.interval_every_seconds({ count: seconds });
}
