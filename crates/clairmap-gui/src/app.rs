//! 窗口、系统对话框与事件（只在 Windows 与 macOS 上编译）。
//!
//! 界面进程以普通权限运行（PLT-015，清单见 `windows-app-manifest.xml`），启动时与 CLI 一样先做进程加固。
//!
//! 主窗口的 WebView：
//!
//! - **无痕模式**：不落缓存、表单记录与站点数据；预览过的明文不会留在 WebView 的磁盘数据里（SEC-006）；
//! - **用户数据目录**放在只有当前用户能访问的私有目录里（`<本机应用数据>/clairmap.gui/webview-offline-<散列>`）；
//! - **导航规则**（[`crate::security::navigation_allowed`]）之外的地址一律拦下，新窗口与下载一律拒绝（PRV-002）；
//! - 不装浏览器扩展。
//!
//! 已知缺口（ADR-0040）：预览的明文会进入 WebView 的渲染进程，那是系统的 WebView2 进程，本程序的进程加固管不到它的崩溃转储。

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clairmap_contracts::audit::Via;
use clairmap_core::text::Zeroizing;
use clairmap_core::{Engine, LongTreeDecision, LongTreePrompt, ParsePrompts};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use serde_json::Value;
use tauri::ipc::JavaScriptChannelId;
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Emitter, Manager, Webview, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};

use crate::bridge::{self, Background, Dialogs, Interrupts, Outcome, ProgressThrottle, StreamPump};
use crate::display::{self, DisplayRules};
use crate::pool::{self, ReadPool};
use crate::security;

/// 窗口标题与对话框标题。
const TITLE: &str = "clairmap";
/// 主窗口的标签（权限清单 `capabilities/main.json` 按它授权）。
const MAIN_WINDOW: &str = "main";
/// 进度事件的名称。
const PROGRESS_EVENT: &str = "progress";

/// 确认框的两个按钮。
const CONFIRM_LABEL: &str = "确认执行";
const CANCEL_LABEL: &str = "取消";

/// 长树确认的三个按钮（ADR-0036 D62 第 3 点）。
const CONTINUE_LABEL: &str = "继续";
const HOLD_LABEL: &str = "暂缓这个压缩包";
const CONTINUE_ALL_LABEL: &str = "本次都继续";

/// 系统对话框：挂在主窗口上，由 Rust 一侧弹出，页面里的脚本碰不到它。
struct NativeDialogs {
    window: WebviewWindow,
}

impl Dialogs for NativeDialogs {
    fn confirm(&self, text: &str) -> bool {
        let answer = MessageDialog::new()
            .set_parent(&self.window)
            .set_level(MessageLevel::Warning)
            .set_title(TITLE)
            .set_description(format!("{text}\n\n这项操作需要你亲自确认。"))
            .set_buttons(MessageButtons::OkCancelCustom(
                CONFIRM_LABEL.to_string(),
                CANCEL_LABEL.to_string(),
            ))
            .show();
        // 只有明确点了“确认执行”才算同意；关掉对话框、按 Esc 都是取消。
        // `Ok` 是系统不支持自定义按钮文字、退回成“确定 / 取消”时的同意。
        match answer {
            MessageDialogResult::Custom(label) => label == CONFIRM_LABEL,
            MessageDialogResult::Ok => true,
            _ => false,
        }
    }
}

/// 字节数的写法（对话框里用）。
fn bytes_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// 时长的写法（对话框里用）。
fn duration_text(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} 秒"),
        60..=3599 => format!("{} 分钟", secs.div_ceil(60)),
        _ => format!("{} 小时 {} 分钟", secs / 3600, (secs % 3600) / 60),
    }
}

/// 解析的交互钩子：长树的确认弹系统对话框；解析途中不问口令——核心在结果里给出等待口令的文件数，
/// 口令由“待处理”页的安全输入框经 [`run_command_with_password`] 交给核心（PRS-006）。
struct GuiPrompts {
    window: WebviewWindow,
}

