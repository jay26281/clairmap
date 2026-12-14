<script lang="ts">
  // 来自资料的文本一律经这个组件显示（PRV-002）：片段都是文本节点，零宽字符、双向控制字符与控制字节画成可见的转义。
  // 给了 `find` 时，把普通片段里与它匹配的部分包进 <mark>（仍是文本节点），用于文档内查找；匹配不跨过转义字符。
  import { t } from "../i18n";
  import { plainMatches } from "../reading";
  import { contentText, segments } from "../safe-text";
  import { currentRules } from "../state.svelte";

  let {
    value,
    mode = "name",
    find = "",
  }: { value: string | null | undefined; mode?: "name" | "content"; find?: string } = $props();

  interface Piece {
    text: string;
    escaped: boolean;
    hit: boolean;
  }

  const parts = $derived.by(() => {
    const out: Piece[] = [];
    const list = mode === "content" ? segments(contentText(value ?? ""), currentRules().content) : segments(value ?? "", currentRules().names);
    for (const part of list) {
      if (part.escaped || find === "") {
        out.push({ text: part.text, escaped: part.escaped, hit: false });
        continue;
      }
      let at = 0;
      for (const [start, end] of plainMatches(part.text, find)) {
        if (start > at) {
          out.push({ text: part.text.slice(at, start), escaped: false, hit: false });
        }
        out.push({ text: part.text.slice(start, end), escaped: false, hit: true });
        at = end;
      }
      if (at < part.text.length) {
        out.push({ text: part.text.slice(at), escaped: false, hit: false });
      }
    }
    return out;
  });
</script>

{#each parts as part}{#if part.escaped}<span class="ctl" title={t("safe.control")}>{part.text}</span>{:else if part.hit}<mark class="find">{part.text}</mark>{:else}{part.text}{/if}{/each}
