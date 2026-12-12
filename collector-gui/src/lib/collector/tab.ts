import { goto } from "$app/navigation";
import { resolve } from "$app/paths";

export type CollectorTab = "sources" | "logs" | "yaml";

export const COLLECTOR_TABS: readonly CollectorTab[] = ["sources", "logs", "yaml"];

export function isCollectorTab(value: string | null): value is CollectorTab {
  return value !== null && (COLLECTOR_TABS as readonly string[]).includes(value);
}

export function gotoAddSource(): void {
  void goto(resolve("/collector?tab=sources&add=1"), { replace: true, reset: false });
}

export function gotoCollectorTab(tab: CollectorTab): void {
  const options = { replace: true, reset: false } as const;
  switch (tab) {
    case "logs":
      void goto(resolve("/collector?tab=logs"), options);
      break;
    case "yaml":
      void goto(resolve("/collector?tab=yaml"), options);
      break;
    default:
      void goto(resolve("/collector?tab=sources"), options);
      break;
  }
}
