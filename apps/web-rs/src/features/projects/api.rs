//! 书架数据层：`/api/projects` 与章节计数接口。
//!
//! 只在本功能域内收口书架用到的请求；共享的 HTTP 细节仍走 `services::api`。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::models::Project;
use crate::services::{api_delete, api_get, api_post, api_put, list_projects, ApiError};

/// 新建 / 更新项目的请求体。
///
/// 后端对空值返回 `null`，但请求侧用 `Option` + `skip_serializing_if`：
/// 缺省字段在 PUT 时表示「保持原值」，与 React 版省略 undefined 的语义一致。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pen_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_word_count: Option<i64>,
}

/// 书架列表 + 每本书的章节数（`GET /chapters/projects/:id/count`）。
#[derive(Debug, Clone, Default)]
pub struct ShelfData {
    pub projects: Vec<Project>,
    pub chapter_counts: HashMap<String, u32>,
}

/// `GET /chapters/projects/:id/count` 的响应体。
#[derive(Debug, Clone, Deserialize)]
struct ChapterCount {
    // 后端理论上总是返回数字；仍按 `Option` 兜底，避免任何 null 破坏整页解析。
    #[serde(default)]
    count: Option<i64>,
}

/// 先取项目列表，再逐个补齐章节计数。
///
/// 计数失败不影响列表本身（缺省显示 0），与 React 版「计数不是阻塞条件」一致。
pub async fn load_shelf() -> Result<ShelfData, ApiError> {
    let projects = list_projects().await?;
    // 章节数按项目**并发**拉取。原实现是串行 `for … await`：N 本书就是
    // N 次往返排队（3 本约 90 ms，20 本接近 1 秒），书架首屏会明显卡顿。
    let futures = projects.iter().map(|project| {
        let id = project.id.clone();
        async move {
            let path = format!("/chapters/projects/{id}/count");
            let count = api_get::<ChapterCount>(&path)
                .await
                .ok()
                .and_then(|body| body.count)
                .unwrap_or(0)
                .max(0) as u32;
            (id, count)
        }
    });
    let chapter_counts: HashMap<String, u32> = futures::future::join_all(futures)
        .await
        .into_iter()
        .collect();
    Ok(ShelfData { projects, chapter_counts })
}

pub async fn create_project(input: &ProjectInput) -> Result<Project, ApiError> {
    api_post("/projects", input).await
}

pub async fn update_project(id: &str, input: &ProjectInput) -> Result<Project, ApiError> {
    api_put(&format!("/projects/{id}"), input).await
}

pub async fn delete_project(id: &str) -> Result<(), ApiError> {
    let _: serde_json::Value = api_delete(&format!("/projects/{id}")).await?;
    Ok(())
}
