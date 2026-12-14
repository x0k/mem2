import { describe, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";

import DiscoverPanel, {
  type DiscoverLabels,
  type DiscoverResponseData,
} from "../src/lib/DiscoverPanel.svelte";

const labels: DiscoverLabels = {
  title: "Discover",
  searchingWeb: "Searching the web…",
  notSavedHint: "Web results are not saved until you capture one.",
  noResults: "No web results.",
  untitledResult: "Untitled result",
  noExcerpt: "This result has no excerpt to capture.",
  capture: "Capture",
  capturing: "Capturing…",
  relevanceScoreTitle: "Relevance score",
  score: (score) => `score ${score}`,
  resultsSummary: (count, tookMs) => `${count} result(s) · ${tookMs} ms · not saved`,
  openOriginal: "Open original",
};

const RESPONSE: DiscoverResponseData = {
  tookMs: 12,
  results: [
    {
      title: "Brushless motors",
      url: "https://example.test/motors",
      content: "How brushless motors commute.",
      score: 0.75,
    },
    { title: null, url: "https://example.test/empty", content: "  ", score: null },
  ],
};

function failureText(failure: { reason: string; error?: unknown }): string {
  return failure.reason === "error" ? String(failure.error) : failure.reason;
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Polls until `check` stops throwing (the panel debounces 600ms before calling). */
async function waitFor(check: () => void): Promise<void> {
  const deadline = Date.now() + 5000;
  for (;;) {
    try {
      check();
      return;
    } catch (error) {
      if (Date.now() > deadline) throw error;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }
}

function captureButtons(): HTMLButtonElement[] {
  return [...document.querySelectorAll<HTMLButtonElement>("button")].filter(
    (button) => button.textContent?.trim() === "Capture",
  );
}

describe("DiscoverPanel", () => {
  test("renders its chrome but never searches for an empty query", async () => {
    const discover = vi.fn(async () => RESPONSE);
    const screen = await render(DiscoverPanel, {
      query: "  ",
      labels,
      discover,
      captureResult: vi.fn(async () => ({ status: "created", id: "doc-1" })),
      failureText,
      errorText,
      onCaptured: vi.fn(),
    });

    // Visibility is the parent's call (mount only while a web search should
    // be on screen); the panel itself always renders and just never searches.
    await expect.element(screen.getByRole("heading", { name: "Discover" })).toBeInTheDocument();
    expect(discover).not.toHaveBeenCalled();
  });

  test("searches for the query and renders the web results", async () => {
    const discover = vi.fn(async () => RESPONSE);
    const screen = await render(DiscoverPanel, {
      query: "brushless",
      labels,
      discover,
      captureResult: vi.fn(async () => ({ status: "created", id: "doc-1" })),
      failureText,
      errorText,
      onCaptured: vi.fn(),
    });

    await waitFor(() => {
      if (!discover.mock.calls.length || !document.body.textContent?.includes("Brushless motors")) {
        throw new Error("results not rendered yet");
      }
    });
    expect(discover).toHaveBeenCalledWith(
      { query: "brushless", max_results: 5 },
      expect.anything(),
    );
    await expect.element(screen.getByRole("heading", { name: "Discover" })).toBeInTheDocument();
    await expect.element(screen.getByText("score 0.750")).toBeInTheDocument();
    await expect.element(screen.getByText("2 result(s) · 12 ms · not saved")).toBeInTheDocument();
  });

  test("capturing a result posts its excerpt and reports the outcome", async () => {
    const captureResult = vi.fn(async () => ({ status: "created", id: "doc-1" }));
    const onCaptured = vi.fn();
    await render(DiscoverPanel, {
      query: "brushless",
      labels,
      discover: vi.fn(async () => RESPONSE),
      captureResult,
      failureText,
      errorText,
      onCaptured,
    });

    await waitFor(() => {
      if (captureButtons().length !== 2) throw new Error("results not rendered yet");
    });
    await captureButtons()[0].click();

    await waitFor(() => {
      if (!document.body.textContent?.includes("created: doc-1")) {
        throw new Error("capture outcome not shown yet");
      }
    });
    expect(captureResult).toHaveBeenCalledWith({
      body: "How brushless motors commute.",
      source_type: "web",
      title: "Brushless motors",
      url: "https://example.test/motors",
    });
    expect(onCaptured).toHaveBeenCalledTimes(1);
  });

  test("a result without an excerpt is not captured", async () => {
    const captureResult = vi.fn(async () => ({ status: "created", id: "doc-1" }));
    await render(DiscoverPanel, {
      query: "brushless",
      labels,
      discover: vi.fn(async () => RESPONSE),
      captureResult,
      failureText,
      errorText,
      onCaptured: vi.fn(),
    });

    await waitFor(() => {
      if (captureButtons().length !== 2) throw new Error("results not rendered yet");
    });
    await captureButtons()[1].click();

    await waitFor(() => {
      if (!document.body.textContent?.includes("This result has no excerpt to capture.")) {
        throw new Error("no-excerpt note not shown yet");
      }
    });
    expect(captureResult).not.toHaveBeenCalled();
  });
});
