use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use novel_fanqie::crawler::{
    AppBatchSink, AppChapter, DirectoryChapter, FanqieUpstream, LandingBook, LandingChapter,
    ReaderChapter,
};
use novel_fanqie::parser::{SharePage, SharePageFetcher};
use novel_fanqie::{CancelToken, FanqieConfig, FanqieState};
use serde_json::{json, Value};
use tower::ServiceExt;

#[derive(Clone, Default)]
struct FakeUpstream {
    landing: LandingBook,
    directory: Vec<DirectoryChapter>,
    app: HashMap<String, AppChapter>,
    reader: HashMap<String, ReaderChapter>,
    landing_delay: Duration,
    app_delay: Duration,
    app_rounds: Arc<Mutex<Vec<usize>>>,
    app_empty_first: bool,
}

#[async_trait]
impl SharePageFetcher for FakeUpstream {
    async fn fetch_following_redirects(
        &self,
        _url: &str,
        _timeout: Duration,
        _max_redirects: usize,
    ) -> novel_fanqie::FanqieResult<SharePage> {
        Ok(SharePage::default())
    }

    async fn fetch_text(
        &self,
        _url: &str,
        _desktop: bool,
        _timeout: Duration,
    ) -> novel_fanqie::FanqieResult<SharePage> {
        Ok(SharePage::default())
    }
}

#[async_trait]
impl FanqieUpstream for FakeUpstream {
    async fn fetch_landing(
        &self,
        _book_id: &str,
        _timeout: Duration,
    ) -> novel_fanqie::FanqieResult<LandingBook> {
        if !self.landing_delay.is_zero() {
            tokio::time::sleep(self.landing_delay).await;
        }
        Ok(self.landing.clone())
    }

    async fn fetch_directory(
        &self,
        _book_id: &str,
        _timeout: Duration,
    ) -> novel_fanqie::FanqieResult<Vec<DirectoryChapter>> {
        Ok(self.directory.clone())
    }

    async fn fetch_reader(
        &self,
        item_id: &str,
        _timeout: Duration,
    ) -> novel_fanqie::FanqieResult<ReaderChapter> {
        self.reader
            .get(item_id)
            .cloned()
            .ok_or_else(|| novel_fanqie::FanqieError::upstream("空正文"))
    }

    async fn fetch_app_chapters(
        &self,
        _book_id: &str,
        item_ids: &[String],
        max_rounds: usize,
        _timeout: Duration,
        _cancel: CancelToken,
        on_batch: Option<AppBatchSink>,
    ) -> novel_fanqie::FanqieResult<HashMap<String, AppChapter>> {
        self.app_rounds.lock().unwrap().push(max_rounds);
        if !self.app_delay.is_zero() {
            tokio::time::sleep(self.app_delay).await;
        }
        if self.app_empty_first && max_rounds <= 1 {
            return Ok(HashMap::new());
        }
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

fn fake_upstream() -> FakeUpstream {
    FakeUpstream {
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
                    title: "第1章".to_string(),
                    content: "第一章".to_string(),
                    locked: false,
                },
                LandingChapter {
                    item_id: Some("item2".to_string()),
                    title: "第2章".to_string(),
                    content: String::new(),
                    locked: true,
                },
                LandingChapter {
                    item_id: None,
                    title: "第3章".to_string(),
                    content: "第三章".to_string(),
                    locked: false,
                },
            ],
            item_names: vec![
                "第1章".to_string(),
                "第2章".to_string(),
                "第3章".to_string(),
            ],
        },
        directory: vec![
            DirectoryChapter {
                index: 1,
                item_id: Some("item1".to_string()),
                title: "第1章".to_string(),
                locked: false,
            },
            DirectoryChapter {
                index: 2,
                item_id: Some("item2".to_string()),
                title: String::new(),
                locked: true,
            },
            DirectoryChapter {
                index: 3,
                item_id: None,
                title: "第3章".to_string(),
                locked: false,
            },
        ],
        app: HashMap::from([
            (
                "item1".to_string(),
                AppChapter {
                    title: "第1章 APP".to_string(),
                    content: "第一章 APP".to_string(),
                    locked: false,
                },
            ),
            (
                "item2".to_string(),
                AppChapter {
                    title: "第2章 APP".to_string(),
                    content: r#"<html><h1 class="chapterTitle1"><blk>第2章 APP</blk></h1><p class="content"><blk>第二章 APP</blk></p></html>"#.to_string(),
                    locked: true,
                },
            ),
        ]),
        reader: HashMap::new(),
        landing_delay: Duration::ZERO,
        app_delay: Duration::ZERO,
        app_rounds: Arc::new(Mutex::new(Vec::new())),
        app_empty_first: false,
    }
}

