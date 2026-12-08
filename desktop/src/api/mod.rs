pub mod auth;
pub mod catalog;
pub mod hls_crypto;
pub mod oauth_login;
pub mod oauth_stream;
pub mod stream;
pub mod users;
pub mod discover; // [discover]
// [library] Playlist create / rename / delete / add-remove tracks / like.
pub mod playlists_edit;
pub mod lyrics; // [audio]
pub mod smart_radio; // [smart-radio]
pub mod ytmusic; // [ytm-search]
pub mod adblock; // [native-adblock]

use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};
use reqwest::{Client, Method, StatusCode};
use serde::de::DeserializeOwned;
use tokio::sync::{Mutex, RwLock};

use crate::config::{normalize_oauth_api_host, normalize_oauth_token, NetworkProxyMode};

pub const SC_BASE_URL: &str = "https://soundcloud.com";
pub const SC_API_V2: &str = "https://api-v2.soundcloud.com";
pub const MOTLY_AUTH_API_HOST: &str = "https://motlysuana.org";
pub const FALLBACK_OAUTH_API_HOSTS: &[&str] = &[
    "https://api.scdinternal.site",
    "https://api.scnative.space",
];
pub const SC_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const CLIENT_ID_MIN_REFRESH: Duration = Duration::from_secs(30);

/// Applies the selected proxy policy to a reqwest builder.
pub fn configure_http_proxy(
    builder: reqwest::ClientBuilder,
    mode: NetworkProxyMode,
    proxy_url: &str,
) -> Result<reqwest::ClientBuilder, String> {
    match mode {
        // reqwest's system-proxy feature reads native Windows/macOS proxy settings
        // and the standard HTTP_PROXY / HTTPS_PROXY / ALL_PROXY environment variables.
        NetworkProxyMode::System => Ok(builder),
        NetworkProxyMode::Direct => Ok(builder.no_proxy()),
        NetworkProxyMode::Manual => {
            let raw = proxy_url.trim();
            if raw.is_empty() {
                return Err("Proxy address is empty".to_string());
            }
            let parsed = url::Url::parse(raw)
                .map_err(|e| format!("Invalid proxy address: {e}"))?;
            if !matches!(parsed.scheme(), "http" | "https" | "socks5") || parsed.host_str().is_none() {
                return Err("Proxy must use http://, https://, or socks5:// with a valid host".to_string());
            }
            let proxy = reqwest::Proxy::all(raw)
                .map_err(|e| format!("Invalid proxy configuration: {e}"))?;
            Ok(builder.proxy(proxy))
        }
    }
}

/// Builds a lightweight client for the Network Settings connection test.
pub fn build_proxy_test_client(
    mode: NetworkProxyMode,
    proxy_url: &str,
) -> Result<Client, String> {
    configure_http_proxy(Client::builder(), mode, proxy_url)?
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| format!("Failed to build proxy test client: {e}"))
}

/// Resolves the strict OAuth API host list for an active session so credentials from
/// `motlysuana.org` are never sent to fallback third-party hosts (and vice versa).
pub fn resolve_session_hosts(pinned_host: Option<&str>) -> &'static [&'static str] {
    match pinned_host.and_then(normalize_oauth_api_host).as_deref() {
        Some(MOTLY_AUTH_API_HOST) => &[MOTLY_AUTH_API_HOST],
        Some("https://api.scnative.space") => &[
            "https://api.scnative.space",
            "https://api.scdinternal.site",
        ],
        Some("https://api.scdinternal.site") | None | Some(_) => FALLBACK_OAUTH_API_HOSTS,
    }
}

/// Direct SoundCloud API v2 client supporting both `oauth_token` (direct api-v2 non-DRM HQ)
/// and one-click `oauth_session_id` (OAuth Allow flow via `motlysuana.org` or backup hosts).
#[derive(Clone)]
pub struct SoundCloudClient {
    pub(crate) http: Client,
    pub(crate) media_http: Client,
    pub(crate) no_redirect_http: Client,
    pub(crate) oauth_token: Arc<RwLock<Option<String>>>,
    pub(crate) oauth_session_id: Arc<RwLock<Option<String>>>,
    pub(crate) oauth_api_host: Arc<RwLock<Option<String>>>,
    pub(crate) client_id: Arc<RwLock<Option<String>>>,
    pub(crate) user_id: Arc<RwLock<Option<u64>>>,
    pub(crate) refresh_gate: Arc<Mutex<Option<Instant>>>,
}

impl SoundCloudClient {
    pub fn new(oauth_token: Option<String>, client_id: Option<String>) -> Result<Self, String> {
        Self::new_with_proxy(oauth_token, client_id, NetworkProxyMode::System, "")
    }

