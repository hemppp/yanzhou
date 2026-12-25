//! In-memory download queue and job state machine.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::FutureExt;
use tokio::sync::Notify;

use crate::cache::{Clock, SystemClock};
use crate::error::{ErrorCode, FanqieError, FanqieResult};
use crate::types::{DownloadResult, JobError, JobProgress, JobStatus, ProgressSink, ProgressUpdate};

#[derive(Debug, Clone)]
pub struct JobRequest {
    pub book_id: String,
    pub start_chapter: Option<usize>,
    pub end_chapter: Option<usize>,
}

#[async_trait]
pub trait JobRunner: Send + Sync {
    async fn run(
        &self,
        request: JobRequest,
        cancel: CancelToken,
        progress: ProgressSink,
    ) -> FanqieResult<DownloadResult>;
}

struct CancelInner {
    canceled: std::sync::atomic::AtomicBool,
    notify: Notify,
}

#[derive(Clone)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(CancelInner {
                canceled: std::sync::atomic::AtomicBool::new(false),
                notify: Notify::new(),
            }),
        }
    }

    pub fn cancel(&self) {
        if !self
            .inner
            .canceled
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            // `notify_one` stores a permit if no waiter is registered yet,
            // closing the check/await race in `cancelled()`.
            self.inner.notify.notify_one();
            self.inner.notify.notify_waiters();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.canceled.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let notified = self.inner.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

pub struct JobManagerOptions {
    pub ttl: Duration,
    pub max_waiting: usize,
    pub max_results: usize,
    pub job_timeout: Duration,
    pub clock: Arc<dyn Clock>,
}

impl Default for JobManagerOptions {
    fn default() -> Self {
        Self {
            ttl: Duration::from_secs(30 * 60),
            max_waiting: 2,
            max_results: 3,
            job_timeout: Duration::from_secs(60 * 60),
            clock: Arc::new(SystemClock),
        }
    }
}

struct JobRecord {
    id: String,
    book_id: String,
    start_chapter: Option<usize>,
    end_chapter: Option<usize>,
    status: JobStatus,
    title: String,
    current: usize,
    total: usize,
    chapter_title: String,
    error: Option<JobError>,
    created_at: Instant,
    started_at: Option<Instant>,
    finished_at: Option<Instant>,
    finish_sequence: u64,
    cancel: Option<CancelToken>,
    result: Option<Arc<DownloadResult>>,
}

struct ManagerState {
    jobs: HashMap<String, JobRecord>,
    queue: VecDeque<String>,
    active_id: Option<String>,
    next_finish_sequence: u64,
}

struct ManagerInner {
    state: Mutex<ManagerState>,
    runner: Arc<dyn JobRunner>,
    options: JobManagerOptions,
}

#[derive(Clone)]
pub struct JobManager {
    inner: Arc<ManagerInner>,
}

impl JobManager {
    pub fn new(runner: Arc<dyn JobRunner>, options: JobManagerOptions) -> Self {
        Self {
            inner: Arc::new(ManagerInner {
                state: Mutex::new(ManagerState {
                    jobs: HashMap::new(),
                    queue: VecDeque::new(),
                    active_id: None,
                    next_finish_sequence: 0,
                }),
                runner,
                options,
            }),
        }
    }

    pub fn start_cleanup(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let manager = self.clone();
        handle.spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(60));
            ticker.tick().await;
            loop {
                ticker.tick().await;
                manager.cleanup();
            }
        });
    }

    pub fn enqueue(&self, request: JobRequest) -> FanqieResult<String> {
        self.cleanup();
        let id = uuid::Uuid::new_v4().to_string();
        {
            let mut state = self.lock_state();
            let waiting = state.queue.len();
            let queue_full = if state.active_id.is_some() {
                waiting >= self.inner.options.max_waiting
            } else {
                waiting >= self.inner.options.max_waiting.saturating_add(1)
            };
            if queue_full {
                return Err(FanqieError::new(
                    ErrorCode::Busy,
                    "下载队列已满，请稍后再试".to_string(),
                ));
            }
            let now = self.now();
            state.jobs.insert(
                id.clone(),
                JobRecord {
                    id: id.clone(),
                    book_id: request.book_id,
                    start_chapter: request.start_chapter,
                    end_chapter: request.end_chapter,
                    status: JobStatus::Queued,
                    title: String::new(),
                    current: 0,
                    total: 0,
                    chapter_title: String::new(),
                    error: None,
                    created_at: now,
                    started_at: None,
                    finished_at: None,
                    finish_sequence: 0,
                    cancel: None,
                    result: None,
                },
            );
            state.queue.push_back(id.clone());
        }
        self.spawn_pump();
        Ok(id)
    }

    pub fn get(&self, job_id: &str) -> Option<JobProgress> {
        self.cleanup();
        let state = self.lock_state();
        state.jobs.get(job_id).map(progress_of)
    }

    pub fn get_result(&self, job_id: &str) -> Option<Arc<DownloadResult>> {
        self.cleanup();
        let state = self.lock_state();
        let job = state.jobs.get(job_id)?;
        (job.status == JobStatus::Done)
            .then(|| job.result.clone())
            .flatten()
    }

    pub fn cancel(&self, job_id: &str) -> FanqieResult<()> {
        self.cleanup();
        let mut state = self.lock_state();
        let Some(status) = state.jobs.get(job_id).map(|job| job.status) else {
            return Err(FanqieError::new(
                ErrorCode::JobNotFound,
                "下载任务不存在或已过期",
            ));
        };
        match status {
            JobStatus::Done | JobStatus::Error => Ok(()),
            JobStatus::Queued => {
                state.queue.retain(|queued| queued != job_id);
                let now = self.now();
                if let Some(job) = state.jobs.get_mut(job_id) {
                    finish_error(job, ErrorCode::Canceled, "已取消", now);
                }
                Ok(())
            }
            JobStatus::Running => {
                if let Some(job) = state.jobs.get_mut(job_id) {
                    job.chapter_title = "正在取消…".to_string();
                    if let Some(token) = job.cancel.as_ref() {
                        token.cancel();
                    }
                }
                Ok(())
            }
        }
    }

    pub fn cleanup(&self) {
        let now = self.now();
        let Some(cutoff) = now.checked_sub(self.inner.options.ttl) else {
            return;
        };
        let mut state = self.lock_state();
        let expired: HashSet<String> = state
            .jobs
            .iter()
            .filter(|(_, job)| job.finished_at.is_some_and(|at| at < cutoff))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            state.jobs.remove(&id);
            state.queue.retain(|queued| queued != &id);
        }
    }

    fn spawn_pump(&self) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let manager = self.clone();
        handle.spawn(async move {
            manager.pump().await;
        });
    }

    async fn pump(&self) {
        loop {
            let Some((job_id, request, token, sink)) = self.take_next() else {
                return;
            };
            self.run_active(job_id, request, token, sink).await;
            // run_active clears active_id; loop immediately to start the next
            // queued job. A concurrent enqueue may already have started a pump;
            // take_next returns None in that case.
        }
    }

    fn take_next(&self) -> Option<(String, JobRequest, CancelToken, ProgressSink)> {
        let mut state = self.lock_state();
        if state.active_id.is_some() {
            return None;
        }
        loop {
            let job_id = state.queue.pop_front()?;
            let Some(job) = state.jobs.get_mut(&job_id) else {
                continue;
            };
            if job.status != JobStatus::Queued {
                continue;
            }
            let now = self.now();
            let (request, token, sink) = {
                job.status = JobStatus::Running;
                job.started_at = Some(now);
                job.error = None;
                job.chapter_title = "正在解析书籍…".to_string();
                let token = CancelToken::new();
                job.cancel = Some(token.clone());
                let request = JobRequest {
                    book_id: job.book_id.clone(),
                    start_chapter: job.start_chapter,
                    end_chapter: job.end_chapter,
                };
                let sink = self.progress_sink(job_id.clone());
                (request, token, sink)
            };
            state.active_id = Some(job_id.clone());
            return Some((job_id, request, token, sink));
        }
    }

    fn progress_sink(&self, job_id: String) -> ProgressSink {
        let inner = self.inner.clone();
        Arc::new(move |update: ProgressUpdate| {
            let mut state = inner
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(job) = state.jobs.get_mut(&job_id) else {
                return;
            };
            if job.status != JobStatus::Running {
                return;
            }
            if !update.title.is_empty() {
                job.title = update.title;
            }
            job.total = update.total;
            job.current = if job.total > 0 {
                update.current.min(job.total)
            } else {
                update.current
            };
            job.chapter_title = update.chapter_title;
        })
    }

    async fn run_active(
        &self,
        job_id: String,
        request: JobRequest,
        token: CancelToken,
        sink: ProgressSink,
    ) {
        let runner = self.inner.runner.clone();
        let job_timeout = self.inner.options.job_timeout;
        let runner_future =
            AssertUnwindSafe(runner.run(request, token.clone(), sink)).catch_unwind();
        let outcome = race(
            runner_future,
            tokio::time::sleep(job_timeout),
            token.cancelled(),
        )
        .await;

        let mut state = self.lock_state();
        let finish_sequence = state.next_finish_sequence;
        state.next_finish_sequence = state.next_finish_sequence.wrapping_add(1);
        let now = self.now();
        let Some(job) = state.jobs.get_mut(&job_id) else {
            state.active_id = None;
            return;
        };
        match outcome {
            Outcome::Timeout => {
                token.cancel();
                let message = timeout_message(job_timeout);
                finish_error(
                    job,
                    ErrorCode::JobTimeout,
                    &message,
                    now,
                );
            }
            Outcome::Canceled => {
                finish_error(job, ErrorCode::Canceled, "已取消", now);
            }
            Outcome::Panicked => {
                token.cancel();
                finish_error(job, ErrorCode::InternalError, "任务执行异常，已停止", now);
            }
            Outcome::Finished(result) => {
                if token.is_cancelled() {
                    finish_error(job, ErrorCode::Canceled, "已取消", now);
                } else {
                    match result {
                        Ok(download) => {
                            job.status = JobStatus::Done;
                            job.title = download.title.clone();
                            job.total = download.total;
                            job.current = download.total;
                            job.chapter_title.clear();
                            job.error = None;
                            job.finished_at = Some(now);
                            job.finish_sequence = finish_sequence;
                            job.result = Some(Arc::new(download));
                        }
                        Err(error) if error.code == ErrorCode::Canceled => {
                            finish_error(job, ErrorCode::Canceled, "已取消", now);
                        }
                        Err(error) => {
                            finish_error(job, error.code, &error.message, now);
                        }
                    }
                }
            }
        }
        if let Some(job) = state.jobs.get_mut(&job_id) {
            job.cancel = None;
        }
        state.active_id = None;
        prune_results(&mut state, self.inner.options.max_results);
    }

    fn now(&self) -> Instant {
        self.inner.options.clock.now()
    }

    fn lock_state(&self) -> MutexGuard<'_, ManagerState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

