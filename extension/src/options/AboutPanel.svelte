<script lang="ts">
  import { PanelHead } from "mem2-ui";

  import { icons } from "../icons";

  let { version }: { version: string } = $props();

  const AboutIcon = icons.about;
  const PrivacyIcon = icons.privacy;
</script>

<PanelHead icon={AboutIcon} title="About mem2 Capture" headingLevel={1}>
  Version {version}. Automatic capture needs access to every http(s) page so it can decide whether a
  page is worth reading.
</PanelHead>

<div class="panel-body prose">
  <h2>Permissions and privacy</h2>
  <p>
    Filtering happens in the browser: the page is read only when the graph reaches a node that needs
    it, and only pages that reach a
    <strong>Capture</strong> node are sent to your server. The API key is kept in this browser
    profile with <code>chrome.storage.local</code>; it is not synced and is only sent to the server
    above. A revoked key stops automatic capture and pauses the outbox until you save a new one. The
    current tab is skipped when it is mem2 itself.
  </p>

  <h2>Capture modes</h2>
  <p>
    <strong>Save page</strong> sends the readable text and the page URL, so re-capturing a page
    refreshes the same document.
    <strong>Save selection</strong> sends the selected text as a note without a URL, so it cannot overwrite
    the full page.
  </p>

  <h2>Shortcuts</h2>
  <p>
    The toolbar popup, the right-click menu, and
    <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>
    (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> on macOS) capture the current page immediately.
  </p>

  <h2>Site lists</h2>
  <p>
    Site lists are optional JSON files of URLPatterns. Select the <strong>Global blocklist</strong>
    node and upload or remove lists in its <strong>Site lists</strong> panel. Pages on a list are blocked
    like any other blocklist entry; the blocklist runs first, so remove a page from it to capture that
    page automatically. Manual capture always works.
  </p>

  <div class="privacy-badge">
    <PrivacyIcon class="icon-md" aria-hidden="true" />
    <span>
      Pages are read locally. Only the extracted text and URL are sent, and only when the pipeline
      reaches Capture.
    </span>
  </div>
</div>

<style>
  /* Flex column owns the rhythm: gap between sections, no child margins.
     Full width like the other tabs (no narrow prose column). */
  .prose {
    display: flex;
    flex-direction: column;
    gap: 20px;
    color: var(--dim);
    line-height: 1.55;
  }

  .prose h2 {
    margin: 0;
    color: var(--fg);
    font-size: 15px;
  }

  .prose p {
    margin: 0;
  }

  .privacy-badge {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 13px 15px;
    border: 1px solid color-mix(in srgb, var(--ok) 36%, var(--line));
    border-radius: 10px;
    background: color-mix(in srgb, var(--ok) 6%, var(--panel));
    color: var(--fg);
  }

  .privacy-badge :global(svg) {
    flex: none;
    color: var(--ok);
  }
</style>
