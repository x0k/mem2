import { m } from "#lib/paraglide/messages.js";
import type { ToolsConfig } from "#lib/tauri";

// External-tool readiness for capture formats, mirroring the backend
// extract logic (collector `extract.rs` / `tools.rs`): which formats work
// with the tools configured right now. Shared by the Capture dropzone
// list and the Add Source wizard tiles so both agree.
export interface ToolReadiness {
  ocrImage: boolean;
  ocrPdf: boolean;
  audio: boolean;
  video: boolean;
}

/// Validation message for an env-var *name* field, or undefined when
/// blank/valid. Names follow the usual `[A-Za-z_][A-Za-z0-9_]*` shape.
export function envVarNameError(value: string | null | undefined): string | undefined {
  if (!value) return undefined;
  return /^[A-Za-z_][A-Za-z0-9_]*$/.test(value) ? undefined : m.sources_env_var_name_error();
}

/// The Settings command field that unblocks video capture: subtitle
/// extraction or ffmpeg audio extraction first, then transcription.
export function videoSetupCommand(tools: ToolsConfig | null | undefined): string {
  return tools?.commands?.extract_audio?.trim() ? "transcribe" : "extract_audio";
}

export function toolReadiness(tools: ToolsConfig | null | undefined): ToolReadiness {
  const commands = tools?.commands ?? {};
  const hasCommand = (name: string): boolean => {
    const command = commands[name];
    return typeof command === "string" && command.trim().length > 0;
  };
  const canTranscribe = hasCommand("transcribe") || !!tools?.stt?.url?.trim();
  return {
    ocrImage: hasCommand("ocr_image"),
    ocrPdf:
      (tools?.ocr_mode ?? "") !== "skip" && (hasCommand("ocr_pdf") || hasCommand("ocr_image")),
    audio: canTranscribe,
    video: hasCommand("extract_subtitles") || (hasCommand("extract_audio") && canTranscribe),
  };
}
