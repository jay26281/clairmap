//! WebView 的安全边界（PRV-002、SEC-006）：页面只能是本程序自带的那一份，哪里也去不了。
//!
//! 三层，互不依赖：
//!
//! 1. **内容安全策略**（`tauri.conf.json` 的 `app.security.csp`）：`default-src 'none'`，脚本、样式、图片、字体只允许
//!    本程序自带的（`'self'`），连接只允许 Tauri 自己的进程内通道；没有 `unsafe-inline`、`unsafe-eval`，没有任何远程来源。
//!    资料里的文本即使被当成 HTML 插进页面，也加载不了外部资源、执行不了脚本。
//! 2. **导航规则**（[`navigation_allowed`]）：主框架只能停在本程序自带的页面上；任何别的地址（含 `http`、`https`、
//!    `file`、`data`、`javascript`）都被拦下。新窗口与下载在 `app.rs` 里一律拒绝。
//! 3. **前端不用任何“把字符串当 HTML”的接口**：一律按文本节点渲染（Svelte 的插值本身就转义），本模块的测试扫描前端源码，
//!    出现 `{@html`、`innerHTML` 之类即失败。
//!
//! 网页组件（WebView2）自己也不许外连（PLT-013）：启动参数见 [`BROWSER_ARGS`]。
//!
//! 权限清单（`capabilities/main.json`）只给主窗口“监听事件”一项，不授予任何插件权限与远程来源。

