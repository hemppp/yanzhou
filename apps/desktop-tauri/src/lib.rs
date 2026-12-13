// ============================================================
// apps/desktop-tauri/src/lib.rs
// Tauri 2 桌面壳入口（与 Electron 版并存，不改 Electron）。
//
// 启动顺序（对齐 ADR-0008 D12.3）：
//   ① 单实例锁（tauri-plugin-single-instance）
//   ② 解析布局、装配环境、挑端口、拉起 Rust server 子进程
//   ③ 等待 /api/health 就绪
//   ④ 创建主窗口（1440×900，min 1024×640，背景 #121212），加载前端
//   ⑤ 退出时优雅关停子进程（stdin 令牌 → 超时强杀）
//
// 桌面能力桥（见 desktop_api.rs）：
//   · 9 个 Tauri 命令 + 窗口初始化脚本注入 `window.desktopAPI`；
//   · 窗口加载的是 http://127.0.0.1:<port>/（远程 origin），因此 capabilities
//     必须显式声明 `remote.urls` 才能让这 9 个命令被 IPC ACL 放行。
//
// 前端来源：
//   - 生产：Rust server 通过 WEB_DIST_PATH 托管前端产物（优先 <userData>/app-runtime/web-dist，
//     其次资源目录 web-dist），窗口加载 `http://127.0.0.1:<port>/`（与 Electron 同架构）。
//   - 开发（debug）：默认加载 `http://localhost:3834`（可用 NOVELMUSE_DEV_SERVER_URL 覆盖）。
// ============================================================