    pub fn new_with_proxy(
        oauth_token: Option<String>,
        client_id: Option<String>,
        proxy_mode: NetworkProxyMode,
        proxy_url: &str,
    ) -> Result<Self, String> {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(USER_AGENT, HeaderValue::from_static(SC_USER_AGENT));
        default_headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/javascript, */*; q=0.01"),
        );
        default_headers.insert(ORIGIN, HeaderValue::from_static(SC_BASE_URL));
        default_headers.insert(REFERER, HeaderValue::from_static("https://soundcloud.com/"));

        let http = configure_http_proxy(Client::builder(), proxy_mode, proxy_url)?
            .default_headers(default_headers)
            .redirect(reqwest::redirect::Policy::limited(10))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(4)
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        crate::api::lyrics::register_shared_http_client(http.clone());

        let mut media_headers = HeaderMap::new();
        media_headers.insert(USER_AGENT, HeaderValue::from_static(SC_USER_AGENT));
        media_headers.insert(ACCEPT, HeaderValue::from_static("*/*"));

        let media_http = configure_http_proxy(Client::builder(), proxy_mode, proxy_url)?
            .default_headers(media_headers.clone())
            .redirect(reqwest::redirect::Policy::limited(10))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Failed to build media HTTP client: {e}"))?;

        let no_redirect_http = configure_http_proxy(Client::builder(), proxy_mode, proxy_url)?
            .default_headers(media_headers)
            .redirect(reqwest::redirect::Policy::none())
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(12))
            .build()
            .map_err(|e| format!("Failed to build no-redirect HTTP client: {e}"))?;

