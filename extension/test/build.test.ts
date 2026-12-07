import { readFile, stat } from "node:fs/promises";
import { describe, expect, it } from "vitest";

const dist = new URL("../dist/", import.meta.url);

async function text(name: string): Promise<string> {
  return readFile(new URL(name, dist), "utf8");
}

describe("built extension/dist", () => {
  it("has a manifest that points at the bundled worker and pages", async () => {
    const manifest = JSON.parse(await text("manifest.json"));
    const pkg = JSON.parse(await readFile(new URL("../../package.json", import.meta.url), "utf8"));
    expect(manifest.manifest_version).toBe(3);
    expect(manifest.name).toBe("mem2 Capture");
    expect(manifest.version).toBe(pkg.version.split(/[-+]/)[0]);
    expect(manifest.background.service_worker).toBe("background.js");
    expect(manifest.action.default_popup).toBe("popup.html");
    expect(manifest.options_ui.page).toBe("options.html");
  });

  it("ships the docs favicon and every toolbar status variant", async () => {
    const manifest = JSON.parse(await text("manifest.json"));
    for (const size of [16, 32, 48, 128]) {
      expect(manifest.icons[String(size)]).toBe(`icons/base-${size}.png`);
      expect(manifest.action.default_icon[String(size)]).toBe(
        `icons/base-${size}.png`,
      );
    }
    for (const variant of ["base", "ready", "skip", "queued", "error"]) {
      for (const size of [16, 32, 48, 128]) {
        await expect(
          stat(new URL(`icons/${variant}-${size}.png`, dist)),
        ).resolves.toBeTruthy();
      }
    }
  });

  it("ships the worker as one self-contained file", async () => {
    const source = await text("background.js");
    expect(source).not.toMatch(/^\s*import\s/m);
    expect(source).not.toMatch(/^\s*export\s/m);
    expect(source).toContain("chrome.runtime.onMessage.addListener");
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
    expect(await text("popup.css")).toContain("header");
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
