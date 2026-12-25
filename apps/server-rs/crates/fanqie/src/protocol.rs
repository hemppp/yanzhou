//! Adapter from `novel-fanqie-protocol` to the business orchestration traits.

use std::collections::HashMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::FutureExt;

use crate::crawler::{
    AppBatchSink, AppChapter, DirectoryChapter, FanqieUpstream, LandingBook, LandingChapter,
    ReaderChapter,
};
use crate::error::{ErrorCode, FanqieError, FanqieResult};
use crate::jobs::CancelToken;
use crate::parser::{SharePage, SharePageFetcher};

pub struct ProtocolUpstream {
    app: novel_fanqie_protocol::app_api::AppApi,
}

impl ProtocolUpstream {
    pub fn new(
        device_cache_path: PathBuf,
        app_timeout: Duration,
        app_interval: Duration,
    ) -> FanqieResult<Self> {
        let timeout = if app_timeout.is_zero() {
            Duration::from_millis(1)
        } else {
            app_timeout
        };
        let app = novel_fanqie_protocol::app_api::AppApi::new(
            device_cache_path,
            timeout,
            app_interval,
        )
        .map_err(map_protocol_error)?;
        Ok(Self { app })
    }
}

#[async_trait]
impl SharePageFetcher for ProtocolUpstream {
    async fn fetch_following_redirects(
        &self,
        url: &str,
        timeout: Duration,
        _max_redirects: usize,
    ) -> FanqieResult<SharePage> {
        let client = http_client(timeout)?;
        let followed = guard(
            client.get_text_following(url, novel_fanqie_protocol::http::UserAgent::Mobile),
        )
        .await?;
        Ok(SharePage {
            final_url: followed.final_url,
            history: followed.history,
            text: followed.text,
        })
    }

    async fn fetch_text(
        &self,
        url: &str,
        desktop: bool,
        timeout: Duration,
    ) -> FanqieResult<SharePage> {
        let client = http_client(timeout)?;
        let ua = if desktop {
            novel_fanqie_protocol::http::UserAgent::Desktop
        } else {
            novel_fanqie_protocol::http::UserAgent::Mobile
        };
        let followed = guard(client.get_text_following(url, ua)).await?;
        Ok(SharePage {
            final_url: followed.final_url,
            history: followed.history,
            text: followed.text,
        })
    }
}

#[async_trait]
impl FanqieUpstream for ProtocolUpstream {
    async fn fetch_landing(
        &self,
        book_id: &str,
        timeout: Duration,
    ) -> FanqieResult<LandingBook> {
        let client = http_client(timeout)?;
        let landing =
            guard(novel_fanqie_protocol::landing::fetch(&client, book_id)).await?;
        Ok(LandingBook {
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
        })
    }

    async fn fetch_directory(
        &self,
        book_id: &str,
        timeout: Duration,
    ) -> FanqieResult<Vec<DirectoryChapter>> {
        let client = http_client(timeout)?;
        let chapters =
            guard(novel_fanqie_protocol::directory::fetch(&client, book_id)).await?;
        Ok(chapters
            .into_iter()
            .map(|chapter| DirectoryChapter {
                index: chapter.index,
                item_id: chapter.item_id,
                title: chapter.title,
                locked: chapter.locked,
            })
            .collect())
    }

    async fn fetch_reader(
        &self,
        item_id: &str,
        timeout: Duration,
    ) -> FanqieResult<ReaderChapter> {
        let client = http_client(timeout)?;
        let chapter = guard(novel_fanqie_protocol::reader::fetch(&client, item_id)).await?;
        Ok(ReaderChapter {
            title: chapter.title,
            content: chapter.content,
            locked: chapter.locked,
        })
    }

    async fn fetch_app_chapters(
        &self,
        book_id: &str,
        item_ids: &[String],
        max_rounds: usize,
        _timeout: Duration,
        cancel: CancelToken,
        on_batch: Option<AppBatchSink>,
    ) -> FanqieResult<HashMap<String, AppChapter>> {
        let callback =
            on_batch.map(|sink| -> novel_fanqie_protocol::app_api::AppBatchCallback {
                Arc::new(move |ids: &[String], content: &HashMap<String, String>| {
                    let batch: HashMap<String, AppChapter> = content
                        .iter()
                        .map(|(item_id, content)| {
                            (
                                item_id.clone(),
                                AppChapter {
                                    title: String::new(),
                                    content: content.clone(),
                                    locked: false,
                                },
                            )
                        })
                        .collect();
                    sink(ids, &batch);
                })
            });
        let future = guard(self.app.fetch_chapters_with_options(
            book_id,
            item_ids,
            max_rounds,
            callback,
        ));
        let raw = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(FanqieError::canceled()),
            result = future => result?,
        };
        Ok(raw
            .into_iter()
            .map(|(item_id, content)| {
                (
                    item_id,
                    AppChapter {
                        title: String::new(),
                        content,
                        locked: false,
                    },
                )
            })
            .collect())
    }
}

fn http_client(timeout: Duration) -> FanqieResult<novel_fanqie_protocol::http::HttpClient> {
    novel_fanqie_protocol::http::HttpClient::new(timeout).map_err(map_protocol_error)
}

async fn guard<T>(
    future: impl Future<Output = Result<T, novel_fanqie_protocol::ProtocolError>>,
) -> FanqieResult<T> {
    match AssertUnwindSafe(future).catch_unwind().await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(map_protocol_error(error)),
        Err(payload) => Err(FanqieError::upstream(format!(
            "番茄协议层调用失败：{}",
            panic_message(payload)
        ))),
    }
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "协议实现未完成".to_string()
    }
}

fn map_protocol_error(error: novel_fanqie_protocol::ProtocolError) -> FanqieError {
    use novel_fanqie_protocol::ProtocolError;
    match error {
        ProtocolError::InvalidInput(message) => FanqieError::invalid_input(message),
        ProtocolError::BookNotFound => FanqieError::book_not_found(),
        ProtocolError::CaptchaRequired => FanqieError::new(
            ErrorCode::CaptchaRequired,
            "触发番茄风控验证码，请稍后重试（不会自动更换设备硬闯）",
        ),
        ProtocolError::RateLimited => FanqieError::new(
            ErrorCode::RateLimited,
            "请求过于频繁，请稍后重试",
        ),
        ProtocolError::Timeout => FanqieError::timeout("上游请求超时"),
        ProtocolError::Upstream(message) => FanqieError::upstream(message),
        ProtocolError::EmptyResponse(message) => FanqieError::new(
            ErrorCode::RateLimited,
            if message.is_empty() {
                "上游暂时返回空响应，请稍后重试".to_string()
            } else {
                format!("上游返回空响应（{message}），请稍后重试")
            },
        ),
        ProtocolError::KeyInvalid => {
            FanqieError::upstream("正文密钥无效，请稍后重试")
        }
        ProtocolError::FontUncovered => {
            FanqieError::upstream("字体映射未覆盖部分字符，可能是字体已更新")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upstream_receives_configured_interval() {
        let upstream = ProtocolUpstream::new(
            PathBuf::from("data/fanqie-device.json"),
            Duration::from_secs(30),
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(upstream.app.batch_interval(), Duration::from_secs(1));
        assert_eq!(upstream.app.timeout(), Duration::from_secs(30));
    }
}

