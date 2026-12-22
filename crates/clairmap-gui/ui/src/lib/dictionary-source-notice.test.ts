import { render } from "svelte/server";
import { expect, it } from "vitest";

import DictionarySourceNotice from "./components/DictionarySourceNotice.svelte";

const notice = {
  count: 2,
  message: "2 条旧词条来源未知，注销资料不会停用它们。",
  fix: "只停用这些旧词条，请运行 clairmap llm dictionary-revoke --unknown-only 并确认。",
};

it("llm_006_397_the_dictionary_notice_renders_only_the_count_and_guidance", () => {
  const fixture = { ...notice, items: [{ text: "沈雨浦" }] };
  const { body } = render(DictionarySourceNotice, { props: { notice: fixture } });
  expect(body).toContain(`${notice.message}${notice.fix}`);
  expect(body).not.toContain("沈雨浦");
});

it("llm_006_397_the_dictionary_notice_is_hidden_when_empty", () => {
  expect(render(DictionarySourceNotice).body).not.toContain('role="status"');
  const { body } = render(DictionarySourceNotice, { props: { notice: { ...notice, count: 0 } } });
  expect(body).not.toContain('role="status"');
});
