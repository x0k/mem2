<script lang="ts">
  import { registerHighlight } from "#lib/highlight";

  interface Props {
    text: string;
    query?: string;
    class?: string;
  }

  let { text, query = "", class: extra = "" }: Props = $props();

  // An attachment so new text or a new query re-registers the ranges. Reading
  // `text` here is what makes a text change trigger it.
  function mark(node: HTMLElement): () => void {
    void text;
    return registerHighlight(node, query);
  }
</script>

<span {@attach mark} class={extra}>{text}</span>
