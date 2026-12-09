<script lang="ts">
  // 一个配置键的控件（gui.md 第 10.6 节）：按 config list 给的类型生成——布尔是开关，枚举是下拉，整数与文本是输入框，
  // 列表是逗号分隔的输入框（交给核心时写成 TOML 数组）。改动经 config.set 交给核心（核心记审计；
  // 需要人确认的值，如沙箱最低等级 L0，由 Rust 一侧弹确认框）；“恢复缺省”经 config.unset。
  import { untrack } from "svelte";

  import type { ConfigChange, ConfigListEntry } from "../commands";
  import { label, t } from "../i18n";
  import { call } from "../state.svelte";
  import ErrorBox from "./ErrorBox.svelte";
  import SafeText from "./SafeText.svelte";

  let { entry, onchange }: { entry: ConfigListEntry; onchange: () => void } = $props();

  function initial(value: unknown): string {
    if (Array.isArray(value)) {
      return value.join(", ");
    }
    return value == null ? "" : String(value);
  }

  let text = $state(untrack(() => initial(entry.value)));
  let busy = $state(false);
  let error = $state<{ code: string; message: string; hint?: string } | null>(null);

  const locked = $derived(entry.source === "environment");

  function encode(): string {
    if (entry.value_type === "text_list") {
      const items = text
        .split(/[,，\n]/)
        .map((item) => item.trim())
        .filter((item) => item !== "");
      return JSON.stringify(items);
    }
    return text.trim();
  }

  async function save(value: string): Promise<void> {
    busy = true;
    const outcome = await call<ConfigChange>("config.set", { key: entry.key, value });
    error = outcome.ok ? null : (outcome.error ?? null);
    busy = false;
    onchange();
  }

  async function reset(): Promise<void> {
    busy = true;
    const outcome = await call("config.unset", { key: entry.key });
    error = outcome.ok ? null : (outcome.error ?? null);
    busy = false;
    onchange();
  }
</script>

<div class="config-field">
  <div class="config-label">
    <code>{entry.key}</code>
    <span class="tag">{label("config.source", entry.source ?? "default")}</span>
  </div>
  <div class="muted"><SafeText value={entry.description} mode="content" /></div>
  <div class="row">
    {#if entry.value_type === "boolean"}
      <label class="inline">
        <input type="checkbox" checked={entry.value === true} disabled={busy || locked} onchange={(event) => save(event.currentTarget.checked ? "true" : "false")} />
        <span>{entry.value === true ? t("config.on") : t("config.off")}</span>
      </label>
    {:else if entry.value_type === "choice"}
      <select value={String(entry.value ?? "")} disabled={busy || locked} onchange={(event) => save(event.currentTarget.value)}>
        {#each entry.choices ?? [] as choice}<option value={choice}>{choice}</option>{/each}
      </select>
    {:else}
      <input type="text" bind:value={text} disabled={busy || locked} spellcheck="false" />
      <button type="button" disabled={busy || locked || text === initial(entry.value)} onclick={() => save(encode())}>{t("config.save")}</button>
    {/if}
    {#if entry.is_set && !locked}
      <button type="button" class="link" disabled={busy} onclick={reset}>{t("config.reset")}</button>
    {/if}
  </div>
  {#if locked}<div class="muted">{t("config.locked", { name: entry.env_var ?? "" })}</div>{/if}
  <ErrorBox {error} />
</div>
