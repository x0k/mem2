import { createRawSnippet } from "svelte";
import { describe, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";
import { userEvent } from "vitest/browser";

import type { DocumentCardLabels } from "../src/lib/DocumentCard.svelte";
import type { PagedListLabels } from "../src/lib/PagedList.svelte";
import SearchPanel, {
  type SearchLabels,
  type SearchPageLoader,
} from "../src/lib/SearchPanel.svelte";

const labels: SearchLabels = {
  modeLabel: "Search mode",
  modeHybrid: "Best match",
  modeText: "Exact words",
  modeSemantic: "By meaning",
  searchLabel: "Search",
  searchPlaceholder: "Search…",
  searchInputAriaLabel: "Search memories",
  sourceLabel: "Source",
  sourceAny: "Any",
  domainLabel: "Domain",
  sinceLabel: "Since",
  untilLabel: "Until",
  clearLabel: "Clear",
  clearFilters: "Clear filters",
  webResultsLabel: "Web results",
  discoverOff: "No web results",
  discoverBelow: "Show web results below",
  discoverBelowShort: "Below",
  discoverColumns: "Show web results in two columns",
  discoverColumnsShort: "Two columns",
  categoriesLoadFailed: "Couldn't load categories.",
  retry: "Retry",
};

const listLabels: PagedListLabels = {
  loading: "Loading…",
  retry: "Retry",
  loadMore: "Load more",
  noMoreResults: "No more results.",
  selectAll: "Select all",
  selectAllMatching: "Select all matching",
  selectedCount: (count) => `${count} selected`,
  selectDocument: (title) => `Select ${title}`,
  actions: "Actions",
  bulkDeleteAction: "Delete selected",
  bulkDeleteConfirmMessage: (count) => `Delete ${count}?`,
  bulkDeleteConfirmLabel: "Delete",
};

const cardLabels: DocumentCardLabels = {
  matchedBoth: "both",
  matchedText: "text",
  matchedSemantic: "meaning",
  percentSimilar: (percent) => `${percent}% similar`,
  vectorDistanceTitle: (distance) => `distance ${distance}`,
  cosineDistanceTitle: (distance) => `distance ${distance}`,
  filterByCategory: (kind, label) => `${kind}:${label}`,
  filterByDomain: (domain) => domain,
  notFullyEmbedded: "not fully embedded",
  openOriginal: "Open original",
  chunk: (number) => `chunk ${number}`,
  wordCount: (count) => `${count} words`,
};

/** Polls until `check` stops throwing (the panel debounces its calls). */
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

describe("SearchPanel", () => {
  test("searches through the injected loader and mounts web results only when toggled on", async () => {
    localStorage.removeItem("mem2.discover.mode");
    const loadPage = vi.fn<SearchPageLoader>(async () => ({
      cards: [],
      count: 0,
      total: 0,
      hasMore: false,
    }));
    const discover = vi.fn(async () => ({
      tookMs: 5,
      results: [
        { title: "Web hit", url: "https://example.test", content: "An excerpt.", score: null },
      ],
    }));
    const screen = await render(SearchPanel, {
      labels,
      listLabels,
      cardLabels,
      loadPage,
      listCategories: async () => ({
        categories: [{ kind: "topic", label: "technology", count: 3 }],
      }),
      categoryKinds: ["topic", "durability", "language"],
      categoryKindLabel: (kind) => kind,
      sourceTypes: [{ value: "web", label: "Web" }],
      onBulkDelete: async () => {},
      failureText: (failure) => failure.reason,
      errorText: (error) => String(error),
      discover,
      captureResult: async () => ({ status: "created", id: "doc-1" }),
      discoverLabels: {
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
      },
      emptyState: createRawSnippet(() => ({ render: () => "No results" })),
    });

    const searchbox = screen.getByRole("searchbox", { name: "Search memories" });

    // Layout is meaningful here: the harness compiles Tailwind
    // (tests/test.css), so heights are the shipped ones — the toggles
    // share the search input's rendered height by construction (fixed
    // 42px input box; the toggle row stretches to fill its cell).
    const modeGroup = (await screen
      .getByRole("radiogroup", { name: "Search mode" })
      .element()) as HTMLElement;
    const searchInput = (await searchbox.element()) as HTMLElement;
    expect(modeGroup.offsetHeight).toBe(searchInput.offsetHeight);

    await searchbox.click();
    await userEvent.keyboard("brushless");

    await waitFor(() => {
      const searching = loadPage.mock.calls.some(([, request]) => request.searching);
      if (!searching) throw new Error("loader not called with a searching request yet");
    });
    const [, request] = loadPage.mock.calls.find(([, req]) => req.searching)!;
    expect(request.q).toBe("brushless");

    // Toggle off (the default): the panel mounts no web results at all.
    expect(document.querySelector("#discover-results-title")).toBeNull();
    expect(discover).not.toHaveBeenCalled();

    await screen.getByRole("radio", { name: "Show web results below" }).click();

    await waitFor(() => {
      if (!document.querySelector("#discover-results-title")) {
        throw new Error("discover panel not mounted yet");
      }
      if (!document.body.textContent?.includes("Web hit")) {
        throw new Error("web result not rendered yet");
      }
    });
    expect(discover).toHaveBeenCalledWith(
      expect.objectContaining({ query: "brushless" }),
      expect.anything(),
    );
  });
});
