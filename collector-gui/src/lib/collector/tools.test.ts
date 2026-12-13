import { describe, expect, it } from "vitest";

import type { Platform, ToolsConfig } from "#lib/tauri";

import {
  CAPABILITIES,
  CAPABILITY_EXAMPLES,
  CAPABILITY_EXAMPLES_WINDOWS,
  capabilityExamples,
  envVarNameError,
  toolReadiness,
  videoSetupCommand,
} from "./tools";

function tools(partial: Partial<ToolsConfig> = {}): ToolsConfig {
  return { stt: {}, commands: {}, ...partial };
}

describe("toolReadiness", () => {
  it("reports nothing ready with no tools configured", () => {
    expect(toolReadiness(tools())).toEqual({
      ocrImage: false,
      ocrPdf: false,
      audio: false,
      video: false,
    });
    expect(toolReadiness(null)).toEqual({
      ocrImage: false,
      ocrPdf: false,
      audio: false,
      video: false,
    });
  });

  it("ocr_image enables images and scanned PDFs", () => {
    const readiness = toolReadiness(tools({ commands: { ocr_image: "tesseract" } }));
    expect(readiness.ocrImage).toBe(true);
    expect(readiness.ocrPdf).toBe(true);
    expect(readiness.audio).toBe(false);
  });

  it("ocr_mode skip disables scanned-PDF readiness", () => {
    const readiness = toolReadiness(tools({ ocr_mode: "skip", commands: { ocr_pdf: "ocrmypdf" } }));
    expect(readiness.ocrPdf).toBe(false);
  });

  it("audio needs a transcribe command or an STT URL", () => {
    expect(toolReadiness(tools({ commands: { transcribe: "whisper" } })).audio).toBe(true);
    expect(toolReadiness(tools({ stt: { url: "https://api.example.com/stt" } })).audio).toBe(true);
    expect(toolReadiness(tools({ stt: { url: "  " } })).audio).toBe(false);
  });

  it("video needs subtitle extraction, or ffmpeg plus transcription", () => {
    expect(toolReadiness(tools({ commands: { extract_subtitles: "yt-dlp" } })).video).toBe(true);
    expect(toolReadiness(tools({ commands: { extract_audio: "ffmpeg" } })).video).toBe(false);
    expect(
      toolReadiness(tools({ commands: { extract_audio: "ffmpeg", transcribe: "whisper" } })).video,
    ).toBe(true);
  });
});

describe("capabilityExamples", () => {
  it("covers every capability in both maps", () => {
    expect(Object.keys(CAPABILITY_EXAMPLES).toSorted()).toEqual([...CAPABILITIES].toSorted());
    expect(Object.keys(CAPABILITY_EXAMPLES_WINDOWS).toSorted()).toEqual(
      [...CAPABILITIES].toSorted(),
    );
  });

  it("returns windows examples on windows", () => {
    const examples = capabilityExamples("windows");
    expect(examples.extract_pdf_text).toContain(".exe");
    expect(examples.extract_pdf_text).toContain("{file}");
    expect(examples.ocr_image).toContain("tesseract.exe");
    expect(examples.extract_audio).toContain("ffmpeg.exe");
    expect(examples.extract_audio).toContain("{dir}\\{stem}.wav");
    expect(examples.prepare_pdf).toContain("qpdf.exe");
    expect(examples.prepare_pdf).toContain("{dir}\\{stem}-prepared.pdf");
    expect(examples.fetch_subtitles).toContain("{dir}\\{stem}");
    expect(examples.transcribe).toBe(
      "whisper {file} --model base --output_format txt --output_dir {dir}",
    );
  });

  it("falls back to the unix examples for other platforms", () => {
    for (const platform of ["linux", "macos", "other"] as Platform[]) {
      const examples = capabilityExamples(platform);
      expect(examples).toBe(CAPABILITY_EXAMPLES);
      expect(examples.extract_pdf_text).toBe("pdftotext -layout {file} -");
      expect(examples.extract_audio).toContain("{dir}/{stem}.wav");
      expect(examples.fetch_subtitles).toContain("{dir}/{stem}");
    }
  });
});

describe("videoSetupCommand", () => {
  it("points at extract_audio until it is configured, then transcribe", () => {
    expect(videoSetupCommand(tools())).toBe("extract_audio");
    expect(videoSetupCommand(tools({ commands: { extract_audio: "ffmpeg" } }))).toBe("transcribe");
  });
});

describe("envVarNameError", () => {
  it("accepts blank and well-formed names", () => {
    expect(envVarNameError(undefined)).toBeUndefined();
    expect(envVarNameError(null)).toBeUndefined();
    expect(envVarNameError("")).toBeUndefined();
    expect(envVarNameError("MEM2_API_KEY")).toBeUndefined();
    expect(envVarNameError("_PRIVATE1")).toBeUndefined();
  });

  it("rejects malformed names", () => {
    expect(envVarNameError("bad-name")).toBeDefined();
    expect(envVarNameError("9LIVES")).toBeDefined();
    expect(envVarNameError("has space")).toBeDefined();
  });
});
