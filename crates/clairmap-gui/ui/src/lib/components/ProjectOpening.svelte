<script lang="ts">
  // 当前项目的页面还不能放出来时占住页面区：在升级项目库、等别的程序用完，或没打开。
  // 核版本一般只要一小会儿，那句“正在打开”晚一点才显出来，免得一闪。
  import { t } from "../i18n";
  import { app, openOverlay, retryOpening } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";

  const opening = $derived(app.opening);
</script>

{#snippet retry()}
  <button type="button" class="primary sm" onclick={() => void retryOpening()}>{t("notice.retry")}</button>
{/snippet}
{#snippet change()}
  <button type="button" class="sm" onclick={() => openOverlay("switcher")}>{t("action.switch")}</button>
{/snippet}

<div class="panel-page">
  {#if opening?.phase === "checking"}
    <div class="muted appear-late" role="status">{t("opening.checking")}</div>
  {:else if opening?.phase === "upgrading"}
    <section class="box" role="status">
      <strong>{t("opening.upgrading")}</strong>
      <div class="muted">{t("opening.upgrading.hint")}</div>
    </section>
  {:else if opening?.phase === "waiting"}
    <section class="box" role="status">
      <strong>{t("opening.waiting")}</strong>
      <div class="muted">{t("opening.waiting.hint")}</div>
      <div class="row">{@render retry()}{@render change()}</div>
    </section>
  {:else if opening?.phase === "failed"}
    {@const reason = opening.reason}
    <section class="box">
      <strong>{t(reason === "gone" ? "opening.gone" : reason === "newer" ? "opening.newer" : "opening.failed")}</strong>
      <ErrorBox error={opening.error} />
      <div class="muted">{t(reason === "gone" ? "opening.gone.hint" : reason === "newer" ? "opening.newer.hint" : "opening.failed.hint")}</div>
      <div class="row">
        {#if reason !== "newer" && reason !== "gone"}{@render retry()}{/if}
        {@render change()}
      </div>
    </section>
  {/if}
</div>
