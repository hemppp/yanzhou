//! SQLite 数据层：主库 + 每项目独立库（LRU 缓存）。
//!
//! 与 TypeScript 版保持同一份 schema：
//! - 主库迁移：`packages/db/drizzle/*.sql`（按文件名排序）
//! - 项目库迁移：`packages/db/drizzle/project_tables.sql`
//!
//! 使用 sqlx 的运行时查询（非编译期宏），避免构建时依赖 DATABASE_URL。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqliteConnection, SqlitePool};
use tokio::sync::Mutex;
use tracing::{info, warn};

pub const MAX_OPEN_PROJECT_DBS: usize = 5;
pub const PROJECT_ID_PATTERN_LEN: usize = 64;
pub const LOCAL_USER_ID: &str = "local-user";

/// 拆分迁移完成标记，写入主库 `__novelmuse_migrations.filename`。
pub const PROJECT_DBS_SPLIT_MARKER: &str = "__project_dbs_split__";

// ============================================================
// 主库 → 项目库拆分迁移：项目级表清单
//
// 与 `packages/db/src/migrate-to-project-dbs.ts` 中的
// PROJECT_TABLES_WITH_PID / PROJECT_TABLES_BY_CHAPTER / ALL_PROJECT_TABLES
// 逐项保持一致（顺序也一致，便于对照排查）。
// ============================================================

/// 带有 project_id 的项目级表（TS：PROJECT_TABLES_WITH_PID）。
pub const PROJECT_TABLES_WITH_PID: &[&str] = &[
    "chapters",
    "characters",
    "items",
    "locations",
    "story_events",
    "foreshadows",
    "earmarks",
    "annotations",
    "outline_nodes",
    "timeline_events",
    "notes",
    "reference_books",
    "writing_stats",
    "ai_conversations",
];

/// 没有 project_id、通过 chapter_id 关联的项目级表（TS：PROJECT_TABLES_BY_CHAPTER）。
pub const PROJECT_TABLES_BY_CHAPTER: &[&str] = &["snapshots", "text_markers"];

/// 所有项目级表（TS：ALL_PROJECT_TABLES）。
pub const ALL_PROJECT_TABLES: &[&str] = &[
    "chapters",
    "characters",
    "items",
    "locations",
    "story_events",
    "foreshadows",
    "earmarks",
    "annotations",
    "outline_nodes",
    "timeline_events",
    "notes",
    "reference_books",
    "writing_stats",
    "ai_conversations",
    "snapshots",
    "text_markers",
];

/// 拆分迁移统计（对应 TS 的 `MigrationStats`）。
#[derive(Debug, Clone, Default)]
pub struct MigrateStats {
    /// 成功处理的项目数。
    pub projects_migrated: usize,
    /// 从主库复制到项目库的总行数。
    pub rows_migrated: u64,
    /// 迁移完成后从主库 DROP 掉的表数。
    pub tables_dropped: usize,
    /// 总耗时（毫秒）。
    pub duration_ms: u64,
}

struct ProjectEntry {
    pool: SqlitePool,
    last_used: Instant,
}

pub struct Db {
    main: SqlitePool,
    projects: Mutex<HashMap<String, ProjectEntry>>,
    projects_dir: PathBuf,
    migrations_dir: PathBuf,
}

impl Db {
    pub async fn open(
        db_path: &Path,
        projects_dir: &Path,
        migrations_dir: &Path,
    ) -> Result<Arc<Self>> {
        if let Some(parent) = db_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("创建主库目录失败: {}", parent.display()))?;
        }
        tokio::fs::create_dir_all(projects_dir)
            .await
            .with_context(|| format!("创建项目库目录失败: {}", projects_dir.display()))?;

        let main = open_pool(db_path).await?;
        run_main_migrations(&main, migrations_dir).await?;
        apply_main_compat_patches(&main).await;

        info!(path = %db_path.display(), "主库已就绪");

        Ok(Arc::new(Self {
            main,
            projects: Mutex::new(HashMap::new()),
            projects_dir: projects_dir.to_path_buf(),
            migrations_dir: migrations_dir.to_path_buf(),
        }))
    }

    pub fn main_pool(&self) -> &SqlitePool {
        &self.main
    }

    /// 启动自愈：项目库文件还在、但主库 `projects` 行丢失时，补一条记录。
    ///
    /// 正常流程不应出现；可一旦主库记录因为异常启动、迁移或误删丢失，章节与
    /// 实体仍然完整地躺在 `data/projects/<id>.db` 里，而书架完全看不到这本书。
    /// 这里用项目库里的第一章标题作为兜底名称，把项目重新挂回书架，避免静默丢书。
    pub async fn recover_orphan_projects(&self) -> Result<usize> {
        let known: HashSet<String> = sqlx::query_scalar::<_, String>("SELECT id FROM projects")
            .fetch_all(&self.main)
            .await?
            .into_iter()
            .collect();

        let mut entries = tokio::fs::read_dir(&self.projects_dir).await?;
        let mut recovered = 0usize;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("db") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            let project_id = stem.to_string();
            if known.contains(&project_id) || validate_project_id(&project_id).is_err() {
                continue;
            }

            let pool = match open_pool(&path).await {
                Ok(pool) => pool,
                Err(err) => {
                    warn!(project_id = %project_id, error = %err, "孤儿项目库无法打开，跳过自愈");
                    continue;
                }
            };
            let title: Option<String> =
                sqlx::query_scalar("SELECT title FROM chapters ORDER BY \"order\" LIMIT 1")
                    .fetch_optional(&pool)
                    .await
                    .ok()
                    .flatten();
            let words: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(word_count), 0) FROM chapters")
                .fetch_one(&pool)
                .await
                .unwrap_or(0);
            let created: Option<i64> = sqlx::query_scalar("SELECT MIN(created_at) FROM chapters")
                .fetch_one(&pool)
                .await
                .ok();
            pool.close().await;

            let name = title.unwrap_or_else(|| "未命名作品".to_string());
            let now = now_sec();
            let created_at = created.unwrap_or(now);
            let result = sqlx::query(
                "INSERT OR IGNORE INTO projects (id, user_id, name, current_word_count, mode, created_at, updated_at) \
                 VALUES (?, ?, ?, ?, 'manual', ?, ?)",
            )
            .bind(&project_id)
            .bind(LOCAL_USER_ID)
            .bind(&name)
            .bind(words)
            .bind(created_at)
            .bind(now)
            .execute(&self.main)
            .await;
            match result {
                Ok(_) => {
                    recovered += 1;
                    warn!(project_id = %project_id, name = %name, "已从孤儿项目库恢复主库记录");
                }
                Err(err) => {
                    warn!(project_id = %project_id, error = %err, "恢复孤儿项目主库记录失败");
                }
            }
        }
        Ok(recovered)
    }

    /// 健康检查：主库是否可查询。
    pub async fn ping(&self) -> bool {
        sqlx::query("SELECT 1").execute(&self.main).await.is_ok()
    }

    /// 确保本地单用户存在，并把历史项目归到该用户。
    pub async fn ensure_local_user(&self) -> Result<String> {
        let row = sqlx::query(
            "SELECT id FROM users ORDER BY is_admin DESC, created_at ASC LIMIT 1",
        )
        .fetch_optional(&self.main)
        .await?;

        let user_id = match row {
            Some(row) => row.get::<String, _>("id"),
            None => {
                let now = now_sec();
                sqlx::query(
                    "INSERT INTO users (id, username, password_hash, display_name, is_admin, created_at, updated_at) \
                     VALUES (?, 'local', '', '本地用户', 0, ?, ?)",
                )
                .bind(LOCAL_USER_ID)
                .bind(now)
                .bind(now)
                .execute(&self.main)
                .await?;
                warn!(user_id = LOCAL_USER_ID, "已创建本地用户");
                LOCAL_USER_ID.to_string()
            }
        };

        sqlx::query("UPDATE projects SET user_id = ? WHERE user_id IS NULL OR user_id <> ?")
            .bind(&user_id)
            .bind(&user_id)
            .execute(&self.main)
            .await
            .ok();

        Ok(user_id)
    }

    pub async fn project_pool(&self, project_id: &str) -> Result<SqlitePool> {
        validate_project_id(project_id)?;

        {
            let mut guard = self.projects.lock().await;
            if let Some(entry) = guard.get_mut(project_id) {
                entry.last_used = Instant::now();
                return Ok(entry.pool.clone());
            }
        }

        let path = self.project_db_path(project_id)?;
        let pool = open_pool(&path).await?;
        run_project_migrations(&pool, &self.migrations_dir).await?;
        apply_project_compat_patches(&pool).await;

        let mut guard = self.projects.lock().await;
        if let Some(entry) = guard.get_mut(project_id) {
            entry.last_used = Instant::now();
            return Ok(entry.pool.clone());
        }
        guard.insert(
            project_id.to_string(),
            ProjectEntry {
                pool: pool.clone(),
                last_used: Instant::now(),
            },
        );

        if guard.len() > MAX_OPEN_PROJECT_DBS {
            let oldest = guard
                .iter()
                .filter(|(id, _)| id.as_str() != project_id)
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(id, _)| id.clone());
            if let Some(oldest_id) = oldest {
                if let Some(entry) = guard.remove(&oldest_id) {
                    entry.pool.close().await;
                    info!(project_id = %oldest_id, "LRU 淘汰项目库");
                }
            }
        }

        info!(project_id, path = %path.display(), "项目库已初始化");
        Ok(pool)
    }

    /// 删除项目库文件并关闭缓存连接（对应 TS `deleteProjectDb`）。
    ///
    /// - 先从 LRU 缓存移除并关闭连接池，避免 Windows 上文件被占用；
    /// - 再删除 `.db` 及 `-wal` / `-shm` / `-journal` / `.bak` 侧车文件；
    /// - 文件不存在视为成功（与 TS 一致），其它删除错误只记录告警。
    pub async fn delete_project_db(&self, project_id: &str) -> Result<()> {
        validate_project_id(project_id)?;
        let entry = self.projects.lock().await.remove(project_id);
        if let Some(entry) = entry {
            entry.pool.close().await;
        }

        let db_path = self.project_db_path(project_id)?;
        for suffix in ["", "-wal", "-shm", "-journal", ".bak"] {
            let mut file = db_path.as_os_str().to_os_string();
            file.push(suffix);
            let file = PathBuf::from(file);
            if let Err(err) = tokio::fs::remove_file(&file).await {
                if err.kind() != std::io::ErrorKind::NotFound {
                    warn!(path = %file.display(), "删除项目库文件失败: {err}");
                }
            }
        }
        Ok(())
    }

    pub fn project_db_path(&self, project_id: &str) -> Result<PathBuf> {
        validate_project_id(project_id)?;
        Ok(self.projects_dir.join(format!("{project_id}.db")))
    }

    /// 主库 → 项目库拆分迁移（使用当前 Db 的主库、项目库目录与迁移目录）。
    ///
    /// 对应 TS 版 `migrateToProjectDbs(mainSqlite, knownProjectIds)` 的入口。
    pub async fn migrate_to_project_dbs(&self) -> Result<MigrateStats> {
        let stats = migrate_to_project_dbs_with_migrations(
            &self.main,
            &self.projects_dir,
            &self.migrations_dir,
        )
        .await?;

        // 与 TS 版一致：迁移后关闭已缓存的项目库实例，让后续 service 层重新打开，
        // 避免持有迁移前的旧连接/旧 schema。没有实际迁移时不动缓存。
        if stats.projects_migrated > 0 || stats.tables_dropped > 0 {
            let mut guard = self.projects.lock().await;
            for (_, entry) in guard.drain() {
                entry.pool.close().await;
            }
        }
        Ok(stats)
    }

    pub async fn close_all(&self) {
        self.main.close().await;
        let mut guard = self.projects.lock().await;
        for (_, entry) in guard.drain() {
            entry.pool.close().await;
        }
    }
}

