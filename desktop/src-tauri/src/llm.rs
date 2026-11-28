//! Natural-language rule assistant with OS keyring API-key storage,
//! string-safe JSON extraction, and pre-preview rule validation.

use crate::rules::{normalize_key_name, InputRule, KeymapConfig};
use serde::{Deserialize, Serialize};
use std::env;
use thiserror::Error;

pub const DEFAULT_BASE_URL: &str = "https://coarena.ai/api/v1";
pub const DEFAULT_MODEL: &str = "gpt-6-luna";
const KEYRING_SERVICE: &str = "adaptive-runner-desktop";
const KEYRING_USER: &str = "coarena-api-key";

#[derive(Debug, Error)]
pub enum AssistantError {
    #[error("keyring error: {0}")]
    Keyring(String),
    #[error("http error: {0}")]
    Http(String),
    #[error("invalid assistant response: {0}")]
    Parse(String),
    #[error("proposed rule failed validation: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantProposal {
    pub explanation: String,
    pub proposed_rules: Vec<InputRule>,
    pub used_remote_llm: bool,
}

#[derive(Debug, Deserialize)]
struct RawAssistantPayload {
    #[serde(default)]
    explanation: String,
    #[serde(default)]
    proposed_rules: Vec<InputRule>,
}

pub fn save_api_key(api_key: &str) -> Result<(), AssistantError> {
    let trimmed = api_key.trim();
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| AssistantError::Keyring(e.to_string()))?;
    if trimmed.is_empty() {
        let _ = entry.delete_credential();
        return Ok(());
    }
    entry
        .set_password(trimmed)
        .map_err(|e| AssistantError::Keyring(e.to_string()))
}

pub fn load_api_key() -> Option<String> {
    if let Ok(env_key) = env::var("ADAPTIVE_RUNNER_API_KEY") {
        let trimmed = env_key.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).ok()?;
    let secret = entry.get_password().ok()?;
    let trimmed = secret.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Extracts the first balanced JSON object while properly respecting JSON string literals
/// and escape sequences (fixes premature truncation on literal `}` inside prose strings).
pub fn extract_json_object(text: &str) -> Result<&str, AssistantError> {
    let trimmed = text.trim();
    let body = if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.find('\n').map(|i| &rest[i + 1..]).unwrap_or(rest);
        after_lang
            .rfind("```")
            .map(|i| after_lang[..i].trim())
            .unwrap_or(after_lang.trim())
    } else {
        trimmed
    };

    let start = body
        .find('{')
        .ok_or_else(|| AssistantError::Parse("no JSON object found in response".into()))?;
    let slice = &body[start..];

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for (idx, ch) in slice.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(&slice[..=idx]);
                }
            }
            _ => {}
        }
    }
    Err(AssistantError::Parse("unterminated JSON object".into()))
}

pub fn parse_and_validate_response(
    raw_text: &str,
    active_keymap: &KeymapConfig,
    used_remote_llm: bool,
) -> Result<AssistantProposal, AssistantError> {
    let json_slice = extract_json_object(raw_text)?;
    let parsed: RawAssistantPayload =
        serde_json::from_str(json_slice).map_err(|e| AssistantError::Parse(e.to_string()))?;

    let mut candidate = active_keymap.clone();
    let mut normalized_rules = Vec::with_capacity(parsed.proposed_rules.len());
    for mut rule in parsed.proposed_rules {
        rule.normalize_and_validate()
            .map_err(|e| AssistantError::Validation(e.to_string()))?;
        normalized_rules.push(rule);
    }
    candidate.input_rules.extend(normalized_rules.clone());
    candidate
        .normalize_and_validate()
        .map_err(|e| AssistantError::Validation(e.to_string()))?;

    Ok(AssistantProposal {
        explanation: parsed.explanation,
        proposed_rules: normalized_rules,
        used_remote_llm,
    })
}

