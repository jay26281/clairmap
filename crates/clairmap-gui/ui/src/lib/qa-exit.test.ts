/// <reference types="vite/client" />

import { parse } from "svelte/compiler";
import ts from "typescript";
import { expect, test } from "vitest";
import type { CommandName } from "./commands";
import type { QaAskParams } from "./qa";

const sources = import.meta.glob(["../**/*.svelte", "../**/*.ts", "!../**/*.test.ts"], {
  eager: true, import: "default", query: "?raw",
}) as Record<string, string>;
const chat = "./components/QaChat.svelte";
const panel = "./components/QaPanel.svelte";
const exit = "./qa-send.ts";
const askCommand = "qa.ask";

const state = "./qa-state.svelte.ts";
const ipc = "./ipc.ts";
const handlers = new Set(["send", "regenerate", "confirmRetry", "onKeydown"]);

function enclosingFunction(node: ts.Node): string | undefined {
  for (let parent = node.parent; parent; parent = parent.parent) {
    if (ts.isFunctionDeclaration(parent)) return parent.name?.text;
    if (ts.isFunctionLike(parent)) return undefined;
  }
  return undefined;
}

function restrictedDependency(specifier: string): boolean {
  const path = specifier.split(/[?#]/, 1)[0]!;
  return /(?:^|\/)(?:ipc|qa-send|qa-state\.svelte)(?:\.ts)?$/.test(path) || path.startsWith("@tauri-apps/");
}

// 唯一出口检查核对命令字面量、受限模块的静态和动态导入、已知发送入口的越界引用和别名，以及出口导出项。
// 这项检查无法可靠判定运行时拼接出的命令名、计算得到的属性名或 eval 生成的代码。
// 通用 IPC 仍会按白名单校验命令，Rust 桥仍要求问答走专属流式通道。其余动态写法由代码评审检查。
function violations(files: Record<string, string>): string[] {
  const issues: string[] = [];
  const owners = new Map<string, readonly string[]>([
    ["runDisplayedQaRequest", [state, exit]],
    ["registerQaDisplay", [state, chat]],
    ["sendWithDisplayedTarget", [exit, chat]],
    ["qaSource", [state]],
  ]);

  for (const [path, text] of Object.entries(files)) {
    const fail = (reason: string) => issues.push(`${path}: ${reason}`);
    function checkDynamicImport(specifier: unknown): void {
      if (typeof specifier !== "string") fail("动态导入须使用可检查的模块名");
      else if (restrictedDependency(specifier)) fail(`不得动态导入问答边界模块 ${specifier}`);
    }
    const view = path.endsWith(".svelte") ? parse(text, { modern: true }) : undefined;
    const parts = view
      ? [view.instance, view.module].flatMap((script) => {
        if (!script) return [];
        const { start, end } = script.content as typeof script.content & { start: number; end: number };
        return [text.slice(start, end)];
      })
      : [text];
    // 脚本使用 TypeScript 的语法树，读取字符串值和别名的右值。
    for (const part of parts) {
      const source = ts.createSourceFile(path, part, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
      if (path === exit) {
        const exported = source.statements.filter((statement) => ts.isExportDeclaration(statement)
          || ts.isExportAssignment(statement)
          || (ts.canHaveModifiers(statement) && ts.getModifiers(statement)?.some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword)));
        if (exported.length !== 1 || !ts.isFunctionDeclaration(exported[0]!)
          || exported[0].name?.text !== "sendWithDisplayedTarget") {
          fail(exported.map((statement) => statement.getText(source)).join(" "));
        }
      }

      function visit(node: ts.Node): void {
        if (path !== exit && ts.isStringLiteralLike(node) && node.text === askCommand) fail(askCommand);
        if (ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword) {
          const specifier = node.arguments[0];
          checkDynamicImport(specifier && ts.isStringLiteralLike(specifier) ? specifier.text : undefined);
        }
        if ((ts.isImportDeclaration(node) || ts.isExportDeclaration(node))
          && node.moduleSpecifier && ts.isStringLiteral(node.moduleSpecifier)
          && restrictedDependency(node.moduleSpecifier.text)) {
          const specifier = node.moduleSpecifier.text;
          if (specifier.startsWith("@tauri-apps/") && !(path === ipc || (path === exit && specifier === "@tauri-apps/api/core"))) {
            fail(`不得直接依赖 Tauri 模块 ${specifier}`);
          }
          if (!ts.isImportDeclaration(node) || node.importClause?.name
            || !node.importClause?.namedBindings || !ts.isNamedImports(node.importClause.namedBindings)) {
            fail(`问答边界模块只允许按名称导入 ${specifier}`);
          }
        }
        if (ts.isIdentifier(node)) {
          const allowed = owners.get(node.text);
          if (allowed && !allowed.includes(path)) fail(node.text);
          if (allowed && ts.isImportSpecifier(node.parent) && node.parent.propertyName === node) {
            fail(node.parent.getText(source));
          }
          if (path === chat && handlers.has(node.text)) {
            const declaration = ts.isFunctionDeclaration(node.parent) && node.parent.name === node;
            const enter = ts.isCallExpression(node.parent) && node.parent.expression === node
              && node.text === "send" && enclosingFunction(node) === "onKeydown";
            if (!declaration && !enter) fail(node.parent.getText(source));
          }
          if (path === chat && node.text === "sendWithDisplayedTarget" && !ts.isImportSpecifier(node.parent)) {
            if (!ts.isCallExpression(node.parent) || node.parent.expression !== node
              || !handlers.has(enclosingFunction(node) ?? "") || enclosingFunction(node) === "onKeydown") {
              fail(node.parent.getText(source));
            }
          }
        }
        ts.forEachChild(node, visit);
      }
      visit(source);
    }

    // 模板可以内联事件处理，检查其中的命令字面量和出口内部接口。
    if (view) {
      function inspectTemplate(node: unknown): void {
        if (!node || typeof node !== "object") return;
        const value = node as Record<string, unknown>;
        if (value.type === "Literal" && value.value === askCommand) fail(askCommand);
        if (value.type === "TemplateElement" && (value.value as { cooked?: string })?.cooked === askCommand) fail(askCommand);
        if (value.type === "ImportExpression") {
          const source = value.source as { type?: string; value?: unknown } | undefined;
          checkDynamicImport(source?.type === "Literal" ? source.value : undefined);
        }
        if (value.type === "Identifier" && typeof value.name === "string" && owners.has(value.name)) fail(value.name);
        for (const child of Object.values(value)) inspectTemplate(child);
      }
      inspectTemplate(view.fragment);
    }
  }
  return issues;
}

function change(path: string, edit: (source: string) => string): Record<string, string> {
  const source = sources[path]!;
  const changed = edit(source);
  expect(changed).not.toBe(source);
  return { ...sources, [path]: changed };
}

// REQ: LLM-002
test("桌面问答只通过一个带目标的出口", () => {
  expect(violations(sources)).toEqual([]);
  expect(sources[exit]).toContain(askCommand);
  const required: undefined extends QaAskParams["expected_model"] ? false : true = true;
  const reserved: typeof askCommand extends CommandName ? false : true = true;
  expect([required, reserved]).toEqual([true, true]);
});

// REQ: LLM-002
test("检查挡住工具栏别名和额外发送按钮", () => {
  const files = change(chat, (source) => source
    .replace("  async function regenerate(", "  const sendFromToolbar = send;\n\n  async function regenerate(")
    .replace('<div class="qa-composer">', '<div class="qa-composer">\n    <button type="button" onclick={sendFromToolbar}>工具栏发送</button>'));
  expect(violations(files)).toContainEqual(expect.stringContaining("sendFromToolbar"));
});

// REQ: LLM-002
test("检查挡住侧栏拿走问答来源并直接发问", () => {
  const files = change(panel, (source) => source
    .replace("openConversation, qa, toggleQaPanel", "openConversation, qa, qaSource, toggleQaPanel")
    .replace("  <QaChat compact", `  <button type="button" onclick={() => {
    const last = qa.turns.at(-1);
    if (qa.current && last) void qaSource()?.ask({ conversation_id: qa.current, retry_of: last.turn_id }, () => {}, "repeat-last");
  }}>重问上一轮</button>
  <QaChat compact`));
  expect(violations(files)).toContainEqual(expect.stringContaining("qaSource"));
});

// REQ: LLM-002
test("底层命令即使经常量别名也只能在出口模块引用，出口只能导出发送函数", () => {
  expect(violations({ ...sources, "./toolbar.ts": `const send = "${askCommand}";` }))
    .toContainEqual(expect.stringContaining("./toolbar.ts"));
  expect(violations({ ...sources, [exit]: `${sources[exit] ?? ""}\nexport const sendRaw = () => null;` }))
    .toContainEqual(expect.stringContaining("sendRaw"));
});

// REQ: LLM-002
test("检查挡住用动态模块依赖和模板类型取得底层 IPC", () => {
  const files = change(panel, (source) => source.replace("</script>", [
    '  async function repeatFixture() {',
    '    const module = await import("../ipc");',
    '    const method: `stream${"Command"}` = `stream${"Command"}`;',
    '    return module[method];',
    '  }',
    '</script>',
  ].join("\n")));
  expect(violations(files)).toContainEqual(expect.stringContaining("动态导入"));
});
