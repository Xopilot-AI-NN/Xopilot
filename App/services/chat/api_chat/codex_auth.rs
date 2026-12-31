// Описание: Безопасная OAuth 2.0 + PKCE (S256) авторизация OpenAI Codex (подписка ChatGPT).
use crate::services::db::{Store, read_json};
use anyhow::{Context, Result, bail, ensure};
use base64::{
    Engine, engine::general_purpose::URL_SAFE_NO_PAD,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub const CODEX_BASE_URL: &str =
    "https://chatgpt.com/backend-api/codex";
pub const CODEX_RESPONSES_URL: &str =
    "https://chatgpt.com/backend-api/codex/responses";
pub const CODEX_MODELS_URL: &str =
    "https://chatgpt.com/backend-api/codex/models";
pub const CODEX_USAGE_URL: &str =
    "https://chatgpt.com/backend-api/wham/usage";
pub const CODEX_CLIENT_VERSION: &str = "0.180.0";

/// Возвращает версию клиента Codex с возможностью переопределения через env.
pub fn codex_client_version() -> String {
    std::env::var("XOPILOT_CODEX_CLIENT_VERSION")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| CODEX_CLIENT_VERSION.to_owned())
}
pub const AUTH_URL: &str =
    "https://auth.openai.com/oauth/authorize";
pub const TOKEN_URL: &str =
    "https://auth.openai.com/oauth/token";
pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub const CALLBACK_PORT: u16 = 1455;
pub const REDIRECT_URI: &str =
    "http://localhost:1455/auth/callback";
pub const STORE_KEY: &str = "codex_oauth_v1";
pub const KEY_SENTINEL: &str = "codex-oauth";
pub const DEFAULT_SCOPE: &str =
    "openid profile email offline_access";

/// Резервный список моделей Codex (если живой каталог временно недоступен).
pub const DEFAULT_MODELS: &[(&str, &str)] = &[
    ("gpt-6.3-astra", "GPT-6.3 Astra"),
    ("gpt-6.2-astra", "GPT-6.2 Astra"),
    ("gpt-6.2-sol", "GPT-6.2 Sol"),
    ("gpt-6.1-sol", "GPT-6.1 Sol"),
    ("gpt-6-astra", "GPT-6 Astra"),
    ("gpt-6-sol", "GPT-6 Sol"),
    ("gpt-6-luna", "GPT-6 Luna"),
    ("gpt-5.6-sol", "GPT-5.6 Sol"),
    ("gpt-5.6-terra", "GPT-5.6 Terra"),
    ("gpt-5.6-luna", "GPT-5.6 Luna"),
    ("gpt-5.5", "GPT-5.5"),
    ("gpt-5.4", "GPT-5.4"),
    ("gpt-5.3-codex", "GPT-5.3 Codex"),
    ("gpt-5.2-codex", "GPT-5.2 Codex"),
    ("gpt-5.1-codex", "GPT-5.1 Codex"),
    ("gpt-5-codex", "GPT-5 Codex"),
];

const REFRESH_MARGIN_SECS: u64 = 120;
const MAX_CALLBACK_REQUEST_BYTES: usize = 8 * 1024;
const MAX_CODE_LEN: usize = 4096;

static REFRESH_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn refresh_lock() -> &'static Mutex<()> {
    REFRESH_LOCK.get_or_init(|| Mutex::new(()))
}

/// Проверяет, что URL относится строго к бэкенду ChatGPT Codex.
pub fn is_codex_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str() == Some("chatgpt.com")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.path().trim_end_matches('/'),
            "/backend-api/codex"
                | "/backend-api/codex/responses"
        )
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct StoredCodexSession {
    access_token: String,
    refresh_token: String,
    expires_at: u64,
    account_id: String,
}

impl fmt::Debug for StoredCodexSession {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        f.debug_struct("StoredCodexSession")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field(
                "account_id",
                &mask_account(&self.account_id),
            )
            .finish()
    }
}