/// 本程序自带页面的来源：Windows 上是 `http://tauri.localhost`（WebView2 的自定义协议映射，不经网络），
/// macOS 上是 `tauri://localhost`。
const APP_ORIGINS: &[&str] = &[
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

/// 建主窗口时给网页组件（WebView2）的启动参数。
///
/// - `--disable-component-update`、`--disable-background-networking`：不查组件更新，不做后台联网。不给这两个，
///   每次开窗它都会自己连微软（PLT-013：除了用户配置的模型和同步，不发起任何外联）；
/// - 其余是框架缺省给的。自己给了参数，框架的缺省就整个不用了（wry `src/webview2/mod.rs` 的
///   `additional_browser_args.unwrap_or_else`），所以照抄在这里。升级 wry 时要重新核对，测试按锁定的版本把关。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
     --autoplay-policy=no-user-gesture-required \
     --disable-component-update --disable-background-networking";

/// 主框架能不能导航到 `url`（规范化之后的完整地址）：只有本程序自带的页面与空白页可以。
///
/// 来源之后必须紧跟路径、查询、片段或结束：`http://tauri.localhost.example.com/` 与 `http://tauri.localhost@example.com/`
/// 都不是本程序的页面。
pub(crate) fn navigation_allowed(url: &str) -> bool {
    if url == "about:blank" {
        return true;
    }
    APP_ORIGINS.iter().any(|origin| {
        url.strip_prefix(origin).is_some_and(|rest| {
            rest.is_empty()
                || rest.starts_with('/')
                || rest.starts_with('?')
                || rest.starts_with('#')
        })
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use clairmap_core::commands;
    use serde_json::Value;

    use super::{BROWSER_ARGS, navigation_allowed};

    fn crate_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn read(relative: &str) -> String {
        let path = crate_dir().join(relative);
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("读 {}：{error}", path.display()))
    }

    /// 前端源码（`ui/src` 下的全部文件，与 `ui/index.html`）：相对路径与内容。
    fn frontend_sources() -> Vec<(String, String)> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
            let mut entries: Vec<_> = std::fs::read_dir(dir)
                .unwrap_or_else(|error| panic!("读 {}：{error}", dir.display()))
                .map(|entry| entry.expect("目录项").path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    let relative = path
                        .strip_prefix(root)
                        .expect("在根目录之下")
                        .to_string_lossy()
                        .replace('\\', "/");
                    let text = std::fs::read_to_string(&path)
                        .unwrap_or_else(|error| panic!("读 {}：{error}", path.display()));
                    out.push((relative, text));
                }
            }
        }
        let ui = crate_dir().join("ui");
        let mut out = Vec::new();
        walk(&ui.join("src"), &ui, &mut out);
        out.push(("index.html".to_string(), read("ui/index.html")));
        assert!(out.len() > 5, "前端源码不应是空的");
        out
    }

    fn frontend_release_sources() -> impl Iterator<Item = (String, String)> {
        // Vitest 的夹具可以声明回环服务的地址，发布源码仍按完整的禁止清单检查。
        frontend_sources()
            .into_iter()
            .filter(|(path, _)| !path.ends_with(".test.ts"))
    }

    #[test]
    fn prv_002_gui_navigation_stays_on_the_bundled_page() {
        for allowed in [
            "about:blank",
            "http://tauri.localhost",
            "http://tauri.localhost/",
            "http://tauri.localhost/index.html",
            "http://tauri.localhost/#/docs",
            "tauri://localhost",
            "tauri://localhost/index.html",
        ] {
            assert!(navigation_allowed(allowed), "{allowed}");
        }
        for refused in [
            "http://example.com/",
            "https://example.com/",
            "http://tauri.localhost.example.com/",
            "http://tauri.localhost@example.com/",
            "http://tauri.localhost:8080/",
            "http://localhost/",
            "http://127.0.0.1:1420/",
            "file:///C:/Windows/win.ini",
            "\\\\server\\share\\x.html",
            "data:text/html,<script>alert(1)</script>",
            "javascript:alert(1)",
            "ms-msdt:/id",
            "about:srcdoc",
            "",
        ] {
            assert!(!navigation_allowed(refused), "{refused}");
        }
    }

    /// 网页组件自己不查更新、不做后台联网，框架缺省给的参数也没有被顶掉。
    #[test]
    fn plt_013_the_web_component_does_not_connect_out_on_its_own() {
        let args: Vec<&str> = BROWSER_ARGS.split_whitespace().collect();
        assert_eq!(
            args,
            [
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
                "--autoplay-policy=no-user-gesture-required",
                "--disable-component-update",
                "--disable-background-networking",
            ]
        );
        // 参数真的交给了主窗口，而且只有这一处建窗口（tauri.conf.json 里不另建）。
        let app = read("src/app.rs");
        assert_eq!(app.matches("WebviewWindowBuilder::new(").count(), 1);
        assert_eq!(
            app.matches(".additional_browser_args(security::BROWSER_ARGS)")
                .count(),
            1
        );
        // 按启动参数取名的目录也真的交给了它，不然会落到框架的缺省目录。
        for call in [
            "base.join(bridge::webview_subdir(",
            "let Some(dir) = webview_data_dir(app)",
            "builder.data_directory(dir)",
        ] {
            assert_eq!(app.matches(call).count(), 1, "{call}");
        }
        let config: Value =
            serde_json::from_str(&read("tauri.conf.json")).expect("tauri.conf.json");
        assert!(
            config
                .pointer("/app/windows")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty),
            "窗口只在 app.rs 里建"
        );
        // 框架的缺省参数只写在它的源码里，没有接口可查。升级以后先重新核对缺省参数、再开窗确认这几个参数还在
        // （看 msedgewebview2.exe 的命令行），然后改这里的版本。
        let lock = read("../../Cargo.lock").replace("\r\n", "\n");
        for (name, version) in [("wry", "0.58.2"), ("tauri-runtime-wry", "2.13.0")] {
            assert!(
                lock.contains(&format!("name = \"{name}\"\nversion = \"{version}\"\n")),
                "{name} 换了版本：重新核对网页组件的缺省启动参数，再改 BROWSER_ARGS 与这里的版本"
            );
        }
    }

    /// 内容安全策略拆成“指令 → 来源列表”。
    fn csp() -> Vec<(String, Vec<String>)> {
        let config: Value =
            serde_json::from_str(&read("tauri.conf.json")).expect("tauri.conf.json");
        let csp = config
            .pointer("/app/security/csp")
            .and_then(Value::as_str)
            .expect("app.security.csp 必须是一个字符串")
            .to_string();
        csp.split(';')
            .map(str::trim)
            .filter(|directive| !directive.is_empty())
            .map(|directive| {
                let mut parts = directive.split_whitespace().map(str::to_string);
                (parts.next().expect("指令名"), parts.collect())
            })
            .collect()
    }

    #[test]
    fn prv_002_gui_content_security_policy_allows_only_bundled_resources() {
        let csp = csp();
        let sources = |name: &str| -> Vec<String> {
            csp.iter()
                .find(|(directive, _)| directive == name)
                .unwrap_or_else(|| panic!("内容安全策略缺少 {name}"))
                .1
                .clone()
        };
        // 没有列出的资源类型一律不许。
        assert_eq!(sources("default-src"), ["'none'"]);
        // 脚本、样式、图片、字体：只有本程序自带的。
        for name in ["script-src", "style-src", "img-src", "font-src"] {
            assert_eq!(sources(name), ["'self'"], "{name}");
        }
        // 连接：只有 Tauri 的进程内通道（`ipc:` 与它在 WebView2 上的映射 `http://ipc.localhost`，都不经网络）。
        assert_eq!(sources("connect-src"), ["ipc:", "http://ipc.localhost"]);
        for name in [
            "object-src",
            "base-uri",
            "form-action",
            "frame-src",
            "frame-ancestors",
        ] {
            assert_eq!(sources(name), ["'none'"], "{name}");
        }
        // 全部指令里都没有放宽项，也没有任何远程来源或通配。
        let known = ["'none'", "'self'", "ipc:", "http://ipc.localhost"];
        for (directive, values) in &csp {
            for value in values {
                assert!(
                    known.contains(&value.as_str()),
                    "{directive} 里有未登记的来源 {value}"
                );
            }
        }
    }

    #[test]
    fn prv_002_gui_csp_has_no_blob_eval_or_inline_and_workers_fall_back_to_self() {
        // 图谱的布局在随包的 Worker 里跑（D135）：策略不写 worker-src，按 CSP 3 回落到 script-src 'self'；
        // 不用 blob: 地址起 Worker，不用 eval，也不放行内联脚本与样式。
        let csp = csp();
        for (directive, values) in &csp {
            for value in values {
                for refused in [
                    "blob:",
                    "data:",
                    "'unsafe-eval'",
                    "'unsafe-inline'",
                    "'wasm-unsafe-eval'",
                    "*",
                ] {
                    assert!(!value.contains(refused), "{directive} 里有 {value}");
                }
            }
        }
        let names: Vec<&str> = csp
            .iter()
            .map(|(directive, _)| directive.as_str())
            .collect();
        for absent in ["worker-src", "child-src"] {
            assert!(
                !names.contains(&absent),
                "不要单独写 {absent}，让它回落到 script-src 'self'"
            );
        }
        // Cytoscape 要插的 <style> 用页面里的 <link> 占位消掉（它按这个 id 判断已经有了）。
        let index = read("ui/index.html");
        assert!(
            index.contains(r#"<link id="__________cytoscape_stylesheet" rel="stylesheet" href="/cytoscape-container.css" />"#),
            "index.html 要有 Cytoscape 的样式占位"
        );
        assert!(
            read("ui/public/cytoscape-container.css").contains(".__________cytoscape_container")
        );
    }

    #[test]
    fn prv_002_gui_config_has_no_dev_server_remote_window_or_global_api() {
        let config: Value =
            serde_json::from_str(&read("tauri.conf.json")).expect("tauri.conf.json");
        // 不配开发服务器：页面永远来自程序内嵌的产物，不占端口、不连网络。
        assert!(config.pointer("/build/devUrl").is_none());
        assert_eq!(
            config.pointer("/build/frontendDist"),
            Some(&Value::from("ui/dist"))
        );
        // 窗口在 app.rs 里建（要带导航规则与无痕模式），配置里不许另建窗口。
        assert_eq!(
            config.pointer("/app/windows"),
            Some(&Value::Array(Vec::new()))
        );
        assert_eq!(
            config.pointer("/app/withGlobalTauri"),
            Some(&Value::Bool(false))
        );
        assert_eq!(
            config.pointer("/app/security/freezePrototype"),
            Some(&Value::Bool(true))
        );
        // 不开本地文件协议（`asset:`）：开了它，Tauri 会按内容识别用户文件的类型（见 deny.toml 对 infer 的说明）。
        assert!(config.pointer("/app/security/assetProtocol").is_none());
        let manifest = read("../../Cargo.toml");
        let dependency = manifest
            .lines()
            .find(|line| line.starts_with("tauri = "))
            .expect("工作区依赖里的 tauri");
        assert!(
            !dependency.contains("protocol-asset"),
            "不得启用 tauri 的 protocol-asset 特性"
        );
        assert!(
            dependency.contains("default-features = false"),
            "{dependency}"
        );
    }

    #[test]
    fn prv_002_gui_capability_grants_event_listening_only_and_no_remote_origin() {
        let capability: Value =
            serde_json::from_str(&read("capabilities/main.json")).expect("capabilities/main.json");
        assert!(capability.get("remote").is_none(), "不得授予任何远程来源");
        assert_eq!(capability["local"], Value::Bool(true));
        assert_eq!(capability["windows"], serde_json::json!(["main"]));
        let permissions: BTreeSet<&str> = capability["permissions"]
            .as_array()
            .expect("permissions")
            .iter()
            .map(|permission| permission.as_str().expect("权限是字符串"))
            .collect();
        assert_eq!(
            permissions,
            BTreeSet::from(["core:event:allow-listen", "core:event:allow-unlisten"])
        );
        // 只有这一份权限清单。
        let files: Vec<_> = std::fs::read_dir(crate_dir().join("capabilities"))
            .expect("capabilities 目录")
            .map(|entry| entry.expect("目录项").file_name())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
    }

    #[test]
    fn prv_002_gui_frontend_never_treats_text_as_html_or_code() {
        // 把字符串当 HTML 或代码的接口，以及会加载外部资源的写法：前端一处都不许有。
        let forbidden = [
            "{@html",
            "innerHTML",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "DOMParser",
            "createContextualFragment",
            "srcdoc",
            "eval(",
            "new Function",
            "<iframe",
            "<object",
            "<embed",
            "http://",
            "https://",
            "//cdn",
            "@import",
            "url(",
            "fetch(",
            "XMLHttpRequest",
            "WebSocket",
            "window.open",
        ];
        for (path, text) in frontend_release_sources() {
            for needle in forbidden {
                assert!(!text.contains(needle), "{path} 里出现了 {needle}");
            }
        }
    }

    #[test]
    fn plt_015_gui_manifest_runs_as_invoker_without_elevation() {
        let manifest = read("windows-app-manifest.xml");
        assert!(
            manifest.contains(r#"<requestedExecutionLevel level="asInvoker" uiAccess="false" />"#)
        );
        for elevated in [
            "requireAdministrator",
            "highestAvailable",
            r#"uiAccess="true""#,
        ] {
            assert!(!manifest.contains(elevated), "{elevated}");
        }
        // 构建脚本用的就是这一份清单。
        assert!(read("build.rs").contains(r#"include_str!("windows-app-manifest.xml")"#));
    }

    /// 前端通用命令清单（`ui/src/lib/command-names.ts` 里 `COMMANDS` 的各项）。
    fn frontend_commands() -> BTreeSet<String> {
        let text = read("ui/src/lib/command-names.ts");
        let start = text
            .find("export const COMMANDS = [")
            .expect("COMMANDS 清单");
        let body = &text[start..];
        let end = body
            .find("] as const")
            .expect("COMMANDS 清单以 `] as const` 结束");
        body[..end]
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn arc_007_gui_frontend_calls_only_commands_in_the_registry() {
        let declared = frontend_commands();
        assert!(declared.len() >= 8, "{declared:?}");
        for name in &declared {
            let spec = commands::find(name)
                .unwrap_or_else(|| panic!("前端声明的命令 {name} 不在注册表里"));
            assert!(spec.is_engine(), "{name} 只存在于命令行");
        }
        let qa = commands::find("qa.ask").expect("问答发送出口的命令已登记");
        assert_eq!(qa.stream_output(), Some("cli.qa-stream-event"));
        assert_eq!(
            commands::registry()
                .iter()
                .filter(|spec| spec.output == Some("cli.qa-turn"))
                .map(|spec| spec.name)
                .collect::<Vec<_>>(),
            [qa.name],
        );
        assert!(!declared.contains(qa.name));
        // 通用调用和事件监听归 ipc.ts，问答流归 qa-send.ts。前端的模块依赖另由 qa-exit.test.ts 核对。
        for (path, text) in frontend_release_sources() {
            if path == "src/lib/qa-send.ts" {
                assert!(text.contains("\"qa.ask\""), "问答出口须使用注册的规范名");
                for needle in ["listen(", "listen<", "@tauri-apps/api/event"] {
                    assert!(!text.contains(needle), "问答出口不注册全局监听：{needle}");
                }
            } else if path != "src/lib/ipc.ts" {
                for needle in ["invoke(", "invoke<", "listen(", "listen<", "@tauri-apps/"] {
                    assert!(
                        !text.contains(needle),
                        "{path} 绕过了桌面的 IPC 模块：{needle}"
                    );
                }
            }
            if path != "src/lib/ipc.ts" && path != "src/lib/commands.ts" {
                assert!(
                    !text.contains("runCommand"),
                    "{path} 绕过了 lib/commands.ts 的 run"
                );
            }
        }
    }

    #[test]
    fn arc_007_gui_registers_one_generic_command_entry() {
        // 界面登记的进程内命令只有六个：通用入口、带口令的通用入口（只接受注册表里标着要口令的命令）、命令清单（能力发现）、
        // 显示规则、系统的文件选择框，以及取消一次进行中的调用（只置起那次调用的中断标志，不执行任何命令）。新增界面专用的业务命令要先改这条测试，那多半说明该加的是注册表里的命令，而不是界面自己的入口。
        let app = read("src/app.rs");
        let start = app.find("generate_handler![").expect("generate_handler!");
        let body = &app[start + "generate_handler![".len()..];
        let list = &body[..body.find(']').expect("右括号")];
        let names: BTreeSet<&str> = list
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect();
        assert_eq!(
            names,
            BTreeSet::from([
                "cancel_command",
                "command_manifest",
                "display_rules",
                "pick_paths",
                "run_command",
                "run_command_with_password"
            ])
        );
    }

    // REQ: LLM-007
    #[test]
    fn llm_007_gui_qa_stream_is_bound_to_the_calling_main_window_only() {
        // ADR-0050 第 2 节：问答流走 `run_command` 这次调用专属的 Tauri 通道，只回送给发起调用的主窗口；
        // 不借全局事件广播明文（`emit` 只用于只有计数的进度事件，且只发给主窗口），通道标识先按普通值校验。
        let app = read("src/app.rs");
        assert!(
            app.contains("bridge::valid_stream_id(&id)"),
            "通道标识要先按普通值校验"
        );
        assert!(
            app.contains("window.label() == MAIN_WINDOW && webview.label() == MAIN_WINDOW"),
            "通道只绑定到主窗口"
        );
        assert!(
            app.contains(".channel_on::<_, Value>(webview)"),
            "通道绑定到发起调用的 WebView"
        );
        assert!(app.contains("StreamPump::start"), "事件经有界队列转发");
        for forbidden in [".emit(", ".emit_filter(", "emit_str("] {
            assert!(!app.contains(forbidden), "不得用全局事件：{forbidden}");
        }
        assert_eq!(
            app.matches(".emit_to(").count(),
            1,
            "只有进度事件发给主窗口"
        );
        let qa = read("ui/src/lib/qa-send.ts");
        assert!(qa.contains("new Channel<"), "问答出口建调用专属的通道");
        assert!(
            !read("ui/src/lib/ipc.ts").contains("new Channel<"),
            "通用入口不建问答通道"
        );
    }

    #[test]
    fn prs_006_gui_password_inputs_are_never_bound_to_frontend_state() {
        // 口令输入框（LLM-001、PRS-006）：不绑定到任何状态（`bind:value`），值在提交时读出、立刻清空，只经
        // `runWithPassword` 交给 Rust 一侧；也不许浏览器记住或自动填充。
        let mut found = 0;
        for (path, text) in frontend_sources() {
            // 只看组件里的标记（样式表里的 `input[type="password"]` 不是输入框）。
            let mut rest = if path.ends_with(".svelte") {
                text.as_str()
            } else {
                ""
            };
            while let Some(at) = rest.find(r#"type="password""#) {
                let start = rest[..at].rfind('<').expect("输入框的开始");
                let end = at + rest[at..].find('>').expect("输入框的结束");
                let tag = &rest[start..end];
                assert!(
                    !tag.contains("bind:value"),
                    "{path} 的口令框绑定了状态：{tag}"
                );
                assert!(
                    tag.contains(r#"autocomplete="new-password""#),
                    "{path} 的口令框允许自动填充：{tag}"
                );
                found += 1;
                rest = &rest[end..];
            }
            if path != "src/lib/commands.ts"
                && path != "src/lib/state.svelte.ts"
                && !path.ends_with(".test.ts")
            {
                assert!(
                    !text.contains("runWithPassword"),
                    "{path} 绕过了 state 的 callWithPassword"
                );
            }
        }
        assert!(found >= 1, "待处理页应当有口令输入框");
    }
}
