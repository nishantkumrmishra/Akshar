use std::sync::OnceLock;
use std::time::Duration;

use reqwest::StatusCode;
use serde::{Deserialize, Serialize};

use crate::provider::{
    chunk_text, split_whitespace_edges, BoxFuture, ConversionMode, ConvertResponse, ProviderError,
    ProviderErrorKind, TextProvider, TRANSLITERATE_CHUNK_LIMIT,
};
use crate::secrets;
use crate::settings::TranslationTone;

const SARVAM_BASE_URL: &str = "https://api.sarvam.ai";
const TRANSLATE_CHUNK_LIMIT: usize = 1000;

static HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn http_client() -> Result<&'static reqwest::Client, ProviderError> {
    if let Some(client) = HTTP_CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| {
            ProviderError::new(
                ProviderErrorKind::Network,
                format!("Failed to initialize HTTP client: {e}"),
            )
        })?;
    Ok(HTTP_CLIENT.get_or_init(|| client))
}

#[derive(Serialize)]
struct TransliterateRequest<'a> {
    input: &'a str,
    source_language_code: &'a str,
    target_language_code: &'a str,
}

#[derive(Deserialize)]
struct TransliterateResponse {
    transliterated_text: String,
}

#[derive(Serialize)]
struct TranslateRequest<'a> {
    input: &'a str,
    source_language_code: &'a str,
    target_language_code: &'a str,
    model: &'a str,
    mode: &'a str,
}

#[derive(Deserialize)]
struct TranslateResponse {
    translated_text: String,
}

#[derive(Deserialize)]
struct SarvamErrorEnvelope {
    error: Option<SarvamErrorDetail>,
    detail: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct SarvamErrorDetail {
    message: Option<String>,
}

pub struct SarvamProvider;

impl SarvamProvider {
    pub fn new() -> Self {
        Self
    }

    pub async fn test_key(api_key: &str) -> Result<String, ProviderError> {
        let client = http_client()?;
        let _ = call_transliterate(client, api_key, "namaste", "en-IN", "hi-IN").await?;
        Ok("Key verified! Sarvam AI responded successfully.".to_string())
    }

    pub async fn convert_with_tone(
        &self,
        text: &str,
        from: &str,
        to: &str,
        mode: ConversionMode,
        tone: TranslationTone,
    ) -> Result<ConvertResponse, ProviderError> {
        let api_key = secrets::get_api_key(self.id())
            .map_err(|e| ProviderError::new(ProviderErrorKind::MissingApiKey, e))?
            .ok_or_else(|| {
                ProviderError::new(
                    ProviderErrorKind::MissingApiKey,
                    "No Sarvam AI API key saved in Windows Credential Manager. Open Settings → Online Provider to add one.",
                )
            })?;

        let client = http_client()?;
        let limit = match mode {
            ConversionMode::Transliterate => TRANSLITERATE_CHUNK_LIMIT,
            ConversionMode::Translate => TRANSLATE_CHUNK_LIMIT,
        };

        let chunks = chunk_text(text, limit);
        let chunk_count = chunks.len();
        let mut out = String::with_capacity(text.len());

        for chunk in chunks {
            let (leading, core, trailing) = split_whitespace_edges(&chunk);
            if core.is_empty() {
                out.push_str(&chunk);
                continue;
            }

            let converted = match mode {
                ConversionMode::Transliterate => {
                    call_transliterate(client, &api_key, core, from, to).await?
                }
                ConversionMode::Translate => {
                    call_translate(client, &api_key, core, from, to, tone).await?
                }
            };

            out.push_str(leading);
            out.push_str(converted.trim());
            out.push_str(trailing);
        }

        Ok(ConvertResponse {
            output: out,
            provider_used: self.id().to_string(),
            chunk_count,
            used_fallback: false,
            intermediate_hindi: None,
        })
    }
}

impl TextProvider for SarvamProvider {
    fn id(&self) -> &'static str {
        "sarvam"
    }

    fn convert<'a>(
        &'a self,
        text: &'a str,
        from: &'a str,
        to: &'a str,
        mode: ConversionMode,
    ) -> BoxFuture<'a, Result<ConvertResponse, ProviderError>> {
        Box::pin(async move {
            self.convert_with_tone(text, from, to, mode, TranslationTone::Formal)
                .await
        })
    }
}

