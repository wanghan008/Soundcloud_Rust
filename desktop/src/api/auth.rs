use std::io::Write;
use std::sync::OnceLock;

macro_rules! sc_diag {
    ($level:literal, $($arg:tt)*) => {{
        let message = format!($($arg)*);
        let path = std::env::temp_dir().join("MotlySCL-client-id.log");
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let timestamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let _ = writeln!(file, "[{timestamp}] {}: {message}", $level);
        }
    }};
}

use regex::Regex;
use reqwest::{Client, Method};
use serde::Deserialize;

use crate::api::catalog::normalize_nfc;
use crate::api::{SoundCloudClient, SC_API_V2, SC_BASE_URL};
use crate::models::User;

#[derive(Debug, Deserialize)]
struct MeProductDto {
    id: Option<String>,
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MeSubscriptionDto {
    product: Option<MeProductDto>,
}

#[derive(Debug, Deserialize)]
struct MeDto {
    id: u64,
    username: String,
    avatar_url: Option<String>,
    permalink_url: Option<String>,
    #[serde(default)]
    subscriptions: Vec<MeSubscriptionDto>,
    consumer_subscription: Option<MeSubscriptionDto>,
    #[serde(default)]
    consumer_subscriptions: Vec<MeSubscriptionDto>,
}

fn detect_go_plus_product(prod_id: &str, prod_name: &str) -> (bool, Option<String>) {
    let id_trimmed = prod_id.trim();
    let id_lower = id_trimmed.to_ascii_lowercase();
    let name_trimmed = prod_name.trim();
    let name_lower = name_trimmed.to_ascii_lowercase();

    if id_lower == "consumer-high-tier"
        || id_lower.contains("high-tier")
        || id_lower.contains("high_tier")
    {
        let label = if !name_trimmed.is_empty() && name_trimmed != id_trimmed {
            name_trimmed.to_string()
        } else {
            "SoundCloud Go+".to_string()
        };
        return (true, Some(label));
    }

    if id_lower == "consumer-mid-tier"
        || id_lower.contains("mid-tier")
        || id_lower.contains("mid_tier")
    {
        let label = if !name_trimmed.is_empty() && name_trimmed != id_trimmed {
            name_trimmed.to_string()
        } else {
            "SoundCloud Go".to_string()
        };
        return (false, Some(label));
    }

    let go_plus = id_lower.contains("high")
        || id_lower.contains("go+")
        || id_lower.contains("go")
        || id_lower.contains("pro")
        || name_lower.contains("go+");
    let label = if !name_trimmed.is_empty() {
        Some(name_trimmed.to_string())
    } else if !id_trimmed.is_empty() {
        Some(id_trimmed.to_string())
    } else {
        None
    };
    (go_plus, label)
}

fn collect_product_dto(
    prod: &MeProductDto,
    is_go_plus: &mut bool,
    plan_name: &mut Option<String>,
) {
    let prod_id = prod.id.as_deref().unwrap_or("");
    let prod_name = prod.name.as_deref().unwrap_or("");
    let (go_plus, label) = detect_go_plus_product(prod_id, prod_name);
    if go_plus {
        *is_go_plus = true;
        if let Some(lbl) = label {
            *plan_name = Some(lbl);
        }
    } else if plan_name.is_none() {
        *plan_name = label;
    }
}

fn collect_product_value(
    prod: &serde_json::Value,
    is_go_plus: &mut bool,
    plan_name: &mut Option<String>,
) {
    let prod_id = prod.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let prod_name = prod.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let (go_plus, label) = detect_go_plus_product(prod_id, prod_name);
    if go_plus {
        *is_go_plus = true;
        if let Some(lbl) = label {
            *plan_name = Some(lbl);
        }
    } else if plan_name.is_none() {
        *plan_name = label;
    }
}

fn me_dto_to_user(me: MeDto) -> User {
    let mut plan_name: Option<String> = None;
    let mut is_go_plus = false;

    for sub in me
        .consumer_subscription
        .iter()
        .chain(me.consumer_subscriptions.iter())
        .chain(me.subscriptions.iter())
    {
        if let Some(prod) = &sub.product {
            collect_product_dto(prod, &mut is_go_plus, &mut plan_name);
        }
    }

    User {
        id: me.id,
        urn: Some(format!("soundcloud:users:{}", me.id)),
        username: normalize_nfc(&me.username),
        avatar_url: me.avatar_url,
        permalink_url: me.permalink_url,
        subscription_plan: plan_name,
        is_go_plus,
    }
}

/// Pulls SoundCloud's public web `client_id` from `window.__sc_hydration` HTML.
pub fn extract_client_id_from_hydration(html: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r#""hydratable"[ \t\r\n]*:[ \t\r\n]*"apiClient"[ \t\r\n]*,[ \t\r\n]*"data"[ \t\r\n]*:[ \t\r\n]*\{[ \t\r\n]*"id"[ \t\r\n]*:[ \t\r\n]*"([^"]+)""#,
        )
        .expect("valid hydration client_id regex")
    });
    re.captures(html)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_string())
}

