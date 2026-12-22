import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { run, runWithPassword, type CommandName } from "./commands";
import * as ipc from "./ipc";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));

const manifest = [{ name: "qa.ask", output: "cli.qa-turn" }];
const allowed = { ok: true, notices: [], suggestions: [] };
const question = { question: "夹具问题" };

beforeEach(() => {
  invoke.mockReset().mockImplementation(async (entry) =>
    entry === "command_manifest" ? manifest : allowed);
});
afterEach(() => vi.unstubAllGlobals());

// REQ: LLM-002
test.each([
  { variant: "拼接名称", send: () => run(["qa", "ask"].join(".") as CommandName, question) },
  { variant: "能力清单", send: async () => {
    const name = (await ipc.commandManifest()).find((spec) => spec.output === "cli.qa-turn")!.name;
    return run(name as CommandName, question);
  } },
  { variant: "模块转发", send: async () => {
    const relay = await import("./commands");
    return relay.run(manifest[0]!.name as CommandName, question);
  } },
  { variant: "全局转发", send: () => {
    const forward = (name: CommandName, args: object) => run(name, args);
    vi.stubGlobal("repeatQuestion", forward);
    const bridge = globalThis as typeof globalThis & { repeatQuestion: typeof forward };
    return bridge.repeatQuestion(manifest[0]!.name as CommandName, question);
  } },
])("$variant 的名称不能经通用入口发送问答", async ({ send }) => {
  const outcome = await send();
  expect(outcome).toMatchObject({ ok: false, error: { code: "USAGE" } });
  expect(invoke.mock.calls.filter(([entry]) => entry === "run_command")).toEqual([]);
});

// REQ: LLM-002
test("通用 IPC 模块没有公开的流式发送接口", () => {
  expect(ipc).not.toHaveProperty("streamCommand");
});

// REQ: ARC-007
test("带口令的通用入口也拒绝发送命令，普通问答读取仍能调用", async () => {
  const outcome = await runWithPassword(manifest[0]!.name as CommandName, question, "夹具口令");
  expect(outcome).toMatchObject({ ok: false, error: { code: "USAGE" } });
  expect(invoke).not.toHaveBeenCalled();
  await expect(run("qa.show", {})).resolves.toEqual(allowed);
  expect(invoke).toHaveBeenCalledWith("run_command", expect.objectContaining({ name: "qa.show" }));
});
