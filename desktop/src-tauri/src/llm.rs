//! Natural-language rule assistant with OS keyring API-key storage,
//! workspace api-key fallback, model selection, string-safe JSON extraction,
//! multi-rule offline parser, and pre-preview validation.

use crate::rules::{normalize_key_name, InputRule, KeymapConfig};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::Path;
use thiserror::Error;

pub const DEFAULT_BASE_URL: &str = "https://coarena.ai/api/v1";
pub const DEFAULT_MODEL: &str = "gpt-6-luna";
pub const SUPPORTED_MODELS: &[&str] = &[
    "gpt-6-luna",
    "gemini-3-8-flash",
    "deepseek-v4-1-flash-1017",
];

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
    pub model_used: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantStatus {
    pub has_api_key: bool,
    pub key_source: String,
    pub selected_model: String,
    pub available_models: Vec<String>,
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
    load_api_key_with_workspace(None).map(|(k, _)| k)
}

pub fn load_api_key_with_workspace(workspace: Option<&Path>) -> Option<(String, &'static str)> {
    if let Ok(env_key) = env::var("ADAPTIVE_RUNNER_API_KEY") {
        let trimmed = env_key.trim().to_string();
        if !trimmed.is_empty() {
            return Some((trimmed, "env"));
        }
    }
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
        if let Ok(secret) = entry.get_password() {
            let trimmed = secret.trim().to_string();
            if !trimmed.is_empty() {
                return Some((trimmed, "keyring"));
            }
        }
    }
    if let Some(ws) = workspace {
        let file_path = ws.join(".adaptive-runner").join("api-key.txt");
        if let Ok(raw) = fs::read_to_string(file_path) {
            let trimmed = raw.trim().to_string();
            if !trimmed.is_empty() {
                return Some((trimmed, "workspace_file"));
            }
        }
    }
    None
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
    parse_and_validate_response_with_model(raw_text, active_keymap, used_remote_llm, DEFAULT_MODEL)
}

pub fn parse_and_validate_response_with_model(
    raw_text: &str,
    active_keymap: &KeymapConfig,
    used_remote_llm: bool,
    model_used: &str,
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
        .normalize_and_validate_studio_lanes()
        .map_err(|e| AssistantError::Validation(e.to_string()))?;

    Ok(AssistantProposal {
        explanation: parsed.explanation,
        proposed_rules: normalized_rules,
        used_remote_llm,
        model_used: model_used.to_string(),
    })
}

fn detect_key_in_clause(clause: &str) -> Option<String> {
    let lower = clause.to_ascii_lowercase();
    if clause.contains("스페이스") || lower.contains("space") {
        return Some("SPACE".into());
    }
    if clause.contains("위쪽") || clause.contains("방향키 위") || clause.contains("위키") || lower.contains("up") {
        return Some("UP".into());
    }
    if clause.contains("아래쪽") || clause.contains("방향키 아래") || lower.contains("down") {
        return Some("DOWN".into());
    }
    if clause.contains("왼쪽") || lower.contains("left") {
        return Some("LEFT".into());
    }
    if clause.contains("오른쪽") || lower.contains("right") {
        return Some("RIGHT".into());
    }
    if clause.contains("엔터") || lower.contains("enter") {
        return Some("ENTER".into());
    }
    if clause.contains("쉬프트") || lower.contains("shift") {
        return Some("SHIFT".into());
    }
    for tok in clause.split(|c: char| !c.is_ascii_alphanumeric()) {
        if tok.len() == 1 && tok.chars().all(|c| c.is_ascii_alphabetic()) {
            if let Ok(norm) = normalize_key_name(tok) {
                return Some(norm);
            }
        }
    }
    None
}