/// Fallback: extracts SoundCloud asset script URLs from the homepage HTML.
fn extract_asset_script_urls(html: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"src="(https://a-v2\.sndcdn\.com/assets/[^"]+\.js)""#)
            .expect("valid asset script URL regex")
    });
    re.captures_iter(html)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().to_string()))
        .collect()
}

/// Fallback: extracts `client_id:"..."` from a SoundCloud JS asset bundle.
pub fn extract_client_id_from_js(js: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"client_id[ \t\r\n]*:[ \t\r\n]*["']([a-zA-Z0-9]{24,40})["']"#)
            .expect("valid JS client_id regex")
    });
    re.captures(js)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

pub async fn scrape_client_id(client: &Client) -> Result<String, String> {
    sc_diag!("INFO", "SoundCloud client_id: requesting homepage");

    let response = client
        .get(SC_BASE_URL)
        .send()
        .await
        .map_err(|e| {
            sc_diag!("ERROR", "SoundCloud homepage request failed (network/proxy): {e}");
            format!("Failed to reach soundcloud.com: {e}")
        })?;

    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown")
        .to_string();
    sc_diag!("INFO", 
        "SoundCloud homepage response: status={}, content_type={}",
        status,
        content_type
    );

    let html = response.text().await.map_err(|e| {
        sc_diag!("ERROR", "Failed to read SoundCloud homepage body: {e}");
        format!("Failed to read soundcloud.com body: {e}")
    })?;

    let lower_html = html.to_ascii_lowercase();
    let looks_like_block_page = lower_html.contains("cf-chl-")
        || lower_html.contains("cloudflare")
        || lower_html.contains("attention required")
        || lower_html.contains("captcha")
        || lower_html.contains("verify you are human")
        || lower_html.contains("access denied");

    sc_diag!("INFO", 
        "SoundCloud homepage body: bytes={}, html_document={}, cloudflare_or_block_page_marker={}",
        html.len(),
        lower_html.contains("<html") || lower_html.contains("<!doctype html"),
        looks_like_block_page
    );

    if !status.is_success() {
        sc_diag!("WARN", 
            "SoundCloud homepage returned non-success HTTP status {}; body length={}",
            status,
            html.len()
        );
    }
    if looks_like_block_page {
        sc_diag!("WARN", 
            "SoundCloud homepage may be a Cloudflare/anti-bot block page; inspect status and response markers"
        );
    }

    if status == reqwest::StatusCode::FORBIDDEN {
        sc_diag!("WARN", "SoundCloud homepage returned HTTP 403; current network exit may be blocked");
        return Err("SoundCloud 拒绝了当前网络出口（HTTP 403）。请尝试切换代理节点后重试。".to_string());
    }

    if let Some(cid) = extract_client_id_from_hydration(&html) {
        sc_diag!("INFO", "SoundCloud client_id extracted from homepage hydration");
        return Ok(cid);
    }
    sc_diag!("WARN", 
        "SoundCloud hydration extraction failed; falling back to JavaScript assets"
    );

    let scripts = extract_asset_script_urls(&html);
    let scripts_found = scripts.len();
    sc_diag!("INFO", 
        "SoundCloud homepage JavaScript asset URLs found: {}",
        scripts_found
    );
    if scripts.is_empty() {
        sc_diag!("WARN", 
            "No matching SoundCloud JavaScript asset URLs found in homepage HTML"
        );
    }

    let mut attempted = 0usize;
    for script_url in scripts.into_iter().rev().take(6) {
        attempted += 1;
        let host = reqwest::Url::parse(&script_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string());

        let response = match client.get(&script_url).send().await {
            Ok(response) => response,
            Err(e) => {
                sc_diag!("WARN", 
                    "SoundCloud JS asset request failed (host={}, network/proxy): {}",
                    host,
                    e
                );
                continue;
            }
        };

        let js_status = response.status();
        sc_diag!("INFO", 
            "SoundCloud JS asset response: host={}, status={}",
            host,
            js_status
        );
        if !js_status.is_success() {
            sc_diag!("WARN", 
                "Skipping SoundCloud JS asset due to non-success HTTP status: host={}, status={}",
                host,
                js_status
            );
            continue;
        }

        let js = match response.text().await {
            Ok(js) => js,
            Err(e) => {
                sc_diag!("WARN", 
                    "Failed to read SoundCloud JS asset body (host={}): {}",
                    host,
                    e
                );
                continue;
            }
        };

        let contains_client_id_marker = js.contains("client_id");
        sc_diag!("INFO", 
            "SoundCloud JS asset body: host={}, bytes={}, contains_client_id_marker={}",
            host,
            js.len(),
            contains_client_id_marker
        );

        if let Some(cid) = extract_client_id_from_js(&js) {
            sc_diag!("INFO", 
                "SoundCloud client_id extracted successfully from JS asset (host={})",
                host
            );
            return Ok(cid);
        }
        sc_diag!("DEBUG", 
            "No usable client_id found in this SoundCloud JS asset (host={})",
            host
        );
    }

    sc_diag!("ERROR", 
        "SoundCloud client_id extraction failed: hydration unavailable; JS assets found/attempted={}/{}",
        scripts_found,
        attempted
    );
    Err("Could not extract SoundCloud client_id from homepage".to_string())
}

