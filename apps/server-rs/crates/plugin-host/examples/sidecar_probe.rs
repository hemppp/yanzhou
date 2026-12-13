//! 手动验证：启动 Bun sidecar → GET /api/health → 优雅关闭。
//!
//! ```bash
//! # 运行时若 bun 不在 PATH，用 BUN_BIN 指定绝对路径
//! BUN_BIN=C:/Users/1/.poc-tools/bun/bun.exe \
//!     cargo run -p novel-plugin-host --example sidecar_probe
//! ```
//!
//! 环境变量与 [`novel_plugin_host::SidecarConfig`] 一致（PLUGIN_HOST_PORT /
//! PLUGINS_ROOT / DB_PATH / PLUGIN_HOST_CMD / BUN_BIN）。

use novel_plugin_host::Supervisor;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut supervisor = Supervisor::from_env();
    let base_url = match supervisor.start().await {
        Ok(url) => url,
        Err(err) => {
            eprintln!("sidecar 启动失败: {err}");
            std::process::exit(1);
        }
    };

    let health_url = format!("{base_url}/api/health");
    let response = reqwest::get(&health_url).await?;
    let status = response.status();
    let body = response.text().await?;
    println!("GET {health_url} -> {status}");
    println!("{body}");

    supervisor.shutdown().await;
    Ok(())
}
