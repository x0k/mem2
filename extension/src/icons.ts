// Icons used by the popup, options page and pipeline editor.
//
// unplugin-icons turns each import into a tiny Svelte component, so only the
// icons that are actually used end up in the page bundle. The icon set lives in
// devDependencies; the service worker never imports this module.

import type { Component } from "svelte";
import CircleDot from "~icons/lucide/circle-dot";
import Link from "~icons/lucide/link";
import Split from "~icons/lucide/split";
import List from "~icons/lucide/list";
import Youtube from "~icons/lucide/youtube";
import Clock from "~icons/lucide/clock";
import Type from "~icons/lucide/type";
import ScanEye from "~icons/lucide/scan-eye";
import Sparkles from "~icons/lucide/sparkles";
import Save from "~icons/lucide/save";
import Ban from "~icons/lucide/ban";
import Plug from "~icons/lucide/plug";
import Workflow from "~icons/lucide/workflow";
import DatabaseBackup from "~icons/lucide/database-backup";
import BookOpen from "~icons/lucide/book-open";
import Plus from "~icons/lucide/plus";
import Trash from "~icons/lucide/trash";
import X from "~icons/lucide/x";
import Check from "~icons/lucide/circle-check";
import Failed from "~icons/lucide/circle-x";
import Loader from "~icons/lucide/loader";
import ExternalLink from "~icons/lucide/external-link";
import RotateCcw from "~icons/lucide/rotate-ccw";
import Upload from "~icons/lucide/upload";
import Download from "~icons/lucide/download";
import ChevronUp from "~icons/lucide/chevron-up";
import ChevronDown from "~icons/lucide/chevron-down";
import KeyRound from "~icons/lucide/key-round";
import Server from "~icons/lucide/server";
import ShieldCheck from "~icons/lucide/shield-check";
import type { PipelineNodeKind } from "./types";

export type UiIcon = Component<{
  class?: string;
  "aria-hidden"?: boolean | "true" | "false";
}>;

export const nodeIcons: Record<PipelineNodeKind, UiIcon> = {
  entry: CircleDot,
  url: Link,
  switch: Split,
  registry: List,
  youtube: Youtube,
  seen: Clock,
  "min-chars": Type,
  quality: ScanEye,
  decision: Sparkles,
  capture: Save,
  skip: Ban,
};

export const icons = {
  connection: Plug,
  capture: ScanEye,
  pipeline: Workflow,
  backup: DatabaseBackup,
  about: BookOpen,
  add: Plus,
  delete: Trash,
  close: X,
  save: Save,
  check: Check,
  failed: Failed,
  loading: Loader,
  external: ExternalLink,
  reset: RotateCcw,
  upload: Upload,
  download: Download,
  up: ChevronUp,
  down: ChevronDown,
  key: KeyRound,
  server: Server,
  privacy: ShieldCheck,
  youtube: Youtube,
};
