//! 砚舟 AI 内置工具库。
//!
//! 把 TS `apps/server/src/ai/tools/*.ts` 中注册的内置工具移植到 Rust，
//! 通过 [`novel_ai::ToolRegistry`] 暴露给聊天工具循环。
//!
//! ## 已移植
//! - 只读：`read_tools.rs`（12 个）
//! - 实体写入：角色 / 物品 / 地点 / 伏笔（共 8 个）
//! - 大纲：`set_outline_core_conflict` / `set_chapter_outline` / `set_outline_section`
//! - 章节提案：`propose_chapter_edit`
//! - 插件：`list_local_plugins`（[`register_builtin_tools`]）
//!   与 `create_plugin`（[`register_plugin_tools`]，需传入 [`PluginToolEnv`]）
//!
//! ## 安全边界（沿用 TS）
//! - 只暴露 create/update，不暴露 delete；
//! - 所有 handler 都用 [`novel_ai::ToolContext::project_id`] 打开项目库，
//!   不做跨项目读写；
//! - 章节正文只能通过 `propose_chapter_edit` 提交提案，不直接写库。

mod chapter_proposal_tools;
mod character_tools;
mod foreshadow_tools;
mod item_tools;
mod location_tools;
mod outline_tools;
mod plugin_tools;
mod read_tools;
mod util;

use std::sync::Arc;

use novel_ai::ToolRegistry;
use novel_db::Db;

pub use plugin_tools::PluginToolEnv;
pub use util::html_to_text;

/// 注册全部已移植的内置工具。
///
/// `db` 只用于打开项目库（`Db::project_pool(ctx.project_id)`）；
/// 工具本身不缓存连接。
///
/// 注意：`create_plugin` 需要插件根目录与 sidecar 地址，不在本函数注册；
/// 调用 [`register_plugin_tools`] 追加注册（保持本函数原有 25 个工具不变）。
pub fn register_builtin_tools(registry: &ToolRegistry, db: Arc<Db>) {
    read_tools::register(registry, db.clone());
    character_tools::register(registry, db.clone());
    item_tools::register(registry, db.clone());
    location_tools::register(registry, db.clone());
    foreshadow_tools::register(registry, db.clone());
    outline_tools::register(registry, db.clone());
    chapter_proposal_tools::register(registry, db.clone());
    plugin_tools::register(registry, db);
}