impl ParsePrompts for GuiPrompts {
    fn confirm_long_tree(&self, prompt: &LongTreePrompt) -> LongTreeDecision {
        // 提示里只有文档 ID 与计数，没有成员名与路径。
        let text = format!(
            "文档 {} 展开后还有 {} 个文件要处理（共 {}），按本机速度预计还要 {}。",
            prompt.document_id,
            prompt.children,
            bytes_text(prompt.bytes),
            duration_text(prompt.estimated_secs)
        );
        let answer = MessageDialog::new()
            .set_parent(&self.window)
            .set_level(MessageLevel::Info)
            .set_title(TITLE)
            .set_description(text)
            .set_buttons(MessageButtons::YesNoCancelCustom(
                CONTINUE_LABEL.to_string(),
                HOLD_LABEL.to_string(),
                CONTINUE_ALL_LABEL.to_string(),
            ))
            .show();
        match answer {
            MessageDialogResult::Custom(label) if label == HOLD_LABEL => LongTreeDecision::Hold,
            // 系统不支持自定义按钮文字、退回成“是 / 否 / 取消”时，“否”是暂缓。
            MessageDialogResult::No => LongTreeDecision::Hold,
            MessageDialogResult::Custom(label) if label == CONTINUE_ALL_LABEL => {
                LongTreeDecision::ContinueAll
            }
            // 没有人回答（关掉对话框）就是继续：能提醒就不拒绝。
            _ => LongTreeDecision::Continue,
        }
    }

    fn ask_password(&self, _waiting: u64) -> Option<Zeroizing<String>> {
        None
    }
}

/// 一次调用用的引擎：入口 `gui`，接上进度事件与解析的交互钩子。目录位置按环境变量与默认位置解析，与 CLI 相同。
///
/// `pipeline_yield` 是后台推进的让行标志（[`bridge::with_background_yield`]）：前台写命令与关闭窗口时置起，核心在批边界
/// 收尾、结果标出 `yielded`。取消另走进度标记登记的中断标志（[`Interrupts`]），两面不共用（BUG11-D1）。
fn engine_for(
    app: &AppHandle,
    window: &WebviewWindow,
    token: Option<String>,
    pipeline_yield: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Engine {
    let engine = Engine::new()
        .with_via(Via::Gui)
        .with_confirmation_window(window.label())
        .with_parse_prompts(Arc::new(GuiPrompts {
            window: window.clone(),
        }));
    let engine = match pipeline_yield {
        Some(flag) => bridge::with_background_yield(engine, flag),
        None => engine,
    };
    let Some(token) = token.filter(|token| bridge::valid_token(token)) else {
        return engine;
    };
    // 带进度标记的调用都可以取消：登记中断标志，命令结束时在 [`finish_call`] 里注销。
    let engine = match app.state::<Interrupts>().register(&token) {
        Some(flag) => engine.with_interrupt(flag),
        None => engine,
    };
    let app = app.clone();
    let throttle = ProgressThrottle::default();
    engine.with_progress(move |event| {
        if throttle.pass(&event) {
            // 事件只有阶段与计数；发不出去（窗口已关）不影响命令本身。
            let _ = app.emit_to(
                MAIN_WINDOW,
                PROGRESS_EVENT,
                bridge::progress_payload(&token, &event),
            );
        }
    })
}

/// 只读调用的引擎池（BUG-14，见 [`crate::pool`]）。
type EnginePool = ReadPool<Engine>;

/// 后台线程：每隔 [`pool::REAP_INTERVAL`] 看一次，从最后一次用户调用起闲置满 [`pool::IDLE_RELEASE`] 就整池释放。
/// 线程起不来时记一行（只有固定文字）；池在每次借出、归还时也顺带回收，只要还有调用，到期的引擎照样释放。
fn start_pool_reaper(app: &AppHandle) {
    let app = app.clone();
    let started = std::thread::Builder::new()
        .name("engine-pool-reaper".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(pool::REAP_INTERVAL);
                app.state::<EnginePool>().reap();
            }
        });
    if started.is_err() {
        eprintln!("引擎池的回收线程没有起来：改为在借出、归还时顺带回收。");
    }
}