        let clean_token = oauth_token.as_deref().and_then(normalize_oauth_token);
        let clean_cid = client_id
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());

        Ok(Self {
            http,
            media_http,
            no_redirect_http,
            oauth_token: Arc::new(RwLock::new(clean_token)),
            oauth_session_id: Arc::new(RwLock::new(None)),
            oauth_api_host: Arc::new(RwLock::new(None)),
            client_id: Arc::new(RwLock::new(clean_cid)),
            user_id: Arc::new(RwLock::new(None)),
            refresh_gate: Arc::new(Mutex::new(None)),
        })
    }

    pub fn http_client(&self) -> Client {
        self.http.clone()
    }

    #[allow(dead_code)]
    pub fn media_http_client(&self) -> Client {
        self.media_http.clone()
    }

    pub async fn set_oauth_token(&self, token: Option<String>) {
        let clean = token.as_deref().and_then(normalize_oauth_token);
        *self.oauth_token.write().await = clean;
        if self.oauth_token.read().await.is_none() && self.oauth_session_id.read().await.is_none() {
            *self.user_id.write().await = None;
        }
    }

    pub async fn set_oauth_session_id(&self, session_id: Option<String>) {
        let clean = session_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "undefined" && s != "null");
        *self.oauth_session_id.write().await = clean;
        if self.oauth_token.read().await.is_none() && self.oauth_session_id.read().await.is_none() {
            *self.user_id.write().await = None;
        }
    }

    pub async fn set_oauth_api_host(&self, host: Option<String>) {
        let clean = host.as_deref().and_then(normalize_oauth_api_host);
        *self.oauth_api_host.write().await = clean;
    }

    pub(crate) async fn active_oauth_hosts(&self) -> &'static [&'static str] {
        let guard = self.oauth_api_host.read().await;
        resolve_session_hosts(guard.as_deref())
    }

    /// Best-effort server-side session revocation (`POST /auth/logout` on `motly-auth-api`).
    pub async fn logout_remote_session(
        http: Client,
        session_id: String,
        pinned_host: Option<String>,
    ) {
        for &host in resolve_session_hosts(pinned_host.as_deref()) {
            let url = format!("{host}/auth/logout");
            match http
                .post(&url)
                .header("x-session-id", &session_id)
                .timeout(Duration::from_secs(6))
                .send()
                .await
            {
                Ok(resp)
                    if resp.status().is_success()
                        || resp.status() == StatusCode::UNAUTHORIZED
                        || resp.status() == StatusCode::NOT_FOUND =>
                {
                    break;
                }
                _ => {}
            }
        }
    }

    pub async fn set_user_id(&self, id: Option<u64>) {
        *self.user_id.write().await = id;
    }

    pub async fn current_client_id(&self) -> Option<String> {
        self.client_id.read().await.clone()
    }

    pub async fn current_session_id(&self) -> Option<String> {
        self.oauth_session_id.read().await.clone()
    }

    pub async fn has_direct_token(&self) -> bool {
        self.oauth_token.read().await.is_some()
    }


    pub(crate) async fn oauth_token_value(&self) -> Option<String> {
        self.oauth_token.read().await.clone()
    }

    pub(crate) async fn get_or_fetch_client_id(&self) -> Result<String, String> {
        if let Some(cid) = self.client_id.read().await.clone() {
            return Ok(cid);
        }
        self.coalesced_refresh_client_id(None).await
    }

    pub(crate) async fn coalesced_refresh_client_id(
        &self,
        failed_id: Option<&str>,
    ) -> Result<String, String> {
        let mut gate = self.refresh_gate.lock().await;
        if let Some(last) = *gate {
            if let Some(cached) = self.client_id.read().await.clone() {
                if last.elapsed() < CLIENT_ID_MIN_REFRESH
                    || failed_id.is_some_and(|f| f != cached)
                {
                    return Ok(cached);
                }
            }
        }
        let cid = auth::scrape_client_id(&self.http).await?;
        *self.client_id.write().await = Some(cid.clone());
        *gate = Some(Instant::now());
        Ok(cid)
    }

    /// Sends an authenticated SoundCloud API request and automatically refreshes
    /// `client_id` once if SoundCloud rejects a stale `client_id` with 401/403.
    pub(crate) async fn api_request_json<T: DeserializeOwned>(
        &self,
        method: Method,
        url_without_cid: &str,
    ) -> Result<T, String> {
        let cid = self.get_or_fetch_client_id().await?;
        match self
            .send_json_with_cid::<T>(method.clone(), url_without_cid, &cid)
            .await
        {
            Ok(val) => Ok(val),
            Err((Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), first_err)) => {
                // Only retry if scraping yields a different client_id; otherwise the OAuth token itself is rejected.
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(first_err),
                };
                self.send_json_with_cid::<T>(method, url_without_cid, &new_cid)
                    .await
                    .map_err(|(_, e)| e)
            }
            Err((_, err)) => Err(err),
        }
    }

    pub(crate) async fn api_send_empty(
        &self,
        method: Method,
        url_without_cid: &str,
    ) -> Result<(), String> {
        let cid = self.get_or_fetch_client_id().await?;
        match self
            .send_empty_with_cid(method.clone(), url_without_cid, &cid)
            .await
        {
            Ok(()) => Ok(()),
            Err((Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), first_err)) => {
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(first_err),
                };
                self.send_empty_with_cid(method, url_without_cid, &new_cid)
                    .await
                    .map_err(|(_, e)| e)
            }
            Err((_, err)) => Err(err),
        }
    }

    async fn send_json_with_cid<T: DeserializeOwned>(
        &self,
        method: Method,
        url: &str,
        cid: &str,
    ) -> Result<T, (Option<StatusCode>, String)> {
        let full_url = append_client_id(url, cid);
        let mut req = self.http.request(method, &full_url);
        if let Some(tok) = self.oauth_token.read().await.as_deref() {
            req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("Network error: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            let detail = if body.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                let snippet: String = body.trim().chars().take(160).collect();
                format!("HTTP {status}: {snippet}")
            };
            return Err((Some(status), detail));
        }
        resp.json::<T>()
            .await
            .map_err(|e| (Some(status), format!("JSON decode error: {e}")))
    }

    async fn send_empty_with_cid(
        &self,
        method: Method,
        url: &str,
        cid: &str,
    ) -> Result<(), (Option<StatusCode>, String)> {
        let full_url = append_client_id(url, cid);
        let mut req = self.http.request(method, &full_url);
        if let Some(tok) = self.oauth_token.read().await.as_deref() {
            req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("Network error: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err((Some(status), format!("HTTP {status}")));
        }
        Ok(())
    }

    pub(crate) async fn scnative_request_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<T, String> {
        let sid = self
            .current_session_id()
            .await
            .ok_or_else(|| "Missing OAuth session".to_string())?;
        let mut last_err = "OAuth API unreachable".to_string();

        for &host in self.active_oauth_hosts().await {
            let url = format!("{host}{path}");
            let mut req = self
                .http
                .request(method.clone(), &url)
                .header("x-session-id", &sid)
                .timeout(Duration::from_secs(12));
            if let Some(ref b) = body {
                req = req
                    .header(CONTENT_TYPE, "application/json")
                    .json(b);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    return resp
                        .json::<T>()
                        .await
                        .map_err(|e| format!("JSON decode error: {e}"));
                }
                Ok(resp) => {
                    let st = resp.status();
                    last_err = format!("HTTP {st}");
                    if st == StatusCode::UNAUTHORIZED || st == StatusCode::NOT_FOUND {
                        return Err(last_err);
                    }
                }
                Err(e) => {
                    last_err = format!("Network error: {e}");
                }
            }
            if method != Method::GET {
                break;
            }
        }
        Err(last_err)
    }

    pub(crate) async fn scnative_send_empty(
        &self,
        method: Method,
        path: &str,
    ) -> Result<(), String> {
        let sid = self
            .current_session_id()
            .await
            .ok_or_else(|| "Missing OAuth session".to_string())?;
        let mut last_err = "OAuth API unreachable".to_string();

        for &host in self.active_oauth_hosts().await {
            let url = format!("{host}{path}");
            match self
                .http
                .request(method.clone(), &url)
                .header("x-session-id", &sid)
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => return Ok(()),
                Ok(resp) => {
                    let st = resp.status();
                    last_err = format!("HTTP {st}");
                    if st == StatusCode::UNAUTHORIZED {
                        return Err(last_err);
                    }
                }
                Err(e) => last_err = format!("Network error: {e}"),
            }
            if method != Method::GET {
                break;
            }
        }
        Err(last_err)
    }
}

