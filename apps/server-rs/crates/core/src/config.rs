use std::env;
use std::path::{Path, PathBuf};

/// 运行配置。启动时从环境变量读取一次。
#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub db_path: PathBuf,
    pub projects_dir: PathBuf,
    pub migrations_dir: PathBuf,
    pub plugins_root: PathBuf,
    pub plugin_host_url: Option<String>,
    pub host_mode: String,
    /// 前端构建产物目录（`WEB_DIST_PATH`）。设置后由 Rust 直接托管静态资源。
    pub web_dist_path: Option<PathBuf>,
}

impl Config {
    pub fn from_env() -> Self {
        let repo_root = find_repo_root();
        let db_path = env::var("DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| repo_root.join("data").join("novelmuse.db"));

        let projects_dir = db_path
            .parent()
            .map(|p| p.join("projects"))
            .unwrap_or_else(|| repo_root.join("data").join("projects"));

        let migrations_dir = env::var("MIGRATIONS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| repo_root.join("packages").join("db").join("drizzle"));

        let plugins_root = env::var("PLUGINS_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| repo_root.join("apps").join("plugins"));

        Self {
            host: env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string()),
            port: env::var("PORT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3774),
            db_path,
            projects_dir,
            migrations_dir,
            plugins_root,
            plugin_host_url: env::var("PLUGIN_HOST_URL").ok().filter(|v| !v.is_empty()),
            host_mode: env::var("HOST_MODE").unwrap_or_else(|_| "all".to_string()),
            web_dist_path: env::var("WEB_DIST_PATH")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from),
        }
    }
}

/// 向上查找 pnpm-workspace.yaml 作为仓库根标记。
pub fn find_repo_root() -> PathBuf {
    let start = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut dir: &Path = &start;
    loop {
        if dir.join("pnpm-workspace.yaml").exists() {
            return dir.to_path_buf();
        }
        match dir.parent() {
            Some(parent) => dir = parent,
            None => return start,
        }
    }
}
