<script lang="ts">
  // 资料检视器与实体详情里的“发现”一节（gui.md 第 6.4、6.7 节）：按严重度的条数，点了到发现页并筛到这份资料或这个实体。
  // 计数取自 finding marks（异步，取不到就不出现这一节）；不含已消失与误报。
  import { t } from "../i18n";
  import { availableAll, navigate } from "../state.svelte";
  import { markTitle, type FindingMarks } from "../finding-marks.svelte";
  import { readOrder, REST } from "../read-order";
  import RiskMark from "./RiskMark.svelte";
  import { onDestroy } from "svelte";

  let { kind, id, marks }: { kind: "doc" | "entity"; id: string; marks: FindingMarks } = $props();

  // 排在名单与阅读器的首屏正文后面（BUG-14）：finding marks 单条要一秒多，先发会挡住用户正等着看的读取。
  let alive = true;
  onDestroy(() => {
    alive = false;
  });
  $effect(() => {
    const wanted = id;
    void readOrder.run(REST, () => alive && wanted === id, () => marks.load([wanted]));
  });
  const mark = $derived(marks.of(id));
  const openable = $derived(availableAll(["finding.list", "finding.show"]));
</script>

{#if mark}
  <div class="section-title">{t("findings.related")}</div>
  <div class="related-findings">
    <RiskMark {mark} />
    <span>{markTitle(mark)}</span>
    {#if openable}
      <button type="button" class="link" onclick={() => navigate({ page: "findings", filters: { [kind]: id } })}>{t("findings.related.open")}</button>
    {/if}
  </div>
{/if}