/// Токены для одного запроса; автоматически затираются при удалении из памяти.
pub(crate) struct ActiveCodexToken {
    pub access_token: Zeroizing<String>,
    pub account_id: String,
}

impl fmt::Debug for ActiveCodexToken {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        f.debug_struct("ActiveCodexToken")
            .field("access_token", &"<redacted>")
            .field(
                "account_id",
                &mask_account(&self.account_id),
            )
            .finish()
    }
}

/// Безопасный статус подключения для отображения в UI (без секретов).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodexStatus {
    pub connected: bool,
    pub account_hint: String,
    pub expires_at: u64,
}

/// Параметры PKCE-сессии входа.
pub struct PkceSession {
    pub verifier: Zeroizing<String>,
    pub state: String,
    pub auth_url: String,
}

impl fmt::Debug for PkceSession {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        f.debug_struct("PkceSession")
            .field("verifier", &"<redacted>")
            .field("state", &"<redacted>")
            .field("auth_url", &"<redacted>")
            .finish()
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn mask_account(account_id: &str) -> String {
    let trimmed = account_id.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let tail: String = trimmed
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if trimmed.chars().count() <= 6 {
        tail
    } else {
        format!("…{tail}")
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Генерирует новый PKCE S256 запрос и URL авторизации OpenAI.
pub fn begin_pkce() -> PkceSession {
    // 32 байта из криптостойкого OS CSPRNG (getrandom через UUIDv4).
    let mut raw = [0u8; 32];
    raw[..16]
        .copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    raw[16..]
        .copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    let verifier =
        Zeroizing::new(URL_SAFE_NO_PAD.encode(raw));
    let challenge = s256_challenge(&verifier);
    let state = URL_SAFE_NO_PAD
        .encode(uuid::Uuid::new_v4().as_bytes());

    let mut url = reqwest::Url::parse(AUTH_URL)
        .expect("AUTH_URL must be valid");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("scope", DEFAULT_SCOPE)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("id_token_add_organizations", "true")
        .append_pair("codex_cli_simplified_flow", "true")
        .append_pair("state", &state);

    PkceSession {
        verifier,
        state,
        auth_url: url.to_string(),
    }
}

/// Проверяет redirect URL (из localhost callback или ручной вставки) и возвращает authorization code.
pub fn parse_callback_url(
    input: &str,
    expected_state: &str,
) -> Result<String> {
    let raw = input.trim();
    ensure!(
        !raw.is_empty(),
        "Вставьте URL перенаправления"
    );
    let url = reqwest::Url::parse(raw)
        .context("Некорректный URL перенаправления")?;
    ensure!(
        url.scheme() == "http",
        "Ожидался HTTP redirect URL на localhost"
    );
    ensure!(
        matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1")
        ),
        "Redirect URL должен вести на localhost"
    );
    ensure!(
        url.path() == "/auth/callback",
        "Неверный путь callback-адреса"
    );

    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut description = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => {
                description = Some(v.into_owned())
            }
            _ => {}
        }
    }

    if let Some(err) = error {
        let detail = description
            .filter(|d| !d.trim().is_empty())
            .unwrap_or(err);
        bail!("Отказ авторизации: {detail}");
    }

    let got_state = state
        .context("В URL отсутствует параметр state")?;
    ensure!(
        constant_time_eq(&got_state, expected_state),
        "Не совпал параметр state — вход отменён"
    );
    let code =
        code.context("В URL отсутствует код входа")?;
    ensure!(
        !code.is_empty() && code.len() <= MAX_CODE_LEN,
        "Некорректный код авторизации"
    );
    Ok(code)
}