/// 注册插件创建工具（`create_plugin`）。
///
/// `plugins_root` 来自 `Config.plugins_root`，`host_url` 来自
/// `Config.plugin_host_url`（Bun sidecar）。未配置 `host_url` 时仍会写文件，
/// 但返回文案会提示「重启 server 后自动加载」。
pub fn register_plugin_tools(registry: &ToolRegistry, env: PluginToolEnv) {
    plugin_tools::register_create_plugin(registry, env);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use novel_ai::{ToolContext, ToolRegistry};
    use serde_json::json;

    use super::*;

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        db: Arc<Db>,
        registry: ToolRegistry,
        root: PathBuf,
    }

    impl Fixture {
        async fn new() -> Self {
            let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let root = std::env::temp_dir().join(format!(
                "novel-ai-tools-{}-{nanos}-{unique}",
                std::process::id()
            ));
            let projects_dir = root.join("projects");
            std::fs::create_dir_all(&projects_dir).unwrap();
            let migrations = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../packages/db/drizzle");
            assert!(
                migrations.join("project_tables.sql").exists(),
                "测试需要仓库中的 packages/db/drizzle/project_tables.sql: {}",
                migrations.display()
            );

            let db = Db::open(&root.join("main.db"), &projects_dir, &migrations)
                .await
                .unwrap();
            let registry = ToolRegistry::new();
            register_builtin_tools(&registry, db.clone());
            Self { db, registry, root }
        }

        async fn cleanup(self) {
            self.db.close_all().await;
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    async fn seed_project(fixture: &Fixture, project_id: &str) {
        let pool = fixture.db.project_pool(project_id).await.unwrap();
        sqlx::query(
            "INSERT INTO chapters (id, project_id, title, content, \"order\", word_count, status, \
                created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind("c1")
        .bind(project_id)
        .bind("开端")
        .bind("<p>你好</p><p>世界</p>")
        .bind(1_i64)
        .bind(4_i64)
        .bind("draft")
        .bind(1_i64)
        .bind(1_i64)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO chapters (id, project_id, title, content, \"order\", word_count, status, \
                created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind("c2")
        .bind(project_id)
        .bind("高潮")
        .bind("")
        .bind(2_i64)
        .bind(0_i64)
        .bind("draft")
        .bind(1_i64)
        .bind(1_i64)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO characters (id, project_id, name, aliases, role, desire, fear, belief, \
                weakness, appearance, personality, backstory, speech_style, states, relations, \
                chapters, tags, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, '[]', '[]', '[]', ?, ?, ?)",
        )
        .bind("ch1")
        .bind(project_id)
        .bind("林砚")
        .bind(r#"["小砚"]"#)
        .bind("protagonist")
        .bind("变强")
        .bind("失去")
        .bind("守诺")
        .bind("心软")
        .bind("青衣")
        .bind("沉稳")
        .bind("边城少年")
        .bind("寡言")
        .bind(r#"["主角"]"#)
        .bind(1_i64)
        .bind(1_i64)
        .execute(&pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn registers_expected_builtin_tool_set() {
        let fixture = Fixture::new().await;
        // 12 只读 + 2 角色 + 2 物品 + 2 地点 + 2 伏笔 + 3 大纲 + 1 提案 + 1 插件 = 25。
        assert_eq!(fixture.registry.len(), 25);

        let names: BTreeSet<String> = fixture
            .registry
            .definitions()
            .into_iter()
            .map(|definition| definition.function.name)
            .collect();
        for expected in [
            "list_project_assets",
            "list_chapters",
            "read_chapter",
            "list_characters",
            "list_locations",
            "list_items",
            "list_foreshadows",
            "list_events",
            "list_outline",
            "list_reference_books",
            "read_reference_book",
            "list_notes",
            "create_character",
            "update_character",
            "create_item",
            "update_item",
            "create_location",
            "update_location",
            "create_foreshadow",
            "update_foreshadow",
            "set_outline_core_conflict",
            "set_chapter_outline",
            "set_outline_section",
            "propose_chapter_edit",
            "list_local_plugins",
        ] {
            assert!(names.contains(expected), "缺少工具 {expected}");
        }
        // create_plugin 需要插件环境，仅在 register_plugin_tools 后注册。
        assert!(!names.contains("create_plugin"));

        let create_character = fixture.registry.definition("create_character").unwrap();
        assert_eq!(
            create_character.function.parameters["required"],
            json!(["name"])
        );
        let create_foreshadow = fixture.registry.definition("create_foreshadow").unwrap();
        assert_eq!(
            create_foreshadow.function.parameters["required"],
            json!(["description", "type", "seedChapter"])
        );
        assert_eq!(
            create_foreshadow.function.parameters["properties"]["seedChapter"]["type"],
            json!("integer")
        );
        let list_plugins = fixture.registry.definition("list_local_plugins").unwrap();
        assert_eq!(list_plugins.function.parameters["required"], json!([]));

        fixture.cleanup().await;
    }

    #[tokio::test]
    async fn registering_plugin_tools_adds_create_plugin() {
        let fixture = Fixture::new().await;
        assert_eq!(fixture.registry.len(), 25);
        register_plugin_tools(
            &fixture.registry,
            PluginToolEnv {
                plugins_root: fixture.root.join("plugins"),
                host_url: None,
                allow_custom_code: false,
            },
        );
        assert_eq!(fixture.registry.len(), 26);
        assert!(fixture.registry.contains("create_plugin"));
        let definition = fixture.registry.definition("create_plugin").unwrap();
        assert_eq!(
            definition.function.parameters["required"],
            json!(["id", "name"])
        );
        fixture.cleanup().await;
    }

    #[tokio::test]
    async fn validates_parameters_before_touching_database() {
        let fixture = Fixture::new().await;
        let ctx = ToolContext::new("p1");

        let result = fixture
            .registry
            .execute("create_character", json!({}), &ctx)
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：name 不能为空");

        let result = fixture
            .registry
            .execute("create_foreshadow", json!({"description": ""}), &ctx)
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：description 不能为空");

        let result = fixture
            .registry
            .execute(
                "create_foreshadow",
                json!({"description": "一枚旧玉佩", "type": "identity"}),
                &ctx,
            )
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：seedChapter 不能为空");

        let result = fixture
            .registry
            .execute("create_item", json!({"name": "  "}), &ctx)
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：name 不能为空");

        let result = fixture
            .registry
            .execute("set_outline_section", json!({"title": "一句话故事"}), &ctx)
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：content 不能为空");

        let result = fixture
            .registry
            .execute("set_outline_core_conflict", json!({}), &ctx)
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：text 不能为空");

        let result = fixture
            .registry
            .execute(
                "set_chapter_outline",
                json!({"text": "推进冲突"}),
                &ctx,
            )
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：必须提供 chapter_title 或 chapter_order");

        let result = fixture
            .registry
            .execute("propose_chapter_edit", json!({"content": "  "}), &ctx)
            .await;
        assert!(!result.success);
        assert_eq!(result.result, "错误：content 为空，没有可提案的内容。");

        fixture.cleanup().await;
    }

    #[tokio::test]
    async fn list_chapters_and_read_chapter_match_ts_output() {
        let fixture = Fixture::new().await;
        seed_project(&fixture, "p1").await;
        let ctx = ToolContext::new("p1");

        let result = fixture
            .registry
            .execute("list_chapters", json!({}), &ctx)
            .await;
        assert!(result.success, "{}", result.result);
        assert!(result.result.contains("共 2 章："), "{}", result.result);
        assert!(
            result.result.contains("1. 开端（4 字，draft）"),
            "{}",
            result.result
        );
        assert!(
            result.result.contains("2. 高潮（0 字，draft）"),
            "{}",
            result.result
        );

        let result = fixture
            .registry
            .execute("read_chapter", json!({"chapterOrder": 1}), &ctx)
            .await;
        assert!(result.success, "{}", result.result);
        assert!(
            result.result.contains("【第1章 开端】（4 字）"),
            "{}",
            result.result
        );
        assert!(result.result.contains("你好\n世界"), "{}", result.result);

        // 标题模糊匹配。
        let result = fixture
            .registry
            .execute("read_chapter", json!({"chapterTitle": "开"}), &ctx)
            .await;
        assert!(result.success, "{}", result.result);
        assert!(result.result.contains("【第1章 开端】"), "{}", result.result);

        // 未找到时的错误文案。
        let result = fixture
            .registry
            .execute("read_chapter", json!({"chapterOrder": 9}), &ctx)
            .await;
        assert!(!result.success);
        assert_eq!(
            result.result,
            "未找到第 9 章。可用 list_chapters 先看有哪些章。"
        );

        fixture.cleanup().await;
    }

    #[tokio::test]
    async fn list_characters_filters_by_role_and_isolates_projects() {
        let fixture = Fixture::new().await;
        seed_project(&fixture, "p1").await;
        let ctx = ToolContext::new("p1");

        let result = fixture
            .registry
            .execute("list_characters", json!({"role": "protagonist"}), &ctx)
            .await;
        assert!(result.success, "{}", result.result);
        assert!(result.result.contains("【角色设定】共 1 位"), "{}", result.result);
        assert!(result.result.contains("1. 林砚（主角）"), "{}", result.result);
        assert!(result.result.contains("欲望=变强"), "{}", result.result);
        assert!(result.result.contains("别名=小砚"), "{}", result.result);

        let result = fixture
            .registry
            .execute("list_characters", json!({"role": "minor"}), &ctx)
            .await;
        assert!(result.success, "{}", result.result);
        assert_eq!(result.result, "本项目暂无定位为 minor 的角色。");

        // 项目隔离：另一个项目看不到 p1 的数据。
        let other = ToolContext::new("p2");
        let result = fixture
            .registry
            .execute("list_chapters", json!({}), &other)
            .await;
        assert!(result.success, "{}", result.result);
        assert_eq!(result.result, "本项目暂无章节。");

        fixture.cleanup().await;
    }

    #[tokio::test]
    async fn outline_tools_return_structured_payload_without_writing() {
        let fixture = Fixture::new().await;
        let ctx = ToolContext::new("p1");

        let result = fixture
            .registry
            .execute(
                "set_outline_core_conflict",
                json!({"text": "主角想回家，宿命阻拦。", "merge": true}),
                &ctx,
            )
            .await;
        assert!(result.success, "{}", result.result);
        let entity = result.entity.expect("outline entity");
        assert_eq!(entity.entity_type, novel_ai::ToolEntityType::Outline);
        assert_eq!(entity.action, novel_ai::ToolEntityAction::Update);
        let payload = entity.payload.unwrap();
        assert_eq!(payload["field"], json!("core_conflict"));
        assert_eq!(payload["merge"], json!(true));
        assert!(result.result.contains("已追加核心冲突内容"));

        let result = fixture
            .registry
            .execute(
                "set_chapter_outline",
                json!({"chapter_order": 2, "text": "冲突升级。"}),
                &ctx,
            )
            .await;
        assert!(result.success, "{}", result.result);
        let payload = result.entity.unwrap().payload.unwrap();
        assert_eq!(payload["field"], json!("chapter_detail"));
        assert_eq!(payload["chapterOrder"], json!(2));
        assert_eq!(payload["chapterTitle"], json!(""));
        assert!(result.result.contains("「第2章」的大纲细节"));

        fixture.cleanup().await;
    }
}