/// 前端唯一的命令入口（ARC-007）：`name` 是注册表里的规范名，`params` 是该命令参数类型的 JSON 形态；
/// `token` 是可选的进度标记，给了就把这次调用的进度事件发给前端。
///
/// `stream` 是这次调用专属的 Tauri 通道（ADR-0050 第 2 节）：只有注册表声明了问答流、允许 GUI 调用的命令（`qa.ask`）
/// 接受；标识先按普通值校验，再绑定到发起调用的主窗口的 WebView，事件只回送给它，不经全局事件广播。
///
/// `urgent` 是适配层自己的排队提示（BUG-14），不是命令参数、不交给核心：只读调用在后端排队，为真时排到队首
/// （预览、回资料页的名单、新页面的第一批读取）。对写命令与带进度标记、带输出流的调用没有作用。
///
/// `background` 同样是适配层的提示：为真表示这是界面定时发的查询（后台循环的 `pipeline status`、面板与语义分析页的
/// 定时刷新），不是用户发起的，不让引擎池的闲置计时重新开始（负责人 2026-12-17 定）。后台推进（`pipeline run`）不看提示，一律算后台。
// 参数是前端 `invoke` 的各个键（Tauri 按名字注入），拆不成结构体而不改前端的调用写法。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn run_command(
    app: AppHandle,
    window: WebviewWindow,
    webview: Webview,
    name: String,
    params: Value,
    token: Option<String>,
    stream: Option<String>,
    urgent: Option<bool>,
    background: Option<bool>,
    queue: Option<String>,
) -> Outcome {
    let channel = match stream {
        None => None,
        Some(id) => {
            let parsed = bridge::valid_stream_id(&id)
                .then(|| id.parse::<JavaScriptChannelId>().ok())
                .flatten();
            match parsed {
                Some(id) if window.label() == MAIN_WINDOW && webview.label() == MAIN_WINDOW => {
                    Some(id.channel_on::<_, Value>(webview))
                }
                _ => {
                    return Outcome::failed(
                        &clairmap_core::CommandError::usage("输出流的标识无效。"),
                        Vec::new(),
                    );
                }
            }
        }
    };
    // 用户发起还是界面定时发的（引擎池的闲置计时只看用户发起的调用）。
    let origin = bridge::call_origin(&name, background == Some(true));
    // 命令可能运行很久（导入、解析），放到阻塞线程上，界面保持响应。
    let task = tauri::async_runtime::spawn_blocking(move || {
        let background = app.state::<Background>();
        // 前台优先（ADR-0052 D174 第 4 点）：写命令之前让后台推进在批边界收尾，至多等 5 秒。
        let _front =
            bridge::needs_foreground(&name).then(|| background.foreground(bridge::FOREGROUND_WAIT));
        // 后台推进：登记它的让行标志，前台写命令与关闭窗口时置起（核心在批边界收尾，结果标出让行）。
        let yield_flag = (name == bridge::BACKGROUND_COMMAND)
            .then(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let _bg = yield_flag.clone().map(|flag| background.begin(flag));
        let pool = app.state::<EnginePool>();
        // 只读、不带进度标记、不带输出流的调用从引擎池借引擎（BUG-14）；写命令在 execute_call 里整池作废。
        if channel.is_none() && token.is_none() && yield_flag.is_none() {
            let make = || engine_for(&app, &window, None, None);
            let dialogs = NativeDialogs {
                window: window.clone(),
            };
            let urgent = urgent.unwrap_or(false);
            return bridge::execute_call(
                &pool,
                urgent,
                origin,
                queue.as_deref(),
                make,
                &name,
                params,
                &dialogs,
            );
        }
        // 其余调用（带进度标记或输出流、后台推进）照旧每次新建引擎；这次调用会写的，前后整池作废（bridge::around_unpooled）。
        let checked = params.clone();
        let outcome = bridge::around_unpooled(&pool, origin, &name, &checked, || {
            let engine = engine_for(&app, &window, token.clone(), yield_flag);
            let dialogs = NativeDialogs { window };
            match channel {
                None => bridge::execute(&engine, &name, params, &dialogs),
                Some(channel) => {
                    // 有界队列 + 转发线程：页面卡住或掉线不阻塞核心；发不出去（窗口已关）只丢预览。
                    let mut pump = StreamPump::start(move |event| {
                        let _ = channel.send(event);
                    });
                    let outcome =
                        bridge::execute_streaming(&engine, &name, params, &dialogs, &mut |event| {
                            pump.push(&event);
                        });
                    pump.finish();
                    outcome
                }
            }
        });
        finish_call(&app, token.as_deref());
        outcome
    });
    task.await
        .unwrap_or_else(|_| Outcome::internal("命令的执行线程异常结束。"))
}

/// 带口令的命令入口（PRS-006、D136）：口令来自界面的安全输入框，进来就放进会清零的容器，经 [`bridge::execute_with_password`]
/// 直接交给核心，不进命令参数、不写日志。只有注册表里标着要口令的命令（`password.add`）接受。
#[tauri::command]
async fn run_command_with_password(
    app: AppHandle,
    window: WebviewWindow,
    name: String,
    params: Value,
    password: String,
    token: Option<String>,
) -> Outcome {
    let password = Zeroizing::new(password);
    let task = tauri::async_runtime::spawn_blocking(move || {
        let background = app.state::<Background>();
        let _front =
            bridge::needs_foreground(&name).then(|| background.foreground(bridge::FOREGROUND_WAIT));
        let make = || engine_for(&app, &window, token.clone(), None);
        let dialogs = NativeDialogs {
            window: window.clone(),
        };
        // 带口令的命令照旧每次新建引擎，前后整池作废（BUG-14）。
        let outcome = bridge::execute_password_call(
            &app.state::<EnginePool>(),
            make,
            &name,
            params,
            password,
            &dialogs,
        );
        finish_call(&app, token.as_deref());
        outcome
    });
    task.await
        .unwrap_or_else(|_| Outcome::internal("命令的执行线程异常结束。"))
}

/// 调用结束：注销它的中断标志。
fn finish_call(app: &AppHandle, token: Option<&str>) {
    if let Some(token) = token {
        app.state::<Interrupts>().finish(token);
    }
}

/// 请求取消一次进行中的调用（gui.md 第 13.10 节）：`token` 是发起调用时给的进度标记。只置起那次调用的中断标志，
/// 由支持中断的命令自己收尾（如 `llm test` 不再写回档位）；不支持的命令照常做完。
/// 同一个值也当作普通读取的队列标签（BUG-29）：带这个标签、还在排队的读取摘掉，不执行。
/// 返回是否找到这次调用，或摘到了排队的读取。切页前刚发出、还没进池的读取会晚于摘除才排进去，摘不到：
/// 它照常执行，只影响效率，结果由前端丢弃。
#[tauri::command]
fn cancel_command(app: AppHandle, token: String) -> bool {
    // 同一个标记也是普通读取的队列标签（BUG-29）：排着还没开始的摘掉；已开始的照常做完。
    let dropped = bridge::cancel_queued(&app.state::<EnginePool>(), &token);
    app.state::<Interrupts>().cancel(&token) || dropped > 0
}

/// 命令清单（能力发现，D126）：前端启动时取一次，据此决定页面与动作是否出现。
#[tauri::command]
fn command_manifest() -> Vec<bridge::ManifestEntry> {
    bridge::manifest()
}

/// 显示安全的字符规则（PRV-002）：前端启动时取一次。
#[tauri::command]
fn display_rules() -> DisplayRules {
    display::display_rules()
}

/// 系统的文件选择框：`kind` 为 `files` 选文件（可多选），为 `folders` 选文件夹（可多选）；
/// 为 `save-csv`、`save-json` 时是“另存为”框（导出发现清单，至多一个路径）。返回用户选中的路径；取消时为空。
/// 选的路径只交给 `import` 命令的 `paths` 或 `finding export` 的 `out` 参数，界面自己不读写这些文件；
/// 目标已存在时由核心拒绝（不覆盖，command-api.md 第 19.4 节）。
#[tauri::command]
async fn pick_paths(window: WebviewWindow, kind: String) -> Vec<String> {
    let task = tauri::async_runtime::spawn_blocking(move || {
        let dialog = rfd::FileDialog::new().set_parent(&window);
        let picked: Option<Vec<PathBuf>> = match kind.as_str() {
            "files" => dialog.set_title("选择要导入的文件").pick_files(),
            "folders" => dialog.set_title("选择要导入的文件夹").pick_folders(),
            "save-csv" => dialog
                .set_title("导出发现清单")
                .set_file_name("findings.csv")
                .add_filter("CSV", &["csv"])
                .save_file()
                .map(|path| vec![path]),
            "save-json" => dialog
                .set_title("导出发现清单")
                .set_file_name("findings.json")
                .add_filter("JSON", &["json"])
                .save_file()
                .map(|path| vec![path]),
            _ => None,
        };
        picked
            .unwrap_or_default()
            .into_iter()
            // 命令参数是 JSON 字符串：含不成对代理项的路径（极少见）表示不了，丢掉而不是改写成另一个路径。
            .filter_map(|path| path.into_os_string().into_string().ok())
            .collect()
    });
    task.await.unwrap_or_default()
}

/// WebView 的用户数据目录：`<本机应用数据>/clairmap.gui/webview-offline-<启动参数的散列>`，上一级建成只有当前用户能访问的私有目录。
/// 数据目录不是默认位置时（`CLAIRMAP_DATA_DIR` 或参数），按数据目录分开（[`bridge::webview_subdir`]），
/// 不同数据目录的实例不会挂到同一个 WebView 浏览器进程上。
/// 建不成私有目录（如所在卷不能限制访问）时照常使用：窗口是无痕模式，内容不落盘。
fn webview_data_dir(app: &AppHandle) -> Option<PathBuf> {
    let base = app.path().app_local_data_dir().ok()?;
    match clairmap_platform::create_private_dir(&base) {
        Ok(_) => {}
        Err(error) if error.is_already_exists() => {}
        Err(_) => {
            eprintln!("界面的数据目录没能建成私有目录，照常继续（窗口是无痕模式，内容不落盘）。")
        }
    }
    let locations = Engine::new().locations().ok();
    Some(base.join(bridge::webview_subdir(locations.as_ref())))
}

/// 建主窗口。
fn open_main_window(app: &AppHandle) -> tauri::Result<()> {
    let mut builder =
        WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::App("index.html".into()))
            .title(TITLE)
            .inner_size(1200.0, 800.0)
            .min_inner_size(960.0, 600.0)
            .incognito(true)
            .browser_extensions_enabled(false)
            .zoom_hotkeys_enabled(false)
            .on_navigation(|url| security::navigation_allowed(url.as_str()))
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_download(|_, _| false);
    if let Some(dir) = webview_data_dir(app) {
        builder = builder.data_directory(dir);
    }
    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(security::BROWSER_ARGS);
    }
    builder.build()?;
    Ok(())
}