/// Извлекает chatgpt_account_id из payload JWT (приходит напрямую от auth.openai.com по HTTPS).
pub fn extract_account_id(jwt: &str) -> Option<String> {
    let payload = jwt.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let value: serde_json::Value =
        serde_json::from_slice(&decoded).ok()?;
    if let Some(id) = value["https://api.openai.com/auth"]
        ["chatgpt_account_id"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        return Some(id.to_owned());
    }
    value["account_id"]
        .as_str()
        .or_else(|| value["chatgpt_account_id"].as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn oauth_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .context("Не удалось создать HTTP-клиент OAuth")
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// Сохраняет сессию в зашифрованную базу SQLCipher.
fn save_session(
    store: &Store,
    session: &StoredCodexSession,
) -> Result<()> {
    let raw = serde_json::to_string(session)?;
    store.with(|db| Ok(db.set_setting(STORE_KEY, &raw)?))
}

fn load_session(
    store: &Store,
) -> Result<Option<StoredCodexSession>> {
    let session: StoredCodexSession =
        store.with(|db| read_json(db, STORE_KEY))?;
    if session.access_token.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(session))
}

/// Возвращает безопасный статус подключения для интерфейса.
pub fn status(store: &Store) -> Result<CodexStatus> {
    let Some(session) = load_session(store)? else {
        return Ok(CodexStatus::default());
    };
    Ok(CodexStatus {
        connected: true,
        account_hint: mask_account(&session.account_id),
        expires_at: session.expires_at,
    })
}

/// Полностью удаляет OAuth-токены Codex из SQLCipher.
pub fn disconnect(store: &Store) -> Result<()> {
    store.with(|db| Ok(db.set_setting(STORE_KEY, "{}")?))
}

/// Обменивает authorization code на токены и сохраняет их в SQLCipher.
pub async fn exchange_code(
    store: Store,
    pkce: PkceSession,
    code: String,
) -> Result<CodexStatus> {
    let client = oauth_http_client()?;
    let body = serde_urlencoded_form(&[
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", REDIRECT_URI),
        ("client_id", CLIENT_ID),
        ("code_verifier", pkce.verifier.as_str()),
    ]);
    let response = client
        .post(TOKEN_URL)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(body)
        .send()
        .await
        .context(
            "Не удалось обратиться к auth.openai.com",
        )?;

    let status_code = response.status();
    let payload: serde_json::Value = response
        .json()
        .await
        .context("Некорректный ответ auth.openai.com")?;
    if !status_code.is_success() {
        let msg = payload["error_description"]
            .as_str()
            .or_else(|| payload["error"].as_str())
            .unwrap_or("ошибка обмена кода");
        bail!(
            "Не удалось завершить вход Codex (HTTP {status_code}): {msg}"
        );
    }

    let tokens: TokenResponse =
        serde_json::from_value(payload)
            .context("В ответе отсутствуют токены Codex")?;
    let access_token = Zeroizing::new(
        tokens.access_token.trim().to_owned(),
    );
    ensure!(
        !access_token.is_empty(),
        "Пустой access_token от OpenAI"
    );
    let refresh_token = Zeroizing::new(
        tokens
            .refresh_token
            .unwrap_or_default()
            .trim()
            .to_owned(),
    );
    let account_id = tokens
        .id_token
        .as_deref()
        .and_then(extract_account_id)
        .or_else(|| extract_account_id(&access_token))
        .unwrap_or_default();
    let expires_at = now_secs()
        .saturating_add(tokens.expires_in.unwrap_or(3600));

    let session = StoredCodexSession {
        access_token: access_token.to_string(),
        refresh_token: refresh_token.to_string(),
        expires_at,
        account_id,
    };
    save_session(&store, &session)?;
    Ok(CodexStatus {
        connected: true,
        account_hint: mask_account(&session.account_id),
        expires_at: session.expires_at,
    })
}

/// Возвращает действующий токен, при необходимости обновляя его через refresh_token.
pub(crate) async fn active_token(
    store: &Store,
    force_refresh: bool,
) -> Result<ActiveCodexToken> {
    let _guard = refresh_lock().lock().await;
    let session = load_session(store)?.context(
        "Codex не подключён. Выполните вход через ChatGPT в настройках моделей.",
    )?;
    let needs_refresh = force_refresh
        || session.expires_at
            <= now_secs()
                .saturating_add(REFRESH_MARGIN_SECS);
    if !needs_refresh {
        return Ok(ActiveCodexToken {
            access_token: Zeroizing::new(
                session.access_token,
            ),
            account_id: session.account_id,
        });
    }
    ensure!(
        !session.refresh_token.trim().is_empty(),
        "Сессия Codex истекла. Выполните вход заново."
    );
    let client = oauth_http_client()?;
    let body = serde_urlencoded_form(&[
        ("grant_type", "refresh_token"),
        ("refresh_token", session.refresh_token.as_str()),
        ("client_id", CLIENT_ID),
    ]);
    let response = client
        .post(TOKEN_URL)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(body)
        .send()
        .await
        .context("Не удалось обновить токен Codex")?;
    let status_code = response.status();
    let payload: serde_json::Value =
        response.json().await.context(
            "Некорректный ответ при обновлении токена",
        )?;
    if !status_code.is_success() {
        bail!(
            "Сессия Codex истекла (HTTP {status_code}). Выполните вход заново."
        );
    }
    let tokens: TokenResponse = serde_json::from_value(
        payload,
    )
    .context("Не удалось разобрать обновлённый токен")?;
    let access_token = Zeroizing::new(
        tokens.access_token.trim().to_owned(),
    );
    ensure!(
        !access_token.is_empty(),
        "Пустой access_token при обновлении"
    );
    let refresh_token = tokens
        .refresh_token
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or(session.refresh_token);
    let account_id = tokens
        .id_token
        .as_deref()
        .and_then(extract_account_id)
        .or_else(|| extract_account_id(&access_token))
        .unwrap_or(session.account_id);
    let expires_at = now_secs()
        .saturating_add(tokens.expires_in.unwrap_or(3600));
    let updated = StoredCodexSession {
        access_token: access_token.to_string(),
        refresh_token,
        expires_at,
        account_id: account_id.clone(),
    };
    save_session(store, &updated)?;
    Ok(ActiveCodexToken {
        access_token,
        account_id,
    })
}

fn serde_urlencoded_form(pairs: &[(&str, &str)]) -> String {
    let mut dummy =
        reqwest::Url::parse("https://auth.openai.com/")
            .expect("static URL must parse");
    {
        let mut qp = dummy.query_pairs_mut();
        for (k, v) in pairs {
            qp.append_pair(k, v);
        }
    }
    dummy.query().unwrap_or_default().to_owned()
}

/// Временный localhost-сервер (только 127.0.0.1:1455) для приёма одного OAuth callback.
pub async fn wait_for_callback(
    expected_state: String,
    cancel: CancellationToken,
    timeout: Duration,
) -> Result<String> {
    let listener =
        TcpListener::bind(("127.0.0.1", CALLBACK_PORT))
            .await
            .context(
                "Порт 1455 занят. Используйте ручную вставку URL перенаправления.",
            )?;
    let (mut socket, _) = tokio::select! {
        _ = cancel.cancelled() => bail!("Вход отменён"),
        res = tokio::time::timeout(timeout, listener.accept()) => {
            res.context("Время ожидания входа истекло")?
                .context("Ошибка локального callback-сервера")?
        }
    };
    let mut buf = vec![0u8; MAX_CALLBACK_REQUEST_BYTES];
    let n = tokio::time::timeout(
        Duration::from_secs(5),
        socket.read(&mut buf),
    )
    .await
    .context("Таймаут чтения callback-запроса")?
    .context("Ошибка чтения callback-запроса")?;
    let request = String::from_utf8_lossy(&buf[..n]);
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let full_url =
        format!("http://localhost:{CALLBACK_PORT}{target}");
    match parse_callback_url(&full_url, &expected_state) {
        Ok(code) => {
            let body = "<!doctype html><html><meta charset='utf-8'><title>Xopilot</title><body style='font-family:sans-serif;padding:24px'><h2>Вход выполнен</h2><p>Можно закрыть эту вкладку и вернуться в Xopilot.</p></body></html>";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            Ok(code)
        }
        Err(err) => {
            let body = "<!doctype html><html><meta charset='utf-8'><title>Xopilot</title><body style='font-family:sans-serif;padding:24px'><h2>Не удалось завершить вход</h2><p>Вернитесь в Xopilot и повторите попытку.</p></body></html>";
            let resp = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            Err(err)
        }
    }
}

/// Открывает URL авторизации в системном браузере.
pub fn open_browser(url: &str) -> Result<()> {
    ensure!(
        url.split_once('?').map(|(base, _)| base)
            == Some(AUTH_URL)
            && !url.contains('#'),
        "Запрещено открывать неавторизованный OAuth URL"
    );
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        crate::services::platform_links::open(url)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows"
    )))]
    {
        bail!(
            "Скопируйте ссылку и откройте её в браузере, затем вставьте redirect URL ниже."
        );
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexModelEntry {
    pub id: String,
    pub name: String,
    pub input_token_limit: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodexWindow {
    pub used_percent: f64,
    pub limit_window_seconds: u64,
    pub reset_after_seconds: u64,
    pub reset_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodexUsage {
    pub plan_type: String,
    pub allowed: bool,
    pub limit_reached: bool,
    pub primary: Option<CodexWindow>,
    pub secondary: Option<CodexWindow>,
    pub reset_credits: Option<u64>,
}

fn codex_api_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .context("Не удалось создать HTTP-клиент Codex")
}

fn apply_codex_headers(
    request: reqwest::RequestBuilder,
    token: &ActiveCodexToken,
) -> reqwest::RequestBuilder {
    let mut req = request
        .bearer_auth(token.access_token.as_str())
        .header("originator", "codex_cli_rs");
    if !token.account_id.trim().is_empty() {
        req = req.header(
            "ChatGPT-Account-Id",
            token.account_id.trim(),
        );
    }
    req
}

pub fn parse_models_json(
    value: &serde_json::Value,
) -> Vec<CodexModelEntry> {
    let items = value
        .get("models")
        .and_then(|v| v.as_array())
        .or_else(|| {
            value.get("data").and_then(|v| v.as_array())
        })
        .or_else(|| value.as_array());
    let Some(items) = items else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        let Some(id) = item
            .get("slug")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 256)
        else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let name = item
            .get("display_name")
            .or_else(|| item.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_owned();
        let input_token_limit = item
            .get("context_window")
            .or_else(|| item.get("input_token_limit"))
            .and_then(|v| v.as_u64());
        out.push(CodexModelEntry {
            id: id.to_owned(),
            name,
            input_token_limit,
        });
    }
    out
}

pub fn parse_usage_json(
    value: &serde_json::Value,
) -> CodexUsage {
    let plan_type = value
        .get("plan_type")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_owned();
    let rate_limit =
        value.get("rate_limit").unwrap_or(value);
    let allowed = rate_limit
        .get("allowed")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let limit_reached = rate_limit
        .get("limit_reached")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let parse_window = |obj: Option<&serde_json::Value>| -> Option<CodexWindow> {
        let w = obj?.as_object()?;
        let used = w
            .get("used_percent")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        let limit_window_seconds = w
            .get("limit_window_seconds")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let reset_after_seconds = w
            .get("reset_after_seconds")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let reset_at = w
            .get("reset_at")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        Some(CodexWindow {
            used_percent: used,
            limit_window_seconds,
            reset_after_seconds,
            reset_at,
        })
    };
    let primary =
        parse_window(rate_limit.get("primary_window"));
    let secondary =
        parse_window(rate_limit.get("secondary_window"));
    let reset_credits = value
        .get("rate_limit_reset_credits")
        .and_then(|v| v.get("available_count"))
        .and_then(|v| v.as_u64());
    CodexUsage {
        plan_type,
        allowed,
        limit_reached,
        primary,
        secondary,
        reset_credits,
    }
}

async fn codex_get_json(
    store: &Store,
    url: reqwest::Url,
) -> Result<(
    reqwest::StatusCode,
    Option<String>,
    serde_json::Value,
)> {
    let client = codex_api_client()?;
    let mut force_refresh = false;
    for attempt in 0..2 {
        let token =
            active_token(store, force_refresh).await?;
        let resp = apply_codex_headers(
            client.get(url.clone()),
            &token,
        )
        .send()
        .await
        .context("Не удалось обратиться к chatgpt.com")?;
        let status = resp.status();
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if status == reqwest::StatusCode::UNAUTHORIZED
            && attempt == 0
        {
            force_refresh = true;
            continue;
        }
        let body = resp
            .json::<serde_json::Value>()
            .await
            .unwrap_or(serde_json::Value::Null);
        return Ok((status, retry_after, body));
    }
    bail!("Не удалось обновить сессию Codex")
}

/// Загружает актуальный список моделей напрямую с бэкенда ChatGPT Codex.
pub async fn fetch_models(
    store: &Store,
) -> Result<Vec<CodexModelEntry>> {
    let mut url = reqwest::Url::parse(CODEX_MODELS_URL)
        .expect("CODEX_MODELS_URL must be valid");
    url.query_pairs_mut().append_pair(
        "client_version",
        CODEX_CLIENT_VERSION,
    );
    let (status, _, payload) =
        codex_get_json(store, url).await?;
    if !status.is_success() {
        bail!(
            "Не удалось получить список моделей Codex (HTTP {status})"
        );
    }
    let models = parse_models_json(&payload);
    ensure!(
        !models.is_empty(),
        "Сервер Codex вернул пустой список моделей"
    );
    Ok(models)
}

/// Загружает текущие лимиты использования аккаунта ChatGPT Codex.
pub async fn fetch_usage(
    store: Store,
) -> Result<CodexUsage> {
    let url = reqwest::Url::parse(CODEX_USAGE_URL)
        .expect("CODEX_USAGE_URL must be valid");
    let (status, retry_after, payload) =
        codex_get_json(&store, url).await?;
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        if let Some(wait) = retry_after {
            bail!(
                "Лимит запросов к статистике (HTTP 429). Повторите через {wait} с."
            );
        }
        bail!(
            "Лимит запросов к статистике (HTTP 429). Попробуйте чуть позже."
        );
    }
    if !status.is_success() {
        bail!(
            "Не удалось получить лимиты аккаунта (HTTP {status})"
        );
    }
    Ok(parse_usage_json(&payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_is_deterministic_s256() {
        let session = begin_pkce();
        assert!(session.verifier.len() >= 43);
        assert!(session.auth_url.starts_with(AUTH_URL));
        assert!(
            session
                .auth_url
                .contains("code_challenge_method=S256")
        );
        assert!(
            session.auth_url.contains(&format!(
                "state={}",
                session.state
            ))
        );
    }

    #[test]
    fn login_diagnostics_hide_the_complete_url() {
        let session = begin_pkce();
        let debug = format!("{session:?}");
        assert!(!debug.contains(&session.state));
        assert!(!debug.contains(session.verifier.as_str()));
        assert!(!debug.contains("code_challenge"));
    }

    #[test]
    fn callback_validation_enforces_host_path_and_state() {
        let ok = parse_callback_url(
            "http://localhost:1455/auth/callback?code=abc123&state=xyz",
            "xyz",
        )
        .unwrap();
        assert_eq!(ok, "abc123");

        assert!(parse_callback_url(
            "http://localhost:1455/auth/callback?code=abc123&state=wrong",
            "xyz",
        )
        .is_err());

        assert!(parse_callback_url(
            "http://evil.example/auth/callback?code=abc123&state=xyz",
            "xyz",
        )
        .is_err());

        assert!(parse_callback_url(
            "https://localhost:1455/auth/callback?code=abc123&state=xyz",
            "xyz",
        )
        .is_err());

        assert!(parse_callback_url(
            "http://localhost:1455/other?code=abc123&state=xyz",
            "xyz",
        )
        .is_err());

        let err = parse_callback_url(
            "http://localhost:1455/auth/callback?error=access_denied&error_description=User+cancelled",
            "xyz",
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("User cancelled"));
    }

    #[test]
    fn extracts_account_id_from_jwt_payload() {
        let payload = URL_SAFE_NO_PAD.encode(
            r#"{"https://api.openai.com/auth":{"chatgpt_account_id":"acct_1234567890"}}"#,
        );
        let jwt = format!("header.{payload}.sig");
        assert_eq!(
            extract_account_id(&jwt).as_deref(),
            Some("acct_1234567890")
        );
    }

    #[test]
    fn codex_url_check_is_strict() {
        assert!(is_codex_url(CODEX_BASE_URL));
        assert!(is_codex_url(CODEX_RESPONSES_URL));
        assert!(!is_codex_url("https://api.openai.com/v1"));
        assert!(!is_codex_url(
            "http://chatgpt.com/backend-api/codex"
        ));
        assert!(!is_codex_url(
            "https://chatgpt.com.evil.test/backend-api/codex"
        ));
    }

    #[test]
    fn debug_redacts_tokens() {
        let session = StoredCodexSession {
            access_token: "secret-access".into(),
            refresh_token: "secret-refresh".into(),
            expires_at: 123,
            account_id: "acct_999999".into(),
        };
        let dbg = format!("{session:?}");
        assert!(!dbg.contains("secret-access"));
        assert!(!dbg.contains("secret-refresh"));
        assert!(dbg.contains("<redacted>"));
    }

    #[test]
    fn parses_codex_models_payload_and_deduplicates() {
        let payload = serde_json::json!({
            "models": [
                { "slug": "gpt-6.3-astra", "display_name": "GPT-6.3 Astra", "context_window": 400000 },
                { "slug": "gpt-6.3-astra", "display_name": "Duplicate" },
                { "id": "gpt-6.2-sol", "name": "GPT-6.2 Sol" },
                { "slug": "" }
            ]
        });
        let models = parse_models_json(&payload);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "gpt-6.3-astra");
        assert_eq!(models[0].name, "GPT-6.3 Astra");
        assert_eq!(
            models[0].input_token_limit,
            Some(400_000)
        );
        assert_eq!(models[1].id, "gpt-6.2-sol");
    }

    #[test]
    fn parses_codex_usage_and_clamps_percentages() {
        let payload = serde_json::json!({
            "plan_type": "plus",
            "rate_limit": {
                "allowed": true,
                "limit_reached": false,
                "primary_window": {
                    "used_percent": 115.5,
                    "limit_window_seconds": 18000,
                    "reset_after_seconds": 3600,
                    "reset_at": 1790000000
                },
                "secondary_window": {
                    "used_percent": 22.0,
                    "limit_window_seconds": 604800,
                    "reset_after_seconds": 500000,
                    "reset_at": 1790500000
                }
            },
            "rate_limit_reset_credits": {
                "available_count": 2
            }
        });
        let usage = parse_usage_json(&payload);
        assert_eq!(usage.plan_type, "plus");
        assert!(usage.allowed);
        assert!(!usage.limit_reached);
        assert_eq!(
            usage.primary.unwrap().used_percent,
            100.0
        );
        assert_eq!(
            usage.secondary.unwrap().used_percent,
            22.0
        );
        assert_eq!(usage.reset_credits, Some(2));
    }
}
