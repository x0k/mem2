import { readFile, stat } from "node:fs/promises";

import { describe, expect, it } from "vitest";

const dist = new URL("../dist/", import.meta.url);
const firefoxDist = new URL("../dist-firefox/", import.meta.url);

async function text(name: string, from: URL = dist): Promise<string> {
  return readFile(new URL(name, from), "utf8");
}

describe("built extension/dist", () => {
  it("has a manifest that points at the bundled worker and pages", async () => {
    const manifest = JSON.parse(await text("manifest.json"));
    const pkg = JSON.parse(await readFile(new URL("../../package.json", import.meta.url), "utf8"));
    expect(manifest.manifest_version).toBe(3);
    expect(manifest.name).toBe("mem2 Capture");
    expect(manifest.version).toBe(pkg.version.split(/[-+]/)[0]);
    expect(manifest.background.service_worker).toBe("background.js");
    expect(manifest.background.scripts).toBeUndefined();
    expect(manifest.browser_specific_settings).toBeUndefined();
    // The floor that makes the native `browser` namespace unconditional.
    expect(manifest.minimum_chrome_version).toBe("148");
    expect(manifest.action.default_popup).toBe("popup.html");
    expect(manifest.options_ui.page).toBe("options.html");
  });

  it("ships the docs favicon and every toolbar status variant", async () => {
    const manifest = JSON.parse(await text("manifest.json"));
    for (const size of [16, 32, 48, 128]) {
      expect(manifest.icons[String(size)]).toBe(`icons/base-${size}.png`);
      expect(manifest.action.default_icon[String(size)]).toBe(`icons/base-${size}.png`);
    }
    for (const variant of ["base", "ready", "skip", "queued", "error"]) {
      for (const size of [16, 32, 48, 128]) {
        await expect(stat(new URL(`icons/${variant}-${size}.png`, dist))).resolves.toBeTruthy();
      }
    }
  });

  it("ships the worker as one self-contained file", async () => {
    const source = await text("background.js");
    expect(source).not.toMatch(/^\s*import\s/m);
    expect(source).not.toMatch(/^\s*export\s/m);
    expect(source).toMatch(/runtime\.onMessage\.addListener/);
  });

  it("references only assets that were actually emitted", async () => {
    for (const [html, script] of [
      ["popup.html", "popup.js"],
      ["options.html", "options.js"],
    ] as const) {
      const page = await text(html);
      expect(page).toContain(`id="app"`);
      expect(page).toContain(`src="${script}"`);
      expect((await text(script)).length).toBeGreaterThan(100);
      for (const [, ref] of page.matchAll(/(?:href|src)="([^"]+)"/g)) {
        await expect(text(ref)).resolves.toBeTruthy();
      }
    }
    await expect(text("style.css")).resolves.toContain("body");
  });

  it("extracts SvelteFlow CSS into the options stylesheet", async () => {
    const page = await text("options.html");
    expect(page).toContain('href="options.css"');
    expect(await text("options.css")).toContain(".svelte-flow__handle");
  });

  it("extracts scoped component CSS into the popup stylesheet", async () => {
    const page = await text("popup.html");
    expect(page).toContain('href="popup.css"');
    expect(await text("popup.css")).toContain(".topbar");
  });

  it("ships the Svelte pages as self-contained bundles", async () => {
    for (const script of ["popup.js", "options.js"] as const) {
      const source = await text(script);
      expect(source).not.toMatch(/^\s*import\s/m);
      expect(source).not.toMatch(/^\s*export\s/m);
      expect(source).toContain("missing #app");
    }
  });
});

describe("built extension/dist-firefox", () => {
  it("has a Firefox manifest over the same bundles", async () => {
    const manifest = JSON.parse(await text("manifest.json", firefoxDist));
    const chrome = JSON.parse(await text("manifest.json"));
    expect(manifest.manifest_version).toBe(3);
    expect(manifest.version).toBe(chrome.version);
    // Same bundle, event-page form: Firefox has no MV3 background service
    // workers, and the Chromium signing key / CSP must not leak across.
    expect(manifest.background.scripts).toEqual(["background.js"]);
    expect(manifest.background.type).toBe("module");
    expect(manifest.background.service_worker).toBeUndefined();
    expect(manifest.key).toBeUndefined();
    expect(manifest.minimum_chrome_version).toBeUndefined();
    expect(manifest.content_security_policy).toBeUndefined();
    const gecko = manifest.browser_specific_settings?.gecko;
    expect(gecko?.id).toBe("mem2-capture@x0k.github.io");
    expect(gecko?.strict_min_version).toBe("128.0");
    expect(manifest.action.default_popup).toBe("popup.html");
    expect(manifest.options_ui.page).toBe("options.html");
  });

  it("ships byte-identical bundles to the Chromium build", async () => {
    // One source, one compile: only the manifest differs per target.
    for (const file of ["background.js", "popup.js", "options.js"]) {
      expect(await text(file, firefoxDist)).toBe(await text(file));
    }
    const source = await text("background.js", firefoxDist);
    expect(source).not.toMatch(/^\s*import\s/m);
    expect(source).toMatch(/runtime\.onMessage\.addListener/);
  });
});
