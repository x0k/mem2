<script lang="ts">
  import { PanelHead } from "mem2-ui";

  import { icons } from "../icons";
  import { m } from "../paraglide/messages.js";

  let { version }: { version: string } = $props();

  const AboutIcon = icons.about;
  const PrivacyIcon = icons.privacy;
</script>

<PanelHead icon={AboutIcon} title={m.about_title()} headingLevel={1}>
  {m.about_description({ version })}
</PanelHead>

<div class="panel-body prose">
  <h2>{m.about_permissions_heading()}</h2>
  <p>
    {m.about_privacy_before_capture()}<strong>Capture</strong
    >{m.about_privacy_between_capture_code()}<code>browser.storage.local</code
    >{m.about_privacy_after_code()}
  </p>

  <h2>{m.about_capture_modes_heading()}</h2>
  <p>
    <strong>{m.about_save_page_mode()}</strong>{m.about_capture_modes_between()}<strong
      >{m.popup_save_selection()}</strong
    >{m.about_capture_modes_after()}
  </p>

  <h2>{m.about_shortcuts_heading()}</h2>
  <p>
    {m.about_shortcuts_before()}<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd
    >{m.about_shortcuts_middle()}<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd
    >{m.about_shortcuts_after()}
  </p>

  <h2>{m.pipeline_site_lists()}</h2>
  <p>
    {m.about_site_lists_before_blocklist()}<strong>Global blocklist</strong
    >{m.about_site_lists_between()}<strong>{m.pipeline_site_lists()}</strong
    >{m.about_site_lists_after()}
  </p>

  <div class="privacy-badge">
    <PrivacyIcon class="icon-md" aria-hidden="true" />
    <span>
      {m.about_privacy_badge()}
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
