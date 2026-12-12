<script lang="ts">
  import { Field, Switch } from "mem2-ui";

  import { envVarNameError } from "#lib/collector/tools";
  import type { SourceConfig } from "#lib/tauri";

  // Per-type fields shared by the Add Source wizard (base fields) and
  // the Sources editor (`editor` adds port/TLS/limits).
  let { source, editor = false }: { source: SourceConfig; editor?: boolean } = $props();
</script>

{#if source.type === "imap"}
  <div class="grid gap-3 sm:grid-cols-2">
    <Field label="Mail server" hint="Example: imap.example.com">
      <input bind:value={source.host} placeholder="imap.example.com" />
    </Field>
    {#if editor}
      <Field
        label="Port"
        hint="Usually 993 for secure connections, 143 otherwise."
        error={source.port != null && (source.port < 1 || source.port > 65535)
          ? "Between 1 and 65535"
          : undefined}
      >
        <input type="number" min="1" max="65535" bind:value={source.port} />
      </Field>
    {/if}
    <Field label="Email address or username">
      <input bind:value={source.username} autocomplete="username" placeholder="you@example.com" />
    </Field>
    <Field
      label="Password setting"
      hint="Type the NAME of the setting that holds your mailbox password — not the password itself. Example: MEM2_IMAP_PASSWORD"
      error={envVarNameError(source.password_env)}
    >
      <input bind:value={source.password_env} placeholder="MEM2_IMAP_PASSWORD" />
    </Field>
    <Field label="Mailbox name" hint="Usually INBOX">
      <input bind:value={source.mailbox} placeholder="INBOX" />
    </Field>
    {#if editor}
      <Field
        label="New messages per check"
        hint="Maximum to import in one check, so a big backlog doesn't flood mem2 at once."
        error={source.max_per_poll != null && source.max_per_poll < 1 ? "At least 1" : undefined}
      >
        <input type="number" min="1" bind:value={source.max_per_poll} />
      </Field>
    {/if}
  </div>
  {#if editor}
    <Switch
      title="Use a secure connection"
      description="Encrypt the connection (most servers)."
      checked={source.tls === true}
      onchange={(value) => (source.tls = value)}
    />
  {/if}
{:else if source.type === "youtube_api"}
  <div class="grid gap-3 sm:grid-cols-2">
    <Field label="Channel ID" hint="Starts with UC… — copied from the channel's About page.">
      <input bind:value={source.channel_id} placeholder="UC…" />
    </Field>
    <Field
      label="YouTube API key setting"
      hint="Name of the setting holding your YouTube API key — not the key itself. Example: YOUTUBE_API_KEY"
      error={envVarNameError(source.api_key_env)}
    >
      <input bind:value={source.api_key_env} placeholder="YOUTUBE_API_KEY" />
    </Field>
  </div>
{/if}
