// URL canonicalisation shared with the server through the `urlcanon` crate.
//
// The server treats `url` as provenance and never rewrites it, so the same page
// only maps to one document if the client sends a stable `external_id`. Compiling
// the crate to WebAssembly is what keeps that key identical to the canonical form
// the server knows: there is one implementation, not a Rust one and a TypeScript
// approximation of it.
//
// The wasm module next to this file is compiled from the crate by
// `ui/scripts/build-urlcanon.mjs` (the extension build regenerates it there
// too) and committed, so web builds need no Rust toolchain. It is inlined as
// base64 and compiled synchronously the first time `canonicalize` runs:
// Vite's asynchronous wasm forms (a direct import or `?init`) make the module
// graph async, and Chrome forbids top-level await in an extension service
// worker. Inlining also keeps the worker self-contained: there is no second
// request or extension asset to package. The trade-off is bundle size, so
// `urlcanon` is built with the size-optimised `wasm` profile.

import wasmDataUrl from "./urlcanon.wasm?inline";

type UrlcanonExports = {
  memory: WebAssembly.Memory;
  urlcanon_alloc(len: number): number;
  urlcanon_free(ptr: number, len: number): void;
  /// A packed `(pointer << 32) | length`, or 0 when the input is not a web URL.
  urlcanon_canonicalize(ptr: number, len: number): bigint;
};

let exports: UrlcanonExports | null = null;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

function decode(dataUrl: string): Uint8Array<ArrayBuffer> {
  const comma = dataUrl.indexOf(",");
  const binary = atob(comma >= 0 ? dataUrl.slice(comma + 1) : dataUrl);
  const bytes = new Uint8Array(new ArrayBuffer(binary.length));
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function instance(): UrlcanonExports {
  if (!exports) {
    exports = new WebAssembly.Instance(new WebAssembly.Module(decode(wasmDataUrl)), {})
      .exports as unknown as UrlcanonExports;
  }
  return exports;
}

/// Returns the canonical form of `raw`, or null for anything that is not an
/// http(s) URL with a host.
export function canonicalize(raw: unknown): string | null {
  const text = String(raw ?? "");
  if (!text) return null;
  const wasm = instance();

  const input = encoder.encode(text);
  const inputPtr = wasm.urlcanon_alloc(input.length);
  if (!inputPtr) return null;
  new Uint8Array(wasm.memory.buffer, inputPtr, input.length).set(input);

  try {
    const packed = wasm.urlcanon_canonicalize(inputPtr, input.length);
    if (packed === 0n) return null;
    const outputPtr = Number(packed >> 32n);
    const outputLen = Number(packed & 0xffffffffn);
    try {
      return decoder.decode(new Uint8Array(wasm.memory.buffer, outputPtr, outputLen));
    } finally {
      wasm.urlcanon_free(outputPtr, outputLen);
    }
  } finally {
    wasm.urlcanon_free(inputPtr, input.length);
  }
}
