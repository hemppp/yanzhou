// ============================================================
// apps/desktop-tauri/build.rs
// tauri-build 入口。
//
// 除默认的 capabilities / 权限 schema 生成外，本壳还需要一份 **应用级 ACL
// manifest**：窗口加载的是 http://127.0.0.1:<port>/ 这样的远程源，Tauri 对
// 远程 origin 的 IPC **一律强制 ACL 校验**（见 tauri/src/webview/mod.rs 的
// `plugin_command.is_some() || has_app_acl_manifest || !is_local` 分支），
// 因此 9 个桌面命令必须逐条出现在 `commands` 里，才能被 capabilities 引用。
// ============================================================

/// 与 `src/desktop_api.rs` / `src/updater/mod.rs` 注册的命令逐字一致。
static DESKTOP_COMMANDS: &[&str] = &[
    "get_version",
    "get_data_path",
    "relaunch",
    "updater_get_state",
    "updater_set_base_url",
    "updater_check",
    "updater_apply_app",
    "updater_install_plugin",
    "updater_relaunch",
];

fn main() {
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(DESKTOP_COMMANDS));
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
