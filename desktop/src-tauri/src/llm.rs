//! Natural-language rule assistant with OS keyring API-key storage + workspace fallback,
//! prompt-cache-friendly fixed system prefix, full keymap snapshot context,
//! incremental upsert/remove patch merging, multi-rule offline parser, and pre-preview validation.

use crate::project_store::ProjectContextMemory;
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

#[cfg(not(test))]
const KEYRING_SERVICE: &str = "adaptive-runner-desktop";
#[cfg(test)]
const KEYRING_SERVICE: &str = "adaptive-runner-desktop-test";
const KEYRING_USER: &str = "coarena-api-key";

/// Immutable system prompt prefix — kept byte-for-byte stable across turns and projects
/// so upstream LLM APIs maximize automatic Prompt/Prefix Cache hits.
pub const STATIC_SYSTEM_PROMPT: &str = "\
You are the Adaptive Runner incremental rule assistant. Convert the user's game automation GOAL into composable, incremental rule patches without wiping unrelated existing rules.

You have TWO compatible output layers (use BOTH or EITHER as needed — NEVER ask for custom node types or claim something cannot be expressed):
1. Simple periodic rules: `proposed_rules` = [{\"keys\": [\"KEY\"], \"conditions\": [{\"state_index\": 0, \"operator\": \"gte\", \"value\": 0.5}], \"minimum_interval_seconds\": 0.5, \"refresh_interval_seconds\": 19.0}]
2. Composable stateful primitives (for cycles, multi-slot timers, relocation, or cancel gates):
   - `proposed_state_vars`: [{\"name\": \"pos\", \"initial\": 1}]
   - `proposed_timer_pools`: [{\"id\": \"pool_id\", \"duration_seconds\": 30.0, \"max_slots\": 3, \"on_full\": \"refresh_oldest|drop_oldest|reject\", \"on_retrigger\": \"add_or_full_policy|relocate_keep_expiry|reset_all\"}]
   - `proposed_reaction_windows`: [{\"id\": \"win_id\", \"duration_seconds\": 5.0, \"cancel_keys\": [\"a\", \"d\"], \"suppress_target_on_cancel\": true}]
   - `proposed_behavior_rules`: [{\"id\": \"rule_id\", \"priority\": 10, \"trigger\": {\"kind\": \"on_key\", \"key\": \"UP\"} | {\"kind\": \"on_interval\", \"seconds\": 10.0} | {\"kind\": \"on_timer_expire\", \"pool_id\": \"...\"}, \"guards\": [{\"kind\": \"window_closed\", \"window_id\": \"...\"} | {\"kind\": \"window_open\", \"window_id\": \"...\"} | {\"kind\": \"var_compare\", \"var\": \"pos\", \"operator\": \"eq\", \"value\": 1}], \"effects\": [{\"kind\": \"cycle_var\", \"var\": \"pos\", \"min\": 1, \"max\": 3, \"step\": 1} | {\"kind\": \"trigger_pool\", \"pool_id\": \"...\", \"key_by_var\": \"pos\"} | {\"kind\": \"cancel_window\", \"window_id\": \"...\"} | {\"kind\": \"dispatch_keys\", \"keys\": [\"d\"]} | {\"kind\": \"dispatch_random_key\", \"keys\": [\"a\", \"s\", \"d\"]}]}]
   (Use `dispatch_random_key` whenever the user asks to press ONE random key from a set, instead of creating CycleVar rules!)

INCREMENTAL PATCH RULES (CRITICAL):
- Treat the project's existing rules as persistent state. Work INCREMENTALLY.
- NEVER repeat unchanged existing rules in `proposed_*`. Return ONLY newly added or modified items.
- To MODIFY an existing rule or primitive without touching others, emit its updated object with the same `keys` (for `proposed_rules`), same `name` (for `proposed_state_vars`), or same `id` (for `proposed_timer_pools`, `proposed_reaction_windows`, `proposed_behavior_rules`). The app will upsert in place.
- To REMOVE an existing item, list its key/name/id in the optional removal arrays: `remove_rule_keys`, `remove_state_vars`, `remove_timer_pools`, `remove_reaction_windows`, `remove_behavior_rules`.
- Return ONLY valid JSON with `explanation` (Korean, 1-3 sentences), `proposed_rules` (array), and any needed `proposed_*` or `remove_*` arrays.";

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
    #[serde(default)]
    pub proposed_rules: Vec<InputRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_state_vars: Vec<StateVarDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_timer_pools: Vec<TimerPoolDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_reaction_windows: Vec<ReactionWindowDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposed_behavior_rules: Vec<BehaviorRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_rule_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_state_vars: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_timer_pools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_reaction_windows: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove_behavior_rules: Vec<String>,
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
    #[serde(default)]
    remove_rule_keys: Vec<String>,
    #[serde(default)]
    remove_state_vars: Vec<String>,
    #[serde(default)]
    remove_timer_pools: Vec<String>,
    #[serde(default)]
    remove_reaction_windows: Vec<String>,
    #[serde(default)]
    remove_behavior_rules: Vec<String>,
}

fn workspace_api_key_path(workspace: &Path) -> std::path::PathBuf {
    workspace.join(".adaptive-runner").join("api-key.txt")
}

fn write_workspace_api_key(workspace: &Path, key: &str) -> Result<(), AssistantError> {
    let path = workspace_api_key_path(workspace);
    crate::security_io::write_secure_atomic(&path, key.as_bytes())
        .map_err(|e| AssistantError::Keyring(e.to_string()))
}

/// Persists the API key into the OS credential store with readback verification,
/// automatically falling back to the workspace `.adaptive-runner/api-key.txt` file
/// when the OS keyring is unavailable or returns a non-persistent backend.
pub fn save_api_key_with_workspace(
    api_key: &str,
    workspace: Option<&Path>,
) -> Result<&'static str, AssistantError> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
            let _ = entry.delete_credential();
        }
        if let Some(ws) = workspace {
            let _ = fs::remove_file(workspace_api_key_path(ws));
        }
        return Ok("none");
    }

    let keyring_error = match keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
        Ok(entry) => match entry.set_password(trimmed) {
            Ok(()) => {
                // Verify readback via a fresh Entry so non-persistent mock backends are caught.
                let readback_ok = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
                    .ok()
                    .and_then(|check| check.get_password().ok())
                    .map(|val| val.trim() == trimmed)
                    .unwrap_or(false);
                if readback_ok {
                    if let Some(ws) = workspace {
                        let _ = fs::remove_file(workspace_api_key_path(ws));
                    }
                    return Ok("keyring");
                }
                "OS keyring did not persist credential on readback".to_string()
            }
            Err(err) => err.to_string(),
        },
        Err(err) => err.to_string(),
    };

    if let Some(ws) = workspace {
        write_workspace_api_key(ws, trimmed)?;
        return Ok("workspace_file");
    }

    Err(AssistantError::Keyring(keyring_error))
}

pub fn save_api_key(api_key: &str) -> Result<(), AssistantError> {
    save_api_key_with_workspace(api_key, None).map(|_| ())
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
        let file_path = workspace_api_key_path(ws);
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

/// Applies an `AssistantProposal` incrementally onto `active_keymap`:
/// 1) Removes explicitly listed keys/names/ids.
/// 2) Upserts rules & stateful primitives in place (updating matching keys/names/ids
///    and appending new ones without wiping unrelated existing rules).
/// 3) Validates the resulting keymap cleanly before returning.
pub fn apply_proposal_to_keymap(
    active_keymap: &KeymapConfig,
    proposal: &AssistantProposal,
) -> Result<KeymapConfig, AssistantError> {
    let mut candidate = active_keymap.clone();

    if !proposal.remove_rule_keys.is_empty() {
        let remove_set: Vec<String> = proposal
            .remove_rule_keys
            .iter()
            .filter_map(|k| normalize_key_name(k).ok())
            .collect();
        candidate.input_rules.retain(|rule| {
            !rule.keys.iter().any(|rk| {
                normalize_key_name(rk)
                    .map(|nk| remove_set.contains(&nk))
                    .unwrap_or(false)
            })
        });
    }
    if !proposal.remove_state_vars.is_empty() {
        candidate
            .state_vars
            .retain(|sv| !proposal.remove_state_vars.iter().any(|n| n == &sv.name));
    }
    if !proposal.remove_timer_pools.is_empty() {
        candidate
            .timer_pools
            .retain(|tp| !proposal.remove_timer_pools.iter().any(|id| id == &tp.id));
    }
    if !proposal.remove_reaction_windows.is_empty() {
        candidate
            .reaction_windows
            .retain(|rw| !proposal.remove_reaction_windows.iter().any(|id| id == &rw.id));
    }
    if !proposal.remove_behavior_rules.is_empty() {
        candidate
            .behavior_rules
            .retain(|br| !proposal.remove_behavior_rules.iter().any(|id| id == &br.id));
    }

    for mut rule in proposal.proposed_rules.clone() {
        rule.normalize_and_validate()
            .map_err(|e| AssistantError::Validation(e.to_string()))?;
        if let Some(existing) = candidate
            .input_rules
            .iter_mut()
            .find(|r| r.keys == rule.keys && r.conditions == rule.conditions)
        {
            *existing = rule;
        } else {
            candidate.input_rules.push(rule);
        }
    }

    for sv in &proposal.proposed_state_vars {
        if let Some(existing) = candidate.state_vars.iter_mut().find(|v| v.name == sv.name) {
            *existing = sv.clone();
        } else {
            candidate.state_vars.push(sv.clone());
        }
    }

    for tp in &proposal.proposed_timer_pools {
        if let Some(existing) = candidate.timer_pools.iter_mut().find(|p| p.id == tp.id) {
            *existing = tp.clone();
        } else {
            candidate.timer_pools.push(tp.clone());
        }
    }

    for rw in &proposal.proposed_reaction_windows {
        if let Some(existing) = candidate
            .reaction_windows
            .iter_mut()
            .find(|w| w.id == rw.id)
        {
            *existing = rw.clone();
        } else {
            candidate.reaction_windows.push(rw.clone());
        }
    }

    for br in &proposal.proposed_behavior_rules {
        if let Some(existing) = candidate.behavior_rules.iter_mut().find(|r| r.id == br.id) {
            *existing = br.clone();
        } else {
            candidate.behavior_rules.push(br.clone());
        }
    }

    candidate
        .normalize_and_validate_studio_lanes()
        .map_err(|e| AssistantError::Validation(e.to_string()))?;

    Ok(candidate)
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

    if parsed.proposed_rules.len() > 64 || parsed.proposed_behavior_rules.len() > 64 {
        return Err(AssistantError::Validation(
            "proposal exceeds maximum 64 rules per patch".into(),
        ));
    }
    let mut normalized_rules = Vec::with_capacity(parsed.proposed_rules.len());
    for mut rule in parsed.proposed_rules {
        rule.normalize_and_validate()
            .map_err(|e| AssistantError::Validation(e.to_string()))?;
        normalized_rules.push(rule);
    }

    let proposal = AssistantProposal {
        explanation: parsed.explanation,
        proposed_rules: normalized_rules,
        proposed_state_vars: parsed.proposed_state_vars,
        proposed_timer_pools: parsed.proposed_timer_pools,
        proposed_reaction_windows: parsed.proposed_reaction_windows,
        proposed_behavior_rules: parsed.proposed_behavior_rules,
        remove_rule_keys: parsed.remove_rule_keys,
        remove_state_vars: parsed.remove_state_vars,
        remove_timer_pools: parsed.remove_timer_pools,
        remove_reaction_windows: parsed.remove_reaction_windows,
        remove_behavior_rules: parsed.remove_behavior_rules,
        used_remote_llm,
        model_used: model_used.to_string(),
    };

    // Dry-run incremental merge + validation before presenting preview.
    let _ = apply_proposal_to_keymap(active_keymap, &proposal)?;
    Ok(proposal)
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
    let mut remove_rule_keys = Vec::new();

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
            let dur = 60.0;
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
    } else {
        for clause in targets {
            let wants_remove =
                clause.contains("삭제") || clause.contains("제거") || clause.contains("빼");
            let raw_key = detect_key_in_clause(clause).unwrap_or_else(|| "d".into());
            let key = normalize_key_name(&raw_key)
                .map_err(|e| AssistantError::Validation(e.to_string()))?;
            if wants_remove {
                parts.push(format!("{} 제거", key.to_uppercase()));
                remove_rule_keys.push(key);
                continue;
            }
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
            if let Some(r) = refresh {
                parts.push(format!("{} ({}초마다)", key.to_uppercase(), r));
            } else {
                parts.push(format!("{} (최소 {}초)", key.to_uppercase(), safe_min));
            }
            rules.push(rule);
        }
    }

    let explanation = format!(
        "오프라인 파서로 {}개 항목을 준비했습니다: {}",
        rules.len() + behavior_rules.len() + remove_rule_keys.len(),
        parts.join(", ")
    );

    let proposal = AssistantProposal {
        explanation,
        proposed_rules: rules,
        proposed_state_vars: state_vars,
        proposed_timer_pools: timer_pools,
        proposed_reaction_windows: reaction_windows,
        proposed_behavior_rules: behavior_rules,
        remove_rule_keys,
        remove_state_vars: vec![],
        remove_timer_pools: vec![],
        remove_reaction_windows: vec![],
        remove_behavior_rules: vec![],
        used_remote_llm: false,
        model_used: "offline-parser".to_string(),
    };

    let _ = apply_proposal_to_keymap(active_keymap, &proposal)?;
    Ok(proposal)
}

/// Builds the dynamic per-project context message kept separate from `STATIC_SYSTEM_PROMPT`
/// so the fixed system prefix remains cacheable while the LLM still sees all active rules
/// and rolling project memory.
pub fn build_project_context_block(
    active_keymap: &KeymapConfig,
    context_memory: Option<&ProjectContextMemory>,
) -> String {
    let available_keys: Vec<&str> = active_keymap
        .action_keys
        .values()
        .chain(active_keymap.noise_keys.iter())
        .map(String::as_str)
        .collect();

    let active_snapshot = serde_json::json!({
        "available_keys": available_keys,
        "input_rules": active_keymap.input_rules,
        "state_vars": active_keymap.state_vars,
        "timer_pools": active_keymap.timer_pools,
        "reaction_windows": active_keymap.reaction_windows,
        "behavior_rules": active_keymap.behavior_rules,
    });

    let mut sections = Vec::new();
    if let Some(mem) = context_memory {
        if !mem.domain_notes.is_empty() {
            sections.push(format!(
                "[Project Notes]\n{}",
                mem.domain_notes.join("\n")
            ));
        }
        if !mem.rolling_summary.trim().is_empty() {
            sections.push(format!(
                "[Earlier Conversation Summary]\n{}",
                mem.rolling_summary.trim()
            ));
        }
    }
    sections.push(format!(
        "[Current Active Project Rules Snapshot — do NOT repeat unchanged items]\n{}",
        serde_json::to_string(&active_snapshot).unwrap_or_else(|_| "{}".into())
    ));
    sections.join("\n\n")
}

pub fn propose_rules(
    prompt: &str,
    active_keymap: &KeymapConfig,
) -> Result<AssistantProposal, AssistantError> {
    propose_rules_with_context(prompt, active_keymap, None, None, &[], None)
}

pub fn propose_rules_with_options(
    prompt: &str,
    active_keymap: &KeymapConfig,
    model: Option<&str>,
    workspace: Option<&Path>,
    recent_history: &[(String, String)],
) -> Result<AssistantProposal, AssistantError> {
    propose_rules_with_context(prompt, active_keymap, model, workspace, recent_history, None)
}

pub fn propose_rules_with_context(
    prompt: &str,
    active_keymap: &KeymapConfig,
    model: Option<&str>,
    workspace: Option<&Path>,
    recent_history: &[(String, String)],
    context_memory: Option<&ProjectContextMemory>,
) -> Result<AssistantProposal, AssistantError> {
    let Some((api_key, _source)) = load_api_key_with_workspace(workspace) else {
        return propose_rules_offline(prompt, active_keymap);
    };

    let selected_model = model
        .map(str::trim)
        .filter(|m| SUPPORTED_MODELS.contains(m))
        .unwrap_or(DEFAULT_MODEL);

    let mut messages = vec![serde_json::json!({
        "role": "system",
        "content": STATIC_SYSTEM_PROMPT,
    })];

    for (role, content) in recent_history.iter().rev().take(8).rev() {
        if !content.trim().is_empty() && (role == "user" || role == "assistant") {
            messages.push(serde_json::json!({ "role": role, "content": content }));
        }
    }

    let project_context = build_project_context_block(active_keymap, context_memory);
    messages.push(serde_json::json!({
        "role": "user",
        "content": format!("{project_context}\n\n[User Request]\n{prompt}"),
    }));

    let body = serde_json::json!({
        "model": selected_model,
        "temperature": 0.1,
        "max_tokens": 4096,
        "messages": messages,
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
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
    let finish_reason = json["choices"][0]["finish_reason"].as_str().unwrap_or("");
    let content = json["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| AssistantError::Parse("missing choices[0].message.content".into()))?;

    parse_and_validate_response_with_model(content, active_keymap, true, selected_model).map_err(|err| {
        if finish_reason == "length" {
            AssistantError::Parse(
                "AI 응답이 최대 길이에서 잘려 JSON이 완성되지 않았습니다. 규칙을 2~3단계로 나누어 요청해 주세요."
                    .into(),
            )
        } else {
            err
        }
    })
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
    use tempfile::TempDir;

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

    #[test]
    fn incremental_patch_upserts_and_removes_without_wiping_unrelated_rules() {
        let mut km = KeymapConfig::default();
        km.input_rules = vec![
            InputRule {
                keys: vec!["d".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.5,
                refresh_interval_seconds: Some(19.0),
            },
            InputRule {
                keys: vec!["UP".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.5,
                refresh_interval_seconds: Some(2.0),
            },
        ];

        let raw = r#"{
            "explanation": "D키 주기를 15초로 갱신하고 UP 규칙은 제거했습니다.",
            "proposed_rules": [{"keys": ["d"], "minimum_interval_seconds": 0.5, "refresh_interval_seconds": 15.0}],
            "remove_rule_keys": ["UP"]
        }"#;
        let proposal = parse_and_validate_response(raw, &km, true).unwrap();
        let merged = apply_proposal_to_keymap(&km, &proposal).unwrap();
        assert_eq!(merged.input_rules.len(), 1);
        assert_eq!(merged.input_rules[0].keys, vec!["d"]);
        assert_eq!(merged.input_rules[0].refresh_interval_seconds, Some(15.0));
    }

    #[test]
    fn project_context_block_includes_all_stateful_primitives_and_memory() {
        let mut km = KeymapConfig::default();
        km.state_vars.push(StateVarDef {
            name: "pos".into(),
            initial: 1.0,
        });
        let mem = ProjectContextMemory {
            rolling_summary: "- U: 보스전 3슬롯 루틴".into(),
            summarized_turn_count: 2,
            domain_notes: vec!["D=설치기".into()],
        };
        let block = build_project_context_block(&km, Some(&mem));
        assert!(block.contains("\"state_vars\""));
        assert!(block.contains("\"pos\""));
        assert!(block.contains("보스전 3슬롯 루틴"));
        assert!(block.contains("D=설치기"));
    }

    #[test]
    fn save_api_key_with_workspace_persists_and_clears_via_fallback() {
        let dir = TempDir::new().unwrap();
        let source = save_api_key_with_workspace("coa_test_secret_123", Some(dir.path())).unwrap();
        assert!(source == "keyring" || source == "workspace_file");
        if env::var("ADAPTIVE_RUNNER_API_KEY").ok().filter(|v| !v.trim().is_empty()).is_none() {
            let loaded = load_api_key_with_workspace(Some(dir.path()));
            assert_eq!(loaded.map(|(k, _)| k).as_deref(), Some("coa_test_secret_123"));
        }
        let cleared = save_api_key_with_workspace("", Some(dir.path())).unwrap();
        assert_eq!(cleared, "none");
        assert!(!workspace_api_key_path(dir.path()).exists());
    }
}
