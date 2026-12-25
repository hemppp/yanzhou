//! Runtime configuration and route-level limits.

use std::env;
use std::path::PathBuf;
use std::time::Duration;

use novel_core::Config;

#[derive(Debug, Clone)]
pub struct FanqieConfig {
    pub disabled: bool,
    /// Delay between APP content batches.
    pub app_interval: Duration,
    /// Timeout for ordinary page/metadata requests outside a download task.
    pub page_timeout: Duration,
    /// Timeout for upstream calls inside a download task.
    pub download_timeout: Duration,
    /// Hard limit for one running download job.
    pub job_timeout: Duration,
    /// Directory of the SQLite database; used for the device cache fallback.
    pub data_dir: PathBuf,
    pub device_cache_path: PathBuf,

    pub parse_timeout: Duration,
    pub chapters_timeout: Duration,
    pub chapter_timeout: Duration,
    pub precheck_timeout: Duration,

    pub metadata_ttl: Duration,
    pub preview_ttl: Duration,
    pub content_ttl: Duration,
    pub job_result_ttl: Duration,
}

impl Default for FanqieConfig {
    fn default() -> Self {
        let data_dir = PathBuf::from("data");
        Self {
            disabled: false,
            app_interval: Duration::from_secs(6),
            page_timeout: Duration::from_secs(20),
            download_timeout: Duration::from_secs(30),
            job_timeout: Duration::from_secs(60 * 60),
            device_cache_path: data_dir.join("fanqie-device.json"),
            data_dir,
            parse_timeout: Duration::from_secs(40),
            chapters_timeout: Duration::from_secs(40),
            chapter_timeout: Duration::from_secs(25),
            precheck_timeout: Duration::from_secs(40),
            metadata_ttl: Duration::from_secs(10 * 60),
            preview_ttl: Duration::from_secs(5 * 60),
            content_ttl: Duration::from_secs(5 * 60),
            job_result_ttl: Duration::from_secs(30 * 60),
        }
    }
}

impl FanqieConfig {
    /// Derive the module configuration from the server config + environment.
    pub fn from_app(config: &Config) -> Self {
        let mut out = Self::default();
        out.disabled = env_flag("FANQIE_DISABLE");
        out.app_interval = app_interval_from(env::var("FANQIE_APP_INTERVAL").ok().as_deref());
        let download_timeout = env_number("FANQIE_TIMEOUT", 30.0).max(10.0);
        out.download_timeout = Duration::from_secs_f64(download_timeout);
        out.page_timeout = Duration::from_secs_f64(20.0);
        out.job_timeout =
            Duration::from_secs_f64(env_number("FANQIE_JOB_TIMEOUT_SEC", 3600.0).max(60.0));

        let data_dir = config
            .db_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("data"));
        out.data_dir = data_dir.clone();
        out.device_cache_path = env::var("FANQIE_DEVICE_CACHE")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("fanqie-device.json"));
        out
    }

    pub fn app_timeout(&self) -> Duration {
        self.page_timeout.max(self.download_timeout)
    }
}

/// Parse `FANQIE_APP_INTERVAL`: seconds, default 6, lower bound 0.5.
fn app_interval_from(value: Option<&str>) -> Duration {
    let seconds = value
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(6.0)
        .max(0.5);
    Duration::from_secs_f64(seconds)
}

fn env_number(name: &str, fallback: f64) -> f64 {
    env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
}

fn env_flag(name: &str) -> bool {
    env::var(name)
        .map(|value| {
            let value = value.trim();
            value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_contract_sane() {
        let config = FanqieConfig::default();
        assert_eq!(config.app_interval, Duration::from_secs(6));
        assert_eq!(config.page_timeout, Duration::from_secs(20));
        assert_eq!(config.job_timeout, Duration::from_secs(3600));
        assert!(config.device_cache_path.ends_with("fanqie-device.json"));
    }

    #[test]
    fn app_interval_is_parsed_and_clamped() {
        assert_eq!(app_interval_from(Some("1")), Duration::from_secs(1));
        assert_eq!(app_interval_from(Some(" 2.5 ")), Duration::from_millis(2500));
        assert_eq!(app_interval_from(Some("0.1")), Duration::from_millis(500));
        assert_eq!(app_interval_from(Some("-4")), Duration::from_millis(500));
        assert_eq!(app_interval_from(Some("abc")), Duration::from_secs(6));
        assert_eq!(app_interval_from(Some("NaN")), Duration::from_secs(6));
        assert_eq!(app_interval_from(None), Duration::from_secs(6));
    }
}

