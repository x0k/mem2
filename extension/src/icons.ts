// Icons used by the popup, options page and pipeline editor.
//
// unplugin-icons turns each import into a tiny Svelte component, so only the
// icons that are actually used end up in the page bundle. The icon set lives in
// devDependencies; the service worker never imports this module.

import type { Component } from "svelte";
import Ban from "~icons/lucide/ban";
import BookOpen from "~icons/lucide/book-open";
import ChevronDown from "~icons/lucide/chevron-down";
import ChevronUp from "~icons/lucide/chevron-up";
import Check from "~icons/lucide/circle-check";
import CircleDot from "~icons/lucide/circle-dot";
import Failed from "~icons/lucide/circle-x";
import Clock from "~icons/lucide/clock";
import DatabaseBackup from "~icons/lucide/database-backup";
import Download from "~icons/lucide/download";
import ExternalLink from "~icons/lucide/external-link";
import FileText from "~icons/lucide/file-text";
import Highlighter from "~icons/lucide/highlighter";
import Info from "~icons/lucide/info";
import KeyRound from "~icons/lucide/key-round";
import Link from "~icons/lucide/link";
import Plug from "~icons/lucide/plug";
import Plus from "~icons/lucide/plus";
import RotateCcw from "~icons/lucide/rotate-ccw";
import Save from "~icons/lucide/save";
import ScanEye from "~icons/lucide/scan-eye";
import Settings from "~icons/lucide/settings";
import ShieldCheck from "~icons/lucide/shield-check";
import Sparkles from "~icons/lucide/sparkles";
import TextSelect from "~icons/lucide/text-select";
import Trash from "~icons/lucide/trash";
import Upload from "~icons/lucide/upload";
import Workflow from "~icons/lucide/workflow";
import X from "~icons/lucide/x";
import Youtube from "~icons/lucide/youtube";

import type { PipelineNodeKind } from "./types";

export type UiIcon = Component<{
  class?: string;
  "aria-hidden"?: boolean | "true" | "false";
}>;

export const nodeIcons: Record<PipelineNodeKind, UiIcon> = {
  entry: CircleDot,
  url: Link,
  seen: Clock,
  quality: ScanEye,
  decision: Sparkles,
  capture: Save,
  skip: Ban,
};

// Accent per node kind. Mid-tone and token accents read on both themes.
export const nodeAccents: Record<string, string> = {
  entry: "var(--mem2-accent)",
  url: "#ec4899",
  seen: "#64748b",
  quality: "#f59e0b",
  decision: "#a855f7",
  capture: "var(--mem2-ok)",
  skip: "#f59e0b",
};

export const icons = {
  connection: Plug,
  capture: ScanEye,
  clock: Clock,
  link: Link,
  preview: FileText,
  highlight: Highlighter,
  selection: TextSelect,
  settings: Settings,
  pipeline: Workflow,
  backup: DatabaseBackup,
  about: BookOpen,
  add: Plus,
  delete: Trash,
  close: X,
  save: Save,
  check: Check,
  failed: Failed,
  info: Info,
  external: ExternalLink,
  reset: RotateCcw,
  upload: Upload,
  download: Download,
  up: ChevronUp,
  down: ChevronDown,
  key: KeyRound,
  privacy: ShieldCheck,
  youtube: Youtube,
};
