pub mod stt;
pub mod translate;
pub mod vision;

use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use crate::error::{BabelError, Result};

/// Build a reqwest client that bypasses system HTTP proxies for loopback URLs
/// (`127.0.0.1`, `localhost`, `[::1]`) so local llama-server / Ollama / LM Studio
/// always work reliably even when a VPN or corporate proxy is active.
pub(crate) fn build_http_client(base_url: &str, timeout_secs: u64) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(timeout_secs.max(5)));
    let lower = base_url.to_ascii_lowercase();
    if lower.contains("://127.0.0.1")
        || lower.contains("://localhost")
        || lower.contains("://[::1]")
    {
        builder = builder.no_proxy();
    }
    Ok(builder.build()?)
}

pub(crate) fn build_headers(
    api_key: &str,
    extra: &BTreeMap<String, String>,
) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    if !api_key.trim().is_empty() {
        let val = HeaderValue::from_str(&format!("Bearer {}", api_key.trim()))
            .map_err(|e| BabelError::Config(format!("invalid API key header: {e}")))?;
        headers.insert(reqwest::header::AUTHORIZATION, val);
    }
    for (k, v) in extra {
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|e| BabelError::Config(format!("invalid header name '{k}': {e}")))?;
        let val = HeaderValue::from_str(v)
            .map_err(|e| BabelError::Config(format!("invalid header value for '{k}': {e}")))?;
        headers.insert(name, val);
    }
    Ok(headers)
}

pub(crate) fn join_url(base: &str, suffix: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        suffix.trim_start_matches('/')
    )
}
