import { goto } from "$app/navigation";
import { resolve } from "$app/paths";

export type CollectorTab = "sources" | "settings" | "logs";

export type CollectorSettingsView = "form" | "raw";

export const COLLECTOR_TABS: readonly CollectorTab[] = ["sources", "settings", "logs"];

export function isCollectorTab(value: string | null): value is CollectorTab {
  return value !== null && (COLLECTOR_TABS as readonly string[]).includes(value);
}

export function gotoAddSource(): void {
  void goto(resolve("/collector?tab=sources&add=1"), { replace: true, reset: false });
}

export function gotoCollectorTab(tab: CollectorTab): void {
  void goto(resolve(`/collector?tab=${tab}`), { replace: true, reset: false });
}

export function gotoCollectorSettings(view: CollectorSettingsView, focusCommand?: string): void {
  void goto(
    resolve(`/collector?tab=settings&view=${view}${focusCommand ? `&focus=${focusCommand}` : ""}`),
    { replace: true, reset: false },
  );
}

export function gotoCollectorToolCommand(name: string): void {
  gotoCollectorSettings("form", name);
}
