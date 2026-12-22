<script lang="ts">
  import type { LlmModelDictionaryUnknownSources } from "../commands";

  let { notice }: { notice?: LlmModelDictionaryUnknownSources } = $props();
</script>

{#if notice && notice.count > 0}
  <p role="status">{notice.message}{notice.fix}</p>
{/if}
