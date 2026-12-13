// ============================================================
// apps/desktop-tauri/src/desktop_api.rs
// 桌面能力桥：9 个 Tauri 命令 + 注入 `window.desktopAPI` 的初始化脚本。
//
// 契约来源（只读，不得改名）：
//   apps/web/src/types/desktop-api.d.ts:10-31
//   apps/desktop/src/desktop-api.ts（9 方法共享类型）
//
// 键名与返回结构**逐字一致**（9 个方法，无多余键、无缺失键）：
//   getVersion / getDataPath / relaunch /
//   updaterGetState / updaterSetBaseUrl / updaterCheck /
//   updaterApplyApp / updaterInstallPlugin / updaterRelaunch
//
// 注入方式：窗口初始化时（`initialization_script`）把命令包成 Promise 的 JS
// 对象。前端是普通 Web 应用，因此这里只依赖 Tauri 自带的
// `window.__TAURI_INTERNALS__.invoke`，不引入 @tauri-apps/api 打包产物。
// 失败降级语义与 Electron preload 一致：**不 reject**，返回结构合法的兜底值。
// ============================================================

use tauri::{AppHandle, State};

use crate::layout;
use crate::updater::types::{
    UpdaterApplyAppResult, UpdaterCheckResult, UpdaterInstallPluginResult, UpdaterRelaunchResult,
    UpdaterSetBaseUrlResult, UpdaterStateResult,
};
use crate::updater::UpdaterState;

/// ① `getVersion()` —— 与 Electron `app.getVersion()` 一致，返回**安装包版本**。
#[tauri::command]
pub fn get_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// ② `getDataPath()` —— userData 根（D7.1 冻结：Windows 为 `%APPDATA%\NovelMuse`）。
#[tauri::command]
pub fn get_data_path() -> String {
    layout::user_data_root().to_string_lossy().to_string()
}

/// ③ `relaunch()` —— 先优雅关停 server 子进程，再重启应用。
#[tauri::command]
pub fn relaunch(app: AppHandle) {
    relaunch_app(&app);
}

/// ④ `updaterGetState()` —— 无 `ok` 字段（前端直接读 baseUrl / plugins）。
#[tauri::command]
pub fn updater_get_state(state: State<'_, UpdaterState>) -> UpdaterStateResult {
    state.get_state()
}

/// ⑤ `updaterSetBaseUrl(baseUrl)`。
#[tauri::command]
pub fn updater_set_base_url(base_url: String, state: State<'_, UpdaterState>) -> UpdaterSetBaseUrlResult {
    state.set_base_url(&base_url)
}

/// ⑥ `updaterCheck()`。
///
/// 返回 `Result`：async 命令带 `State` 引用入参时，Tauri 要求返回 `Result`。
/// 内部**永远返回 `Ok`**（失败已折叠进 `{ ok:false, error }`），JS 侧不会看到 reject。
#[tauri::command]
pub async fn updater_check(state: State<'_, UpdaterState>) -> Result<UpdaterCheckResult, String> {
    Ok(state.check().await)
}

/// ⑦ `updaterApplyApp()` —— 长任务；前端在 await 期间轮询 updaterGetState 画进度。
#[tauri::command]
pub async fn updater_apply_app(
    state: State<'_, UpdaterState>,
) -> Result<UpdaterApplyAppResult, String> {
    Ok(state.apply_app().await)
}

/// ⑧ `updaterInstallPlugin(pluginId)` —— 只替换插件目录，不重启后端。
#[tauri::command]
pub async fn updater_install_plugin(
    plugin_id: String,
    state: State<'_, UpdaterState>,
) -> Result<UpdaterInstallPluginResult, String> {
    Ok(state.install_plugin(&plugin_id).await)
}

/// ⑨ `updaterRelaunch()` —— 返回 `{ ok }`；重启动作异步进行。
#[tauri::command]
pub fn updater_relaunch(app: AppHandle) -> UpdaterRelaunchResult {
    relaunch_app(&app);
    UpdaterRelaunchResult { ok: true }
}