pub mod desktop_api;
pub mod layout;
mod server;
pub mod updater;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tauri::{AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// 默认开发态前端地址（与 tauri.conf.json 的 build.devUrl 一致）。
const DEFAULT_DEV_URL: &str = "http://localhost:3834";
const DEV_URL_ENV: &str = "NOVELMUSE_DEV_SERVER_URL";

/// 窗口冻结尺寸（ADR D12.2 / Electron window.ts）。
const WINDOW_WIDTH: f64 = 1440.0;
const WINDOW_HEIGHT: f64 = 900.0;
const WINDOW_MIN_WIDTH: f64 = 1024.0;
const WINDOW_MIN_HEIGHT: f64 = 640.0;
const WINDOW_BACKGROUND: &str = "#121212";

/// 已启动的 server 子进程（退出时取走并优雅关停）。
pub(crate) struct ServerState {
    handle: Mutex<Option<server::ServerHandle>>,
    shutting_down: AtomicBool,
}

impl ServerState {
    fn new() -> Self {
        Self {
            handle: Mutex::new(None),
            shutting_down: AtomicBool::new(false),
        }
    }
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // 已有实例：聚焦既有窗口（不建第二个窗口、不重启子进程）。
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        // 外链交系统默认浏览器（Rust 侧调用；不暴露 IPC 命令）。
        .plugin(tauri_plugin_opener::init())
        .manage(ServerState::new())
        .invoke_handler(tauri::generate_handler![
            desktop_api::get_version,
            desktop_api::get_data_path,
            desktop_api::relaunch,
            desktop_api::updater_get_state,
            desktop_api::updater_set_base_url,
            desktop_api::updater_check,
            desktop_api::updater_apply_app,
            desktop_api::updater_install_plugin,
            desktop_api::updater_relaunch,
        ])
        .setup(|app| {
            // 更新器状态：布局在启动时一次性解析（server 与 updater 共用口径）。
            let updater_layout = layout::UpdaterLayout::resolve();
            let package_version = app.package_info().version.to_string();
            app.manage(updater::UpdaterState::new(updater_layout, &package_version));

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                match server::start(&handle).await {
                    Ok(server) => {
                        let origin = server.origin.clone();
                        {
                            let state = handle.state::<ServerState>();
                            *state.handle.lock().unwrap() = Some(server);
                        }
                        // 窗口必须在主线程创建 ⇒ 用 run_on_main_thread 回调。
                        let handle_for_window = handle.clone();
                        let handle_for_error = handle.clone();
                        let dispatch = handle.run_on_main_thread(move || {
                            if let Err(err) = open_main_window(&handle_for_window, &origin) {
                                eprintln!("[desktop-tauri] 创建主窗口失败：{err}");
                                graceful_shutdown(&handle_for_window, "window-error");
                                handle_for_window.exit(1);
                            }
                        });
                        if let Err(err) = dispatch {
                            eprintln!("[desktop-tauri] 投递建窗任务到主线程失败：{err}");
                            graceful_shutdown(&handle_for_error, "window-dispatch-failed");
                            handle_for_error.exit(1);
                        }
                    }
                    Err(reason) => {
                        eprintln!("[desktop-tauri] 后端启动失败：\n{reason}");
                        graceful_shutdown(&handle, "startup-failed");
                        handle.exit(1);
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("构建 Tauri 应用失败（tauri.conf.json / 图标 / capabilities 配置有误）");

    app.run(|handle, event| match event {
        RunEvent::WindowEvent {
            event: WindowEvent::Destroyed,
            ..
        } => {
            if handle.webview_windows().is_empty() {
                graceful_shutdown(handle, "window-all-closed");
                handle.exit(0);
            }
        }
        RunEvent::ExitRequested { .. } => {
            graceful_shutdown(handle, "exit-requested");
        }
        RunEvent::Exit => {
            graceful_shutdown(handle, "exit");
        }
        _ => {}
    });
}

/// 创建主窗口并加载前端。
fn open_main_window(app: &AppHandle, server_origin: &str) -> Result<(), String> {
    let dev_url = resolve_dev_url();
    let target = dev_url.clone().unwrap_or_else(|| format!("{server_origin}/"));

    let allowed: Vec<String> = {
        let mut list = vec![origin_of(server_origin)];
        if let Some(dev) = dev_url.as_deref() {
            list.push(origin_of(dev));
            // 兼容 Electron 版默认开发端口（5173/5174），避免误拦。
            list.push("http://localhost:5173".into());
            list.push("http://localhost:5174".into());
        }
        list
    };

    let url = Url::parse(&target).map_err(|err| format!("前端地址非法（{target}）：{err}"))?;

    let allowed_for_nav = allowed.clone();
    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("砚舟")
        .inner_size(WINDOW_WIDTH, WINDOW_HEIGHT)
        .min_inner_size(WINDOW_MIN_WIDTH, WINDOW_MIN_HEIGHT)
        .background_color(parse_color(WINDOW_BACKGROUND))
        .visible(false)
        // 注入 window.desktopAPI（9 方法，键名与 desktop-api.d.ts 逐字一致）。
        .initialization_script(desktop_api::DESKTOP_API_INIT_SCRIPT)
        .on_navigation(move |url| {
            let origin = url.origin().ascii_serialization();
            let ok = allowed_for_nav.iter().any(|a| *a == origin);
            if !ok {
                eprintln!("[desktop-tauri] 拦截越界导航（同源白名单之外）：{url}");
            }
            ok
        })
        .on_new_window(|url, _features| {
            // 外链一律不开新窗口；http(s) 改交系统浏览器（与 Electron setWindowOpenHandler 对齐）。
            let scheme = url.scheme();
            if scheme == "http" || scheme == "https" {
                eprintln!("[desktop-tauri] 外链交给系统浏览器打开：{url}");
                if let Err(err) = tauri_plugin_opener::open_url(url.as_str(), None::<&str>) {
                    eprintln!("[desktop-tauri] 打开外链失败（{url}）：{err}");
                }
            } else {
                eprintln!("[desktop-tauri] 拒绝打开非 http/https 的外链：{url}");
            }
            tauri::webview::NewWindowResponse::Deny
        });

    let window = builder
        .build()
        .map_err(|err| format!("WebviewWindowBuilder::build 失败：{err}"))?;
    let _ = window.show();
    window.set_focus().ok();

    eprintln!(
        "[desktop-tauri] 主窗口已创建：{}×{}（min {}×{}），加载 {target}",
        WINDOW_WIDTH as i64, WINDOW_HEIGHT as i64, WINDOW_MIN_WIDTH as i64, WINDOW_MIN_HEIGHT as i64
    );
    Ok(())
}

/// 开发态前端地址：debug 构建下默认 http://localhost:3834，可被环境变量覆盖。
/// release 构建（或 `NOVELMUSE_TAURI_PACKAGED=1`）恒返回 None（打包态从 server origin 加载）。
fn resolve_dev_url() -> Option<String> {
    if !layout::dev_mode() {
        return None;
    }
    let raw = std::env::var(DEV_URL_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_DEV_URL.to_string());
    Some(raw)
}

fn origin_of(url: &str) -> String {
    match Url::parse(url) {
        Ok(parsed) => parsed.origin().ascii_serialization(),
        Err(_) => url.trim_end_matches('/').to_string(),
    }
}

/// 把 `#RRGGBB` 解析为 Tauri 颜色（`Color(r, g, b, a)`，不透明）。
fn parse_color(hex: &str) -> tauri::window::Color {
    let trimmed = hex.trim_start_matches('#');
    let value = u32::from_str_radix(trimmed, 16).unwrap_or(0x12_12_12);
    tauri::window::Color(
        ((value >> 16) & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        (value & 0xFF) as u8,
        0xFF,
    )
}

/// 单飞优雅关停：重复事件只跑一次。
pub(crate) fn graceful_shutdown(app: &AppHandle, reason: &str) {
    let state = app.state::<ServerState>();
    if state.shutting_down.swap(true, Ordering::SeqCst) {
        return;
    }
    let server = state.handle.lock().unwrap().take();
    if let Some(server) = server {
        // 在专用线程上等待关停，避免在事件循环线程/异步运行时的上下文里 block_on。
        let reason = reason.to_string();
        let _ = std::thread::spawn(move || {
            tauri::async_runtime::block_on(server.shutdown(&reason));
        })
        .join();
    }
}
