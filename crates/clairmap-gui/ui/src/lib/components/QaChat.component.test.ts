// 进行中的一轮：问答页或面板切走再回来（组件重建），还看得到在等，秒数从发问时刻算。
// REQ: LLM-007
import { mount, tick, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import { t } from "../i18n";
import { liveTurn } from "../qa";
import QaChat from "./QaChat.svelte";

const { qa } = vi.hoisted(() => ({
  qa: {
    current: "c1", turns: [], turnsCursor: undefined, live: null as unknown, busy: false, error: null,
    requestFailure: null, restore: null, pendingQuestion: null, preview: null, gone: {},
  },
}));
vi.mock("../qa-state.svelte", () => ({
  qa,
  canRetryCurrent: () => false,
  expireCurrentRetry: vi.fn(),
  goneKey: vi.fn(),
  goToSource: vi.fn(),
  invalidateCurrentRetry: vi.fn(),
  loadEarlier: vi.fn(),
  openCitation: vi.fn(),
  qaUsesMock: () => true,
  registerQaDisplay: () => () => {},
  stop: vi.fn(),
}));
vi.mock("../qa-send", () => ({ sendWithDisplayedTarget: vi.fn() }));
vi.mock("../state.svelte", () => ({
  available: () => false,
  call: vi.fn(),
  callBackground: vi.fn(),
  currentRules: () => ({ names: [], content: [] }),
  navigate: vi.fn(),
  projectArchived: () => false,
  pushNotice: vi.fn(),
}));

afterEach(() => {
  vi.useRealTimers();
});

function open() {
  const root = document.createElement("div");
  document.body.appendChild(root);
  return { root, view: mount(QaChat, { target: root }) };
}

test("切走再回来仍看得到在等，秒数不从头数", async () => {
  vi.useFakeTimers();
  qa.live = { ...liveTurn("p1", "c1", "问题"), phase: "waiting", reading: { percent: 40 } };
  vi.advanceTimersByTime(65_000);
  const first = open();
  await tick();
  expect(first.root.textContent).toContain(t("qa.elapsed", { seconds: "65.0" }));
  unmount(first.view);

  vi.advanceTimersByTime(30_000);
  const again = open();
  await tick();
  expect(again.root.textContent).toContain(t("qa.phase.reading.percent", { percent: 40 }));
  expect(again.root.textContent).toContain(t("qa.elapsed", { seconds: "95.0" }));
  unmount(again.view);
});