enum Outcome {
    Finished(FanqieResult<DownloadResult>),
    Panicked,
    Canceled,
    Timeout,
}

async fn race<F, T, C>(runner: F, timeout: T, cancel: C) -> Outcome
where
    F: Future<Output = Result<FanqieResult<DownloadResult>, Box<dyn std::any::Any + Send>>>,
    T: Future<Output = ()>,
    C: Future<Output = ()>,
{
    tokio::select! {
        biased;
        result = runner => match result {
            Ok(result) => Outcome::Finished(result),
            Err(_) => Outcome::Panicked,
        },
        _ = timeout => Outcome::Timeout,
        _ = cancel => Outcome::Canceled,
    }
}

fn progress_of(job: &JobRecord) -> JobProgress {
    JobProgress {
        job_id: job.id.clone(),
        book_id: job.book_id.clone(),
        title: job.title.clone(),
        status: job.status,
        current: job.current,
        total: job.total,
        chapter_title: job.chapter_title.clone(),
        error: job.error.clone(),
    }
}

fn finish_error(job: &mut JobRecord, code: ErrorCode, message: &str, now: Instant) {
    job.status = JobStatus::Error;
    job.error = Some(JobError {
        code: code.as_str().to_string(),
        message: message.to_string(),
    });
    job.chapter_title.clear();
    job.finished_at = Some(now);
    job.result = None;
}

