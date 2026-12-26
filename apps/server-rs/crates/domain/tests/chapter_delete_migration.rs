//! QA：旧项目库（1.5.0 schema，无 `credit_transactions.chapter_id`、
//! 无 `chapter_delete_logs`）经 `project_pool` 打开后必须自动补齐并回填。
//!
//! 复现方式：先用当前 `project_tables.sql` 建库，再降级成旧库形态
//! （删列 + 删日志表），然后交给 `project_pool` 走真实兼容补丁路径。

mod support;

use std::path::Path;

use novel_db::{now_sec, Db};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::Row;

async fn create_legacy_project_db(path: &Path, migrations_dir: &Path) {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("打开旧项目库失败");

    let sql = std::fs::read_to_string(migrations_dir.join("project_tables.sql"))
        .expect("读取 project_tables.sql 失败");
    for raw in sql.split("--> statement-breakpoint") {
        let statement = raw.trim();
        if statement.is_empty() {
            continue;
        }
        // 与 execute_sql_file 一致：单条失败不阻断其余语句。
        let _ = sqlx::query(statement).execute(&pool).await;
    }

    sqlx::query("DROP INDEX IF EXISTS idx_credit_transactions_chapter_id")
        .execute(&pool)
        .await
        .expect("删除旧索引失败");
    sqlx::query("ALTER TABLE credit_transactions DROP COLUMN chapter_id")
        .execute(&pool)
        .await
        .expect("降级 credit_transactions 失败（需 SQLite >= 3.35）");
    sqlx::query("DROP TABLE IF EXISTS chapter_delete_logs")
        .execute(&pool)
        .await
        .expect("删除 chapter_delete_logs 失败");

    let t = 1_000_i64;
    sqlx::query(
        "INSERT INTO chapters (id, project_id, title, \"order\", word_count, created_at, updated_at) \
         VALUES ('ch-legacy', 'project-legacy', '第一章', 1, 10, ?, ?)",
    )
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入旧章节失败");
    sqlx::query(
        "INSERT INTO credit_transactions \
         (id, project_id, character_id, chapter, type, amount, created_at, updated_at) \
         VALUES ('cr-legacy', 'project-legacy', 'char-a', 1, 'gain', 5, ?, ?)",
    )
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .expect("插入旧积分流水失败");

    pool.close().await;
}

#[tokio::test]
async fn legacy_project_gains_chapter_id_and_delete_logs() {
    let temp = tempfile::tempdir().expect("创建临时目录失败");
    let main_path = temp.path().join("main.db");
    let projects_dir = temp.path().join("projects");
    std::fs::create_dir_all(&projects_dir).expect("创建项目库目录失败");
    let migrations_dir = support::migrations_dir();

    let legacy_path = projects_dir.join("project-legacy.db");
    create_legacy_project_db(&legacy_path, &migrations_dir).await;

    let db = Db::open(&main_path, &projects_dir, &migrations_dir)
        .await
        .expect("打开测试主库失败");
    let user_id = db.ensure_local_user().await.expect("创建本地用户失败");
    let now = now_sec();
    sqlx::query(
        "INSERT INTO projects (id, user_id, name, description, current_word_count, created_at, updated_at) \
         VALUES ('project-legacy', ?, '旧项目', '', 0, ?, ?)",
    )
    .bind(&user_id)
    .bind(now)
    .bind(now)
    .execute(db.main_pool())
    .await
    .expect("插入旧项目记录失败");

    let pool = db
        .project_pool("project-legacy")
        .await
        .expect("打开旧项目库失败");

    let columns: Vec<String> = sqlx::query("PRAGMA table_info(credit_transactions)")
        .fetch_all(&pool)
        .await
        .expect("读取 credit_transactions 列失败")
        .into_iter()
        .map(|row| row.get("name"))
        .collect();
    assert!(
        columns.iter().any(|name| name == "chapter_id"),
        "旧库打开后 credit_transactions.chapter_id 未补齐: {columns:?}"
    );

    let has_delete_logs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'chapter_delete_logs'",
    )
    .fetch_one(&pool)
    .await
    .expect("查询 chapter_delete_logs 失败");
    assert_eq!(has_delete_logs, 1, "旧库打开后 chapter_delete_logs 未补齐");

    let backfilled: Option<String> =
        sqlx::query_scalar("SELECT chapter_id FROM credit_transactions WHERE id = 'cr-legacy'")
            .fetch_one(&pool)
            .await
            .expect("查询旧积分流水失败");
    assert_eq!(
        backfilled.as_deref(),
        Some("ch-legacy"),
        "旧积分流水的 chapter_id 未按章节 order 回填"
    );
}
