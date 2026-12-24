<script lang="ts">
  // 当前项目的页面还不能放出来时占住页面区：在升级项目库，或升级失败。核版本只要一小会儿，这时不写字，免得一闪。
  import { t } from "../i18n";
  import { app, openOverlay, retryOpening } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
</script>

<div class="panel-page">
  {#if app.opening?.phase === "upgrading"}
    <section class="box" role="status">
      <strong>{t("opening.upgrading")}</strong>
      <div class="muted">{t("opening.upgrading.hint")}</div>
    </section>
  {:else if app.opening?.phase === "failed"}
    <section class="box">
      <strong>{t("opening.failed")}</strong>
      <ErrorBox error={app.opening.error} />
      <div class="muted">{t("opening.failed.hint")}</div>
      <div class="row">
        <button type="button" class="primary sm" onclick={() => void retryOpening()}>{t("notice.retry")}</button>
        <button type="button" class="sm" onclick={() => openOverlay("switcher")}>{t("action.switch")}</button>
      </div>
    </section>
  {/if}
</div>