fn validate_project_id(project_id: &str) -> Result<()> {
    let len = project_id.len();
    let ok = len > 0
        && len <= PROJECT_ID_PATTERN_LEN
        && project_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(anyhow!("非法 projectId（疑似路径穿越）: {project_id:?}"))
    }
}

async fn open_pool(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await
        .with_context(|| format!("打开 SQLite 失败: {}", path.display()))?;
    Ok(pool)
}

/// 打开一个仅供拆分迁移使用的项目库连接池：
/// 单连接（保证 PRAGMA/ATTACH 落在同一连接）+ 关闭外键检查（避免复制顺序问题）+ WAL。
async fn open_migration_pool(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(false);

    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .with_context(|| format!("打开项目库（迁移用）失败: {}", path.display()))
}

async fn ensure_migrations_table(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS __novelmuse_migrations (\
           filename TEXT PRIMARY KEY NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn applied_migrations(pool: &SqlitePool) -> Result<HashSet<String>> {
    ensure_migrations_table(pool).await?;
    let rows = sqlx::query("SELECT filename FROM __novelmuse_migrations")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| row.get::<String, _>("filename"))
        .collect())
}

async fn run_main_migrations(pool: &SqlitePool, migrations_dir: &Path) -> Result<()> {
    let applied = applied_migrations(pool).await?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(migrations_dir)
        .with_context(|| format!("读取迁移目录失败: {}", migrations_dir.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.extension().and_then(|s| s.to_str()) == Some("sql")
                && path.file_name().and_then(|s| s.to_str()) != Some("project_tables.sql")
        })
        .collect();
    files.sort();

    for file in files {
        let name = file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        if applied.contains(&name) {
            continue;
        }
        execute_sql_file(pool, &file).await?;
        sqlx::query(
            "INSERT OR IGNORE INTO __novelmuse_migrations (filename, applied_at) VALUES (?, ?)",
        )
        .bind(&name)
        .bind(now_ms())
        .execute(pool)
        .await?;
        info!(migration = %name, "已执行主库迁移");
    }
    Ok(())
}

async fn run_project_migrations(pool: &SqlitePool, migrations_dir: &Path) -> Result<()> {
    let file = migrations_dir.join("project_tables.sql");
    if file.exists() {
        execute_sql_file(pool, &file).await?;
        info!("项目库 schema 已就绪");
    } else {
        warn!(path = %file.display(), "未找到 project_tables.sql");
    }
    Ok(())
}

async fn execute_sql_file(pool: &SqlitePool, file: &Path) -> Result<()> {
    let sql = tokio::fs::read_to_string(file)
        .await
        .with_context(|| format!("读取 SQL 文件失败: {}", file.display()))?;

    for statement in sql.split("--> statement-breakpoint") {
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        if let Err(err) = sqlx::query(statement).execute(pool).await {
            // 与 TS 版一致：单条失败不阻断其余语句（多数是「已存在」）。
            warn!(file = %file.display(), error = %err, "SQL 语句跳过");
        }
    }
    Ok(())
}