fn app(upstream: FakeUpstream) -> axum::Router {
    app_with_config(FanqieConfig::default(), upstream)
}

fn app_with_config(config: FanqieConfig, upstream: FakeUpstream) -> axum::Router {
    novel_fanqie::router(FanqieState::new(config, Arc::new(upstream)))
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn post_json(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn post_raw(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn health_and_cache_control() {
    let response = app(fake_upstream())
        .oneshot(get("/api/fanqie/health"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(body_json(response).await, json!({ "data": { "ok": true } }));
}

#[tokio::test]
async fn parse_returns_metadata_contract() {
    let response = app(fake_upstream())
        .oneshot(post_json(
            "/api/fanqie/parse",
            json!({ "input": "7682836637625093182" }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    let data = &value["data"];
    assert_eq!(data["bookId"], "7682836637625093182");
    assert_eq!(data["title"], "测试书");
    assert_eq!(data["chapterCount"], 3);
    assert_eq!(data["chapterTitles"].as_array().unwrap().len(), 3);
    assert_eq!(
        data["sourceUrl"],
        "https://fanqienovel.com/page/7682836637625093182"
    );
}

#[tokio::test]
async fn chapters_hide_item_ids_and_fill_empty_titles() {
    let response = app(fake_upstream())
        .oneshot(get("/api/fanqie/chapters?bookId=7682836637625093182"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    assert!(!value.to_string().contains("itemId"));
    let chapters = value["data"]["chapters"].as_array().unwrap();
    assert_eq!(chapters.len(), 3);
    assert_eq!(chapters[1]["index"], 2);
    assert_eq!(chapters[1]["title"], "第2章");
    assert_eq!(chapters[1]["locked"], true);
}

#[tokio::test]
async fn empty_landing_cache_does_not_shift_chapter_indexes() {
    let mut upstream = fake_upstream();
    upstream.landing.first_chapters = vec![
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
    ];
    upstream.landing.item_names = vec![
        String::new(),
        "第二章".to_string(),
        "第三章".to_string(),
    ];
    upstream.directory = (1..=3)
        .map(|index| DirectoryChapter {
            index,
            item_id: Some(format!("item{index}")),
            title: String::new(),
            locked: false,
        })
        .collect();
    upstream.app.insert(
        "item1".to_string(),
        AppChapter {
            title: String::new(),
            content: "APP第1章".to_string(),
            locked: false,
        },
    );
    let router = app(upstream);

    let response = router
        .clone()
        .oneshot(get("/api/fanqie/chapters?bookId=7682836637625093182"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    let chapters = value["data"]["chapters"].as_array().unwrap();
    assert_eq!(chapters[0]["index"], 1);
    assert_eq!(chapters[0]["title"], "第1章");
    assert_eq!(chapters[1]["index"], 2);
    assert_eq!(chapters[1]["title"], "第二章");
    assert_eq!(chapters[2]["index"], 3);
    assert_eq!(chapters[2]["title"], "第三章");

    let response = router
        .clone()
        .oneshot(get(
            "/api/fanqie/chapter?bookId=7682836637625093182&index=1",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    assert_eq!(value["data"]["content"], "APP第1章");

    let response = router
        .oneshot(get(
            "/api/fanqie/chapter?bookId=7682836637625093182&index=2",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    assert_eq!(value["data"]["content"], "第二章");
}

#[tokio::test]
async fn chapter_returns_locked_content_and_range_error() {
    let router = app(fake_upstream());
    let response = router
        .clone()
        .oneshot(get(
            "/api/fanqie/chapter?bookId=7682836637625093182&index=2",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    assert_eq!(value["data"]["locked"], true);
    assert_eq!(value["data"]["title"], "第2章 APP");
    assert_eq!(value["data"]["content"], "第二章 APP");
    assert!(!value["data"]["content"].as_str().unwrap().contains('<'));

    let response = router
        .oneshot(get(
            "/api/fanqie/chapter?bookId=7682836637625093182&index=9",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let value = body_json(response).await;
    assert_eq!(value["error"]["code"], "INVALID_RANGE");
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("共 3 章"));
}

#[tokio::test]
async fn download_result_flows_through_the_queue() {
    let router = app(fake_upstream());
    let response = router
        .clone()
        .oneshot(post_json(
            "/api/fanqie/download",
            json!({ "bookId": "7682836637625093182", "startChapter": 1, "endChapter": 3 }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    let job_id = value["data"]["jobId"].as_str().unwrap().to_string();

    for _ in 0..100 {
        let response = router
            .clone()
            .oneshot(get(&format!("/api/fanqie/progress/{job_id}")))
            .await
            .unwrap();
        let value = body_json(response).await;
        if value["data"]["status"] == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let response = router
        .oneshot(get(&format!("/api/fanqie/result/{job_id}")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    assert_eq!(value["data"]["jobId"], job_id);
    assert_eq!(value["data"]["downloaded"], 3);
    assert_eq!(value["data"]["failed"], 0);
    assert!(value["data"]["content"]
        .as_str()
        .unwrap()
        .contains("由砚舟 · 番茄藏书导入"));
}

#[tokio::test]
async fn single_chapter_download_uses_three_app_rounds_before_falling_back() {
    let mut upstream = fake_upstream();
    upstream.landing.first_chapters[0].content.clear();
    upstream.app_empty_first = true;
    let rounds = upstream.app_rounds.clone();
    let router = app(upstream);

    let response = router
        .clone()
        .oneshot(get(
            "/api/fanqie/chapter?bookId=7682836637625093182&index=1",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(*rounds.lock().unwrap(), vec![1]);
    rounds.lock().unwrap().clear();

    let response = router
        .clone()
        .oneshot(post_json(
            "/api/fanqie/download",
            json!({
                "bookId": "7682836637625093182",
                "startChapter": 1,
                "endChapter": 1
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let job_id = body_json(response).await["data"]["jobId"]
        .as_str()
        .unwrap()
        .to_string();

    for _ in 0..100 {
        let response = router
            .clone()
            .oneshot(get(&format!("/api/fanqie/progress/{job_id}")))
            .await
            .unwrap();
        let value = body_json(response).await;
        if value["data"]["status"] == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let response = router
        .oneshot(get(&format!("/api/fanqie/result/{job_id}")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    assert_eq!(value["data"]["downloaded"], 1);
    assert!(value["data"]["chapters"][0]["content"]
        .as_str()
        .unwrap()
        .contains("第一章 APP"));
    assert_eq!(*rounds.lock().unwrap(), vec![3]);
}

#[tokio::test]
async fn download_range_is_validated_before_enqueue() {
    let response = app(fake_upstream())
        .oneshot(post_json(
            "/api/fanqie/download",
            json!({ "bookId": "7682836637625093182", "startChapter": 4 }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let value = body_json(response).await;
    assert_eq!(value["error"]["code"], "INVALID_RANGE");
    assert_eq!(
        value["error"]["message"],
        "起始章节超出范围（共 3 章）"
    );
}

#[tokio::test]
async fn oversized_body_gets_413() {
    let body = json!({ "input": "x".repeat(70 * 1024) });
    let response = app(fake_upstream())
        .oneshot(post_json("/api/fanqie/parse", body))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn invalid_json_body_returns_invalid_input() {
    let response = app(fake_upstream())
        .oneshot(post_raw("/api/fanqie/download", "{not valid json"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let value = body_json(response).await;
    assert_eq!(value["error"]["code"], "INVALID_INPUT");
    assert_eq!(value["error"]["message"], "请求体不是合法 JSON");
}

#[tokio::test]
async fn download_accepts_25_digit_string_but_rejects_lossy_number() {
    let router = app(fake_upstream());
    let response = router
        .clone()
        .oneshot(post_raw(
            "/api/fanqie/download",
            r#"{"bookId":"1234567890123456789012345"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .oneshot(post_raw(
            "/api/fanqie/download",
            r#"{"bookId":1234567890123456789012345}"#,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let value = body_json(response).await;
    assert_eq!(value["error"]["code"], "INVALID_INPUT");
}

#[tokio::test]
async fn route_timeout_maps_to_504() {
    let mut upstream = fake_upstream();
    upstream.landing_delay = Duration::from_millis(200);
    let config = FanqieConfig {
        parse_timeout: Duration::from_millis(30),
        ..FanqieConfig::default()
    };
    let response = app_with_config(config, upstream)
        .oneshot(post_json(
            "/api/fanqie/parse",
            json!({ "input": "7682836637625093182" }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    let value = body_json(response).await;
    assert_eq!(value["error"]["code"], "UPSTREAM_TIMEOUT");
    assert_eq!(value["error"]["message"], "解析超时，请稍后重试");
}

#[tokio::test]
async fn fourth_download_is_busy() {
    let mut upstream = fake_upstream();
    upstream.app_delay = Duration::from_millis(300);
    let router = app(upstream);
    let mut statuses = Vec::new();
    for _ in 0..4 {
        let response = router
            .clone()
            .oneshot(post_json(
                "/api/fanqie/download",
                json!({ "bookId": "7682836637625093182" }),
            ))
            .await
            .unwrap();
        statuses.push(response.status());
    }
    assert_eq!(statuses[0], StatusCode::OK);
    assert_eq!(statuses[1], StatusCode::OK);
    assert_eq!(statuses[2], StatusCode::OK);
    assert_eq!(statuses[3], StatusCode::TOO_MANY_REQUESTS);
}

