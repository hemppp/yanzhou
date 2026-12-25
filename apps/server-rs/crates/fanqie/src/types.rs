//! JSON contract shared by the eight Fanqie endpoints.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BookMetadata {
    pub book_id: String,
    pub title: String,
    pub author: String,
    pub intro: String,
    pub cover_url: String,
    pub word_count: i64,
    pub chapter_count: i64,
    pub serial_status: String,
    pub score: String,
    pub category_tags: Vec<String>,
    pub reading_count_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapter_titles: Option<Vec<String>>,
    pub source_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChapterPreviewItem {
    pub index: usize,
    pub title: String,
    pub locked: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChapterPreview {
    pub book_id: String,
    pub title: String,
    pub chapter_count: usize,
    pub chapters: Vec<ChapterPreviewItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChapterContent {
    pub book_id: String,
    pub index: usize,
    pub title: String,
    pub content: String,
    pub locked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Error,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JobError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub job_id: String,
    pub book_id: String,
    pub title: String,
    pub status: JobStatus,
    pub current: usize,
    pub total: usize,
    pub chapter_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JobError>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadChapter {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadResult {
    pub book_id: String,
    pub title: String,
    pub author: String,
    pub intro: String,
    pub cover_url: String,
    pub source_url: String,
    pub content: String,
    pub chapters: Vec<DownloadChapter>,
    pub total: usize,
    pub downloaded: usize,
    pub failed: usize,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgressUpdate {
    pub title: String,
    pub current: usize,
    pub total: usize,
    pub chapter_title: String,
}

pub type ProgressSink = std::sync::Arc<dyn Fn(ProgressUpdate) + Send + Sync>;

