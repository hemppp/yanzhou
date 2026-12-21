//! Ghost 预判用的精简设定卡（故事笔记）与 60s 进程内缓存。
//!
//! 与 [`crate::context`] 的完整对话上下文不同：Ghost 每停笔一次就可能请求一次，
//! 这里只取「角色名 + 地点名 + 未回收伏笔」三行，总长 ≤ 600 字，避免延迟与费用。
//! 任何查询失败都静默返回 `None`（Ghost 是旁路能力）。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use sqlx::Row;

use crate::AiApiState;

const STORY_NOTE_MAX_CHARS: usize = 600;
const CACHE_TTL: Duration = Duration::from_secs(60);
const CACHE_MAX_ENTRIES: usize = 128;
const MAX_CHARACTERS: i64 = 8;
const MAX_LOCATIONS: i64 = 6;
const MAX_FORESHADOWS: i64 = 3;

struct Entry {
    text: Option<String>,
    at: Instant,
}

static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<String, Entry>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn take_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// 构建精简设定卡；项目无任何设定时返回 `None`。
pub(crate) async fn story_note(
    state: &AiApiState,
    project_id: &str,
    chapter_id: Option<&str>,
) -> Option<String> {
    if project_id.trim().is_empty() {
        return None;
    }
    let key = format!("{}|{}", project_id.trim(), chapter_id.unwrap_or(""));
    let now = Instant::now();
    {
        let mut guard = cache().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = guard.get(&key) {
            if now.duration_since(entry.at) < CACHE_TTL {
                return entry.text.clone();
            }
            guard.remove(&key);
        }
    }

    let text = build_from_db(state, project_id.trim()).await;

    let mut guard = cache().lock().unwrap_or_else(|p| p.into_inner());
    if guard.len() >= CACHE_MAX_ENTRIES {
        guard.retain(|_, entry| entry.at.elapsed() < CACHE_TTL);
        if guard.len() >= CACHE_MAX_ENTRIES {
            guard.clear();
        }
    }
    guard.insert(
        key,
        Entry {
            text: text.clone(),
            at: Instant::now(),
        },
    );
    text
}

async fn build_from_db(state: &AiApiState, project_id: &str) -> Option<String> {
    let pool = state.db.project_pool(project_id).await.ok()?;
    let mut sections: Vec<String> = Vec::new();

    if let Ok(rows) = sqlx::query("SELECT name, role FROM characters ORDER BY created_at ASC LIMIT ?")
        .bind(MAX_CHARACTERS)
        .fetch_all(&pool)
        .await
    {
        let items: Vec<String> = rows
            .iter()
            .filter_map(|row| {
                let name: String = row.try_get("name").ok()?;
                let name = name.trim();
                if name.is_empty() {
                    return None;
                }
                let role: Option<String> = row.try_get("role").ok().flatten();
                let label = match role.as_deref() {
                    Some("protagonist") => "主角",
                    Some("femaleLead") => "女主",
                    Some("supporting") => "配角",
                    Some("minor") => "路人",
                    _ => "",
                };
                Some(if label.is_empty() {
                    name.to_string()
                } else {
                    format!("{name}（{label}）")
                })
            })
            .collect();
        if !items.is_empty() {
            sections.push(format!("角色：{}", items.join("、")));
        }
    }

    if let Ok(rows) = sqlx::query("SELECT name FROM locations ORDER BY created_at ASC LIMIT ?")
        .bind(MAX_LOCATIONS)
        .fetch_all(&pool)
        .await
    {
        let items: Vec<String> = rows
            .iter()
            .filter_map(|row| row.try_get::<String, _>("name").ok())
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        if !items.is_empty() {
            sections.push(format!("地点：{}", items.join("、")));
        }
    }

    if let Ok(rows) = sqlx::query(
        "SELECT description FROM foreshadows \
         WHERE status NOT IN ('payed_off', 'abandoned') \
         ORDER BY created_at ASC LIMIT ?",
    )
    .bind(MAX_FORESHADOWS)
    .fetch_all(&pool)
    .await
    {
        let items: Vec<String> = rows
            .iter()
            .filter_map(|row| row.try_get::<String, _>("description").ok())
            .map(|description| take_chars(description.trim(), 40))
            .filter(|description| !description.is_empty())
            .collect();
        if !items.is_empty() {
            sections.push(format!("未回收伏笔：{}", items.join("；")));
        }
    }

    if sections.is_empty() {
        return None;
    }
    Some(take_chars(&sections.join("\n"), STORY_NOTE_MAX_CHARS))
}