fn timeout_message(timeout: Duration) -> String {
    let seconds = timeout.as_secs();
    let text = if seconds >= 60 {
        format!("{} 分钟", (seconds as f64 / 60.0).round() as u64)
    } else {
        format!("{} 秒", seconds.max(1))
    };
    format!("任务运行超过 {text}，已自动停止")
}

fn prune_results(state: &mut ManagerState, max_results: usize) {
    let mut completed: Vec<(String, Instant, u64)> = state
        .jobs
        .iter()
        .filter(|(_, job)| job.status == JobStatus::Done && job.result.is_some())
        .map(|(id, job)| {
            (
                id.clone(),
                job.finished_at.unwrap_or(job.created_at),
                job.finish_sequence,
            )
        })
        .collect();
    completed.sort_by_key(|(_, finished_at, sequence)| (*finished_at, *sequence));
    let remove_count = completed.len().saturating_sub(max_results.max(1));
    for (id, _, _) in completed.into_iter().take(remove_count) {
        if let Some(job) = state.jobs.get_mut(&id) {
            job.result = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;
    use crate::types::DownloadChapter;

    struct FakeClock {
        now: Mutex<Instant>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self {
                now: Mutex::new(Instant::now()),
            }
        }

        fn advance(&self, duration: Duration) {
            *self.now.lock().unwrap() += duration;
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            *self.now.lock().unwrap()
        }
    }

    struct ImmediateRunner {
        calls: AtomicUsize,
        hang_first: bool,
    }

    impl ImmediateRunner {
        fn new() -> Self {
            Self {
                calls: AtomicUsize::new(0),
                hang_first: false,
            }
        }

        fn hanging_first() -> Self {
            Self {
                calls: AtomicUsize::new(0),
                hang_first: true,
            }
        }
    }

    fn result_for(request: &JobRequest) -> DownloadResult {
        let total = request
            .end_chapter
            .unwrap_or(3)
            .saturating_sub(request.start_chapter.unwrap_or(1))
            + 1;
        DownloadResult {
            book_id: request.book_id.clone(),
            title: "书".to_string(),
            author: "作者".to_string(),
            intro: String::new(),
            cover_url: String::new(),
            source_url: String::new(),
            content: "正文".to_string(),
            chapters: (0..total)
                .map(|index| DownloadChapter {
                    title: format!("第{}章", index + 1),
                    content: "内容".to_string(),
                })
                .collect(),
            total,
            downloaded: total,
            failed: 0,
            message: format!("下载完成，共 {total} 章"),
        }
    }

    #[async_trait]
    impl JobRunner for ImmediateRunner {
        async fn run(
            &self,
            request: JobRequest,
            cancel: CancelToken,
            _progress: ProgressSink,
        ) -> FanqieResult<DownloadResult> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            if self.hang_first && call == 0 {
                std::future::pending::<()>().await;
            }
            if cancel.is_cancelled() {
                return Err(FanqieError::canceled());
            }
            Ok(result_for(&request))
        }
    }

    #[derive(Default)]
    struct PanicOnceRunner {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl JobRunner for PanicOnceRunner {
        async fn run(
            &self,
            request: JobRequest,
            _cancel: CancelToken,
            _progress: ProgressSink,
        ) -> FanqieResult<DownloadResult> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("runner panic");
            }
            Ok(result_for(&request))
        }
    }

    fn options() -> JobManagerOptions {
        JobManagerOptions {
            ttl: Duration::from_secs(60),
            max_waiting: 2,
            max_results: 3,
            job_timeout: Duration::from_secs(10),
            clock: Arc::new(SystemClock),
        }
    }

    async fn wait_for<F>(mut predicate: F)
    where
        F: FnMut() -> bool,
    {
        for _ in 0..200 {
            if predicate() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("condition did not become true");
    }

    #[tokio::test]
    async fn queue_is_one_running_plus_two_waiting_and_fourth_is_busy() {
        let manager = JobManager::new(Arc::new(ImmediateRunner::hanging_first()), options());
        let mut job_ids = Vec::new();
        for index in 0..3 {
            job_ids.push(
                manager
                    .enqueue(JobRequest {
                        book_id: format!("76828366376250931{index:02}"),
                        start_chapter: None,
                        end_chapter: None,
                    })
                    .unwrap(),
            );
        }
        let error = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093199".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Busy);
        assert_eq!(error.message, "下载队列已满，请稍后再试");
        for job_id in &job_ids {
            assert!(!error.message.contains(job_id));
        }
        assert!(!error.message.contains("7682836637625093"));
    }

    #[tokio::test]
    async fn cancel_queued_and_running_jobs() {
        let manager = JobManager::new(Arc::new(ImmediateRunner::hanging_first()), options());
        let running = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093101".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap();
        let queued = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093102".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap();
        manager.cancel(&queued).unwrap();
        assert_eq!(
            manager.get(&queued).unwrap().error.unwrap().code,
            "CANCELED"
        );
        manager.cancel(&running).unwrap();
        wait_for(|| {
            manager
                .get(&running)
                .is_some_and(|progress| progress.status == JobStatus::Error)
        })
        .await;
        assert_eq!(
            manager.get(&running).unwrap().error.unwrap().code,
            "CANCELED"
        );
    }

    #[tokio::test]
    async fn panicking_runner_is_isolated_and_queue_continues() {
        let manager = JobManager::new(Arc::new(PanicOnceRunner::default()), options());
        let first = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093101".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap();
        let second = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093102".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap();
        wait_for(|| {
            manager
                .get(&first)
                .is_some_and(|progress| progress.status == JobStatus::Error)
                && manager
                    .get(&second)
                    .is_some_and(|progress| progress.status == JobStatus::Done)
        })
        .await;
        assert_eq!(
            manager.get(&first).unwrap().error.unwrap().code,
            "INTERNAL_ERROR"
        );
    }

    #[tokio::test]
    async fn timeout_wins_over_cancel_when_both_are_ready() {
        let outcome = race(
            std::future::pending::<
                Result<FanqieResult<DownloadResult>, Box<dyn std::any::Any + Send>>,
            >(),
            std::future::ready(()),
            std::future::ready(()),
        )
        .await;
        assert!(matches!(outcome, Outcome::Timeout));
    }

    #[tokio::test]
    async fn hanging_runner_times_out_and_queue_continues() {
        let manager = JobManager::new(
            Arc::new(ImmediateRunner::hanging_first()),
            JobManagerOptions {
                job_timeout: Duration::from_millis(80),
                ..options()
            },
        );
        let first = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093101".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap();
        let second = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093102".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap();
        wait_for(|| {
            manager
                .get(&first)
                .is_some_and(|progress| progress.status == JobStatus::Error)
                && manager
                    .get(&second)
                    .is_some_and(|progress| progress.status == JobStatus::Done)
        })
        .await;
        assert_eq!(
            manager.get(&first).unwrap().error.unwrap().code,
            "JOB_TIMEOUT"
        );
    }

    #[tokio::test]
    async fn results_are_capped_and_oldest_result_is_pruned() {
        let manager = JobManager::new(Arc::new(ImmediateRunner::new()), options());
        let mut ids = Vec::new();
        for index in 0..4 {
            let id = manager
                .enqueue(JobRequest {
                    book_id: format!("76828366376250931{index:02}"),
                    start_chapter: None,
                    end_chapter: None,
                })
                .unwrap();
            ids.push(id);
            wait_for(|| {
                manager
                    .get(ids.last().unwrap())
                    .is_some_and(|progress| progress.status == JobStatus::Done)
            })
            .await;
        }
        assert!(manager.get_result(&ids[0]).is_none());
        for id in &ids[1..] {
            assert!(manager.get_result(id).is_some());
        }
    }

    #[tokio::test]
    async fn finished_jobs_expire_after_ttl() {
        let clock = Arc::new(FakeClock::new());
        let manager = JobManager::new(
            Arc::new(ImmediateRunner::new()),
            JobManagerOptions {
                ttl: Duration::from_secs(60),
                clock: clock.clone(),
                ..options()
            },
        );
        let id = manager
            .enqueue(JobRequest {
                book_id: "7682836637625093101".to_string(),
                start_chapter: None,
                end_chapter: None,
            })
            .unwrap();
        wait_for(|| {
            manager
                .get(&id)
                .is_some_and(|progress| progress.status == JobStatus::Done)
        })
        .await;
        clock.advance(Duration::from_secs(61));
        assert!(manager.get(&id).is_none());
    }
}