pub(crate) fn append_client_id(url: &str, client_id: &str) -> String {
    if url.contains("client_id=") {
        return url.to_string();
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}client_id={client_id}")
}

/// Hard byte ceiling (`2.5 MB`) for YouTube / YT Music InnerTube JSON responses.
pub const MAX_INNERTUBE_JSON_BYTES: usize = (5 * 1024 * 1024) / 2;
/// Hard byte ceiling (`1 MB`) for Spotify embed HTML responses.
pub const MAX_SPOTIFY_EMBED_HTML_BYTES: usize = 1024 * 1024;
/// Hard byte ceiling (`96 KB`) when streaming `<head>` metadata on Spotify single-track fallback.
pub const MAX_SPOTIFY_HEAD_HTML_BYTES: usize = 96 * 1024;

#[inline]
pub(crate) fn find_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// Streams an HTTP response body into a bounded `Vec<u8>`, aborting immediately if `Content-Length`
/// or streamed chunks exceed `max_bytes`.
pub async fn read_response_bytes_capped(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length().filter(|&len| len > max_bytes as u64) {
        return Err(format!(
            "Response body exceeds {max_bytes} bytes ({len} bytes)"
        ));
    }
    let init_cap = resp
        .content_length()
        .map(|l| (l as usize).min(max_bytes))
        .unwrap_or(16 * 1024)
        .min(256 * 1024);
    let mut buf = Vec::with_capacity(init_cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Body read error: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("Response body exceeded {max_bytes}-byte cap"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Streams at most `max_bytes` of an HTML response and stops immediately once `</head>` is seen.
pub async fn read_html_head_bounded(mut resp: reqwest::Response, max_bytes: usize) -> String {
    let mut buf = Vec::with_capacity(16 * 1024);
    while let Ok(Some(chunk)) = resp.chunk().await {
        let rem = max_bytes.saturating_sub(buf.len());
        if rem == 0 {
            break;
        }
        let take = chunk.len().min(rem);
        let search_from = buf.len().saturating_sub(7);
        buf.extend_from_slice(&chunk[..take]);
        if let Some(end_rel) = find_ascii_case_insensitive(&buf[search_from..], b"</head>") {
            buf.truncate(search_from + end_rel + 7);
            break;
        }
        if buf.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;


    #[test]
    fn proxy_modes_accept_system_direct_http_and_socks5() {
        assert!(configure_http_proxy(Client::builder(), NetworkProxyMode::System, "").is_ok());
        assert!(configure_http_proxy(Client::builder(), NetworkProxyMode::Direct, "").is_ok());
        assert!(configure_http_proxy(
            Client::builder(),
            NetworkProxyMode::Manual,
            "http://127.0.0.1:7897",
        ).is_ok());
        assert!(configure_http_proxy(
            Client::builder(),
            NetworkProxyMode::Manual,
            "socks5://127.0.0.1:7890",
        ).is_ok());
        assert!(configure_http_proxy(
            Client::builder(),
            NetworkProxyMode::Manual,
            "ftp://127.0.0.1:21",
        ).is_err());
    }

    #[test]
    fn append_client_id_preserves_existing_query_and_avoids_duplication() {
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/me", "abc"),
            "https://api-v2.soundcloud.com/me?client_id=abc"
        );
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/search/tracks?q=lofi", "abc"),
            "https://api-v2.soundcloud.com/search/tracks?q=lofi&client_id=abc"
        );
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/me?client_id=xyz", "abc"),
            "https://api-v2.soundcloud.com/me?client_id=xyz"
        );
    }

    #[test]
    fn resolve_session_hosts_pins_motly_strictly_and_preserves_legacy_fallback() {
        assert_eq!(
            resolve_session_hosts(Some("https://motlysuana.org")),
            &["https://motlysuana.org"]
        );
        assert_eq!(
            resolve_session_hosts(Some("https://api.scnative.space")),
            &["https://api.scnative.space", "https://api.scdinternal.site"]
        );
        assert_eq!(resolve_session_hosts(None), FALLBACK_OAUTH_API_HOSTS);
        assert_eq!(
            resolve_session_hosts(Some("https://untrusted.example.com")),
            FALLBACK_OAUTH_API_HOSTS
        );
    }
}

pub mod external_import; // [spotify-yt-import]
