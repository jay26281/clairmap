<script lang="ts">
  // 一次解析运行的小结：处理了多少、成功失败各多少、沙箱等级。
  import type { ParseSummary } from "../commands";
  import { t } from "../i18n";

  let { parse }: { parse: ParseSummary } = $props();
</script>

<div class="box">
  {#if parse.parse_unavailable}
    <div class="warn">{t("parse.unavailable")}</div>
  {:else if parse.conflict}
    <div class="warn">{t("parse.conflict")}</div>
  {:else}
    <div>
      {t("parse.summary", {
        taken: parse.taken,
        done: parse.done,
        failed: parse.failed,
        unsupported: parse.unsupported,
        blocked: parse.blocked,
      })}
    </div>
    <div class="muted">
      {t("parse.sandbox", { level: parse.sandbox_level })}
      {#if parse.degraded}<span class="warn">{t("parse.degraded")}</span>{/if}
      {#if parse.held}{t("parse.held", { count: parse.held })}{/if}
      {#if parse.children_published}{t("parse.children", { count: parse.children_published })}{/if}
    </div>
  {/if}
</div>
