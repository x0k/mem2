import type { ToolsConfig } from "../tauri";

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
