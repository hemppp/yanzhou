// 阻止 Windows 发布构建额外弹出控制台窗口（与 Tauri 官方模板一致）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    novel_desktop_tauri_lib::run();
}
