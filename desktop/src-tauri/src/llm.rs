//! Natural-language rule assistant with OS keyring API-key storage,
//! workspace api-key fallback, model selection, string-safe JSON extraction,
//! multi-rule offline parser, and pre-preview validation.

use crate::rules::{
    normalize_key_name, BehaviorEffect, BehaviorGuard, BehaviorRule, InputRule, KeymapConfig,
    PoolFullPolicy, PoolRetriggerPolicy, ReactionWindowDef, RuleTrigger, StateVarDef, TimerPoolDef,
};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::Path;
use thiserror::Error;

pub const DEFAULT_BASE_URL: &str = "https://coarena.ai/api/v1";
pub const DEFAULT_MODEL: &str = "gpt-6-luna";
pub const SUPPORTED_MODELS: &[&str] =
    &["gpt-6-luna", "gemini-3-8-flash", "deepseek-v4-1-flash-1017"];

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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_state_vars: Vec<StateVarDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_timer_pools: Vec<TimerPoolDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_reaction_windows: Vec<ReactionWindowDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_behavior_rules: Vec<BehaviorRule>,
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
    #[serde(default)]
    proposed_state_vars: Vec<StateVarDef>,
    #[serde(default)]
    proposed_timer_pools: Vec<TimerPoolDef>,
    #[serde(default)]
    proposed_reaction_windows: Vec<ReactionWindowDef>,
    #[serde(default)]
    proposed_behavior_rules: Vec<BehaviorRule>,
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
        .state_vars
        .extend(parsed.proposed_state_vars.clone());
    candidate
        .timer_pools
        .extend(parsed.proposed_timer_pools.clone());
    candidate
        .reaction_windows
        .extend(parsed.proposed_reaction_windows.clone());
    candidate
        .behavior_rules
        .extend(parsed.proposed_behavior_rules.clone());
    candidate
        .normalize_and_validate_studio_lanes()
        .map_err(|e| AssistantError::Validation(e.to_string()))?;

    Ok(AssistantProposal {
        explanation: parsed.explanation,
        proposed_rules: normalized_rules,
        proposed_state_vars: parsed.proposed_state_vars,
        proposed_timer_pools: parsed.proposed_timer_pools,
        proposed_reaction_windows: parsed.proposed_reaction_windows,
        proposed_behavior_rules: parsed.proposed_behavior_rules,
        used_remote_llm,
        model_used: model_used.to_string(),
    })
}

