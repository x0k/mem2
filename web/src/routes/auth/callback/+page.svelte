<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { Alert, Panel } from "mem2-ui";
  import { onMount } from "svelte";

  import { errorText } from "#lib/api.ts";
  import { completeOidcLogin } from "#lib/oidc.ts";
  import { m } from "#lib/paraglide/messages.js";
  let error = $state("");
  let done = $state(false);
  onMount(async () => {
    try {
      await completeOidcLogin(location.search);
      done = true;
      await goto(resolve("/"), { replace: true });
    } catch (problem) {
      error = errorText(problem);
    }
  });
</script>

<Panel>
  <h1 class="text-lg font-semibold">{m.auth_signing_in()}</h1>
  {#if error}
    <Alert variant="error" class="mt-3">{error}</Alert>
    <p class="mt-3 text-sm"><a href={resolve("/account")}>{m.auth_back_to_account()}</a></p>
  {:else if done}
    <Alert variant="success" class="mt-3">{m.auth_signed_in_redirecting()}</Alert>
  {:else}
    <p class="text-muted mt-3 text-sm">{m.auth_finishing_oidc_login()}</p>
  {/if}
</Panel>