/// 关停 server 子进程后重启。重启在独立线程执行，命令可先返回给前端。
pub fn relaunch_app(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        // 复用 lib.rs 的单飞优雅关停（stdin 令牌 → 5 s → 强杀）。
        crate::graceful_shutdown(&handle, "relaunch");
        // request_restart 置位 restart_on_exit 后请求退出；事件循环收到 Exit 后
        // 由 Tauri 重新拉起进程（见 AppHandle::restart / process::restart）。
        handle.request_restart();
    });
}

/// 注入 `window.desktopAPI` 的初始化脚本（主框架专属）。
///
/// 说明：
///  · 只在 `__TAURI_INTERNALS__.invoke` 可用时注入（浏览器 dev 态自然跳过）。
///  · 所有方法一律不 reject；`{ ok }` 形状失败时返回 `{ ok:false, error }`，
///    `updaterGetState` 失败返回结构合法的空状态（否则 UpdateSection 会崩）。
pub const DESKTOP_API_INIT_SCRIPT: &str = r#"
(function () {
  if (window.desktopAPI) return;
  var internals = window.__TAURI_INTERNALS__;
  if (!internals || typeof internals.invoke !== 'function') return;

  function invoke(cmd, args) {
    return internals.invoke(cmd, args || {});
  }

  function failure(error) {
    var message;
    if (error && typeof error === 'object' && typeof error.message === 'string') {
      message = error.message;
    } else if (typeof error === 'string') {
      message = error;
    } else {
      try { message = JSON.stringify(error); } catch (_e) { message = String(error); }
    }
    return { ok: false, error: message };
  }

  function emptyUpdaterState() {
    return {
      appVersion: '',
      baseUrl: '',
      pluginsDir: '',
      plugins: [],
      progress: { phase: 'idle', receivedBytes: 0, totalBytes: 0, percent: 0, message: '' }
    };
  }

  function invokeOrFailure(cmd, args) {
    return invoke(cmd, args).catch(failure);
  }

  function invokeOrString(cmd) {
    return invoke(cmd, {}).then(function (value) {
      return typeof value === 'string' ? value : '';
    }).catch(function (error) {
      console.warn('[desktopAPI] ' + cmd + ' 调用失败：' + String(error));
      return '';
    });
  }

  function invokeOrVoid(cmd, args) {
    return invoke(cmd, args).then(function () { return undefined; }).catch(function (error) {
      console.warn('[desktopAPI] ' + cmd + ' 调用失败：' + String(error));
      return undefined;
    });
  }

  function invokeOrUpdaterState(cmd) {
    return invoke(cmd, {}).then(function (value) {
      if (value && typeof value === 'object' && Array.isArray(value.plugins)
          && typeof value.baseUrl === 'string' && typeof value.appVersion === 'string'
          && typeof value.pluginsDir === 'string') {
        return value;
      }
      console.warn('[desktopAPI] ' + cmd + ' 返回结构非法，已回退为空状态。');
      return emptyUpdaterState();
    }).catch(function (error) {
      console.warn('[desktopAPI] ' + cmd + ' 调用失败：' + String(error));
      return emptyUpdaterState();
    });
  }

  var desktopAPI = {
    getVersion: function () { return invokeOrString('get_version'); },
    getDataPath: function () { return invokeOrString('get_data_path'); },
    relaunch: function () { return invokeOrVoid('relaunch'); },
    updaterGetState: function () { return invokeOrUpdaterState('updater_get_state'); },
    updaterSetBaseUrl: function (baseUrl) {
      return invokeOrFailure('updater_set_base_url', { baseUrl: String(baseUrl == null ? '' : baseUrl) });
    },
    updaterCheck: function () { return invokeOrFailure('updater_check'); },
    updaterApplyApp: function () { return invokeOrFailure('updater_apply_app'); },
    updaterInstallPlugin: function (pluginId) {
      return invokeOrFailure('updater_install_plugin', { pluginId: String(pluginId == null ? '' : pluginId) });
    },
    updaterRelaunch: function () { return invokeOrFailure('updater_relaunch'); }
  };

  Object.defineProperty(window, 'desktopAPI', { value: Object.freeze(desktopAPI), writable: false, configurable: false });
})();
"#;
