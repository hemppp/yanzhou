//! Built-in Fanqie (番茄小说) module for the Rust server.
//!
//! The public HTTP surface is mounted under `/api/fanqie/*`. It deliberately
//! does not depend on the Bun plugin host.

pub mod cache;
pub mod config;
pub mod crawler;
pub mod error;
pub mod html;
pub mod jobs;
pub mod parser;
pub mod protocol;
pub mod routes;
pub mod security;
pub mod types;

use std::sync::Arc;

use axum::Router;

pub use config::FanqieConfig;
pub use crawler::{Crawler, FanqieUpstream};
pub use error::{ErrorCode, FanqieError, FanqieResult};
pub use jobs::{CancelToken, JobManager, JobManagerOptions, JobRequest, JobRunner};
pub use protocol::ProtocolUpstream;
pub use types::*;

struct FanqieStateInner {
    config: FanqieConfig,
    crawler: Arc<Crawler>,
    jobs: Arc<JobManager>,
}

/// Cloneable router state.
#[derive(Clone)]
pub struct FanqieState {
    inner: Arc<FanqieStateInner>,
}

impl FanqieState {
    pub fn new(config: FanqieConfig, upstream: Arc<dyn FanqieUpstream>) -> Self {
        let crawler = Arc::new(Crawler::new(upstream, &config));
        let jobs = JobManager::new(
            crawler.clone(),
            JobManagerOptions {
                ttl: config.job_result_ttl,
                max_waiting: 2,
                max_results: 3,
                job_timeout: config.job_timeout,
                clock: Arc::new(cache::SystemClock),
            },
        );
        jobs.start_cleanup();
        Self {
            inner: Arc::new(FanqieStateInner {
                config,
                crawler,
                jobs: Arc::new(jobs),
            }),
        }
    }

    /// Build the module state from the server configuration.
    ///
    /// Returns `Ok(None)` when `FANQIE_DISABLE=1`, so callers can skip
    /// mounting the routes without constructing the protocol client.
    pub fn from_config(config: &novel_core::Config) -> FanqieResult<Option<Self>> {
        let fanqie_config = FanqieConfig::from_app(config);
        if fanqie_config.disabled {
            return Ok(None);
        }
        let upstream = ProtocolUpstream::new(
            fanqie_config.device_cache_path.clone(),
            fanqie_config.app_timeout(),
            fanqie_config.app_interval,
        )?;
        Ok(Some(Self::new(fanqie_config, Arc::new(upstream))))
    }

    pub fn config(&self) -> &FanqieConfig {
        &self.inner.config
    }

    pub fn crawler(&self) -> &Arc<Crawler> {
        &self.inner.crawler
    }

    pub fn jobs(&self) -> &Arc<JobManager> {
        &self.inner.jobs
    }

    pub fn cancel_token(&self) -> CancelToken {
        CancelToken::new()
    }
}

/// Mount all `/api/fanqie/*` routes.
///
/// `FANQIE_DISABLE=1` produces an empty router so the server's `/api/{*path}`
/// fallback returns the normal 404 JSON.
pub fn router(state: FanqieState) -> Router {
    if state.config().disabled {
        return Router::new();
    }
    routes::router(state)
}