/// Deterministic local multi-clause fallback when no remote API key is configured.
pub fn propose_rules_offline(
    prompt: &str,
    active_keymap: &KeymapConfig,
) -> Result<AssistantProposal, AssistantError> {
    let clauses: Vec<&str> = prompt
        .split(|c| c == ',' || c == '\n' || c == ';')
        .flat_map(|seg| seg.split("그리고"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let targets = if clauses.is_empty() {
        vec![prompt]
    } else {
        clauses
    };

    let mut rules = Vec::new();
    let mut parts = Vec::new();
    let mut candidate = active_keymap.clone();

    for clause in targets {
        let raw_key = detect_key_in_clause(clause).unwrap_or_else(|| "d".into());
        let key = normalize_key_name(&raw_key)
            .map_err(|e| AssistantError::Validation(e.to_string()))?;
        let refresh = extract_number_before(clause, "초마다")
            .or_else(|| extract_number_before(clause, "초 마다"))
            .or_else(|| extract_number_before(clause, "초"));
        let min_interval = extract_number_after(clause, "최소").unwrap_or(0.5);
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
        candidate.input_rules.push(rule.clone());
        if let Some(r) = refresh {
            parts.push(format!("{} ({}초마다)", key.to_uppercase(), r));
        } else {
            parts.push(format!("{} (최소 {}초)", key.to_uppercase(), safe_min));
        }
        rules.push(rule);
    }

    candidate
        .normalize_and_validate_studio_lanes()
        .map_err(|e| AssistantError::Validation(e.to_string()))?;

    let explanation = format!(
        "오프라인 파서로 {}개 규칙을 준비했습니다: {}",
        rules.len(),
        parts.join(", ")
    );

    Ok(AssistantProposal {
        explanation,
        proposed_rules: rules,
        used_remote_llm: false,
        model_used: "offline-parser".to_string(),
    })
}

pub fn propose_rules(
    prompt: &str,
    active_keymap: &KeymapConfig,
) -> Result<AssistantProposal, AssistantError> {
    propose_rules_with_options(prompt, active_keymap, None, None, &[])
}

pub fn propose_rules_with_options(
    prompt: &str,
    active_keymap: &KeymapConfig,
    model: Option<&str>,
    workspace: Option<&Path>,
    recent_history: &[(String, String)],
) -> Result<AssistantProposal, AssistantError> {
    let Some((api_key, _source)) = load_api_key_with_workspace(workspace) else {
        return propose_rules_offline(prompt, active_keymap);
    };

    let selected_model = model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(DEFAULT_MODEL);

    let available_keys: Vec<&str> = active_keymap
        .action_keys
        .values()
        .chain(active_keymap.noise_keys.iter())
        .map(String::as_str)
        .collect();

    let system_prompt = format!(
        "You are the Adaptive Runner rule assistant. Understand the user's game automation GOAL and convert it into one or more InputRule items.\n\
        Available keys: {:?}\n\
        Existing active rules: {}\n\
        Rules schema: InputRule = {{\"keys\": [\"KEY\"], \"conditions\": [{{\"state_index\": 0, \"operator\": \"gte\", \"value\": 0.5}}], \"minimum_interval_seconds\": 0.5, \"refresh_interval_seconds\": 19.0}}\n\
        Guidance:\n\
        - Interpret Korean intent accurately: \"위쪽 방향키\"=\"UP\", \"D키\"=\"d\", \"스페이스\"=\"SPACE\".\n\
        - Numbers like \"3개 지점\" or \"1번씩\" mean count/goal, NOT key names.\n\
        - Timing like \"20초 후 만료\" -> set refresh_interval_seconds slightly earlier (e.g. 19.0) with minimum_interval_seconds >= 0.5.\n\
        - Return ONLY valid JSON with keys `explanation` (Korean, 1-3 sentences) and `proposed_rules` (non-empty array of InputRule objects). Do NOT wrap in prose.",
        available_keys,
        serde_json::to_string(&active_keymap.input_rules).unwrap_or_else(|_| "[]".into()),
    );

    let mut messages = vec![serde_json::json!({ "role": "system", "content": system_prompt })];
    for (role, content) in recent_history.iter().rev().take(6).rev() {
        if !content.trim().is_empty() && (role == "user" || role == "assistant") {
            messages.push(serde_json::json!({ "role": role, "content": content }));
        }
    }
    messages.push(serde_json::json!({ "role": "user", "content": prompt }));

    let body = serde_json::json!({
        "model": selected_model,
        "temperature": 0.1,
        "max_tokens": 1200,
        "messages": messages,
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| AssistantError::Http(e.to_string()))?;

    let resp = client
        .post(format!("{DEFAULT_BASE_URL}/chat/completions"))
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .map_err(|e| AssistantError::Http(e.to_string()))?;

    if !resp.status().is_success() {
        let code = resp.status();
        let detail = resp.text().unwrap_or_default();
        return Err(AssistantError::Http(format!("status {code}: {detail}")));
    }

    let json: serde_json::Value = resp
        .json()
        .map_err(|e| AssistantError::Parse(e.to_string()))?;
    let content = json["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AssistantError::Parse("missing choices[0].message.content".into()))?;

    parse_and_validate_response_with_model(content, active_keymap, true, selected_model)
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
    fn offline_parser_builds_valid_multi_rule_proposal() {
        let km = KeymapConfig::default();
        let proposal = propose_rules_offline("19초마다 D 키 그리고 스페이스 3초마다", &km).unwrap();
        assert!(!proposal.used_remote_llm);
        assert_eq!(proposal.proposed_rules.len(), 2);
        assert_eq!(proposal.proposed_rules[0].keys, vec!["d"]);
        assert_eq!(proposal.proposed_rules[0].refresh_interval_seconds, Some(19.0));
        assert_eq!(proposal.proposed_rules[1].keys, vec!["SPACE"]);
        assert_eq!(proposal.proposed_rules[1].refresh_interval_seconds, Some(3.0));
    }
}