async fn call_transliterate(
    client: &reqwest::Client,
    api_key: &str,
    input: &str,
    from: &str,
    to: &str,
) -> Result<String, ProviderError> {
    let url = format!("{SARVAM_BASE_URL}/transliterate");
    let body = TransliterateRequest {
        input,
        source_language_code: from,
        target_language_code: to,
    };

    let resp = client
        .post(url)
        .header("api-subscription-key", api_key)
        .json(&body)
        .send()
        .await
        .map_err(map_reqwest_error)?;

    let status = resp.status();
    if !status.is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        return Err(map_http_error(status, &body_text));
    }

    let parsed: TransliterateResponse = resp.json().await.map_err(|e| {
        ProviderError::new(
            ProviderErrorKind::Network,
            format!("Unexpected response from Sarvam /transliterate: {e}"),
        )
    })?;

    Ok(parsed.transliterated_text)
}

async fn call_translate(
    client: &reqwest::Client,
    api_key: &str,
    input: &str,
    from: &str,
    to: &str,
    tone: TranslationTone,
) -> Result<String, ProviderError> {
    let url = format!("{SARVAM_BASE_URL}/translate");
    let body = TranslateRequest {
        input,
        source_language_code: from,
        target_language_code: to,
        model: "mayura:v1",
        mode: tone.sarvam_mode(),
    };

    let resp = client
        .post(url)
        .header("api-subscription-key", api_key)
        .json(&body)
        .send()
        .await
        .map_err(map_reqwest_error)?;

    let status = resp.status();
    if !status.is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        return Err(map_http_error(status, &body_text));
    }

    let parsed: TranslateResponse = resp.json().await.map_err(|e| {
        ProviderError::new(
            ProviderErrorKind::Network,
            format!("Unexpected response from Sarvam /translate: {e}"),
        )
    })?;

    Ok(parsed.translated_text)
}

fn map_reqwest_error(err: reqwest::Error) -> ProviderError {
    if err.is_connect() || err.is_timeout() {
        ProviderError::new(
            ProviderErrorKind::Offline,
            "No internet connection or Sarvam AI is unreachable. Check your connection and try again.",
        )
    } else {
        ProviderError::new(
            ProviderErrorKind::Network,
            format!("Network error while contacting Sarvam AI: {err}"),
        )
    }
}

fn map_http_error(status: StatusCode, body_text: &str) -> ProviderError {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ProviderError::new(
            ProviderErrorKind::InvalidApiKey,
            format!(
                "Invalid Sarvam AI API key (HTTP {}). Check your key in Settings.",
                status.as_u16()
            ),
        ),
        StatusCode::TOO_MANY_REQUESTS => ProviderError::new(
            ProviderErrorKind::RateLimited,
            "Sarvam AI rate limit reached (HTTP 429). Please wait a moment and try again.",
        ),
        _ => {
            let api_msg = extract_error_message(body_text);
            let msg = match api_msg {
                Some(detail) => format!("Sarvam AI error (HTTP {}): {detail}", status.as_u16()),
                None => format!("Sarvam AI request failed (HTTP {}).", status.as_u16()),
            };
            ProviderError::new(ProviderErrorKind::Network, msg)
        }
    }
}

fn extract_error_message(body_text: &str) -> Option<String> {
    let parsed: SarvamErrorEnvelope = serde_json::from_str(body_text).ok()?;
    parsed
        .error
        .and_then(|e| e.message)
        .or(parsed.detail)
        .or(parsed.message)
        .filter(|s| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_401_and_403_to_invalid_api_key() {
        let e401 = map_http_error(StatusCode::UNAUTHORIZED, "");
        assert!(matches!(e401.kind, ProviderErrorKind::InvalidApiKey));

        let e403 = map_http_error(StatusCode::FORBIDDEN, "");
        assert!(matches!(e403.kind, ProviderErrorKind::InvalidApiKey));
    }

    #[test]
    fn maps_429_to_rate_limited() {
        let e429 = map_http_error(StatusCode::TOO_MANY_REQUESTS, "");
        assert!(matches!(e429.kind, ProviderErrorKind::RateLimited));
    }

    #[test]
    fn extracts_sarvam_error_message() {
        let body = r#"{"error":{"message":"Input exceeds limit","code":"unprocessable_entity"}}"#;
        assert_eq!(
            extract_error_message(body).as_deref(),
            Some("Input exceeds limit")
        );
    }
}
