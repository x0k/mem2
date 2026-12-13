import { m } from "#lib/paraglide/messages.js";
import type { Platform, ToolsConfig } from "#lib/tauri";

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

// Capability names accepted in `tools.commands`, mirroring the backend
// registry (collector/src/tools.rs); order is the Settings form's.
export const CAPABILITIES = [
  "extract_pdf_text",
  "ocr_image",
  "ocr_pdf",
  "render_pdf_pages",
  "transcribe",
  "fetch_subtitles",
  "download_audio",
  "extract_audio",
  "extract_subtitles",
  "segment_audio",
  "prepare_pdf",
  "pre_extract",
  "post_capture",
] as const;
export type Capability = (typeof CAPABILITIES)[number];

export const CAPABILITY_EXAMPLES: Record<Capability, string> = {
  extract_pdf_text: "pdftotext -layout {file} -",
  ocr_image: "tesseract {file} stdout",
  ocr_pdf: "ocrmypdf --skip-text {file} {dir}/{stem}-ocr.pdf --sidecar {dir}/{stem}.txt",
  render_pdf_pages: "pdftoppm -png -r 250 {file} {dir}/page",
  transcribe: "whisper {file} --model base --output_format txt --output_dir {dir}",
  fetch_subtitles:
    "yt-dlp --skip-download --write-auto-subs --write-subs --sub-langs en.* --sub-format vtt --output {dir}/{stem} {url}",
  download_audio: "yt-dlp -x --audio-format wav --audio-quality 0 -o {dir}/{stem}.%(ext)s {url}",
  extract_audio:
    "ffmpeg -y -nostats -loglevel error -i {file} -vn -ac 1 -ar 16000 {dir}/{stem}.wav",
  extract_subtitles: "ffmpeg -nostats -loglevel error -i {file} -map 0:s:0 -f srt -",
  segment_audio:
    "ffmpeg -y -nostats -loglevel error -i {file} -vn -ac 1 -ar 16000 -f segment -segment_time {secs} -segment_format wav {dir}/{stem}-%03d.wav",
  prepare_pdf: "qpdf --password={password} {file} {dir}/{stem}-prepared.pdf",
  pre_extract: "my-preprocess {file}",
  post_capture: "my-hook {file} {external_id}",
};

// Windows: zip-installed native tools usually aren't on PATH, so they get
// `C:\tools\<name>.exe`; pip console scripts (whisper/yt-dlp/ocrmypdf) stay
// bare since pip shims them onto PATH. Backslashes are literal path joins
// (the backend splitter keeps them), unlike unix forward slashes.
export const CAPABILITY_EXAMPLES_WINDOWS: Record<Capability, string> = {
  extract_pdf_text: "C:\\tools\\pdftotext.exe -layout {file} -",
  ocr_image: "C:\\tools\\tesseract.exe {file} stdout",
  ocr_pdf: "ocrmypdf --skip-text {file} {dir}\\{stem}-ocr.pdf --sidecar {dir}\\{stem}.txt",
  render_pdf_pages: "C:\\tools\\pdftoppm.exe -png -r 250 {file} {dir}\\page",
  transcribe: "whisper {file} --model base --output_format txt --output_dir {dir}",
  fetch_subtitles:
    "yt-dlp --skip-download --write-auto-subs --write-subs --sub-langs en.* --sub-format vtt --output {dir}\\{stem} {url}",
  download_audio: "yt-dlp -x --audio-format wav --audio-quality 0 -o {dir}\\{stem}.%(ext)s {url}",
  extract_audio:
    "C:\\tools\\ffmpeg.exe -y -nostats -loglevel error -i {file} -vn -ac 1 -ar 16000 {dir}\\{stem}.wav",
  extract_subtitles: "C:\\tools\\ffmpeg.exe -nostats -loglevel error -i {file} -map 0:s:0 -f srt -",
  segment_audio:
    "C:\\tools\\ffmpeg.exe -y -nostats -loglevel error -i {file} -vn -ac 1 -ar 16000 -f segment -segment_time {secs} -segment_format wav {dir}\\{stem}-%03d.wav",
  prepare_pdf: "C:\\tools\\qpdf.exe --password={password} {file} {dir}\\{stem}-prepared.pdf",
  pre_extract: "my-preprocess {file}",
  post_capture: "my-hook {file} {external_id}",
};

export function capabilityExamples(platform: Platform): Record<Capability, string> {
  return platform === "windows" ? CAPABILITY_EXAMPLES_WINDOWS : CAPABILITY_EXAMPLES;
}

/// Validation message for an env-var *name* field, or undefined when
/// blank/valid. Names follow the usual `[A-Za-z_][A-Za-z0-9_]*` shape.
export function envVarNameError(value: string | null | undefined): string | undefined {
  if (!value) return undefined;
  return /^[A-Za-z_][A-Za-z0-9_]*$/.test(value) ? undefined : m.sources_env_var_name_error();
}

/// The Settings command field that unblocks video capture: subtitle
/// extraction or ffmpeg audio extraction first, then transcription.
export function videoSetupCommand(tools: ToolsConfig | null | undefined): Capability {
  return tools?.commands?.extract_audio?.trim() ? "transcribe" : "extract_audio";
}

export function toolReadiness(tools: ToolsConfig | null | undefined): ToolReadiness {
  const commands = tools?.commands ?? {};
  const hasCommand = (name: Capability): boolean => {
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