fn detect_key_in_clause(clause: &str) -> Option<String> {
    let lower = clause.to_ascii_lowercase();
    if clause.contains("스페이스") || lower.contains("space") {
        return Some("SPACE".into());
    }
    if clause.contains("위쪽")
        || clause.contains("방향키 위")
        || clause.contains("위키")
        || lower.contains("up")
    {
        return Some("UP".into());
    }
    if clause.contains("아래쪽") || clause.contains("방향키 아래") || lower.contains("down")
    {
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
    let mut state_vars = Vec::new();
    let mut timer_pools = Vec::new();
    let mut reaction_windows = Vec::new();
    let mut behavior_rules = Vec::new();
    let mut candidate = active_keymap.clone();

    let has_cycle = prompt.contains("순환") || prompt.contains("1-2-3");
    let has_pool =
        prompt.contains("동시에") || prompt.contains("가장 처음") || prompt.contains("오래된");
    let has_breather =
        prompt.contains("숨돌리기") || prompt.contains("방지") || prompt.contains("취소");
    let has_relocate = prompt.contains("옮") || prompt.contains("이전") || prompt.contains("유지");

    if has_cycle || has_pool || has_breather || has_relocate {
        state_vars.push(StateVarDef {
            name: "pos".into(),
            initial: 1.0,
        });
        if has_cycle {
            behavior_rules.push(BehaviorRule {
                id: "offline_cycle_pos".into(),
                priority: 10,
                trigger: RuleTrigger::OnKey { key: "UP".into() },
                guards: vec![],
                effects: vec![BehaviorEffect::CycleVar {
                    var: "pos".into(),
                    min: 1,
                    max: 3,
                    step: 1,
                }],
            });
            parts.push("UP 위치 순환(1→2→3)".to_string());
        }
        if has_breather {
            let win_sec = extract_number_before(prompt, "초").unwrap_or(5.0).min(60.0);
            reaction_windows.push(ReactionWindowDef {
                id: "breather".into(),
                duration_seconds: win_sec,
                cancel_keys: vec!["a".into(), "d".into()],
                suppress_target_on_cancel: true,
            });
            for ck in ["a", "d"] {
                behavior_rules.push(BehaviorRule {
                    id: format!("offline_cancel_breather_{ck}"),
                    priority: 100,
                    trigger: RuleTrigger::OnKey { key: ck.into() },
                    guards: vec![BehaviorGuard::WindowOpen {
                        window_id: "breather".into(),
                    }],
                    effects: vec![BehaviorEffect::CancelWindow {
                        window_id: "breather".into(),
                    }],
                });
            }
            parts.push(format!("반응창({win_sec}초 A/D 우선 취소)"));
        }
        if has_pool {
            let dur = extract_number_before(prompt, "초 타이머").unwrap_or(30.0);
            timer_pools.push(TimerPoolDef {
                id: "slot_pool".into(),
                duration_seconds: dur,
                max_slots: 3,
                on_full: PoolFullPolicy::RefreshOldest,
                on_retrigger: PoolRetriggerPolicy::AddOrFullPolicy,
            });
            let mut guards = Vec::new();
            if has_breather {
                guards.push(BehaviorGuard::WindowClosed {
                    window_id: "breather".into(),
                });
            }
            behavior_rules.push(BehaviorRule {
                id: "offline_pool_d".into(),
                priority: 10,
                trigger: RuleTrigger::OnKey { key: "d".into() },
                guards,
                effects: vec![BehaviorEffect::TriggerPool {
                    pool_id: "slot_pool".into(),
                    key_by_var: Some("pos".into()),
                }],
            });
            parts.push(format!("D 3슬롯 풀({dur}초, 최선입 갱신)"));
        }
        if has_relocate {
            let dur = if prompt.contains("1분") { 60.0 } else { 60.0 };
            timer_pools.push(TimerPoolDef {
                id: "relocate_pool".into(),
                duration_seconds: dur,
                max_slots: 1,
                on_full: PoolFullPolicy::RefreshOldest,
                on_retrigger: PoolRetriggerPolicy::RelocateKeepExpiry,
            });
            behavior_rules.push(BehaviorRule {
                id: "offline_relocate_2".into(),
                priority: 10,
                trigger: RuleTrigger::OnKey { key: "2".into() },
                guards: vec![],
                effects: vec![BehaviorEffect::TriggerPool {
                    pool_id: "relocate_pool".into(),
                    key_by_var: Some("pos".into()),
                }],
            });
            parts.push(format!("2키 위치이전 타이머({dur}초 만료유지)"));
        }
        candidate.state_vars.extend(state_vars.clone());
        candidate.timer_pools.extend(timer_pools.clone());
        candidate.reaction_windows.extend(reaction_windows.clone());
        candidate.behavior_rules.extend(behavior_rules.clone());
    } else {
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
    }

    candidate
        .normalize_and_validate_studio_lanes()
        .map_err(|e| AssistantError::Validation(e.to_string()))?;

    let explanation = format!(
        "오프라인 파서로 {}개 항목을 준비했습니다: {}",
        rules.len() + behavior_rules.len(),
        parts.join(", ")
    );

    Ok(AssistantProposal {
        explanation,
        proposed_rules: rules,
        proposed_state_vars: state_vars,
        proposed_timer_pools: timer_pools,
        proposed_reaction_windows: reaction_windows,
        proposed_behavior_rules: behavior_rules,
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
        "You are the Adaptive Runner rule assistant. Convert the user's game automation GOAL into composable rules.\n\
        Available keys: {:?}\n\
        Existing active rules: {}\n\
        You have TWO compatible output layers (use BOTH or EITHER as needed — NEVER ask for custom node types or claim something cannot be expressed):\n\
        1. Simple periodic rules: `proposed_rules` = [{{\"keys\": [\"KEY\"], \"conditions\": [{{\"state_index\": 0, \"operator\": \"gte\", \"value\": 0.5}}], \"minimum_interval_seconds\": 0.5, \"refresh_interval_seconds\": 19.0}}]\n\
        2. Composable stateful primitives (for cycles, multi-slot timers, relocation, or cancel gates):\n\
           - `proposed_state_vars`: [{{\"name\": \"pos\", \"initial\": 1}}]\n\
           - `proposed_timer_pools`: [{{\"id\": \"pool_id\", \"duration_seconds\": 30.0, \"max_slots\": 3, \"on_full\": \"refresh_oldest|drop_oldest|reject\", \"on_retrigger\": \"add_or_full_policy|relocate_keep_expiry|reset_all\"}}]\n\
           - `proposed_reaction_windows`: [{{\"id\": \"win_id\", \"duration_seconds\": 5.0, \"cancel_keys\": [\"a\", \"d\"], \"suppress_target_on_cancel\": true}}]\n\
           - `proposed_behavior_rules`: [{{\"id\": \"rule_id\", \"priority\": 10, \"trigger\": {{\"kind\": \"on_key\", \"key\": \"UP\"}} | {{\"kind\": \"on_interval\", \"seconds\": 10.0}} | {{\"kind\": \"on_timer_expire\", \"pool_id\": \"...\"}}, \"guards\": [{{\"kind\": \"window_closed\", \"window_id\": \"...\"}} | {{\"kind\": \"window_open\", \"window_id\": \"...\"}} | {{\"kind\": \"var_compare\", \"var\": \"pos\", \"operator\": \"eq\", \"value\": 1}}], \"effects\": [{{\"kind\": \"cycle_var\", \"var\": \"pos\", \"min\": 1, \"max\": 3, \"step\": 1}} | {{\"kind\": \"trigger_pool\", \"pool_id\": \"...\", \"key_by_var\": \"pos\"}} | {{\"kind\": \"cancel_window\", \"window_id\": \"...\"}} | {{\"kind\": \"dispatch_keys\", \"keys\": [\"d\"]}}]}}]\n\
        Return ONLY valid JSON with `explanation` (Korean, 1-3 sentences), `proposed_rules` (array), and any needed `proposed_state_vars`, `proposed_timer_pools`, `proposed_reaction_windows`, `proposed_behavior_rules`.",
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
    num_str
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
}

fn extract_number_after(text: &str, marker: &str) -> Option<f64> {
    let pos = text.find(marker)? + marker.len();
    let rest = text[pos..].trim_start();
    let num_str: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    num_str
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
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
        assert_eq!(
            proposal.proposed_rules[0].refresh_interval_seconds,
            Some(15.0)
        );
    }

    #[test]
    fn offline_parser_builds_valid_multi_rule_proposal() {
        let km = KeymapConfig::default();
        let proposal = propose_rules_offline("19초마다 D 키 그리고 스페이스 3초마다", &km).unwrap();
        assert!(!proposal.used_remote_llm);
        assert_eq!(proposal.proposed_rules.len(), 2);
        assert_eq!(proposal.proposed_rules[0].keys, vec!["d"]);
        assert_eq!(
            proposal.proposed_rules[0].refresh_interval_seconds,
            Some(19.0)
        );
        assert_eq!(proposal.proposed_rules[1].keys, vec!["SPACE"]);
        assert_eq!(
            proposal.proposed_rules[1].refresh_interval_seconds,
            Some(3.0)
        );
    }

    #[test]
    fn offline_parser_compiles_stateful_cycle_pool_breather_and_relocate() {
        let km = KeymapConfig::default();
        let prompt = "방향키 위키로 1-2-3 순환 이동, D키로 동시에 3개 30초 타이머 작동하며 가장 처음 타이머 갱신, 숨돌리기 5초 내 A/D로 방지, 2키로 1분 타이머 이전 유지";
        let proposal = propose_rules_offline(prompt, &km).unwrap();
        assert_eq!(proposal.proposed_state_vars.len(), 1);
        assert_eq!(proposal.proposed_timer_pools.len(), 2);
        assert_eq!(proposal.proposed_reaction_windows.len(), 1);
        assert!(proposal.proposed_behavior_rules.len() >= 5);
    }
}