async fn table_columns(pool: &SqlitePool, table: &str) -> Vec<String> {
    let sql = format!("PRAGMA table_info(\"{}\")", table.replace('"', ""));
    match sqlx::query(&sql).fetch_all(pool).await {
        Ok(rows) => rows
            .into_iter()
            .map(|row| row.get::<String, _>("name"))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 读取指定 schema 下表的所有列名（拆分迁移时用于 `PRAGMA src.table_info(...)`）。
async fn table_columns_in_schema(
    conn: &mut SqliteConnection,
    schema: &str,
    table: &str,
) -> Vec<String> {
    let sql = format!(
        "PRAGMA {}.table_info(\"{}\")",
        schema,
        table.replace('"', "")
    );
    match sqlx::query(&sql).fetch_all(&mut *conn).await {
        Ok(rows) => rows
            .into_iter()
            .map(|row| row.get::<String, _>("name"))
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// 补列；返回是否真的新增了列（用于决定是否要回填历史数据）。
async fn ensure_column(pool: &SqlitePool, table: &str, column: &str, ddl: &str) -> bool {
    let cols = table_columns(pool, table).await;
    if cols.is_empty() || cols.iter().any(|c| c == column) {
        return false;
    }
    let sql = format!("ALTER TABLE \"{}\" ADD COLUMN {}", table, ddl);
    match sqlx::query(&sql).execute(pool).await {
        Ok(_) => {
            info!(table, column, "已补充缺失列");
            true
        }
        Err(err) => {
            warn!(table, column, error = %err, "补充列失败");
            false
        }
    }
}

/// 执行一条索引 DDL；失败仅告警（与 TS 的 safeExec 一致）。
async fn safe_exec(pool: &SqlitePool, sql: &str) {
    if let Err(err) = sqlx::query(sql).execute(pool).await {
        warn!(sql, error = %err, "索引 DDL 失败（忽略）");
    }
}

/// 主库兼容补列 / 补索引。
///
/// 对应 TS `better-sqlite3-adapter.ts` 的 `applyCompatPatches()`：
/// 处理 sql.js 时代或更早 schema 演进中后加的字段、索引与管理员标记。
async fn apply_main_compat_patches(pool: &SqlitePool) {
    // 1. projects.user_id（数据隔离）。新增列时按 TS 版把历史项目归到第一个用户。
    if ensure_column(pool, "projects", "user_id", "user_id TEXT").await {
        let first_user: Option<String> =
            sqlx::query_scalar("SELECT id FROM users LIMIT 1")
                .fetch_optional(pool)
                .await
                .ok()
                .flatten();
        if let Some(user_id) = first_user {
            let _ = sqlx::query(
                "UPDATE projects SET user_id = ? WHERE user_id IS NULL OR user_id = ''",
            )
            .bind(&user_id)
            .execute(pool)
            .await;
        }
        safe_exec(
            pool,
            "CREATE INDEX IF NOT EXISTS idx_projects_user_id ON projects(user_id)",
        )
        .await;
    }

    // 1b. projects.mode（创作模式）。旧库补列后为 NULL，读取侧按 'manual' 兜底，刻意不回填。
    ensure_column(pool, "projects", "mode", "mode TEXT").await;

    // 1c. projects.brief（AI 写作开书设定，JSON 文本）。旧库补列后为 NULL，刻意不回填。
    ensure_column(pool, "projects", "brief", "brief TEXT").await;

    // 2. user_settings.ai_provider_config
    ensure_column(
        pool,
        "user_settings",
        "ai_provider_config",
        "ai_provider_config TEXT",
    )
    .await;

    // 3. chapters.deleted_at（软删除）与索引。
    ensure_column(pool, "chapters", "deleted_at", "deleted_at INTEGER").await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_chapters_deleted_at ON chapters(deleted_at)",
    )
    .await;

    // 4. items.current_holders（从 holders 流转史推导并回填）。
    if ensure_column(pool, "items", "current_holders", "current_holders TEXT").await {
        backfill_item_current_holders(pool).await;
    }

    // 5. items.relations（新增列时初始化为空数组）。
    if ensure_column(pool, "items", "relations", "relations TEXT").await {
        let _ = sqlx::query("UPDATE items SET relations = '[]' WHERE relations IS NULL")
            .execute(pool)
            .await;
    }

    // 系统积分：章节 id 锚点（旧库补列后由 migrate_chapter_references 回填）。
    ensure_column(
        pool,
        "credit_transactions",
        "chapter_id",
        "chapter_id TEXT",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_credit_transactions_chapter_id \
         ON credit_transactions (project_id, chapter_id)",
    )
    .await;

    // 章节删除 / 清空正文清理报告。
    safe_exec(
        pool,
        "CREATE TABLE IF NOT EXISTS chapter_delete_logs (\
           id text PRIMARY KEY NOT NULL, \
           project_id text NOT NULL, \
           chapter_id text NOT NULL, \
           chapter_title text NOT NULL, \
           chapter_order integer NOT NULL, \
           word_count integer DEFAULT 0 NOT NULL, \
           reason text DEFAULT 'delete' NOT NULL, \
           impact text NOT NULL, \
           created_at integer NOT NULL)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_chapter_delete_logs_chapter \
         ON chapter_delete_logs (project_id, chapter_id, created_at DESC)",
    )
    .await;

    // 6. characters.role
    ensure_column(pool, "characters", "role", "role TEXT").await;

    // 6.5 items.credit_price（系统文：积分定价）
    ensure_column(pool, "items", "credit_price", "credit_price REAL").await;

    // 7. locations.world
    ensure_column(pool, "locations", "world", "world TEXT").await;

    // 7.5 locations.relations（新增列时初始化为空数组）。
    if ensure_column(pool, "locations", "relations", "relations TEXT").await {
        let _ = sqlx::query("UPDATE locations SET relations = '[]' WHERE relations IS NULL")
            .execute(pool)
            .await;
    }

    // 8. writing_stats.created_at / updated_at
    ensure_column(
        pool,
        "writing_stats",
        "created_at",
        "created_at INTEGER NOT NULL DEFAULT 0",
    )
    .await;
    ensure_column(
        pool,
        "writing_stats",
        "updated_at",
        "updated_at INTEGER NOT NULL DEFAULT 0",
    )
    .await;

    // 9. snapshots.updated_at（新增列时按 created_at 回填）。
    if ensure_column(pool, "snapshots", "updated_at", "updated_at INTEGER").await {
        let _ = sqlx::query(
            "UPDATE snapshots SET updated_at = created_at WHERE updated_at IS NULL",
        )
        .execute(pool)
        .await;
    }

    // 10. 复合索引（与 TS 版逐条对应，全部为字面量语句）。
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_chapters_project_order ON chapters (project_id, \"order\")",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_annotations_chapter_offset ON annotations (chapter_id, start_offset)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_snapshots_chapter_created ON snapshots (chapter_id, created_at DESC)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_writing_stats_project_date ON writing_stats (project_id, date)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_outline_nodes_project_parent ON outline_nodes (project_id, parent_id)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_ai_conversations_project_updated ON ai_conversations (project_id, updated_at DESC)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_earmarks_chapter_type ON earmarks (chapter_id, type)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_timeline_events_project_chapter ON timeline_events (project_id, chapter)",
    )
    .await;

    // 11. users.is_admin（管理员后台）。新增列时保证至少有一个管理员。
    if ensure_column(
        pool,
        "users",
        "is_admin",
        "is_admin INTEGER NOT NULL DEFAULT 0",
    )
    .await
    {
        promote_admin_user(pool).await;
    }

    // 12. skill_library.user_id（技能归属：NULL=公共，非空=该用户私有）。
    //     已有行保持 NULL（=公共），与 0002 迁移口径一致。
    if ensure_column(pool, "skill_library", "user_id", "user_id TEXT").await {
        safe_exec(
            pool,
            "CREATE INDEX IF NOT EXISTS idx_skill_library_user ON skill_library(user_id)",
        )
        .await;
    }

    // 13. 主库 plugin_kv。
    //     TS 侧由 `packages/db/src/index.ts` 内联建表（drizzle 目录里只有项目库那份），
    //     Rust 单独启动（无 sidecar）时主库没有这张表 ⇒ 本地授权、插件全局 KV 都会失败。
    safe_exec(
        pool,
        "CREATE TABLE IF NOT EXISTS plugin_kv (\
           id text PRIMARY KEY NOT NULL, \
           plugin_id text NOT NULL, \
           key text NOT NULL, \
           value text NOT NULL, \
           project_id text, \
           created_at integer NOT NULL, \
           updated_at integer NOT NULL)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_plugin_kv_unique ON plugin_kv (plugin_id, key, project_id)",
    )
    .await;
}

/// 项目库兼容补列 / 补索引。
///
/// 对应 TS `project-db.ts` 的 `runProjectMigrations()` 末尾补列逻辑，
/// 并覆盖历史项目库可能缺失的列（credit_price / story_time / relations /
/// deleted_at / updated_at / role / fact_conflicts.resolution 等）。
async fn apply_project_compat_patches(pool: &SqlitePool) {
    // items：积分定价、当前持有者（含回填）、物品间关系。
    ensure_column(pool, "items", "credit_price", "credit_price REAL").await;
    if ensure_column(pool, "items", "current_holders", "current_holders TEXT").await {
        backfill_item_current_holders(pool).await;
    }
    if ensure_column(pool, "items", "relations", "relations TEXT").await {
        let _ = sqlx::query("UPDATE items SET relations = '[]' WHERE relations IS NULL")
            .execute(pool)
            .await;
    }

    // characters.role
    ensure_column(pool, "characters", "role", "role TEXT").await;

    // locations.world / relations（新增 relations 时初始化为空数组）。
    ensure_column(pool, "locations", "world", "world TEXT").await;
    if ensure_column(pool, "locations", "relations", "relations TEXT").await {
        let _ = sqlx::query("UPDATE locations SET relations = '[]' WHERE relations IS NULL")
            .execute(pool)
            .await;
    }

    // chapters.story_time / deleted_at 与索引。
    ensure_column(pool, "chapters", "story_time", "story_time TEXT").await;
    ensure_column(pool, "chapters", "deleted_at", "deleted_at INTEGER").await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_chapters_deleted_at ON chapters(deleted_at)",
    )
    .await;

    // snapshots.updated_at（新增列时按 created_at 回填）。
    if ensure_column(pool, "snapshots", "updated_at", "updated_at INTEGER").await {
        let _ = sqlx::query(
            "UPDATE snapshots SET updated_at = created_at WHERE updated_at IS NULL",
        )
        .execute(pool)
        .await;
    }

    // writing_stats 时间戳。
    ensure_column(
        pool,
        "writing_stats",
        "created_at",
        "created_at INTEGER NOT NULL DEFAULT 0",
    )
    .await;
    ensure_column(
        pool,
        "writing_stats",
        "updated_at",
        "updated_at INTEGER NOT NULL DEFAULT 0",
    )
    .await;

    // fact_conflicts.resolution（冲突裁决留痕列；旧库可能只有早期版本）。
    ensure_column(pool, "fact_conflicts", "resolution", "resolution TEXT").await;

    // outline_nodes.story_time（大纲节点的故事内时间）。
    ensure_column(pool, "outline_nodes", "story_time", "story_time TEXT").await;

    // 章节管理分卷：chapters.volume_id（NULL = 未分卷）与 volumes 表 / 索引。
    // 新项目库由 project_tables.sql 建好；旧库在这里补列、补表、补索引。
    ensure_column(pool, "chapters", "volume_id", "volume_id TEXT").await;
    safe_exec(
        pool,
        "CREATE TABLE IF NOT EXISTS volumes (\
           id text PRIMARY KEY NOT NULL, \
           project_id text NOT NULL, \
           title text NOT NULL, \
           \"order\" integer NOT NULL, \
           created_at integer NOT NULL, \
           updated_at integer NOT NULL)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_chapters_volume ON chapters (volume_id)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_volumes_project_order ON volumes (project_id, \"order\")",
    )
    .await;

    // 系统积分：章节 id 锚点（旧项目库补列后由 migrate_character_json_references 回填）。
    // 新项目库由 project_tables.sql 建好；旧库在这里补列、补索引。
    ensure_column(
        pool,
        "credit_transactions",
        "chapter_id",
        "chapter_id TEXT",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_credit_transactions_chapter_id \
         ON credit_transactions (project_id, chapter_id)",
    )
    .await;

    // 章节删除 / 清空正文清理报告（软删 / 硬删后均保留，便于回看）。
    safe_exec(
        pool,
        "CREATE TABLE IF NOT EXISTS chapter_delete_logs (\
           id text PRIMARY KEY NOT NULL, \
           project_id text NOT NULL, \
           chapter_id text NOT NULL, \
           chapter_title text NOT NULL, \
           chapter_order integer NOT NULL, \
           word_count integer DEFAULT 0 NOT NULL, \
           reason text DEFAULT 'delete' NOT NULL, \
           impact text NOT NULL, \
           created_at integer NOT NULL)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_chapter_delete_logs_chapter \
         ON chapter_delete_logs (project_id, chapter_id, created_at DESC)",
    )
    .await;

    if let Err(err) = migrate_character_json_references(pool).await {
        warn!(error = %err, "角色 JSON 数据迁移失败，已保留原值");
    }
    if let Err(err) = migrate_location_json_references(pool).await {
        warn!(error = %err, "地点 JSON 数据迁移失败，已保留原值");
    }

    // 旧项目库可能缺少 project_tables.sql 后续补充的索引，统一补一遍。
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_chapters_project_order ON chapters (project_id, \"order\")",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_annotations_chapter_offset ON annotations (chapter_id, start_offset)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_snapshots_chapter_created ON snapshots (chapter_id, created_at DESC)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_writing_stats_project_date ON writing_stats (project_id, date)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_outline_nodes_project_parent ON outline_nodes (project_id, parent_id)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_ai_conversations_project_updated ON ai_conversations (project_id, updated_at DESC)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_earmarks_chapter_type ON earmarks (chapter_id, type)",
    )
    .await;
    safe_exec(
        pool,
        "CREATE INDEX IF NOT EXISTS idx_timeline_events_project_chapter ON timeline_events (project_id, chapter)",
    )
    .await;
}

const MIGRATION_MAX_RELATIONS: usize = 200;
const MIGRATION_MAX_RELATION_TYPE_CHARS: usize = 64;
const MIGRATION_MAX_RELATION_DESCRIPTION_CHARS: usize = 1000;

fn migration_disallowed_type_char(value: char) -> bool {
    value.is_control()
        || matches!(
            value,
            '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
}

fn migration_normalize_type(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MIGRATION_MAX_RELATION_TYPE_CHARS
        || value.chars().any(migration_disallowed_type_char)
    {
        return None;
    }
    Some(value.to_string())
}

fn migration_normalize_direction(value: Option<&str>) -> String {
    match value.map(|value| value.trim().to_ascii_lowercase()).as_deref() {
        Some("from") => "from",
        Some("to") => "to",
        _ => "mutual",
    }
    .to_string()
}

fn migration_json_array(raw: &Option<String>) -> Vec<Value> {
    raw.as_deref()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(text).ok())
        .unwrap_or_default()
}

#[derive(Default)]
struct MigrationChapterIndex {
    order_to_id: HashMap<i64, String>,
    valid_ids: HashSet<String>,
    id_to_order: HashMap<String, i64>,
}

enum MigrationAnchor {
    None,
    Valid(String),
    Invalid,
}

fn migration_chapter_order(value: &Value) -> Option<i64> {
    if let Some(order) = value.as_i64() {
        return Some(order);
    }
    let number = value.as_f64()?;
    if !number.is_finite()
        || number.fract() != 0.0
        || number < i64::MIN as f64
        || number > i64::MAX as f64
    {
        return None;
    }
    Some(number as i64)
}

fn migration_anchor(value: &Value, chapters: &MigrationChapterIndex) -> MigrationAnchor {
    if value.get("chapterId").is_some() {
        let Some(chapter_id) = value
            .get("chapterId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return MigrationAnchor::Invalid;
        };
        if chapters.valid_ids.contains(chapter_id) {
            return MigrationAnchor::Valid(chapter_id.to_string());
        }
        // chapterId 一旦给出就以它为准：无效 id 不得回退到旧数字 chapter。
        return MigrationAnchor::Invalid;
    }
    if let Some(order) = value.get("chapter").and_then(migration_chapter_order) {
        if let Some(chapter_id) = chapters.order_to_id.get(&order) {
            return MigrationAnchor::Valid(chapter_id.clone());
        }
        return MigrationAnchor::Invalid;
    }
    MigrationAnchor::None
}

fn migration_sanitize_relations(
    owner_id: &str,
    raw: &Option<String>,
    valid_targets: &HashSet<String>,
    chapters: &MigrationChapterIndex,
) -> Vec<Value> {
    let mut entries: Vec<(String, Value)> = Vec::new();
    for relation in migration_json_array(raw) {
        if relation.get("mirror").and_then(Value::as_bool) == Some(true)
            || relation.get("sourceId").is_some()
        {
            continue;
        }
        let Some(target_id) = relation
            .get("targetId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != owner_id)
        else {
            continue;
        };
        if !valid_targets.contains(target_id) {
            continue;
        }
        let Some(relation_type) = relation
            .get("type")
            .and_then(Value::as_str)
            .and_then(migration_normalize_type)
        else {
            continue;
        };
        let mut sanitized = serde_json::Map::new();
        sanitized.insert(
            "targetId".to_string(),
            Value::String(target_id.to_string()),
        );
        sanitized.insert(
            "type".to_string(),
            Value::String(relation_type.clone()),
        );
        sanitized.insert(
            "direction".to_string(),
            Value::String(migration_normalize_direction(
                relation.get("direction").and_then(Value::as_str),
            )),
        );
        if let Some(description) = relation.get("description").and_then(Value::as_str) {
            sanitized.insert(
                "description".to_string(),
                Value::String(
                    description
                        .trim()
                        .chars()
                        .take(MIGRATION_MAX_RELATION_DESCRIPTION_CHARS)
                        .collect(),
                ),
            );
        }
        if let MigrationAnchor::Valid(chapter_id) = migration_anchor(&relation, chapters) {
            sanitized.insert("chapterId".to_string(), Value::String(chapter_id));
        }
        entries.push((
            format!("{target_id}\u{0}{relation_type}"),
            Value::Object(sanitized),
        ));
    }

    let mut last_positions: HashMap<String, usize> = HashMap::new();
    for (index, (key, _)) in entries.iter().enumerate() {
        last_positions.insert(key.clone(), index);
    }
    let mut relations: Vec<Value> = entries
        .into_iter()
        .enumerate()
        .filter(|(index, (key, _))| last_positions.get(key) == Some(index))
        .map(|(_, (_, relation))| relation)
        .collect();
    if relations.len() > MIGRATION_MAX_RELATIONS {
        relations.drain(0..relations.len() - MIGRATION_MAX_RELATIONS);
    }
    relations
}

fn migration_sanitize_chapters(
    raw: &Option<String>,
    order_to_id: &HashMap<i64, String>,
    valid_chapters: &HashSet<String>,
) -> Vec<Value> {
    let mut seen = HashSet::new();
    migration_json_array(raw)
        .into_iter()
        .filter_map(|value| {
            if let Some(chapter_id) = value.as_str().map(str::trim) {
                if valid_chapters.contains(chapter_id) {
                    return Some(chapter_id.to_string());
                }
                return None;
            }
            migration_chapter_order(&value)
                .and_then(|order| order_to_id.get(&order))
                .filter(|chapter_id| valid_chapters.contains(*chapter_id))
                .cloned()
        })
        .filter(|chapter_id| seen.insert(chapter_id.clone()))
        .map(Value::String)
        .collect()
}

/// 迁移 `states[]` / `holders[]` 一类「带章节锚点的对象数组」。
///
/// - 合法锚点 → 写 `chapterId`、删除数字 `chapter`；
/// - 锚点存在但映射不到 → 删除整条（章节绑定条目）；
/// - 无锚点 / 非对象 → 原样保留。
fn migration_sanitize_anchored_entries(
    raw: &Option<String>,
    chapters: &MigrationChapterIndex,
) -> Vec<Value> {
    let mut out = Vec::new();
    for value in migration_json_array(raw) {
        let Some(object) = value.as_object() else {
            out.push(value);
            continue;
        };
        let mut object = object.clone();
        match migration_anchor(&value, chapters) {
            MigrationAnchor::Valid(chapter_id) => {
                object.insert("chapterId".to_string(), Value::String(chapter_id));
                object.remove("chapter");
            }
            MigrationAnchor::Invalid => {
                continue;
            }
            MigrationAnchor::None => {}
        }
        out.push(Value::Object(object));
    }
    out
}

fn migration_sanitize_location_chapters(
    raw: &Option<String>,
    chapters: &MigrationChapterIndex,
) -> (Vec<Value>, usize) {
    let mut seen = HashSet::new();
    let mut dropped = 0;
    let mut out = Vec::new();
    for value in migration_json_array(raw) {
        let chapter_id = if let Some(chapter_id) = value.as_str().map(str::trim) {
            chapters
                .valid_ids
                .contains(chapter_id)
                .then(|| chapter_id.to_string())
        } else {
            migration_chapter_order(&value)
                .and_then(|order| chapters.order_to_id.get(&order).cloned())
        };
        let Some(chapter_id) = chapter_id else {
            dropped += 1;
            continue;
        };
        if seen.insert(chapter_id.clone()) {
            out.push(Value::String(chapter_id));
        }
    }
    (out, dropped)
}

fn migration_sanitize_location_relations(
    raw: &Option<String>,
    chapters: &MigrationChapterIndex,
) -> (Vec<Value>, usize) {
    let mut invalid_anchors = 0;
    let mut out = Vec::new();
    for value in migration_json_array(raw) {
        let Some(object) = value.as_object() else {
            out.push(value);
            continue;
        };
        if !object.contains_key("chapterId") && !object.contains_key("chapter") {
            out.push(value);
            continue;
        }
        let mut object = object.clone();
        match migration_anchor(&value, chapters) {
            MigrationAnchor::Valid(chapter_id) => {
                object.insert("chapterId".to_string(), Value::String(chapter_id));
            }
            MigrationAnchor::Invalid | MigrationAnchor::None => {
                invalid_anchors += 1;
                object.remove("chapterId");
            }
        }
        object.remove("chapter");
        out.push(Value::Object(object));
    }
    (out, invalid_anchors)
}

fn migration_value_changed(raw: &Option<String>, next: &Value) -> bool {
    match raw.as_deref() {
        None => next != &Value::Array(Vec::new()),
        Some(text) => serde_json::from_str::<Value>(text)
            .map(|current| current != *next)
            .unwrap_or(true),
    }
}

fn migration_recompute_current_holders(
    holders: &[Value],
    chapters: &MigrationChapterIndex,
) -> Vec<Value> {
    let mut sorted: Vec<(i64, usize, &Value)> = holders
        .iter()
        .enumerate()
        .map(|(index, holder)| {
            let order = if holder.get("chapterId").is_some() {
                holder
                    .get("chapterId")
                    .and_then(Value::as_str)
                    .and_then(|chapter_id| chapters.id_to_order.get(chapter_id.trim()).copied())
                    .unwrap_or(i64::MAX)
            } else {
                holder
                    .get("chapter")
                    .and_then(Value::as_i64)
                    .unwrap_or(i64::MAX)
            };
            (order, index, holder)
        })
        .collect();
    sorted.sort_by_key(|(order, index, _)| (*order, *index));

    let mut current: Vec<String> = Vec::new();
    for (_, _, holder) in sorted {
        let Some(character_id) = holder.get("characterId").and_then(Value::as_str) else {
            continue;
        };
        match holder.get("action").and_then(Value::as_str) {
            Some("gained") | Some("transferred") => {
                if !current.iter().any(|existing| existing == character_id) {
                    current.push(character_id.to_string());
                }
            }
            Some("lost") => current.retain(|existing| existing != character_id),
            _ => {}
        }
    }
    current.into_iter().map(Value::String).collect()
}

async fn migrate_character_json_references(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin().await?;
    let chapter_rows = sqlx::query(
        "SELECT id, project_id, \"order\" AS chapter_order FROM chapters \
         ORDER BY project_id ASC, \"order\" ASC, \
         CASE WHEN deleted_at IS NULL THEN 0 ELSE 1 END ASC, created_at ASC, id ASC",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut order_to_id: HashMap<(String, i64), String> = HashMap::new();
    let mut valid_chapters: HashMap<String, HashSet<String>> = HashMap::new();
    let mut project_indexes: HashMap<String, MigrationChapterIndex> = HashMap::new();
    for row in chapter_rows {
        let project_id: String = row.get("project_id");
        let chapter_id: String = row.get("id");
        let order: i64 = row.get("chapter_order");
        order_to_id
            .entry((project_id.clone(), order))
            .or_insert_with(|| chapter_id.clone());
        valid_chapters
            .entry(project_id.clone())
            .or_default()
            .insert(chapter_id.clone());
        let index = project_indexes.entry(project_id).or_default();
        index.order_to_id.entry(order).or_insert_with(|| chapter_id.clone());
        index.valid_ids.insert(chapter_id.clone());
        index.id_to_order.entry(chapter_id).or_insert(order);
    }

    let character_id_rows =
        sqlx::query("SELECT id, project_id FROM characters").fetch_all(&mut *tx).await?;
    let mut valid_targets: HashMap<String, HashSet<String>> = HashMap::new();
    for row in character_id_rows {
        valid_targets
            .entry(row.get::<String, _>("project_id"))
            .or_default()
            .insert(row.get::<String, _>("id"));
    }

    let character_rows = sqlx::query(
        "SELECT id, project_id, relations, chapters, states FROM characters",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in character_rows {
        let character_id: String = row.get("id");
        let project_id: String = row.get("project_id");
        let raw_relations: Option<String> = row.get("relations");
        let raw_chapters: Option<String> = row.get("chapters");
        let raw_states: Option<String> = row.get("states");
        let targets = valid_targets.get(&project_id).cloned().unwrap_or_default();
        let chapters = valid_chapters
            .get(&project_id)
            .cloned()
            .unwrap_or_default();
        let order_ids: HashMap<i64, String> = order_to_id
            .iter()
            .filter(|((owner_project, _), _)| owner_project == &project_id)
            .map(|((_, order), chapter_id)| (*order, chapter_id.clone()))
            .collect();

        let empty_index = MigrationChapterIndex::default();
        let chapter_index = project_indexes.get(&project_id).unwrap_or(&empty_index);
        let next_relations =
            migration_sanitize_relations(&character_id, &raw_relations, &targets, chapter_index);
        let next_chapters =
            migration_sanitize_chapters(&raw_chapters, &order_ids, &chapters);
        let next_states = migration_sanitize_anchored_entries(&raw_states, chapter_index);
        let dropped_chapter_refs = migration_json_array(&raw_chapters)
            .iter()
            .filter(|value| match value.as_str() {
                Some(chapter_id) => !chapters.contains(chapter_id.trim()),
                None => value
                    .as_i64()
                    .and_then(|order| order_ids.get(&order))
                    .is_none_or(|chapter_id| !chapters.contains(chapter_id)),
            })
            .count();
        if dropped_chapter_refs > 0 {
            warn!(
                character_id = %character_id,
                dropped = dropped_chapter_refs,
                "角色出场章节迁移丢弃无法映射的引用"
            );
        }
        let next_relations_value = Value::Array(next_relations.clone());
        let next_chapters_value = Value::Array(next_chapters.clone());
        let next_states_value = Value::Array(next_states.clone());
        let relations_changed = migration_value_changed(&raw_relations, &next_relations_value);
        let chapters_changed = migration_value_changed(&raw_chapters, &next_chapters_value);
        let states_changed = migration_value_changed(&raw_states, &next_states_value);
        if !relations_changed && !chapters_changed && !states_changed {
            continue;
        }
        sqlx::query(
            "UPDATE characters SET relations = ?, chapters = ?, states = ? \
             WHERE id = ? AND project_id = ?",
        )
        .bind(serde_json::to_string(&next_relations_value)?)
        .bind(serde_json::to_string(&next_chapters_value)?)
        .bind(serde_json::to_string(&next_states_value)?)
        .bind(&character_id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    }

    // 物品：chapters → id 字符串；holders / states → chapterId；重算 current_holders。
    let item_rows = sqlx::query(
        "SELECT id, project_id, chapters, holders, states, current_holders FROM items",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in item_rows {
        let item_id: String = row.get("id");
        let project_id: String = row.get("project_id");
        let raw_chapters: Option<String> = row.get("chapters");
        let raw_holders: Option<String> = row.get("holders");
        let raw_states: Option<String> = row.get("states");
        let raw_current: Option<String> = row.get("current_holders");
        let empty_index = MigrationChapterIndex::default();
        let chapter_index = project_indexes.get(&project_id).unwrap_or(&empty_index);
        let order_ids: HashMap<i64, String> = chapter_index.order_to_id.clone();

        let next_chapters =
            migration_sanitize_chapters(&raw_chapters, &order_ids, &chapter_index.valid_ids);
        let next_holders = migration_sanitize_anchored_entries(&raw_holders, chapter_index);
        let next_states = migration_sanitize_anchored_entries(&raw_states, chapter_index);
        let next_chapters_value = Value::Array(next_chapters);
        let next_holders_value = Value::Array(next_holders.clone());
        let next_states_value = Value::Array(next_states);
        let next_current_value = Value::Array(migration_recompute_current_holders(
            &next_holders,
            chapter_index,
        ));

        let chapters_changed = migration_value_changed(&raw_chapters, &next_chapters_value);
        let holders_changed = migration_value_changed(&raw_holders, &next_holders_value);
        let states_changed = migration_value_changed(&raw_states, &next_states_value);
        let current_changed = holders_changed
            && migration_value_changed(&raw_current, &next_current_value);
        if !chapters_changed && !holders_changed && !states_changed && !current_changed {
            continue;
        }
        sqlx::query(
            "UPDATE items SET chapters = ?, holders = ?, states = ?, current_holders = ? \
             WHERE id = ? AND project_id = ?",
        )
        .bind(serde_json::to_string(&next_chapters_value)?)
        .bind(serde_json::to_string(&next_holders_value)?)
        .bind(serde_json::to_string(&next_states_value)?)
        .bind(serde_json::to_string(&next_current_value)?)
        .bind(&item_id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
    }

    // 积分：chapter_id 为空的历史行按 order 回填；映射不到保持 NULL。
    let credit_rows = sqlx::query(
        "SELECT id, project_id, chapter, chapter_id FROM credit_transactions",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut unmapped_credits = 0usize;
    let mut invalid_existing_credits = 0usize;
    for row in credit_rows {
        let credit_id: String = row.get("id");
        let project_id: String = row.get("project_id");
        let chapter: i64 = row.get("chapter");
        let chapter_id: Option<String> = row.get("chapter_id");
        if let Some(chapter_id) = chapter_id.as_deref() {
            let valid = project_indexes
                .get(&project_id)
                .is_some_and(|index| index.valid_ids.contains(chapter_id.trim()));
            if !valid {
                invalid_existing_credits += 1;
            }
            continue;
        }
        let Some(index) = project_indexes.get(&project_id) else {
            unmapped_credits += 1;
            continue;
        };
        let Some(mapped) = index.order_to_id.get(&chapter) else {
            unmapped_credits += 1;
            continue;
        };
        sqlx::query("UPDATE credit_transactions SET chapter_id = ? WHERE id = ?")
            .bind(mapped)
            .bind(&credit_id)
            .execute(&mut *tx)
            .await?;
    }
    if unmapped_credits > 0 {
        warn!(
            dropped = unmapped_credits,
            "积分章节锚点迁移：无法映射的旧流水保持 chapter_id = NULL"
        );
    }
    if invalid_existing_credits > 0 {
        warn!(
            invalid = invalid_existing_credits,
            "积分章节锚点迁移：已有 chapter_id 指向不存在章节，按契约保留"
        );
    }

    tx.commit().await?;
    Ok(())
}

/// 地点旧数据迁移：`chapters` 数字章序 → 章节 id；`relations[].chapter` → `chapterId`。
///
/// 迁移保持幂等、不修改 `updated_at`；无法映射的章节引用会被丢弃，
/// 但地点关系本身保留（只删除无效锚点）。
async fn migrate_location_json_references(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin().await?;
    let chapter_rows = sqlx::query(
        "SELECT id, project_id, \"order\" AS chapter_order FROM chapters \
         ORDER BY project_id ASC, \"order\" ASC, \
         CASE WHEN deleted_at IS NULL THEN 0 ELSE 1 END ASC, created_at ASC, id ASC",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut project_indexes: HashMap<String, MigrationChapterIndex> = HashMap::new();
    for row in chapter_rows {
        let project_id: String = row.get("project_id");
        let chapter_id: String = row.get("id");
        let order: i64 = row.get("chapter_order");
        let index = project_indexes.entry(project_id).or_default();
        index
            .order_to_id
            .entry(order)
            .or_insert_with(|| chapter_id.clone());
        index.valid_ids.insert(chapter_id.clone());
        index.id_to_order.entry(chapter_id).or_insert(order);
    }

    let location_rows = sqlx::query(
        "SELECT id, project_id, chapters, relations FROM locations",
    )
    .fetch_all(&mut *tx)
    .await?;
    for row in location_rows {
        let location_id: String = row.get("id");
        let project_id: String = row.get("project_id");
        let raw_chapters: Option<String> = row.get("chapters");
        let raw_relations: Option<String> = row.get("relations");
        let empty_index = MigrationChapterIndex::default();
        let chapter_index = project_indexes.get(&project_id).unwrap_or(&empty_index);

        let (next_chapters, dropped_chapters) =
            migration_sanitize_location_chapters(&raw_chapters, chapter_index);
        let (next_relations, invalid_anchors) =
            migration_sanitize_location_relations(&raw_relations, chapter_index);
        let next_chapters_value = Value::Array(next_chapters);
        let next_relations_value = Value::Array(next_relations);
        let chapters_changed = migration_value_changed(&raw_chapters, &next_chapters_value);
        let relations_changed = migration_value_changed(&raw_relations, &next_relations_value);
        if !chapters_changed && !relations_changed {
            continue;
        }
        sqlx::query(
            "UPDATE locations SET chapters = ?, relations = ? \
             WHERE id = ? AND project_id = ?",
        )
        .bind(serde_json::to_string(&next_chapters_value)?)
        .bind(serde_json::to_string(&next_relations_value)?)
        .bind(&location_id)
        .bind(&project_id)
        .execute(&mut *tx)
        .await?;
        if dropped_chapters > 0 || invalid_anchors > 0 {
            warn!(
                location_id = %location_id,
                project_id = %project_id,
                dropped_chapters,
                invalid_anchors,
                "地点章节引用迁移：丢弃无法映射的引用"
            );
        }
    }
    tx.commit().await?;
    Ok(())
}

/// 新增 users.is_admin 后，优先把 username='admin' 提升为管理员；没有则提升第一个用户。
async fn promote_admin_user(pool: &SqlitePool) {
    let admin: Option<String> =
        sqlx::query_scalar("SELECT id FROM users WHERE username = 'admin' LIMIT 1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    let target = match admin {
        Some(id) => Some(id),
        None => sqlx::query_scalar("SELECT id FROM users ORDER BY created_at ASC LIMIT 1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten(),
    };
    if let Some(user_id) = target {
        let _ = sqlx::query("UPDATE users SET is_admin = 1 WHERE id = ?")
            .bind(&user_id)
            .execute(pool)
            .await;
    }
}

/// 从 `items.holders`（JSON ItemHolder[]）推导当前持有者。
///
/// 与 TS `applyCompatPatches()` 第 4 步一致：
/// 按 chapter 升序取每个角色最后一次动作，动作为 gained / transferred 的保留。
fn derive_current_holders(holders_json: Option<&str>) -> Vec<String> {
    let Some(raw) = holders_json else {
        return Vec::new();
    };
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };

    // (chapter, 原数组下标, characterId, action)
    let mut sorted: Vec<(i64, usize, String, String)> = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let character_id = obj
            .get("characterId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let action = obj.get("action").and_then(|v| v.as_str());
        let (Some(character_id), Some(action)) = (character_id, action) else {
            continue;
        };
        let chapter = obj
            .get("chapter")
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            .unwrap_or(0);
        sorted.push((chapter, idx, character_id.to_string(), action.to_string()));
    }

    // 稳定排序：同 chapter 时保持原数组顺序（与 JS 稳定 sort 一致）。
    sorted.sort_by_key(|(chapter, idx, _, _)| (*chapter, *idx));

    // HashMap 无序，额外用 order 记录首次出现顺序（对应 JS Map 的插入顺序）。
    let mut order: Vec<String> = Vec::new();
    let mut actions: HashMap<String, String> = HashMap::new();
    for (_, _, character_id, action) in sorted {
        if !actions.contains_key(&character_id) {
            order.push(character_id.clone());
        }
        actions.insert(character_id, action);
    }

    order
        .into_iter()
        .filter(|cid| {
            matches!(
                actions.get(cid).map(String::as_str),
                Some("gained") | Some("transferred")
            )
        })
        .collect()
}

/// 新增 `items.current_holders` 列后，用 holders 历史回填。
async fn backfill_item_current_holders(pool: &SqlitePool) {
    let rows = match sqlx::query("SELECT id, holders FROM items")
        .fetch_all(pool)
        .await
    {
        Ok(rows) => rows,
        Err(err) => {
            warn!(error = %err, "读取 items.holders 失败，跳过 current_holders 回填");
            return;
        }
    };

    for row in rows {
        let Ok(item_id) = row.try_get::<String, _>("id") else {
            continue;
        };
        let holders: Option<String> = row.try_get("holders").ok().flatten();
        let current = derive_current_holders(holders.as_deref());
        let json = serde_json::to_string(&current).unwrap_or_else(|_| "[]".to_string());
        if let Err(err) = sqlx::query("UPDATE items SET current_holders = ? WHERE id = ?")
            .bind(json)
            .bind(&item_id)
            .execute(pool)
            .await
        {
            warn!(item_id = %item_id, error = %err, "回填 items.current_holders 失败");
        }
    }
}

// ============================================================
// 主库 → 项目库拆分迁移
// ============================================================

/// 主库 → 项目库拆分迁移（自动从项目库目录向上查找 `packages/db/drizzle`）。
///
/// 对应 TS 版 `migrateToProjectDbs(mainSqlite, knownProjectIds)`。
/// 如果运行时迁移目录不在默认仓库布局中，请改用
/// [`migrate_to_project_dbs_with_migrations`] 显式传入迁移目录。
pub async fn migrate_to_project_dbs(
    main: &SqlitePool,
    projects_dir: &Path,
) -> Result<MigrateStats> {
    let migrations_dir = discover_migrations_dir(projects_dir)?;
    migrate_to_project_dbs_with_migrations(main, projects_dir, &migrations_dir).await
}

/// 主库 → 项目库拆分迁移（显式指定迁移目录）。
///
/// 行为与 TS 版一致：
/// 1. 主库无项目级数据、或已存在 `__project_dbs_split__` 标记 → 直接返回；
/// 2. 收集主库中已知项目的 project_id；
/// 3. 每个项目单独打开一个项目库连接（foreign_keys OFF、WAL），
///    按 project_id / chapter_id 复制行（INSERT OR IGNORE，可重复执行）；
/// 4. 全部复制成功后 DROP 主库的项目级表；
/// 5. 写入 `__project_dbs_split__` 标记。
///
/// 注意：任一项目复制失败都会中止迁移（不会 DROP 主库表），避免数据丢失。
pub async fn migrate_to_project_dbs_with_migrations(
    main: &SqlitePool,
    projects_dir: &Path,
    migrations_dir: &Path,
) -> Result<MigrateStats> {
    let started = Instant::now();
    let mut stats = MigrateStats::default();

    // 先补齐主库列，确保复制时能看到 holders / credit_price 等后加字段。
    apply_main_compat_patches(main).await;

    if !needs_main_split(main).await? {
        stats.duration_ms = elapsed_ms(started);
        return Ok(stats);
    }

    // 迁移前确认项目库 schema 文件存在；否则复制必然失败，提前报错更清晰。
    let schema_file = migrations_dir.join("project_tables.sql");
    if !schema_file.exists() {
        return Err(anyhow!(
            "项目库迁移文件不存在: {}（拆分迁移已中止，主库未做任何修改）",
            schema_file.display()
        ));
    }

    tokio::fs::create_dir_all(projects_dir)
        .await
        .with_context(|| format!("创建项目库目录失败: {}", projects_dir.display()))?;

    let known_projects: HashSet<String> = sqlx::query("SELECT id FROM projects")
        .fetch_all(main)
        .await?
        .into_iter()
        .map(|row| row.get::<String, _>("id"))
        .collect();

    let project_ids = collect_project_ids(main, &known_projects).await?;
    if project_ids.is_empty() {
        insert_split_marker(main).await?;
        stats.duration_ms = elapsed_ms(started);
        info!("主库没有需要拆分的项目级数据，已写入拆分标记");
        return Ok(stats);
    }

    let main_db_path = main_database_path(main).await?;
    info!(
        projects = project_ids.len(),
        main = %main_db_path.display(),
        "开始主库 → 项目库拆分迁移"
    );

    for project_id in project_ids {
        // projectId 白名单（最内层路径穿越防线）。
        // 这里必须中止而不是跳过：跳过之后仍会 DROP 主库表，等于丢数据。
        validate_project_id(&project_id).with_context(|| {
            format!(
                "主库存在非法 projectId（疑似路径穿越），拆分迁移已中止: {project_id:?}"
            )
        })?;
        let db_path = projects_dir.join(format!("{project_id}.db"));
        // 第二道防线：即使白名单将来放宽，也不允许逃出 projects_dir。
        if !db_path.starts_with(projects_dir) {
            return Err(anyhow!(
                "projectId 越出项目库目录，拆分迁移已中止: {project_id:?}"
            ));
        }

        let pool = open_migration_pool(&db_path).await?;
        // 确保项目库 schema 与兼容列就绪；失败时清理连接并终止。
        if let Err(err) = run_project_migrations(&pool, migrations_dir).await {
            pool.close().await;
            return Err(err.context(format!("项目 {project_id} 项目库 schema 初始化失败")));
        }
        apply_project_compat_patches(&pool).await;

        let rows = match copy_project_rows(&main_db_path, &project_id, &pool).await {
            Ok(rows) => rows,
            Err(err) => {
                pool.close().await;
                return Err(err.context(format!("项目 {project_id} 数据复制失败，迁移已中止")));
            }
        };

        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&pool)
            .await;
        pool.close().await;

        stats.projects_migrated += 1;
        stats.rows_migrated += rows;
        info!(project_id = %project_id, rows, "已迁移项目数据");
    }

    stats.tables_dropped = drop_main_project_tables(main).await?;
    insert_split_marker(main).await?;

    // 与 TS 版一样，迁移后强制 checkpoint 主库。
    let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(main)
        .await;

    stats.duration_ms = elapsed_ms(started);
    info!(
        projects = stats.projects_migrated,
        rows = stats.rows_migrated,
        dropped = stats.tables_dropped,
        duration_ms = stats.duration_ms,
        "主库 → 项目库拆分迁移完成"
    );
    Ok(stats)
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis() as u64
}

/// 从项目库目录 / 当前目录向上查找 `packages/db/drizzle/project_tables.sql`。
fn discover_migrations_dir(projects_dir: &Path) -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("MIGRATIONS_DIR") {
        let dir = PathBuf::from(dir);
        if dir.join("project_tables.sql").exists() {
            return Ok(dir);
        }
    }

    let mut starts: Vec<PathBuf> = vec![projects_dir.to_path_buf()];
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }

    for start in starts {
        for ancestor in start.ancestors() {
            let candidate = ancestor.join("packages").join("db").join("drizzle");
            if candidate.join("project_tables.sql").exists() {
                return Ok(candidate);
            }
        }
    }

    Err(anyhow!(
        "未找到 packages/db/drizzle/project_tables.sql；请设置 MIGRATIONS_DIR \
         或改用 migrate_to_project_dbs_with_migrations 显式传入迁移目录"
    ))
}

/// 主库是否需要拆分迁移（对应 TS `needsMigration()`）。
async fn needs_main_split(main: &SqlitePool) -> Result<bool> {
    ensure_migrations_table(main).await?;
    let marker = sqlx::query(
        "SELECT 1 FROM __novelmuse_migrations WHERE filename = ? LIMIT 1",
    )
    .bind(PROJECT_DBS_SPLIT_MARKER)
    .fetch_optional(main)
    .await?;
    if marker.is_some() {
        return Ok(false);
    }

    for table in ALL_PROJECT_TABLES {
        if !table_exists(main, table).await {
            continue;
        }
        let count: i64 = sqlx::query_scalar(&format!(
            "SELECT COUNT(*) FROM {}",
            quote_ident(table)
        ))
        .fetch_one(main)
        .await?;
        if count > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 收集主库中所有 project_id（只保留 `projects` 表里已知的项目，避免迁移孤儿数据）。
async fn collect_project_ids(
    main: &SqlitePool,
    known_projects: &HashSet<String>,
) -> Result<Vec<String>> {
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for table in PROJECT_TABLES_WITH_PID {
        if !table_exists(main, table).await {
            continue;
        }
        let sql = format!(
            "SELECT DISTINCT project_id FROM {}",
            quote_ident(table)
        );
        let rows = sqlx::query(&sql).fetch_all(main).await?;
        for row in rows {
            if let Ok(Some(project_id)) = row.try_get::<Option<String>, _>("project_id") {
                if !project_id.is_empty() {
                    ids.insert(project_id);
                }
            }
        }
    }
    Ok(ids
        .into_iter()
        .filter(|id| known_projects.contains(id))
        .collect())
}

async fn table_exists(pool: &SqlitePool, table: &str) -> bool {
    sqlx::query(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ? LIMIT 1",
    )
    .bind(table)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .is_some()
}

/// 取主库文件路径（拆分迁移需要把主库 ATTACH 到项目库连接上做 INSERT ... SELECT）。
async fn main_database_path(main: &SqlitePool) -> Result<PathBuf> {
    let rows = sqlx::query("PRAGMA database_list").fetch_all(main).await?;
    for row in rows {
        let name: String = row.try_get("name").unwrap_or_default();
        if name != "main" {
            continue;
        }
        let file: String = row.try_get("file").unwrap_or_default();
        if !file.is_empty() {
            return Ok(PathBuf::from(file));
        }
    }
    Err(anyhow!("无法确定主库文件路径（内存库不支持拆分迁移）"))
}

/// 把单个项目的行从主库复制到项目库。
///
/// 通过 ATTACH 主库到项目库连接上，用 `INSERT OR IGNORE ... SELECT` 完成复制：
/// - 显式列名来自主库 `PRAGMA src.table_info(...)`，项目库多出的列（如 story_time）使用默认值；
/// - 整个项目使用一个事务，失败回滚，不会把半成品留在项目库。
async fn copy_project_rows(
    main_db_path: &Path,
    project_id: &str,
    project_pool: &SqlitePool,
) -> Result<u64> {
    let mut conn = project_pool.acquire().await?;

    // 迁移期间关闭外键检查，避免复制顺序问题。
    let _ = sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *conn)
        .await;

    sqlx::query("ATTACH DATABASE ? AS src")
        .bind(main_db_path.to_string_lossy().to_string())
        .execute(&mut *conn)
        .await
        .with_context(|| format!("ATTACH 主库失败: {}", main_db_path.display()))?;

    if let Err(err) = sqlx::query("BEGIN").execute(&mut *conn).await {
        let _ = sqlx::query("DETACH DATABASE src").execute(&mut *conn).await;
        return Err(err).context("开启拆分迁移事务失败");
    }

    let mut total: u64 = 0;
    let mut copy_result: Result<()> = Ok(());

    for table in PROJECT_TABLES_WITH_PID {
        match copy_table_by_project_id(&mut conn, table, project_id).await {
            Ok(rows) => total += rows,
            Err(err) => {
                copy_result = Err(err);
                break;
            }
        }
    }
    if copy_result.is_ok() {
        for table in PROJECT_TABLES_BY_CHAPTER {
            match copy_table_by_chapter(&mut conn, table, project_id).await {
                Ok(rows) => total += rows,
                Err(err) => {
                    copy_result = Err(err);
                    break;
                }
            }
        }
    }

    match copy_result {
        Ok(()) => {
            if let Err(err) = sqlx::query("COMMIT").execute(&mut *conn).await {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                let _ = sqlx::query("DETACH DATABASE src").execute(&mut *conn).await;
                return Err(err).context("提交拆分迁移事务失败");
            }
        }
        Err(err) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
            let _ = sqlx::query("DETACH DATABASE src").execute(&mut *conn).await;
            return Err(err);
        }
    }

    let _ = sqlx::query("DETACH DATABASE src").execute(&mut *conn).await;
    Ok(total)
}

/// 按 project_id 复制单表（对应 TS `copyTableByProjectId`）。
async fn copy_table_by_project_id(
    conn: &mut SqliteConnection,
    table: &str,
    project_id: &str,
) -> Result<u64> {
    let columns = table_columns_in_schema(conn, "src", table).await;
    if columns.is_empty() {
        // 主库没有这张表（旧库），跳过。
        return Ok(0);
    }
    let column_list = columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");

    let sql = format!(
        "INSERT OR IGNORE INTO {} ({column_list}) \
         SELECT {column_list} FROM src.{} WHERE project_id = ?",
        quote_ident(table),
        quote_ident(table)
    );
    let result = sqlx::query(&sql)
        .bind(project_id)
        .execute(&mut *conn)
        .await
        .with_context(|| format!("按 project_id 复制表 {table} 失败"))?;
    Ok(result.rows_affected())
}

/// 按 chapter_id 关联复制单表（对应 TS `copyTableByChapter`）。
async fn copy_table_by_chapter(
    conn: &mut SqliteConnection,
    table: &str,
    project_id: &str,
) -> Result<u64> {
    let columns = table_columns_in_schema(conn, "src", table).await;
    if columns.is_empty() {
        return Ok(0);
    }
    let column_list = columns
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let source_list = columns
        .iter()
        .map(|c| format!("t.{}", quote_ident(c)))
        .collect::<Vec<_>>()
        .join(", ");

    let sql = format!(
        "INSERT OR IGNORE INTO {} ({column_list}) \
         SELECT {source_list} FROM src.{} t \
         INNER JOIN src.{} c ON t.chapter_id = c.id \
         WHERE c.project_id = ?",
        quote_ident(table),
        quote_ident(table),
        quote_ident("chapters")
    );
    let result = sqlx::query(&sql)
        .bind(project_id)
        .execute(&mut *conn)
        .await
        .with_context(|| format!("按 chapter_id 复制表 {table} 失败"))?;
    Ok(result.rows_affected())
}

/// DROP 主库中的项目级表（对应 TS 迁移完成后的清理）。
///
/// 在单连接上临时关闭 foreign_keys，避免 DROP 顺序触发外键约束；
/// 结束后恢复为 ON（sqlx 连接池会复用该连接）。
async fn drop_main_project_tables(main: &SqlitePool) -> Result<usize> {
    let mut conn = main.acquire().await?;
    let _ = sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *conn)
        .await;

    let mut dropped = 0usize;
    for table in ALL_PROJECT_TABLES {
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ? LIMIT 1")
                .bind(table)
                .fetch_optional(&mut *conn)
                .await?;
        if exists.is_none() {
            continue;
        }
        let sql = format!("DROP TABLE IF EXISTS {}", quote_ident(table));
        match sqlx::query(&sql).execute(&mut *conn).await {
            Ok(_) => {
                dropped += 1;
                info!(table, "已从主库 DROP 项目级表");
            }
            Err(err) => warn!(table, error = %err, "DROP 主库项目级表失败"),
        }
    }

    let _ = sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&mut *conn)
        .await;
    Ok(dropped)
}

/// 写入拆分完成标记（对应 TS 插入 `__project_dbs_split__`）。
async fn insert_split_marker(main: &SqlitePool) -> Result<()> {
    ensure_migrations_table(main).await?;
    sqlx::query(
        "INSERT OR IGNORE INTO __novelmuse_migrations (filename, applied_at) VALUES (?, ?)",
    )
    .bind(PROJECT_DBS_SPLIT_MARKER)
    .bind(now_ms())
    .execute(main)
    .await?;
    Ok(())
}

/// 给 SQLite 标识符加双引号（内部转义双引号）。
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 数据库时间戳单位：秒。
///
/// TS 后端使用 Drizzle `integer(... { mode: 'timestamp' })`，SQLite 中存的是
/// Unix **秒**；只有在 API 层才转换成毫秒（`Date.getTime()`）。Rust 写库必须
/// 保持同一单位，否则与旧数据/TS 版本无法互通。
pub fn now_sec() -> i64 {
    now_ms() / 1000
}

/// 把数据库时间戳（Unix 秒）转换为 API 时间戳（Unix 毫秒）。
///
/// TS 后端在 API 层通过 `Date.getTime()` 返回毫秒；Rust 读取旧库/新库时
/// 都要做同样的转换。为了兼容历史上误写成毫秒的数据，超过阈值的值原样返回。
pub fn db_ts_to_ms(v: i64) -> i64 {
    const MS_THRESHOLD: i64 = 10_000_000_000; // 秒值到 2286 年才会达到
    if v >= MS_THRESHOLD {
        v
    } else {
        v * 1000
    }
}

/// `Option` 版本的 [`db_ts_to_ms`]：`None` 保持 `None`。
pub fn db_ts_opt_to_ms(v: Option<i64>) -> Option<i64> {
    v.map(db_ts_to_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_current_holders_keeps_latest_action() {
        let holders = r#"[
            {"characterId":"a","chapter":1,"action":"gained"},
            {"characterId":"a","chapter":3,"action":"lost"},
            {"characterId":"b","chapter":2,"action":"transferred"},
            {"characterId":"c","chapter":1,"action":"gained"},
            {"characterId":"c","chapter":2,"action":"transferred"}
        ]"#;
        // 与 TS 一致：先按 chapter 升序稳定排序（a1,c1,b2,c2,a3），再按 Map 首次出现顺序。
        // a 最终 lost → 排除；c、b 最终 transferred → 保留。
        assert_eq!(
            derive_current_holders(Some(holders)),
            vec!["c".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn derive_current_holders_handles_bad_input() {
        assert!(derive_current_holders(None).is_empty());
        assert!(derive_current_holders(Some("not json")).is_empty());
        assert!(derive_current_holders(Some("{}")).is_empty());
    }

    #[test]
    fn quote_ident_escapes_quotes() {
        assert_eq!(quote_ident("items"), "\"items\"");
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn db_ts_to_ms_converts_seconds_and_keeps_legacy_milliseconds() {
        // 秒级（TS / 正确写入）→ 毫秒。
        assert_eq!(db_ts_to_ms(1_700_000_000), 1_700_000_000_000);
        assert_eq!(db_ts_to_ms(0), 0);
        // 历史误写的毫秒值原样返回。
        assert_eq!(db_ts_to_ms(1_700_000_000_000), 1_700_000_000_000);
        assert_eq!(db_ts_opt_to_ms(None), None);
        assert_eq!(db_ts_opt_to_ms(Some(1_700_000_000)), Some(1_700_000_000_000));
    }

    /// 端到端验证：主库 → 项目库拆分、INSERT OR IGNORE、DROP 主库表、写标记、幂等。
    ///
    /// 使用 std 临时目录（不引入 tempfile 依赖），依赖仓库里的 drizzle SQL。
    #[tokio::test]
    async fn migrate_splits_main_into_project_dbs() {
        let root = std::env::temp_dir().join(format!(
            "novel-db-split-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let projects_dir = root.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let main_path = root.join("main.db");

        let migrations_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../packages/db/drizzle");
        assert!(
            migrations_dir.join("project_tables.sql").exists(),
            "测试需要仓库中的 packages/db/drizzle/project_tables.sql: {}",
            migrations_dir.display()
        );

        let main = open_pool(&main_path).await.unwrap();
        run_main_migrations(&main, &migrations_dir).await.unwrap();
        apply_main_compat_patches(&main).await;

        // 造一个项目及其项目级数据（含按 project_id / chapter_id 两种关联方式）。
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, display_name, is_admin, created_at, updated_at) \
             VALUES ('u1', 'alice', '', 'Alice', 0, 1, 1)",
        )
        .execute(&main)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO projects (id, user_id, name, created_at, updated_at) \
             VALUES ('p1', 'u1', 'Book', 1, 1)",
        )
        .execute(&main)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO chapters (id, project_id, title, \"order\", created_at, updated_at) \
             VALUES ('c1', 'p1', 'Ch1', 1, 1, 1)",
        )
        .execute(&main)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO items (id, project_id, name, holders, current_holders, created_at, updated_at) \
             VALUES ('i1', 'p1', 'Sword', '[]', '[\"char1\"]', 1, 1)",
        )
        .execute(&main)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO snapshots (id, chapter_id, content, word_count, created_at, updated_at) \
             VALUES ('s1', 'c1', 'text', 1, 1, 1)",
        )
        .execute(&main)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO text_markers (id, chapter_id, start_offset, end_offset, color) \
             VALUES ('m1', 'c1', 0, 1, 'red')",
        )
        .execute(&main)
        .await
        .unwrap();

        let stats = migrate_to_project_dbs_with_migrations(&main, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        assert_eq!(stats.projects_migrated, 1);
        assert_eq!(stats.rows_migrated, 4);
        assert_eq!(stats.tables_dropped, ALL_PROJECT_TABLES.len());

        // 项目库应包含复制过来的数据。
        let project_pool = open_pool(&projects_dir.join("p1.db")).await.unwrap();
        let chapter_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM chapters WHERE project_id = 'p1'")
                .fetch_one(&project_pool)
                .await
                .unwrap();
        assert_eq!(chapter_count, 1);
        let current_holders: Option<String> =
            sqlx::query_scalar("SELECT current_holders FROM items WHERE id = 'i1'")
                .fetch_one(&project_pool)
                .await
                .unwrap();
        assert_eq!(current_holders.as_deref(), Some("[\"char1\"]"));
        let snapshot_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM snapshots WHERE id = 's1'")
                .fetch_one(&project_pool)
                .await
                .unwrap();
        assert_eq!(snapshot_count, 1);
        let marker_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM text_markers WHERE id = 'm1'")
                .fetch_one(&project_pool)
                .await
                .unwrap();
        assert_eq!(marker_count, 1);
        project_pool.close().await;

        // 主库项目级表应已 DROP，拆分标记已写入。
        assert!(!table_exists(&main, "chapters").await);
        assert!(!table_exists(&main, "items").await);
        let split_marker: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM __novelmuse_migrations WHERE filename = ?",
        )
        .bind(PROJECT_DBS_SPLIT_MARKER)
        .fetch_one(&main)
        .await
        .unwrap();
        assert_eq!(split_marker, 1);

        // 幂等：第二次调用直接返回。
        let again = migrate_to_project_dbs_with_migrations(&main, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        assert_eq!(again.projects_migrated, 0);
        assert_eq!(again.rows_migrated, 0);

        main.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn project_pool_migrates_character_chapter_ids_and_relations() {
        let root = std::env::temp_dir().join(format!(
            "novel-db-character-migration-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let projects_dir = root.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let main_path = root.join("main.db");
        let migrations_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../packages/db/drizzle");
        let legacy_path = projects_dir.join("legacy.db");

        {
            let pool = open_pool(&legacy_path).await.unwrap();
            run_project_migrations(&pool, &migrations_dir)
                .await
                .unwrap();
            for (id, order, deleted_at, created_at) in [
                ("c1", 1_i64, None::<i64>, 10_i64),
                ("c1-deleted", 1, Some(1), 1),
                ("c2", 2, None, 20),
            ] {
                sqlx::query(
                    "INSERT INTO chapters \
                     (id, project_id, title, \"order\", deleted_at, created_at, updated_at) \
                     VALUES (?, 'legacy', ?, ?, ?, ?, 1)",
                )
                .bind(id)
                .bind(id)
                .bind(order)
                .bind(deleted_at)
                .bind(created_at)
                .execute(&pool)
                .await
                .unwrap();
            }

            let long_description = "x".repeat(1005);
            let bad_relations = serde_json::json!([
                {
                    "targetId": "char-a",
                    "type": " friend ",
                    "direction": "bogus",
                    "description": "old"
                },
                { "targetId": "char-b", "type": "self" },
                { "targetId": "missing", "type": "friend" },
                {
                    "targetId": "char-a",
                    "type": "friend",
                    "description": long_description
                },
                { "targetId": "char-a", "type": "ghost", "mirror": true },
                {
                    "targetId": "char-a",
                    "type": "source",
                    "sourceId": "char-b"
                },
                { "targetId": "char-a", "type": "   " },
                { "targetId": "char-a", "type": "enemy", "direction": "to" }
            ]);
            for (id, relations, chapters) in [
                (
                    "char-a",
                    serde_json::json!([]),
                    serde_json::json!([1, 2, 1, "c2", "missing", { "x": 1 }]),
                ),
                ("char-b", bad_relations, serde_json::json!(["c2"])),
            ] {
                sqlx::query(
                    "INSERT INTO characters \
                     (id, project_id, name, aliases, states, relations, chapters, tags, \
                      created_at, updated_at) \
                     VALUES (?, 'legacy', ?, '[]', '[]', ?, ?, '[]', 1, 1)",
                )
                .bind(id)
                .bind(id)
                .bind(relations.to_string())
                .bind(chapters.to_string())
                .execute(&pool)
                .await
                .unwrap();
            }
            pool.close().await;
        }

        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();
        let (chapters, relations, updated_at): (String, String, i64) =
            sqlx::query_as("SELECT chapters, relations, updated_at FROM characters WHERE id = 'char-a'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&chapters).unwrap(),
            serde_json::json!(["c1", "c2"])
        );
        assert_eq!(
            serde_json::from_str::<Value>(&relations).unwrap(),
            serde_json::json!([])
        );
        assert_eq!(updated_at, 1, "迁移不应改写用户更新时间");

        let (relations, chapters): (String, String) =
            sqlx::query_as("SELECT relations, chapters FROM characters WHERE id = 'char-b'")
                .fetch_one(&pool)
                .await
                .unwrap();
        let relations = serde_json::from_str::<Value>(&relations).unwrap();
        let relations = relations.as_array().unwrap();
        assert_eq!(relations.len(), 2, "relations={relations:?}");
        assert_eq!(relations[0]["targetId"], "char-a");
        assert_eq!(relations[0]["type"], "friend");
        assert_eq!(relations[0]["direction"], "mutual");
        assert_eq!(
            relations[0]["description"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            1000
        );
        assert_eq!(relations[1]["type"], "enemy");
        assert_eq!(relations[1]["direction"], "to");
        assert_eq!(
            serde_json::from_str::<Value>(&chapters).unwrap(),
            serde_json::json!(["c2"])
        );

        db.close_all().await;
        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();
        let (chapters_again, relations_again): (String, String) =
            sqlx::query_as("SELECT chapters, relations FROM characters WHERE id = 'char-b'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(chapters_again, chapters);
        assert_eq!(
            serde_json::from_str::<Value>(&relations_again).unwrap(),
            Value::Array(relations.to_vec())
        );
        db.close_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn project_pool_migrates_item_and_credit_chapter_ids_idempotently() {
        let root = std::env::temp_dir().join(format!(
            "novel-db-item-credit-migration-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let projects_dir = root.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let main_path = root.join("main.db");
        let migrations_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../packages/db/drizzle");
        let legacy_path = projects_dir.join("legacy.db");

        {
            let pool = open_pool(&legacy_path).await.unwrap();
            run_project_migrations(&pool, &migrations_dir)
                .await
                .unwrap();
            for (id, order, deleted_at, created_at) in [
                ("c1", 1_i64, None::<i64>, 10_i64),
                ("c1-deleted", 1, Some(1), 1),
                ("c2", 2, None, 20),
            ] {
                sqlx::query(
                    "INSERT INTO chapters \
                     (id, project_id, title, \"order\", deleted_at, created_at, updated_at) \
                     VALUES (?, 'legacy', ?, ?, ?, ?, 1)",
                )
                .bind(id)
                .bind(id)
                .bind(order)
                .bind(deleted_at)
                .bind(created_at)
                .execute(&pool)
                .await
                .unwrap();
            }

            for (id, states, relations, chapters) in [
                (
                    "char-a",
                    serde_json::json!([{ "chapter": 1, "field": "境界" }]),
                    serde_json::json!([{
                        "targetId": "char-b",
                        "type": "friend",
                        "chapterId": "missing",
                        "chapter": 2
                    }]),
                    serde_json::json!([1, "c2", "missing"]),
                ),
                (
                    "char-b",
                    serde_json::json!([]),
                    serde_json::json!([]),
                    serde_json::json!(["c2"]),
                ),
            ] {
                sqlx::query(
                    "INSERT INTO characters \
                     (id, project_id, name, aliases, states, relations, chapters, tags, \
                      created_at, updated_at) \
                     VALUES (?, 'legacy', ?, '[]', ?, ?, ?, '[]', 1, 1)",
                )
                .bind(id)
                .bind(id)
                .bind(states.to_string())
                .bind(relations.to_string())
                .bind(chapters.to_string())
                .execute(&pool)
                .await
                .unwrap();
            }

            sqlx::query(
                "INSERT INTO items \
                 (id, project_id, name, chapters, holders, current_holders, states, \
                  created_at, updated_at) \
                 VALUES ('item-a', 'legacy', '玉佩', ?, ?, '[]', ?, 1, 1)",
            )
            .bind(serde_json::json!([1, 2, "c2", "missing", 1]).to_string())
            .bind(
                serde_json::json!([{
                    "characterId": "char-a",
                    "chapter": 1,
                    "action": "gained"
                }])
                .to_string(),
            )
            .bind(serde_json::json!([{ "chapter": 2, "field": "状态" }]).to_string())
            .execute(&pool)
            .await
            .unwrap();

            for (id, chapter, chapter_id) in [
                ("cr-map", 1_i64, None::<&str>),
                ("cr-unmapped", 99, None),
                ("cr-existing", 2, Some("c2")),
                ("cr-invalid", 2, Some("ghost")),
            ] {
                sqlx::query(
                    "INSERT INTO credit_transactions \
                     (id, project_id, character_id, chapter, chapter_id, type, amount, \
                      created_at, updated_at) \
                     VALUES (?, 'legacy', 'char-a', ?, ?, 'gain', 10, 1, 1)",
                )
                .bind(id)
                .bind(chapter)
                .bind(chapter_id)
                .execute(&pool)
                .await
                .unwrap();
            }
            pool.close().await;
        }

        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();

        let (chapters, states, relations, updated_at): (String, String, String, i64) =
            sqlx::query_as(
                "SELECT chapters, states, relations, updated_at \
                 FROM characters WHERE id = 'char-a'",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&chapters).unwrap(),
            serde_json::json!(["c1", "c2"])
        );
        assert_eq!(
            serde_json::from_str::<Value>(&states).unwrap(),
            serde_json::json!([{ "chapterId": "c1", "field": "境界" }])
        );
        let relations = serde_json::from_str::<Value>(&relations).unwrap();
        assert_eq!(relations.as_array().unwrap().len(), 1);
        assert!(
            relations[0].get("chapterId").is_none() && relations[0].get("chapter").is_none(),
            "无效 chapterId 不得回退到数字 chapter: {relations}"
        );
        assert_eq!(updated_at, 1, "迁移不应改写用户更新时间");

        let (chapters, holders, states, current): (String, String, String, String) =
            sqlx::query_as(
                "SELECT chapters, holders, states, current_holders \
                 FROM items WHERE id = 'item-a'",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&chapters).unwrap(),
            serde_json::json!(["c1", "c2"])
        );
        assert_eq!(
            serde_json::from_str::<Value>(&holders).unwrap(),
            serde_json::json!([{
                "characterId": "char-a",
                "action": "gained",
                "chapterId": "c1"
            }])
        );
        assert_eq!(
            serde_json::from_str::<Value>(&states).unwrap(),
            serde_json::json!([{ "field": "状态", "chapterId": "c2" }])
        );
        assert_eq!(
            serde_json::from_str::<Value>(&current).unwrap(),
            serde_json::json!(["char-a"])
        );

        let credits: Vec<(String, Option<String>, i64)> = sqlx::query_as(
            "SELECT id, chapter_id, updated_at FROM credit_transactions ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            credits,
            vec![
                ("cr-existing".to_string(), Some("c2".to_string()), 1),
                ("cr-invalid".to_string(), Some("ghost".to_string()), 1),
                ("cr-map".to_string(), Some("c1".to_string()), 1),
                ("cr-unmapped".to_string(), None, 1),
            ]
        );

        let first_item = (chapters, holders, states, current);
        db.close_all().await;

        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();
        let (chapters, holders, states, current): (String, String, String, String) =
            sqlx::query_as(
                "SELECT chapters, holders, states, current_holders \
                 FROM items WHERE id = 'item-a'",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((chapters, holders, states, current), first_item, "二次打开必须幂等");
        let credits_again: Vec<(String, Option<String>, i64)> = sqlx::query_as(
            "SELECT id, chapter_id, updated_at FROM credit_transactions ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(credits_again, credits, "积分迁移必须幂等");

        db.close_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn project_pool_migrates_location_chapter_ids_and_relation_anchors() {
        let root = std::env::temp_dir().join(format!(
            "novel-db-location-migration-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let projects_dir = root.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let main_path = root.join("main.db");
        let migrations_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../packages/db/drizzle");
        let legacy_path = projects_dir.join("legacy.db");

        {
            let pool = open_pool(&legacy_path).await.unwrap();
            run_project_migrations(&pool, &migrations_dir)
                .await
                .unwrap();
            for (id, order, deleted_at, created_at) in [
                ("c1", 1_i64, None::<i64>, 10_i64),
                ("c1-deleted", 1, Some(1), 1),
                ("c2", 2, None, 20),
            ] {
                sqlx::query(
                    "INSERT INTO chapters \
                     (id, project_id, title, \"order\", deleted_at, created_at, updated_at) \
                     VALUES (?, 'legacy', ?, ?, ?, ?, 1)",
                )
                .bind(id)
                .bind(id)
                .bind(order)
                .bind(deleted_at)
                .bind(created_at)
                .execute(&pool)
                .await
                .unwrap();
            }

            let loc_a_relations = serde_json::json!([
                {
                    "targetId": "loc-b",
                    "targetKind": "location",
                    "type": "nearby",
                    "chapter": 1,
                    "description": "keep",
                    "extra": { "x": 1 }
                },
                {
                    "targetId": "char-a",
                    "targetKind": "character",
                    "type": "located_in",
                    "chapterId": "c2",
                    "chapter": 2
                },
                {
                    "targetId": "loc-c",
                    "targetKind": "location",
                    "type": "related_to",
                    "chapterId": "missing",
                    "chapter": 2,
                    "description": "drop anchor"
                },
                {
                    "targetId": "loc-d",
                    "targetKind": "location",
                    "type": "routes_to",
                    "description": "no anchor"
                },
                "passthrough"
            ]);
            for (id, chapters, relations, updated_at) in [
                (
                    "loc-a",
                    serde_json::json!([1, 2, 1, "c2", "missing", 1.0, 2.0, "c1-deleted"]),
                    loc_a_relations,
                    7_i64,
                ),
                (
                    "loc-b",
                    serde_json::json!(["c1", "missing", 2.0]),
                    serde_json::json!([]),
                    8,
                ),
            ] {
                sqlx::query(
                    "INSERT INTO locations \
                     (id, project_id, name, chapters, relations, created_at, updated_at) \
                     VALUES (?, 'legacy', ?, ?, ?, 1, ?)",
                )
                .bind(id)
                .bind(id)
                .bind(chapters.to_string())
                .bind(relations.to_string())
                .bind(updated_at)
                .execute(&pool)
                .await
                .unwrap();
            }
            pool.close().await;
        }

        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();
        let (chapters, relations, updated_at): (String, String, i64) =
            sqlx::query_as("SELECT chapters, relations, updated_at FROM locations WHERE id = 'loc-a'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&chapters).unwrap(),
            serde_json::json!(["c1", "c2", "c1-deleted"])
        );
        let relations = serde_json::from_str::<Value>(&relations).unwrap();
        let relations = relations.as_array().unwrap();
        assert_eq!(relations.len(), 5, "关系本身不得被删除: {relations:?}");
        assert_eq!(relations[0]["chapterId"], "c1");
        assert!(relations[0].get("chapter").is_none());
        assert_eq!(relations[0]["description"], "keep");
        assert_eq!(relations[0]["extra"], serde_json::json!({ "x": 1 }));
        assert_eq!(relations[1]["chapterId"], "c2");
        assert!(relations[1].get("chapter").is_none());
        assert!(
            relations[2].get("chapterId").is_none() && relations[2].get("chapter").is_none(),
            "无效锚点应删除字段但保留关系: {relations:?}"
        );
        assert_eq!(relations[2]["description"], "drop anchor");
        assert_eq!(relations[3]["type"], "routes_to");
        assert_eq!(relations[4], "passthrough");
        assert_eq!(updated_at, 7, "迁移不应改写 updated_at");
        let first = (chapters, relations.to_vec());

        let (chapters, updated_at): (String, i64) =
            sqlx::query_as("SELECT chapters, updated_at FROM locations WHERE id = 'loc-b'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&chapters).unwrap(),
            serde_json::json!(["c1", "c2"])
        );
        assert_eq!(updated_at, 8);
        db.close_all().await;

        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();
        let (chapters, relations, updated_at): (String, String, i64) =
            sqlx::query_as("SELECT chapters, relations, updated_at FROM locations WHERE id = 'loc-a'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(chapters, first.0, "二次打开必须幂等");
        assert_eq!(
            serde_json::from_str::<Value>(&relations).unwrap(),
            Value::Array(first.1),
            "二次打开不得重复改写关系"
        );
        assert_eq!(updated_at, 7);
        db.close_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 旧项目库（chapters 没有 volume_id 列、也没有 volumes 表）经 `project_pool` 打开后，
    /// 应自动补列 / 补表 / 补索引，且原有数据保持不变。
    #[tokio::test]
    async fn project_pool_upgrades_legacy_db_for_volumes() {
        let root = std::env::temp_dir().join(format!(
            "novel-db-legacy-volumes-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let projects_dir = root.join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let main_path = root.join("main.db");
        let migrations_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../packages/db/drizzle");
        assert!(
            migrations_dir.join("project_tables.sql").exists(),
            "测试需要仓库中的 packages/db/drizzle/project_tables.sql: {}",
            migrations_dir.display()
        );

        // 造一个旧版项目库：chapters 缺 volume_id，且没有 volumes 表。
        let legacy_path = projects_dir.join("legacy.db");
        {
            let pool = open_pool(&legacy_path).await.unwrap();
            sqlx::query(
                "CREATE TABLE chapters (\
                   id text PRIMARY KEY NOT NULL, project_id text NOT NULL, title text NOT NULL, \
                   content text DEFAULT '' NOT NULL, \"order\" integer NOT NULL, \
                   word_count integer DEFAULT 0 NOT NULL, summary text, \
                   status text DEFAULT 'draft' NOT NULL, label text, pov text, story_time text, \
                   deleted_at integer, created_at integer NOT NULL, updated_at integer NOT NULL)",
            )
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO chapters (id, project_id, title, \"order\", created_at, updated_at) \
                 VALUES ('c1', 'legacy', 'Ch1', 1, 1, 1)",
            )
            .execute(&pool)
            .await
            .unwrap();
            pool.close().await;
        }

        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();

        let cols = table_columns(&pool, "chapters").await;
        assert!(
            cols.iter().any(|c| c == "volume_id"),
            "旧库应自动补出 chapters.volume_id 列: {cols:?}"
        );
        let volumes_exist: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'volumes'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(volumes_exist, 1, "旧库应自动建出 volumes 表");
        let volume_index: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_chapters_volume'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(volume_index, 1, "旧库应自动建出 idx_chapters_volume 索引");

        let (title, volume_id): (String, Option<String>) =
            sqlx::query_as("SELECT title, volume_id FROM chapters WHERE id = 'c1'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(title, "Ch1");
        assert_eq!(volume_id, None, "旧章节应保持未分卷");

        // 迁移可重复执行：关闭后重新打开同一个库不报错。
        db.close_all().await;
        let db = Db::open(&main_path, &projects_dir, &migrations_dir)
            .await
            .unwrap();
        let pool = db.project_pool("legacy").await.unwrap();
        let chapter_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM chapters")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(chapter_count, 1);
        db.close_all().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
