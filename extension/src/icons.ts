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
import KeyRound from "~icons/lucide/key-round";
import Link from "~icons/lucide/link";
import List from "~icons/lucide/list";
import Loader from "~icons/lucide/loader";
import Plug from "~icons/lucide/plug";
import Plus from "~icons/lucide/plus";
import RotateCcw from "~icons/lucide/rotate-ccw";
import Save from "~icons/lucide/save";
import ScanEye from "~icons/lucide/scan-eye";
import Server from "~icons/lucide/server";
import ShieldCheck from "~icons/lucide/shield-check";
import Sparkles from "~icons/lucide/sparkles";
import Split from "~icons/lucide/split";
import Trash from "~icons/lucide/trash";
import Type from "~icons/lucide/type";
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
