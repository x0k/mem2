<script lang="ts">
  import { Field, Switch } from "mem2-ui";

  import { envVarNameError } from "#lib/collector/tools";
  import { m } from "#lib/paraglide/messages.js";
  import type { SourceConfig } from "#lib/tauri";

  // Per-type fields shared by the Add Source wizard (base fields) and
  // the Sources editor (`editor` adds port/TLS/limits).
  let { source, editor = false }: { source: SourceConfig; editor?: boolean } = $props();
</script>

{#if source.type === "imap"}
  <div class="grid gap-3 sm:grid-cols-2">
    <Field label={m.sourcetype_mail_server()} hint={m.sourcetype_mail_server_hint()}>
      <input bind:value={source.host} placeholder="imap.example.com" />
    </Field>
    {#if editor}
      <Field
        label={m.sourcetype_port()}
        hint={m.sourcetype_port_hint()}
        error={source.port != null && (source.port < 1 || source.port > 65535)
          ? m.sourcetype_port_range_error()
          : undefined}
      >
        <input type="number" min="1" max="65535" bind:value={source.port} />
      </Field>
    {/if}
    <Field label={m.sourcetype_username()}>
      <input bind:value={source.username} autocomplete="username" placeholder="you@example.com" />
    </Field>
    <Field
      label={m.sourcetype_password_setting()}
      hint={m.sourcetype_password_setting_hint()}
      error={envVarNameError(source.password_env)}
    >
      <input bind:value={source.password_env} placeholder="MEM2_IMAP_PASSWORD" />
    </Field>
    <Field label={m.sourcetype_mailbox_name()} hint={m.sourcetype_mailbox_name_hint()}>
      <input bind:value={source.mailbox} placeholder="INBOX" />
    </Field>
    {#if editor}
      <Field
        label={m.sourcetype_max_per_poll()}
        hint={m.sourcetype_max_per_poll_hint()}
        error={source.max_per_poll != null && source.max_per_poll < 1
          ? m.sourcetype_at_least_one()
          : undefined}
      >
        <input type="number" min="1" bind:value={source.max_per_poll} />
      </Field>
    {/if}
  </div>
  {#if editor}
    <Switch
      title={m.sourcetype_tls_title()}
      description={m.sourcetype_tls_description()}
      checked={source.tls === true}
      onchange={(value) => (source.tls = value)}
    />
  {/if}
{:else if source.type === "youtube_api"}
  <div class="grid gap-3 sm:grid-cols-2">
    <Field label={m.sourcetype_channel_id()} hint={m.sourcetype_channel_id_hint()}>
      <input bind:value={source.channel_id} placeholder="UC…" />
    </Field>
    <Field
      label={m.sourcetype_api_key_setting()}
      hint={m.sourcetype_api_key_setting_hint()}
      error={envVarNameError(source.api_key_env)}
    >
      <input bind:value={source.api_key_env} placeholder="YOUTUBE_API_KEY" />
    </Field>
  </div>
{/if}
