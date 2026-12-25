//! Business orchestration over the protocol layer.
//!
//! The protocol crate owns signing, APP API, HTML parsing and font decoding.
//! This module owns caching, fallback order, progress reporting and the
//! user-visible download document format.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use crate::cache::TtlCache;
use crate::config::FanqieConfig;
use crate::error::{ErrorCode, FanqieError, FanqieResult};
use crate::html;
use crate::jobs::{CancelToken, JobRequest, JobRunner};
use crate::parser::{self, SharePageFetcher};
use crate::types::{
    BookMetadata, ChapterContent, ChapterPreview, ChapterPreviewItem, DownloadChapter,
    DownloadResult, ProgressSink, ProgressUpdate,
};

#[derive(Debug, Clone, Default)]
pub struct LandingChapter {
    pub item_id: Option<String>,
    pub title: String,
    /// Plain text, paragraphs separated by `\n\n`.
    pub content: String,
    pub locked: bool,
}

#[derive(Debug, Clone, Default)]
pub struct LandingBook {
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
    pub first_chapters: Vec<LandingChapter>,
    pub item_names: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DirectoryChapter {
    pub index: usize,
    pub item_id: Option<String>,
    pub title: String,
    pub locked: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AppChapter {
    pub title: String,
    /// Plain text, paragraphs separated by `\n\n`.
    pub content: String,
    pub locked: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ReaderChapter {
    pub title: String,
    /// Plain text, paragraphs separated by `\n\n`.
    pub content: String,
    pub locked: bool,
}

pub type AppBatchSink =
    Arc<dyn Fn(&[String], &HashMap<String, AppChapter>) + Send + Sync>;

const APP_PREVIEW_ROUNDS: usize = 1;
const APP_DOWNLOAD_ROUNDS: usize = 3;

/// Semantic surface implemented by the protocol adapter.
///
/// Text fields are expected to be plain text with paragraphs separated by
/// `\n\n`; HTML parsing/entity decoding/font decoding belong to the protocol
/// crate.
#[async_trait]
pub trait FanqieUpstream: SharePageFetcher {
    async fn fetch_landing(
        &self,
        book_id: &str,
        timeout: Duration,
    ) -> FanqieResult<LandingBook>;

    async fn fetch_directory(
        &self,
        book_id: &str,
        timeout: Duration,
    ) -> FanqieResult<Vec<DirectoryChapter>>;

    async fn fetch_reader(
        &self,
        item_id: &str,
        timeout: Duration,
    ) -> FanqieResult<ReaderChapter>;

    async fn fetch_app_chapters(
        &self,
        book_id: &str,
        item_ids: &[String],
        max_rounds: usize,
        timeout: Duration,
        cancel: CancelToken,
        on_batch: Option<AppBatchSink>,
    ) -> FanqieResult<HashMap<String, AppChapter>>;
}

#[derive(Debug, Clone)]
pub struct CrawlerConfig {
    pub page_timeout: Duration,
    pub download_timeout: Duration,
    pub app_timeout: Duration,
    pub pc_chapter_delay: Duration,
}

impl From<&FanqieConfig> for CrawlerConfig {
    fn from(config: &FanqieConfig) -> Self {
        Self {
            page_timeout: config.page_timeout,
            download_timeout: config.download_timeout,
            app_timeout: config.app_timeout(),
            pc_chapter_delay: Duration::from_millis(300),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DownloadInput {
    pub book_id: String,
    pub start_chapter: Option<usize>,
    pub end_chapter: Option<usize>,
}

pub struct Crawler {
    upstream: Arc<dyn FanqieUpstream>,
    config: CrawlerConfig,
    metadata_cache: TtlCache<String, BookMetadata>,
    landing_cache: TtlCache<String, LandingBook>,
    preview_cache: TtlCache<String, ChapterPreview>,
    content_cache: TtlCache<(String, usize), ChapterContent>,
}

impl Crawler {
    pub fn new(upstream: Arc<dyn FanqieUpstream>, config: &FanqieConfig) -> Self {
        Self {
            upstream,
            config: CrawlerConfig::from(config),
            metadata_cache: TtlCache::with_system_clock(config.metadata_ttl, 20),
            landing_cache: TtlCache::with_system_clock(config.metadata_ttl, 20),
            preview_cache: TtlCache::with_system_clock(config.preview_ttl, 100),
            content_cache: TtlCache::with_system_clock(config.content_ttl, 100),
        }
    }

    pub async fn parse_book(&self, input: &str) -> FanqieResult<BookMetadata> {
        let book_id = parser::resolve_book_id(input, self.upstream.as_ref()).await?;
        self.metadata(&book_id, &CancelToken::new()).await
    }

    pub async fn metadata(
        &self,
        book_id: &str,
        cancel: &CancelToken,
    ) -> FanqieResult<BookMetadata> {
        if let Some(cached) = self.metadata_cache.get(&book_id.to_string()) {
            return Ok(cached);
        }

        let landing = self.landing(book_id, cancel).await?;
        let metadata = metadata_from_landing(book_id, &landing);
        self.metadata_cache
            .insert(book_id.to_string(), metadata.clone());
        Ok(metadata)
    }

    async fn landing(
        &self,
        book_id: &str,
        cancel: &CancelToken,
    ) -> FanqieResult<LandingBook> {
        if let Some(cached) = self.landing_cache.get(&book_id.to_string()) {
            return Ok(cached);
        }
        let landing = cancellable(
            cancel,
            self.upstream
                .fetch_landing(book_id, self.config.page_timeout),
        )
        .await?;
        self.landing_cache
            .insert(book_id.to_string(), landing.clone());
        Ok(landing)
    }

    pub async fn chapter_preview(
        &self,
        book_id: &str,
        cancel: &CancelToken,
    ) -> FanqieResult<ChapterPreview> {
        if let Some(cached) = self.preview_cache.get(&book_id.to_string()) {
            return Ok(cached);
        }

        let metadata = self.metadata(book_id, cancel).await?;
        let chapters = self.chapter_list(book_id, cancel).await?;
        let preview_items: Vec<ChapterPreviewItem> = chapters
            .iter()
            .enumerate()
            .map(|(position, chapter)| {
                let index = position + 1;
                ChapterPreviewItem {
                    index,
                    title: chapter_title(chapter, index),
                    locked: chapter.locked,
                }
            })
            .collect();
        let preview = ChapterPreview {
            book_id: book_id.to_string(),
            title: metadata.title,
            chapter_count: if metadata.chapter_count > 0 {
                metadata.chapter_count as usize
            } else {
                preview_items.len()
            },
            chapters: preview_items,
        };
        self.preview_cache
            .insert(book_id.to_string(), preview.clone());
        Ok(preview)
    }

    async fn chapter_list(
        &self,
        book_id: &str,
        cancel: &CancelToken,
    ) -> FanqieResult<Vec<DirectoryChapter>> {
        let mut chapters = match cancellable(
            cancel,
            self.upstream
                .fetch_directory(book_id, self.config.page_timeout),
        )
        .await
        {
            Ok(chapters) => chapters,
            Err(error)
                if error.code == ErrorCode::Canceled
                    || error.code == ErrorCode::CaptchaRequired =>
            {
                return Err(error);
            }
            Err(_) => Vec::new(),
        };

        if chapters.is_empty() {
            let landing = self.landing(book_id, cancel).await?;
            chapters = landing
                .item_names
                .iter()
                .enumerate()
                .map(|(index, title)| DirectoryChapter {
                    index: index + 1,
                    item_id: None,
                    title: title.trim().to_string(),
                    locked: false,
                })
                .collect();
        }

        let needs_landing_titles = chapters.iter().enumerate().any(|(position, chapter)| {
            let title = chapter.title.trim();
            title.is_empty() || title == format!("第{}章", position + 1)
        });
        if needs_landing_titles {
            let landing = self.landing(book_id, cancel).await?;
            for (position, chapter) in chapters.iter_mut().enumerate() {
                let placeholder = format!("第{}章", position + 1);
                let missing = {
                    let title = chapter.title.trim();
                    title.is_empty() || title == placeholder
                };
                if missing {
                    if let Some(title) = landing.item_names.get(position) {
                        let title = title.trim();
                        if !title.is_empty() {
                            chapter.title = title.to_string();
                        }
                    }
                }
            }
        }

        if chapters.is_empty() {
            return Err(FanqieError::upstream(
                "没有拿到这本书的章节目录，请稍后重试",
            ));
        }
        for (index, chapter) in chapters.iter_mut().enumerate() {
            chapter.index = index + 1;
            chapter.title = chapter.title.trim().to_string();
        }
        Ok(chapters)
    }

    pub async fn chapter_content(
        &self,
        book_id: &str,
        index: usize,
        cancel: &CancelToken,
    ) -> FanqieResult<ChapterContent> {
        if index == 0 {
            return Err(FanqieError::invalid_input("章节序号必须是正整数"));
        }
        let cache_key = (book_id.to_string(), index);
        if let Some(cached) = self.content_cache.get(&cache_key) {
            return Ok(cached);
        }

        self.metadata(book_id, cancel).await?;
        let chapters = self.chapter_list(book_id, cancel).await?;
        if index > chapters.len() {
            return Err(FanqieError::invalid_range(format!(
                "章节序号超出范围（共 {} 章）",
                chapters.len()
            )));
        }
        let chapter = &chapters[index - 1];
        let mut title = chapter_title(chapter, index);
        let landing = self.landing(book_id, cancel).await?;
        let mut paragraphs = landing
            .first_chapters
            .get(index - 1)
            .map(|chapter| clean_paragraphs(&chapter.content))
            .unwrap_or_default();

        if paragraphs.is_empty() {
            if let Some(item_id) = chapter.item_id.as_deref() {
                let app = cancellable(
                    cancel,
                    self.upstream.fetch_app_chapters(
                        book_id,
                        &[item_id.to_string()],
                        APP_PREVIEW_ROUNDS,
                        self.config.app_timeout,
                        cancel.clone(),
                        None,
                    ),
                )
                .await;
                match app {
                    Ok(mut result) => {
                        if let Some(content) = result.remove(item_id) {
                            let parsed = html::parse_chapter(&content.content);
                            paragraphs = parsed.paragraphs;
                            if !parsed.title.trim().is_empty() {
                                title = parsed.title.trim().to_string();
                            }
                        }
                    }
                    Err(error)
                        if error.code == ErrorCode::Canceled
                            || error.code == ErrorCode::CaptchaRequired =>
                    {
                        return Err(error);
                    }
                    Err(_) => {}
                }
            }
        }

        if paragraphs.is_empty() {
            if let Some(item_id) = chapter.item_id.as_deref() {
                match cancellable(
                    cancel,
                    self.upstream
                        .fetch_reader(item_id, self.config.page_timeout),
                )
                .await
                {
                    Ok(reader) => paragraphs = clean_paragraphs(&reader.content),
                    Err(error)
                        if error.code == ErrorCode::Canceled
                            || error.code == ErrorCode::CaptchaRequired
                            || error.message.contains("字体映射") =>
                    {
                        return Err(error);
                    }
                    Err(_) => {}
                }
            }
        }

        if paragraphs.is_empty() {
            return Err(FanqieError::upstream(if chapter.locked {
                "付费/会员章节正文为空，可能为 App 独占"
            } else {
                "章节正文为空，可能为 App 独占或付费章节"
            }));
        }

        let content = ChapterContent {
            book_id: book_id.to_string(),
            index,
            title,
            content: paragraphs.join("\n\n"),
            locked: chapter.locked,
        };
        self.content_cache.insert(cache_key, content.clone());
        Ok(content)
    }

    pub async fn download(
        &self,
        input: DownloadInput,
        cancel: &CancelToken,
        progress: ProgressSink,
    ) -> FanqieResult<DownloadResult> {
        if let (Some(start), Some(end)) = (input.start_chapter, input.end_chapter) {
            if start > end {
                return Err(FanqieError::invalid_range("起始章节不能大于结束章节"));
            }
        }
        let metadata = self.metadata(&input.book_id, cancel).await?;
        let all_chapters = self.chapter_list(&input.book_id, cancel).await?;
        let start = input.start_chapter.unwrap_or(1).max(1);
        let end = input.end_chapter.unwrap_or(all_chapters.len());
        if start > all_chapters.len() {
            return Err(FanqieError::invalid_range(format!(
                "起始章节超出范围（共 {} 章）",
                all_chapters.len()
            )));
        }
        if end > all_chapters.len() {
            return Err(FanqieError::invalid_range(format!(
                "结束章节超出范围（共 {} 章）",
                all_chapters.len()
            )));
        }
        if start > end {
            return Err(FanqieError::invalid_range("起始章节不能大于结束章节"));
        }
        let selected: Vec<DirectoryChapter> = all_chapters[start - 1..end].to_vec();
        if selected.is_empty() {
            return Err(FanqieError::upstream("所选范围内没有章节"));
        }

        let landing = self.landing(&input.book_id, cancel).await?;
        let landing_paragraphs: Vec<Vec<String>> = landing
            .first_chapters
            .iter()
            .map(|chapter| clean_paragraphs(&chapter.content))
            .collect();
        let total = selected.len();
        let completed = Arc::new(Mutex::new(HashSet::<usize>::new()));
        let report = make_reporter(metadata.title.clone(), total, progress.clone(), completed.clone());
        progress(ProgressUpdate {
            title: metadata.title.clone(),
            current: 0,
            total,
            chapter_title: "正在准备下载…".to_string(),
        });

        let app_entries = Arc::new(Mutex::new(HashMap::<String, AppChapter>::new()));
        let chapter_by_id: HashMap<String, DirectoryChapter> = selected
            .iter()
            .filter_map(|chapter| chapter.item_id.clone().map(|id| (id, chapter.clone())))
            .collect();
        let item_ids: Vec<String> = selected
            .iter()
            .filter_map(|chapter| chapter.item_id.clone())
            .collect();
        let mut app_error = String::new();

        if !item_ids.is_empty() {
            let batch_sink: AppBatchSink = {
                let app_entries = app_entries.clone();
                let chapter_by_id = chapter_by_id.clone();
                let report = report.clone();
                Arc::new(move |_batch_ids, batch| {
                    let mut reports = Vec::new();
                    {
                        let mut entries = app_entries.lock().unwrap_or_else(|p| p.into_inner());
                        for (item_id, chapter) in batch {
                            entries.insert(item_id.clone(), chapter.clone());
                            if let Some(reference) = chapter_by_id.get(item_id) {
                                reports.push((
                                    reference.clone(),
                                    app_chapter_title(reference, chapter),
                                ));
                            }
                        }
                    }
                    for (chapter, title) in reports {
                        report(&chapter, &title);
                    }
                })
            };
            match cancellable(
                cancel,
                self.upstream.fetch_app_chapters(
                    &input.book_id,
                    &item_ids,
                    APP_DOWNLOAD_ROUNDS,
                    self.config.app_timeout,
                    cancel.clone(),
                    Some(batch_sink),
                ),
            )
            .await
            {
                Ok(result) => {
                    let mut entries = app_entries.lock().unwrap_or_else(|p| p.into_inner());
                    for (item_id, chapter) in result {
                        if !entries.contains_key(&item_id) {
                            if let Some(reference) = chapter_by_id.get(&item_id) {
                                let title = app_chapter_title(reference, &chapter);
                                report(reference, &title);
                            }
                            entries.insert(item_id, chapter);
                        }
                    }
                }
                Err(error)
                    if error.code == ErrorCode::Canceled
                        || cancel.is_cancelled() =>
                {
                    return Err(FanqieError::canceled());
                }
                Err(error) if error.code == ErrorCode::CaptchaRequired => {
                    return Err(error);
                }
                Err(error) => app_error = error.message,
            }
        }

        let mut out: Vec<DownloadChapter> = Vec::new();
        let mut failed = 0usize;
        let mut pc_failure_streak = 0usize;
        let mut pc_disabled = false;

        for chapter in &selected {
            if cancel.is_cancelled() {
                return Err(FanqieError::canceled());
            }
            let mut paragraphs = Vec::new();
            let mut title = chapter_title(chapter, chapter.index);
            if let Some(item_id) = chapter.item_id.as_deref() {
                if let Some(app) = app_entries
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(item_id)
                {
                    let parsed = html::parse_chapter(&app.content);
                    paragraphs = parsed.paragraphs;
                    if !parsed.title.trim().is_empty() {
                        title = parsed.title.trim().to_string();
                    } else if !app.title.trim().is_empty() {
                        title = app.title.trim().to_string();
                    }
                }
            }
            if paragraphs.is_empty() {
                if let Some(landing) = landing_paragraphs.get(chapter.index - 1) {
                    paragraphs = landing.clone();
                }
            }
            if paragraphs.is_empty() && !pc_disabled {
                if let Some(item_id) = chapter.item_id.as_deref() {
                    match cancellable(
                        cancel,
                        self.upstream
                            .fetch_reader(item_id, self.config.download_timeout),
                    )
                    .await
                    {
                        Ok(reader) => {
                            paragraphs = clean_paragraphs(&reader.content);
                            pc_failure_streak = 0;
                        }
                        Err(error)
                            if error.code == ErrorCode::Canceled
                                || error.code == ErrorCode::CaptchaRequired =>
                        {
                            return Err(error);
                        }
                        Err(_) => {
                            pc_failure_streak += 1;
                            if pc_failure_streak >= 3 {
                                pc_disabled = true;
                            }
                        }
                    }
                    sleep_cancellable(self.config.pc_chapter_delay, cancel).await?;
                }
            }

            if paragraphs.is_empty() {
                failed += 1;
            } else {
                out.push(DownloadChapter {
                    title: title.clone(),
                    content: paragraphs
                        .iter()
                        .map(|paragraph| format!("　　{paragraph}"))
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                });
            }
            report(chapter, &title);
        }

        if out.is_empty() {
            let suffix = if app_error.is_empty() {
                String::new()
            } else {
                format!("（APP 接口：{app_error}）")
            };
            return Err(FanqieError::upstream(format!(
                "没有抓到任何章节正文，请稍后重试{suffix}"
            )));
        }

        let word_text = format_word_count(metadata.word_count);
        let mut lines = vec![
            "=".repeat(46),
            format!("书名：{}", metadata.title),
            format!("作者：{}", metadata.author),
            format!("评分：{}", metadata.score),
            format!("字数：{word_text}"),
            format!("状态：{}", metadata.serial_status),
            format!(
                "章节：共 {} 章，本次导出 {}/{} 章",
                all_chapters.len(),
                out.len(),
                total
            ),
            "=".repeat(46),
            String::new(),
        ];
        if !metadata.intro.is_empty() {
            lines.push("【内容简介】".to_string());
            lines.push(metadata.intro.clone());
            lines.push(String::new());
            lines.push("-".repeat(46));
            lines.push(String::new());
        }
        for chapter in &out {
            lines.push(format!("【{}】\n\n{}\n", chapter.title, chapter.content));
        }
        lines.push("=".repeat(46));
        lines.push("由砚舟 · 番茄藏书导入".to_string());
        lines.push("=".repeat(46));
        let content = lines.join("\n");

        let message = if out.len() == total {
            format!("下载完成，共 {} 章", out.len())
        } else {
            let suffix = if app_error.is_empty() {
                String::new()
            } else {
                format!("（APP 接口：{app_error}）")
            };
            format!(
                "已导出 {}/{} 章，{} 章未获取{}",
                out.len(),
                total,
                failed,
                suffix
            )
        };

        let downloaded = out.len();
        Ok(DownloadResult {
            book_id: input.book_id,
            title: metadata.title,
            author: metadata.author,
            intro: metadata.intro,
            cover_url: metadata.cover_url,
            source_url: metadata.source_url,
            content,
            chapters: out,
            total,
            downloaded,
            failed,
            message,
        })
    }
}

#[async_trait]
impl JobRunner for Crawler {
    async fn run(
        &self,
        request: JobRequest,
        cancel: CancelToken,
        progress: ProgressSink,
    ) -> FanqieResult<DownloadResult> {
        self.download(
            DownloadInput {
                book_id: request.book_id,
                start_chapter: request.start_chapter,
                end_chapter: request.end_chapter,
            },
            &cancel,
            progress,
        )
        .await
    }
}

fn metadata_from_landing(book_id: &str, landing: &LandingBook) -> BookMetadata {
    let chapter_count = landing.chapter_count.max(0);
    let item_names: Vec<String> = landing
        .item_names
        .iter()
        .enumerate()
        .map(|(index, title)| {
            let title = title.trim();
            if title.is_empty() {
                format!("第{}章", index + 1)
            } else {
                title.to_string()
            }
        })
        .collect();
    BookMetadata {
        book_id: book_id.to_string(),
        title: non_empty_or(&landing.title, "未知书名"),
        author: non_empty_or(&landing.author, "未知作者"),
        intro: landing.intro.trim().to_string(),
        cover_url: landing.cover_url.clone(),
        word_count: landing.word_count.max(0),
        chapter_count,
        serial_status: non_empty_or(&landing.serial_status, "未知状态"),
        score: non_empty_or(&landing.score, "暂无"),
        category_tags: landing.category_tags.clone(),
        reading_count_text: landing.reading_count_text.clone(),
        chapter_titles: (chapter_count > 0
            && chapter_count <= 200
            && !item_names.is_empty())
        .then_some(item_names),
        source_url: format!("https://fanqienovel.com/page/{book_id}"),
    }
}

fn non_empty_or(value: &str, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_string()
    } else {
        value.to_string()
    }
}

fn chapter_title(chapter: &DirectoryChapter, index: usize) -> String {
    let title = chapter.title.trim();
    if title.is_empty() {
        format!("第{index}章")
    } else {
        title.to_string()
    }
}

fn app_chapter_title(reference: &DirectoryChapter, chapter: &AppChapter) -> String {
    let parsed = html::parse_chapter(&chapter.content);
    if !parsed.title.trim().is_empty() {
        return parsed.title.trim().to_string();
    }
    if !chapter.title.trim().is_empty() {
        return chapter.title.trim().to_string();
    }
    chapter_title(reference, reference.index)
}

fn make_reporter(
    title: String,
    total: usize,
    progress: ProgressSink,
    completed: Arc<Mutex<HashSet<usize>>>,
) -> Arc<dyn Fn(&DirectoryChapter, &str) + Send + Sync> {
    Arc::new(move |chapter, chapter_title| {
        let current = {
            let mut completed = completed.lock().unwrap_or_else(|p| p.into_inner());
            if !completed.insert(chapter.index) {
                return;
            }
            completed.len()
        };
        progress(ProgressUpdate {
            title: title.clone(),
            current,
            total,
            chapter_title: chapter_title.to_string(),
        });
    })
}

pub fn clean_paragraphs(raw: &str) -> Vec<String> {
    html::parse_chapter(raw).paragraphs
}

fn format_word_count(word_count: i64) -> String {
    if word_count >= 100_000_000 {
        format!("{:.2} 亿字", word_count as f64 / 100_000_000.0)
    } else if word_count >= 10_000 {
        format!("{:.1} 万字", word_count as f64 / 10_000.0)
    } else {
        format!("{word_count} 字")
    }
}

async fn cancellable<T>(
    cancel: &CancelToken,
    future: impl std::future::Future<Output = FanqieResult<T>>,
) -> FanqieResult<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(FanqieError::canceled()),
        result = future => result,
    }
}

async fn sleep_cancellable(
    duration: Duration,
    cancel: &CancelToken,
) -> FanqieResult<()> {
    if cancel.is_cancelled() {
        return Err(FanqieError::canceled());
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(FanqieError::canceled()),
        _ = tokio::time::sleep(duration) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use super::*;
    use crate::parser::SharePage;

    #[derive(Clone, Default)]
    struct FakeUpstream {
        landing: LandingBook,
        directory: Vec<DirectoryChapter>,
        app: HashMap<String, AppChapter>,
        reader: HashMap<String, ReaderChapter>,
    }

    #[async_trait]
    impl SharePageFetcher for FakeUpstream {
        async fn fetch_following_redirects(
            &self,
            _url: &str,
            _timeout: Duration,
            _max_redirects: usize,
        ) -> FanqieResult<SharePage> {
            Ok(SharePage::default())
        }

        async fn fetch_text(
            &self,
            _url: &str,
            _desktop: bool,
            _timeout: Duration,
        ) -> FanqieResult<SharePage> {
            Ok(SharePage::default())
        }
    }

    #[async_trait]
    impl FanqieUpstream for FakeUpstream {
        async fn fetch_landing(
            &self,
            _book_id: &str,
            _timeout: Duration,
        ) -> FanqieResult<LandingBook> {
            Ok(self.landing.clone())
        }

        async fn fetch_directory(
            &self,
            _book_id: &str,
            _timeout: Duration,
        ) -> FanqieResult<Vec<DirectoryChapter>> {
            Ok(self.directory.clone())
        }

        async fn fetch_reader(
            &self,
            item_id: &str,
            _timeout: Duration,
        ) -> FanqieResult<ReaderChapter> {
            self.reader
                .get(item_id)
                .cloned()
                .ok_or_else(|| FanqieError::upstream("空正文"))
        }

        async fn fetch_app_chapters(
            &self,
            _book_id: &str,
            item_ids: &[String],
            _max_rounds: usize,
            _timeout: Duration,
            _cancel: CancelToken,
            on_batch: Option<AppBatchSink>,
        ) -> FanqieResult<HashMap<String, AppChapter>> {
            let result: HashMap<String, AppChapter> = item_ids
                .iter()
                .filter_map(|id| self.app.get(id).map(|chapter| (id.clone(), chapter.clone())))
                .collect();
            if let Some(sink) = on_batch {
                sink(&item_ids.to_vec(), &result);
            }
            Ok(result)
        }
    }

    fn config() -> FanqieConfig {
        FanqieConfig::default()
    }

    fn fake_book() -> (FakeUpstream, Crawler) {
        let mut app = HashMap::new();
        app.insert(
            "item1".to_string(),
            AppChapter {
                title: "第1章 APP".to_string(),
                content: "第一段\n\n第二段".to_string(),
                locked: false,
            },
        );
        app.insert(
            "item2".to_string(),
            AppChapter {
                title: "第2章 APP".to_string(),
                content: "第二章".to_string(),
                locked: true,
            },
        );
        let upstream = FakeUpstream {
            landing: LandingBook {
                title: "测试书".to_string(),
                author: "测试作者".to_string(),
                intro: "简介".to_string(),
                cover_url: "cover".to_string(),
                word_count: 1_410_000,
                chapter_count: 3,
                serial_status: "已完结".to_string(),
                score: "9.2".to_string(),
                category_tags: vec!["标签".to_string()],
                reading_count_text: "1.2 万人在读".to_string(),
                first_chapters: vec![
                    LandingChapter {
                        item_id: Some("item1".to_string()),
                        title: "第1章 落地".to_string(),
                        content: "落地第一章".to_string(),
                        locked: false,
                    },
                    LandingChapter {
                        item_id: Some("item2".to_string()),
                        title: "第2章 落地".to_string(),
                        content: String::new(),
                        locked: true,
                    },
                    LandingChapter {
                        item_id: None,
                        title: "第3章 落地".to_string(),
                        content: "落地第三章".to_string(),
                        locked: false,
                    },
                ],
                item_names: vec![
                    "第1章".to_string(),
                    "第2章".to_string(),
                    "第3章 目录".to_string(),
                ],
            },
            directory: vec![
                DirectoryChapter {
                    index: 1,
                    item_id: Some("item1".to_string()),
                    title: "第1章 目录".to_string(),
                    locked: false,
                },
                DirectoryChapter {
                    index: 2,
                    item_id: Some("item2".to_string()),
                    title: "".to_string(),
                    locked: true,
                },
                DirectoryChapter {
                    index: 3,
                    item_id: None,
                    title: "第3章 目录".to_string(),
                    locked: false,
                },
            ],
            app,
            reader: HashMap::new(),
        };
        let crawler = Crawler::new(Arc::new(upstream), &config());
        // Return a fresh fake for shape completeness; the crawler holds its own.
        (FakeUpstream::default(), crawler)
    }

    fn noop_progress() -> ProgressSink {
        Arc::new(|_| {})
    }

    #[tokio::test]
    async fn metadata_and_preview_follow_the_contract() {
        let (_fake, crawler) = fake_book();
        let metadata = crawler
            .metadata("7682836637625093182", &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(metadata.title, "测试书");
        assert_eq!(metadata.chapter_count, 3);
        assert_eq!(metadata.chapter_titles.unwrap().len(), 3);

        let preview = crawler
            .chapter_preview("7682836637625093182", &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(preview.chapters[1].title, "第2章");
        assert!(preview.chapters[1].locked);
        assert_eq!(preview.chapter_count, 3);
    }

    #[tokio::test]
    async fn chapter_prefers_app_and_keeps_locked_flag() {
        let (_fake, crawler) = fake_book();
        let chapter = crawler
            .chapter_content("7682836637625093182", 2, &CancelToken::new())
            .await
            .unwrap();
        assert!(chapter.locked);
        assert_eq!(chapter.title, "第2章");
        assert_eq!(chapter.content, "第二章");
    }

    #[tokio::test]
    async fn empty_landing_chapter_does_not_shift_later_indexes() {
        let mut app = HashMap::new();
        for index in 1..=3 {
            app.insert(
                format!("item{index}"),
                AppChapter {
                    title: String::new(),
                    content: format!("APP第{index}章"),
                    locked: false,
                },
            );
        }
        let upstream = FakeUpstream {
            landing: LandingBook {
                title: "书".to_string(),
                chapter_count: 3,
                first_chapters: vec![
                    LandingChapter {
                        item_id: Some("item1".to_string()),
                        title: String::new(),
                        content: String::new(),
                        locked: false,
                    },
                    LandingChapter {
                        item_id: Some("item2".to_string()),
                        title: "第二章".to_string(),
                        content: "<p>第二章</p>".to_string(),
                        locked: false,
                    },
                    LandingChapter {
                        item_id: Some("item3".to_string()),
                        title: "第三章".to_string(),
                        content: "<p>第三章</p>".to_string(),
                        locked: false,
                    },
                ],
                item_names: vec![
                    String::new(),
                    "第二章".to_string(),
                    "第三章".to_string(),
                ],
                ..Default::default()
            },
            directory: (1..=3)
                .map(|index| DirectoryChapter {
                    index,
                    item_id: Some(format!("item{index}")),
                    title: String::new(),
                    locked: false,
                })
                .collect(),
            app,
            reader: HashMap::new(),
        };
        let crawler = Crawler::new(Arc::new(upstream), &config());

        let first = crawler
            .chapter_content("7682836637625093182", 1, &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(first.content, "APP第1章");

        let second = crawler
            .chapter_content("7682836637625093182", 2, &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(second.content, "第二章");

        let preview = crawler
            .chapter_preview("7682836637625093182", &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(preview.chapters[0].title, "第1章");
        assert_eq!(preview.chapters[1].title, "第二章");
        assert_eq!(preview.chapters[2].title, "第三章");
    }

    #[tokio::test]
    async fn parsed_volume_header_and_empty_landing_slots_keep_indexes_aligned() {
        let directory = novel_fanqie_protocol::directory::parse(
            r#"{
              "data": {"chapterListWithVolume": [[
                {"title": "第一卷"},
                {"itemId": "item1", "title": ""},
                {"itemId": "item2", "title": ""},
                {"itemId": "item3", "title": ""}
              ]]}
            }"#,
        )
        .unwrap();
        assert_eq!(directory.len(), 3);
        assert_eq!(directory[0].index, 1);
        assert_eq!(directory[2].index, 3);

        let landing = novel_fanqie_protocol::landing::parse(
            r#"{
              "err_no": 0,
              "data": {"book_data": {
                "title": "书",
                "chapter_count": 3,
                "item_names": ["", "第二章", "第三章"],
                "first_chapters_content": ["", "<p>第二章</p>", "<p>第三章</p>"]
              }}
            }"#,
            "7682836637625093182",
        )
        .unwrap();
        assert_eq!(landing.first_chapters.len(), 3);
        assert!(landing.first_chapters[0].content.is_empty());

        let mut app = HashMap::new();
        app.insert(
            "item1".to_string(),
            AppChapter {
                title: String::new(),
                content: "APP第1章".to_string(),
                locked: false,
            },
        );
        let upstream = FakeUpstream {
            landing: LandingBook {
                title: landing.title,
                author: landing.author,
                intro: landing.intro,
                cover_url: landing.cover_url,
                word_count: landing.word_count,
                chapter_count: landing.chapter_count,
                serial_status: landing.serial_status,
                score: landing.score,
                category_tags: landing.category_tags,
                reading_count_text: landing.reading_count_text,
                first_chapters: landing
                    .first_chapters
                    .into_iter()
                    .map(|chapter| LandingChapter {
                        item_id: chapter.item_id,
                        title: chapter.title,
                        content: chapter.content,
                        locked: chapter.locked,
                    })
                    .collect(),
                item_names: landing.item_names,
            },
            directory: directory
                .into_iter()
                .map(|chapter| DirectoryChapter {
                    index: chapter.index,
                    item_id: chapter.item_id,
                    title: chapter.title,
                    locked: chapter.locked,
                })
                .collect(),
            app,
            reader: HashMap::new(),
        };
        let crawler = Crawler::new(Arc::new(upstream), &config());

        let first = crawler
            .chapter_content("7682836637625093182", 1, &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(first.content, "APP第1章");

        let second = crawler
            .chapter_content("7682836637625093182", 2, &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(second.content, "第二章");

        let preview = crawler
            .chapter_preview("7682836637625093182", &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(preview.chapters[0].index, 1);
        assert_eq!(preview.chapters[0].title, "第1章");
        assert_eq!(preview.chapters[1].index, 2);
        assert_eq!(preview.chapters[1].title, "第二章");
        assert_eq!(preview.chapters[2].index, 3);
        assert_eq!(preview.chapters[2].title, "第三章");
    }

    #[tokio::test]
    async fn download_uses_app_and_landing_fallbacks() {
        let (_fake, crawler) = fake_book();
        let result = crawler
            .download(
                DownloadInput {
                    book_id: "7682836637625093182".to_string(),
                    start_chapter: Some(1),
                    end_chapter: Some(3),
                },
                &CancelToken::new(),
                noop_progress(),
            )
            .await
            .unwrap();
        assert_eq!(result.total, 3);
        assert_eq!(result.downloaded, 3);
        assert_eq!(result.failed, 0);
        assert_eq!(result.chapters.len(), 3);
        assert!(result.content.starts_with(&"=".repeat(46)));
        assert!(result.content.contains("书名：测试书"));
        assert!(result.content.contains("字数：141.0 万字"));
        assert!(result.content.contains("【第1章 APP】"));
        assert!(result.content.contains("　　第一段\n\n　　第二段"));
        assert!(result.content.contains("由砚舟 · 番茄藏书导入"));
        assert_eq!(result.message, "下载完成，共 3 章");
    }

    #[tokio::test]
    async fn download_reports_partial_failures() {
        let mut upstream = FakeUpstream {
            landing: LandingBook {
                title: "书".to_string(),
                chapter_count: 2,
                ..Default::default()
            },
            directory: vec![
                DirectoryChapter {
                    index: 1,
                    item_id: Some("ok".to_string()),
                    title: "第一章".to_string(),
                    locked: false,
                },
                DirectoryChapter {
                    index: 2,
                    item_id: Some("missing".to_string()),
                    title: "第二章".to_string(),
                    locked: false,
                },
            ],
            app: HashMap::from([(
                "ok".to_string(),
                AppChapter {
                    title: "第一章".to_string(),
                    content: "有正文".to_string(),
                    locked: false,
                },
            )]),
            reader: HashMap::new(),
        };
        upstream.landing.first_chapters.clear();
        let crawler = Crawler::new(Arc::new(upstream), &config());
        let result = crawler
            .download(
                DownloadInput {
                    book_id: "7682836637625093182".to_string(),
                    start_chapter: None,
                    end_chapter: None,
                },
                &CancelToken::new(),
                noop_progress(),
            )
            .await
            .unwrap();
        assert_eq!(result.downloaded, 1);
        assert_eq!(result.failed, 1);
        assert_eq!(result.message, "已导出 1/2 章，1 章未获取");
    }

    #[tokio::test]
    async fn app_xhtml_is_parsed_before_reaching_the_ui() {
        let xhtml = format!(
            r#"<?xml version="1.0"?><html><h1 class="chapterTitle1"><blk>第11章 进士？</blk></h1><p class="content"><blk>四月过完了&amp;夏天来了</blk></p><p class="content"><blk>第二段{}正文</blk></p></html>"#,
            '\u{200b}'
        );
        let upstream = FakeUpstream {
            landing: LandingBook {
                title: "书".to_string(),
                chapter_count: 1,
                ..Default::default()
            },
            directory: vec![DirectoryChapter {
                index: 1,
                item_id: Some("item11".to_string()),
                title: "第11章 目录标题".to_string(),
                locked: true,
            }],
            app: HashMap::from([(
                "item11".to_string(),
                AppChapter {
                    title: String::new(),
                    content: xhtml,
                    locked: true,
                },
            )]),
            reader: HashMap::new(),
        };
        let crawler = Crawler::new(Arc::new(upstream), &config());
        let chapter = crawler
            .chapter_content("7682836637625093182", 1, &CancelToken::new())
            .await
            .unwrap();
        assert_eq!(chapter.title, "第11章 进士？");
        assert!(chapter.locked);
        assert_eq!(chapter.content, "四月过完了&夏天来了\n\n第二段正文");
        assert!(!chapter.content.contains('<'));

        let result = crawler
            .download(
                DownloadInput {
                    book_id: "7682836637625093182".to_string(),
                    start_chapter: None,
                    end_chapter: None,
                },
                &CancelToken::new(),
                noop_progress(),
            )
            .await
            .unwrap();
        assert_eq!(result.chapters[0].title, "第11章 进士？");
        assert!(result.chapters[0].content.starts_with("　　四月过完了"));
        assert!(!result.content.contains("<blk>"));
    }

    #[test]
    fn clean_paragraphs_strips_ideographic_spaces_and_blank_lines() {
        assert_eq!(
            clean_paragraphs("\u{3000}\u{3000}第一段\r\n\r\n　第二段\u{200b}"),
            vec!["第一段".to_string(), "第二段".to_string()]
        );
    }
}