/// 启动界面，直到窗口关闭。
pub(crate) fn run() -> ExitCode {
    // 与 CLI 一样先做进程加固（SEC-008）：在任何秘密值进入内存之前。
    clairmap_core::harden_process();
    let result = tauri::Builder::default()
        .manage(Interrupts::default())
        .manage(Background::default())
        .manage(EnginePool::default())
        .invoke_handler(tauri::generate_handler![
            run_command,
            run_command_with_password,
            command_manifest,
            display_rules,
            pick_paths,
            cancel_command
        ])
        .setup(|app| {
            start_pool_reaper(app.handle());
            open_main_window(app.handle())?;
            Ok(())
        })
        // 发起调用的窗口退出：请求取消所有进行中的调用（问答按取消收尾，不留半截答案）。
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::Destroyed) {
                window.app_handle().state::<Interrupts>().cancel_all();
                // 关窗口：池里的引擎当场释放（核心在释放时清零密钥、关库），之后借出的用完也不再收回。
                window.app_handle().state::<EnginePool>().close();
                // 后台推进在批边界收尾，等至多 2 秒；还没退出就随进程结束，下次打开从待办接着做。
                window
                    .app_handle()
                    .state::<Background>()
                    .stop_all(bridge::CLOSE_WAIT);
            }
        })
        .run(tauri::generate_context!());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            // 说明是固定文字：最常见的原因是系统没有装 WebView2 运行时。
            let message = "界面启动失败。请确认系统已安装 Microsoft Edge WebView2 运行时；命令行 clairmap 不受影响。";
            eprintln!("{message}");
            MessageDialog::new()
                .set_level(MessageLevel::Error)
                .set_title(TITLE)
                .set_description(message)
                .set_buttons(MessageButtons::Ok)
                .show();
            ExitCode::from(1)
        }
    }
}