/// Maps an OAuth `/me` JSON payload (from `scnative`) into our `User` model.
pub(crate) fn map_scnative_me(val: &serde_json::Value) -> Result<User, String> {
    let id = val
        .get("id")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            val.get("urn")
                .and_then(|v| v.as_str())
                .and_then(|u| u.rsplit(':').next())
                .and_then(|s| s.parse::<u64>().ok())
        })
        .ok_or_else(|| "OAuth /me response missing user ID".to_string())?;
    let username = val
        .get("username")
        .and_then(|v| v.as_str())
        .map(normalize_nfc)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("User {id}"));
    let plan_raw = val
        .get("plan")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("Free"))
        .map(str::to_string);
    let mut is_go_plus = plan_raw
        .as_deref()
        .is_some_and(|p| {
            let l = p.to_lowercase();
            l.contains("go+") || l.contains("pro") || l.contains("high") || l.contains("next")
        });
    let mut subscription_plan = plan_raw;
    if let Some(prod) = val
        .get("consumer_subscription")
        .and_then(|sub| sub.get("product"))
    {
        collect_product_value(prod, &mut is_go_plus, &mut subscription_plan);
    }
    for key in ["consumer_subscriptions", "subscriptions"] {
        if let Some(subs) = val.get(key).and_then(|v| v.as_array()) {
            for sub in subs {
                if let Some(prod) = sub.get("product") {
                    collect_product_value(prod, &mut is_go_plus, &mut subscription_plan);
                }
            }
        }
    }

    Ok(User {
        id,
        urn: val
            .get("urn")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| Some(format!("soundcloud:users:{id}"))),
        username,
        avatar_url: val
            .get("avatar_url")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        permalink_url: val
            .get("permalink_url")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        subscription_plan,
        is_go_plus,
    })
}

impl SoundCloudClient {
    /// Verifies either the direct `oauth_token` (`api-v2`) or the OAuth `session_id`
    /// and returns the authenticated user profile.
    pub async fn verify_token_and_fetch_me(&self) -> Result<User, String> {
        if self.has_direct_token().await {
            let url = format!("{SC_API_V2}/me");
            let me: MeDto = self.api_request_json(Method::GET, &url).await?;

            self.set_user_id(Some(me.id)).await;
            return Ok(me_dto_to_user(me));
        }

        if let Some(sid) = self.current_session_id().await {
            let mut last_err = "OAuth session expired".to_string();
            for &host in self.active_oauth_hosts().await {
                match crate::api::oauth_login::fetch_scnative_me(&self.http, host, &sid).await {
                    Ok(user) => {
                        self.set_user_id(Some(user.id)).await;
                        return Ok(user);
                    }
                    Err(e) => {
                        last_err = e;
                        if last_err.contains("401") {
                            break;
                        }
                    }
                }
            }
            return Err(last_err);
        }

        Err("Missing oauth_token or OAuth session".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_client_id_from_sc_hydration() {
        let html = r#"<script>window.__sc_hydration = [{"hydratable":"apiClient","data":{"id":"A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6","isConsumer":true}}];</script>"#;
        assert_eq!(
            extract_client_id_from_hydration(html).as_deref(),
            Some("A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6")
        );
    }

    #[test]
    fn extracts_client_id_from_js_fallback() {
        let js = r#"var e={client_id:"Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4",env:"prod"};"#;
        assert_eq!(
            extract_client_id_from_js(js).as_deref(),
            Some("Z9y8X7w6V5u4T3s2R1q0P9o8N7m6L5k4")
        );
        let html = r#"<script src="https://a-v2.sndcdn.com/assets/0-abc123.js"></script><script src="https://a-v2.sndcdn.com/assets/49-def456.js"></script>"#;
        assert_eq!(
            extract_asset_script_urls(html),
            vec![
                "https://a-v2.sndcdn.com/assets/0-abc123.js",
                "https://a-v2.sndcdn.com/assets/49-def456.js",
            ]
        );
    }

    #[test]
    fn detects_go_plus_from_consumer_subscription() {
        let raw = r#"{
            "id": 77,
            "username": "go_listener",
            "subscriptions": [],
            "consumer_subscription": {
                "product": { "id": "consumer-high-tier" }
            }
        }"#;
        let dto: MeDto = serde_json::from_str(raw).expect("MeDto");
        let direct_user = me_dto_to_user(dto);
        assert!(direct_user.is_go_plus);
        assert_eq!(
            direct_user.subscription_plan.as_deref(),
            Some("SoundCloud Go+")
        );

        let val: serde_json::Value = serde_json::from_str(raw).expect("Value");
        let oauth_user = map_scnative_me(&val).expect("map_scnative_me");
        assert!(oauth_user.is_go_plus);
        assert_eq!(
            oauth_user.subscription_plan.as_deref(),
            Some("SoundCloud Go+")
        );
    }
}
