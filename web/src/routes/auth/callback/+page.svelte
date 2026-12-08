<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { onMount } from "svelte";

  import { errorText } from "#lib/api.ts";
  import Alert from "#lib/components/Alert.svelte";
  import Panel from "#lib/components/Panel.svelte";
  import { completeOidcLogin } from "#lib/oidc.ts";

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
  <h1 class="text-lg font-semibold">Signing in</h1>
  {#if error}
    <Alert variant="error" class="mt-3">{error}</Alert>
    <p class="mt-3 text-sm"><a href={resolve("/account")}>Back to Account</a></p>
  {:else if done}
    <Alert variant="success" class="mt-3">Signed in. Redirecting…</Alert>
  {:else}
    <p class="text-muted mt-3 text-sm">Finishing the OIDC login…</p>
  {/if}
</Panel>