/// Deterministic local fallback when no remote API key is configured.
pub fn propose_rules_offline(
    prompt: &str,
    active_keymap: &KeymapConfig,
) -> Result<AssistantProposal, AssistantError> {
    let lower = prompt.to_ascii_lowercase();
    let raw_key = if prompt.contains("스페이스") || lower.contains("space") {
        "SPACE"
    } else if prompt.contains("위쪽") || prompt.contains("방향키 위") || lower.contains("up") {
        "UP"
    } else if prompt.contains("왼쪽") || lower.contains("left") {
        "LEFT"
    } else if prompt.contains("오른쪽") || lower.contains("right") {
        "RIGHT"
    } else {
        prompt
            .split(|c: char| !c.is_ascii_alphanumeric())
            .find(|tok| tok.len() == 1 && tok.chars().all(|c| c.is_ascii_alphabetic()))
            .unwrap_or("d")
    };
    let key = normalize_key_name(raw_key).map_err(|e| AssistantError::Validation(e.to_string()))?;
    let refresh = extract_number_before(prompt, "초마다")
        .or_else(|| extract_number_before(prompt, "초 마다"))
        .or_else(|| extract_number_before(prompt, "초"));
    let min_interval = extract_number_after(prompt, "최소").unwrap_or(0.5);
    let safe_min = match refresh {
        Some(r) if r < min_interval => r,
        _ => min_interval,
    };

    let rule = InputRule {
        keys: vec![key.clone()],
        conditions: vec![],
        minimum_interval_seconds: safe_min,
        refresh_interval_seconds: refresh,
    };

    let mut candidate = active_keymap.clone();
    candidate.input_rules.push(rule.clone());
    candidate
        .normalize_and_validate()
        .map_err(|e| AssistantError::Validation(e.to_string()))?;

    let explanation = match refresh {
        Some(r) => format!("{} 키를 {}초 주기로 실행하는 규칙을 준비했습니다.", key.to_uppercase(), r),
        None => format!("{} 키를 최소 {}초 간격으로 사용하는 규칙을 준비했습니다.", key.to_uppercase(), safe_min),
    };

    Ok(AssistantProposal {
        explanation,
        proposed_rules: vec![rule],
        used_remote_llm: false,
    })
}

pub fn propose_rules(
    prompt: &str,
    active_keymap: &KeymapConfig,
) -> Result<AssistantProposal, AssistantError> {
    let Some(api_key) = load_api_key() else {
        return propose_rules_offline(prompt, active_keymap);
    };

    let available_keys: Vec<&str> = active_keymap
        .action_keys
        .values()
        .chain(active_keymap.noise_keys.iter())
        .map(String::as_str)
        .collect();

    let system_prompt = format!(
        "You are the Adaptive Runner rule assistant. Return ONLY valid JSON with keys \
         `explanation` (Korean, 1-2 sentences) and `proposed_rules` (array of InputRule objects). \
         Available keys: {:?}.",
        available_keys
    );

    let body = serde_json::json!({
        "model": DEFAULT_MODEL,
        "temperature": 0.1,
        "max_tokens": 1024,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": prompt }
        ]
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .map_err(|e| AssistantError::Http(e.to_string()))?;

    let resp = client
        .post(format!("{DEFAULT_BASE_URL}/chat/completions"))
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .map_err(|e| AssistantError::Http(e.to_string()))?;

    if !resp.status().is_success() {
        return Err(AssistantError::Http(format!("status {}", resp.status())));
    }

    let json: serde_json::Value = resp
        .json()
        .map_err(|e| AssistantError::Parse(e.to_string()))?;
    let content = json["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AssistantError::Parse("missing choices[0].message.content".into()))?;

    parse_and_validate_response(content, active_keymap, true)
}

fn extract_number_before(text: &str, marker: &str) -> Option<f64> {
    let pos = text.find(marker)?;
    let prefix = text[..pos].trim_end();
    let num_str: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    num_str.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

fn extract_number_after(text: &str, marker: &str) -> Option<f64> {
    let pos = text.find(marker)? + marker.len();
    let rest = text[pos..].trim_start();
    let num_str: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    num_str.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_json_survives_unmatched_brace_inside_string() {
        let raw = r#"```json
{"explanation": "닫는 괄호 } 테스트 설명입니다.", "proposed_rules": [{"keys": ["d"], "minimum_interval_seconds": 0.5, "refresh_interval_seconds": 15.0}]}
```"#;
        let km = KeymapConfig::default();
        let proposal = parse_and_validate_response(raw, &km, true).unwrap();
        assert_eq!(proposal.proposed_rules.len(), 1);
        assert_eq!(proposal.proposed_rules[0].keys, vec!["d"]);
        assert_eq!(proposal.proposed_rules[0].refresh_interval_seconds, Some(15.0));
    }

    #[test]
    fn offline_parser_builds_valid_rule_proposal() {
        let km = KeymapConfig::default();
        let proposal = propose_rules_offline("19초마다 D 키 눌러줘", &km).unwrap();
        assert!(!proposal.used_remote_llm);
        assert_eq!(proposal.proposed_rules[0].keys, vec!["d"]);
        assert_eq!(proposal.proposed_rules[0].refresh_interval_seconds, Some(19.0));
    }
}
