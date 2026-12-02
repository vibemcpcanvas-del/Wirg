//! Validated keymap and input-rule schema compatible with `adaptive_runner/config.py`.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use thiserror::Error;

pub const STATE_DIM: usize = 14;
pub const KEYBOARD_DIM: usize = 11;
pub const MAX_RULE_INTERVAL_SECONDS: f64 = 3600.0;
pub const ANSI_104_KEY_COUNT: usize = 104;

pub const REQUIRED_ACTIONS: [&str; 8] = [
    "TELEPORT",
    "BATTERY",
    "SNACK",
    "REST",
    "SHOWBOAT",
    "TURN_BACK",
    "TURN_LEFT",
    "TURN_RIGHT",
];

#[derive(Debug, Error)]
pub enum RuleError {
    #[error("key must not be empty")]
    EmptyKey,
    #[error("unsupported key: {0}")]
    UnsupportedKey(String),
    #[error("condition state_index must be from 0 through 13")]
    InvalidStateIndex,
    #[error("condition operator must be eq, ne, lt, lte, gt, or gte")]
    InvalidOperator,
    #[error("{0} must be finite")]
    NonFinite(&'static str),
    #[error("{0} must be finite and from 0 through 3600")]
    IntervalOutOfRange(&'static str),
    #[error("refresh interval must be positive and at least the minimum interval")]
    InvalidRefreshInterval,
    #[error("input rule keys must be non-empty and unique")]
    InvalidRuleKeys,
    #[error("action_keys must contain exactly the supported non-WAIT, non-NOISE actions")]
    InvalidActionKeys,
    #[error("noise_keys must contain at least one key")]
    EmptyNoiseKeys,
    #[error("arm_toggle_key and shutdown_key must be different")]
    DuplicateControlHotkeys,
    #[error("control hotkeys must not overlap action_keys or noise_keys")]
    ControlHotkeyOverlap,
    #[error("tracked_keys must contain exactly 11 keys")]
    InvalidTrackedKeys,
    #[error("input rule keys must match an available action key or noise key")]
    UnknownRuleKey,
    #[error("active input rules conflict because their overlapping key sets are empty")]
    ConflictingRuleKeys,
    #[error("active input rules conflict because minimum interval exceeds refresh interval")]
    ConflictingRuleTiming,
    #[error("invalid behavior primitive: {0}")]
    InvalidBehaviorPrimitive(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputCondition {
    pub state_index: usize,
    pub operator: String,
    pub value: f64,
}

impl InputCondition {
    pub fn validate(&self) -> Result<(), RuleError> {
        if self.state_index >= STATE_DIM {
            return Err(RuleError::InvalidStateIndex);
        }
        if !matches!(
            self.operator.as_str(),
            "eq" | "ne" | "lt" | "lte" | "gt" | "gte"
        ) {
            return Err(RuleError::InvalidOperator);
        }
        if !self.value.is_finite() {
            return Err(RuleError::NonFinite("condition value"));
        }
        Ok(())
    }

    pub fn matches_value(&self, candidate: f64) -> bool {
        match self.operator.as_str() {
            "eq" => candidate == self.value,
            "ne" => candidate != self.value,
            "lt" => candidate < self.value,
            "lte" => candidate <= self.value,
            "gt" => candidate > self.value,
            "gte" => candidate >= self.value,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputRule {
    pub keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<InputCondition>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub minimum_interval_seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_interval_seconds: Option<f64>,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

impl InputRule {
    pub fn normalize_and_validate(&mut self) -> Result<(), RuleError> {
        if self.keys.is_empty() {
            return Err(RuleError::InvalidRuleKeys);
        }
        let mut normalized = Vec::with_capacity(self.keys.len());
        let mut seen = BTreeSet::new();
        for key in &self.keys {
            let canonical = normalize_key_name(key)?;
            if !seen.insert(canonical.clone()) {
                return Err(RuleError::InvalidRuleKeys);
            }
            normalized.push(canonical);
        }
        self.keys = normalized;

        for condition in &self.conditions {
            condition.validate()?;
        }

        if !self.minimum_interval_seconds.is_finite()
            || !(0.0..=MAX_RULE_INTERVAL_SECONDS).contains(&self.minimum_interval_seconds)
        {
            return Err(RuleError::IntervalOutOfRange("minimum interval"));
        }

        if let Some(refresh) = self.refresh_interval_seconds {
            if !refresh.is_finite() || !(0.0..=MAX_RULE_INTERVAL_SECONDS).contains(&refresh) {
                return Err(RuleError::IntervalOutOfRange("refresh interval"));
            }
            if refresh <= 0.0 || refresh < self.minimum_interval_seconds {
                return Err(RuleError::InvalidRefreshInterval);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateVarDef {
    pub name: String,
    #[serde(default)]
    pub initial: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PoolFullPolicy {
    #[default]
    RefreshOldest,
    DropOldest,
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PoolRetriggerPolicy {
    #[default]
    AddOrFullPolicy,
    RelocateKeepExpiry,
    ResetAll,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimerPoolDef {
    pub id: String,
    pub duration_seconds: f64,
    pub max_slots: usize,
    #[serde(default)]
    pub on_full: PoolFullPolicy,
    #[serde(default)]
    pub on_retrigger: PoolRetriggerPolicy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReactionWindowDef {
    pub id: String,
    pub duration_seconds: f64,
    #[serde(default)]
    pub cancel_keys: Vec<String>,
    #[serde(default = "default_true")]
    pub suppress_target_on_cancel: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RuleTrigger {
    OnKey {
        key: String,
    },
    OnInterval {
        seconds: f64,
    },
    OnTimerExpire {
        pool_id: String,
    },
    OnSignal {
        signal: String,
        operator: String,
        value: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BehaviorGuard {
    VarCompare {
        var: String,
        operator: String,
        value: f64,
    },
    WindowOpen {
        window_id: String,
    },
    WindowClosed {
        window_id: String,
    },
    PoolActiveCount {
        pool_id: String,
        operator: String,
        value: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BehaviorEffect {
    CycleVar {
        var: String,
        min: i64,
        max: i64,
        #[serde(default = "default_step_one")]
        step: i64,
    },
    SetVar {
        var: String,
        value: f64,
    },
    AddVar {
        var: String,
        delta: f64,
    },
    TriggerPool {
        pool_id: String,
        #[serde(default)]
        key_by_var: Option<String>,
    },
    OpenWindow {
        window_id: String,
    },
    CancelWindow {
        window_id: String,
    },
    DispatchKeys {
        keys: Vec<String>,
    },
    DispatchRandomKey {
        keys: Vec<String>,
    },
}

fn default_step_one() -> i64 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BehaviorRule {
    pub id: String,
    #[serde(default)]
    pub priority: i32,
    pub trigger: RuleTrigger,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<BehaviorGuard>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<BehaviorEffect>,
}

pub fn compare_operator(op: &str, lhs: f64, rhs: f64) -> bool {
    match op {
        "eq" => (lhs - rhs).abs() < 1e-9,
        "ne" => (lhs - rhs).abs() >= 1e-9,
        "lt" => lhs < rhs,
        "lte" => lhs <= rhs,
        "gt" => lhs > rhs,
        "gte" => lhs >= rhs,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeymapConfig {
    pub action_keys: BTreeMap<String, String>,
    #[serde(default = "default_noise_keys")]
    pub noise_keys: Vec<String>,
    #[serde(default = "default_arm_toggle_key")]
    pub arm_toggle_key: String,
    #[serde(default = "default_shutdown_key")]
    pub shutdown_key: String,
    #[serde(default = "default_tracked_keys")]
    pub tracked_keys: Vec<String>,
    #[serde(default)]
    pub input_rules: Vec<InputRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_vars: Vec<StateVarDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timer_pools: Vec<TimerPoolDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reaction_windows: Vec<ReactionWindowDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub behavior_rules: Vec<BehaviorRule>,
}

fn default_noise_keys() -> Vec<String> {
    ["4", "2", "e", "w", "a", "t", "PAGE_DOWN", "f", "g"]
        .into_iter()
        .map(String::from)
        .collect()
}

fn default_arm_toggle_key() -> String {
    "CAPS_LOCK".to_string()
}

fn default_shutdown_key() -> String {
    "PAUSE".to_string()
}

fn default_tracked_keys() -> Vec<String> {
    [
        "w", "a", "s", "d", "q", "e", "r", "f", "SHIFT", "SPACE", "ENTER",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

impl Default for KeymapConfig {
    fn default() -> Self {
        let mut action_keys = BTreeMap::new();
        action_keys.insert("TELEPORT".into(), "UP".into());
        action_keys.insert("BATTERY".into(), "d".into());
        action_keys.insert("SNACK".into(), "x".into());
        action_keys.insert("REST".into(), "w".into());
        action_keys.insert("SHOWBOAT".into(), "q".into());
        action_keys.insert("TURN_BACK".into(), "s".into());
        action_keys.insert("TURN_LEFT".into(), "LEFT".into());
        action_keys.insert("TURN_RIGHT".into(), "RIGHT".into());
        Self {
            action_keys,
            noise_keys: default_noise_keys(),
            arm_toggle_key: default_arm_toggle_key(),
            shutdown_key: default_shutdown_key(),
            tracked_keys: default_tracked_keys(),
            input_rules: Vec::new(),
            state_vars: Vec::new(),
            timer_pools: Vec::new(),
            reaction_windows: Vec::new(),
            behavior_rules: Vec::new(),
        }
    }
}

impl KeymapConfig {
    pub fn normalize_and_validate(&mut self) -> Result<(), RuleError> {
        let expected: BTreeSet<&str> = REQUIRED_ACTIONS.into_iter().collect();
        let actual: BTreeSet<&str> = self.action_keys.keys().map(String::as_str).collect();
        if actual != expected {
            return Err(RuleError::InvalidActionKeys);
        }

        let mut normalized_actions = BTreeMap::new();
        for (action, key) in &self.action_keys {
            normalized_actions.insert(action.clone(), normalize_key_name(key)?);
        }
        self.action_keys = normalized_actions;

        if self.noise_keys.is_empty() {
            return Err(RuleError::EmptyNoiseKeys);
        }
        self.noise_keys = self
            .noise_keys
            .iter()
            .map(|key| normalize_key_name(key))
            .collect::<Result<Vec<_>, _>>()?;

        self.arm_toggle_key = normalize_key_name(&self.arm_toggle_key)?;
        self.shutdown_key = normalize_key_name(&self.shutdown_key)?;
        let arm_vk = canonical_vk(key_to_vk(&self.arm_toggle_key)?);
        let shutdown_vk = canonical_vk(key_to_vk(&self.shutdown_key)?);
        if arm_vk == shutdown_vk {
            return Err(RuleError::DuplicateControlHotkeys);
        }

        let mut reserved_vks = BTreeSet::new();
        for key in self.action_keys.values().chain(self.noise_keys.iter()) {
            for part in chord_key_names(key)? {
                reserved_vks.insert(canonical_vk(key_to_vk(&part)?));
            }
        }
        if reserved_vks.contains(&arm_vk) || reserved_vks.contains(&shutdown_vk) {
            return Err(RuleError::ControlHotkeyOverlap);
        }

        if self.tracked_keys.len() != KEYBOARD_DIM {
            return Err(RuleError::InvalidTrackedKeys);
        }
        self.tracked_keys = self
            .tracked_keys
            .iter()
            .map(|key| normalize_key_name(key))
            .collect::<Result<Vec<_>, _>>()?;
        if self.tracked_keys.iter().any(|key| key.contains('+')) {
            return Err(RuleError::InvalidTrackedKeys);
        }

        let available: BTreeSet<String> = self
            .action_keys
            .values()
            .chain(self.noise_keys.iter())
            .cloned()
            .collect();

        for rule in &mut self.input_rules {
            rule.normalize_and_validate()?;
            if rule.keys.iter().any(|k| !available.contains(k)) {
                return Err(RuleError::UnknownRuleKey);
            }
        }

        validate_rule_set_consistency(&self.input_rules)?;
        self.normalize_and_validate_behavior_primitives()?;
        Ok(())
    }

    /// Consumer-studio validation that automatically adds non-reserved keys to `noise_keys`
    /// and validates per-key timing conflicts without forbidding independent multi-key rule lanes.
    pub fn normalize_and_validate_studio_lanes(&mut self) -> Result<(), RuleError> {
        let expected: BTreeSet<&str> = REQUIRED_ACTIONS.into_iter().collect();
        let actual: BTreeSet<&str> = self.action_keys.keys().map(String::as_str).collect();
        if actual != expected {
            return Err(RuleError::InvalidActionKeys);
        }

        let mut normalized_actions = BTreeMap::new();
        for (action, key) in &self.action_keys {
            normalized_actions.insert(action.clone(), normalize_key_name(key)?);
        }
        self.action_keys = normalized_actions;

        if self.noise_keys.is_empty() {
            return Err(RuleError::EmptyNoiseKeys);
        }
        self.noise_keys = self
            .noise_keys
            .iter()
            .map(|key| normalize_key_name(key))
            .collect::<Result<Vec<_>, _>>()?;

        self.arm_toggle_key = normalize_key_name(&self.arm_toggle_key)?;
        self.shutdown_key = normalize_key_name(&self.shutdown_key)?;
        let arm_vk = canonical_vk(key_to_vk(&self.arm_toggle_key)?);
        let shutdown_vk = canonical_vk(key_to_vk(&self.shutdown_key)?);
        if arm_vk == shutdown_vk {
            return Err(RuleError::DuplicateControlHotkeys);
        }

        let mut available: BTreeSet<String> = self
            .action_keys
            .values()
            .chain(self.noise_keys.iter())
            .cloned()
            .collect();

        for rule in &mut self.input_rules {
            rule.normalize_and_validate()?;
            for key in &rule.keys {
                let overlaps_control = chord_key_names(key)?.iter().try_fold(
                    false,
                    |overlaps, part| -> Result<bool, RuleError> {
                        let vk = canonical_vk(key_to_vk(part)?);
                        Ok(overlaps || vk == arm_vk || vk == shutdown_vk)
                    },
                )?;
                if overlaps_control {
                    return Err(RuleError::ControlHotkeyOverlap);
                }
                if available.insert(key.clone()) {
                    self.noise_keys.push(key.clone());
                }
            }
        }

        // Check per-key timing consistency across rules sharing the same key.
        let mut min_intervals: HashMap<String, f64> = HashMap::new();
        let mut refresh_intervals: HashMap<String, f64> = HashMap::new();
        for rule in &self.input_rules {
            for key in &rule.keys {
                let entry = min_intervals.entry(key.clone()).or_insert(0.0);
                *entry = entry.max(rule.minimum_interval_seconds);
                if let Some(refresh) = rule.refresh_interval_seconds {
                    refresh_intervals
                        .entry(key.clone())
                        .and_modify(|current| *current = current.min(refresh))
                        .or_insert(refresh);
                }
            }
        }
        for (key, refresh) in refresh_intervals {
            if min_intervals.get(&key).copied().unwrap_or(0.0) > refresh {
                return Err(RuleError::ConflictingRuleTiming);
            }
        }
        self.normalize_and_validate_behavior_primitives()?;
        Ok(())
    }

    pub fn normalize_and_validate_behavior_primitives(&mut self) -> Result<(), RuleError> {
        let arm_vk = canonical_vk(key_to_vk(&self.arm_toggle_key)?);
        let shutdown_vk = canonical_vk(key_to_vk(&self.shutdown_key)?);

        let mut var_names = BTreeSet::new();
        for v in &mut self.state_vars {
            v.name = v.name.trim().to_string();
            if v.name.is_empty() || !var_names.insert(v.name.clone()) {
                return Err(RuleError::InvalidBehaviorPrimitive(
                    "state_vars must have non-empty unique names".into(),
                ));
            }
            if !v.initial.is_finite() {
                return Err(RuleError::NonFinite("state_var initial"));
            }
        }

        if self.input_rules.len() > 64 || self.behavior_rules.len() > 64 {
            return Err(RuleError::InvalidBehaviorPrimitive(
                "rule count exceeds 64-rule safety cap".into(),
            ));
        }

        let mut pool_ids = BTreeSet::new();
        for p in &mut self.timer_pools {
            p.id = p.id.trim().to_string();
            if p.id.is_empty() || !pool_ids.insert(p.id.clone()) {
                return Err(RuleError::InvalidBehaviorPrimitive(
                    "timer_pools must have non-empty unique ids".into(),
                ));
            }
            if !p.duration_seconds.is_finite()
                || p.duration_seconds <= 0.0
                || p.duration_seconds > MAX_RULE_INTERVAL_SECONDS
            {
                return Err(RuleError::IntervalOutOfRange("timer_pool duration_seconds"));
            }
            if p.max_slots == 0 || p.max_slots > 32 {
                return Err(RuleError::InvalidBehaviorPrimitive(
                    "timer_pool max_slots must be between 1 and 32".into(),
                ));
            }
        }

        let mut window_ids = BTreeSet::new();
        for w in &mut self.reaction_windows {
            w.id = w.id.trim().to_string();
            if w.id.is_empty() || !window_ids.insert(w.id.clone()) {
                return Err(RuleError::InvalidBehaviorPrimitive(
                    "reaction_windows must have non-empty unique ids".into(),
                ));
            }
            if !w.duration_seconds.is_finite()
                || w.duration_seconds <= 0.0
                || w.duration_seconds > MAX_RULE_INTERVAL_SECONDS
            {
                return Err(RuleError::IntervalOutOfRange(
                    "reaction_window duration_seconds",
                ));
            }
            let mut norm_cancel = Vec::with_capacity(w.cancel_keys.len());
            for k in &w.cancel_keys {
                let canonical = normalize_key_name(k)?;
                let overlaps_control = chord_key_names(&canonical)?.iter().try_fold(
                    false,
                    |overlaps, part| -> Result<bool, RuleError> {
                        let vk = canonical_vk(key_to_vk(part)?);
                        Ok(overlaps || vk == arm_vk || vk == shutdown_vk)
                    },
                )?;
                if overlaps_control {
                    return Err(RuleError::ControlHotkeyOverlap);
                }
                norm_cancel.push(canonical);
            }
            w.cancel_keys = norm_cancel;
        }

        let mut rule_ids = BTreeSet::new();
        for rule in &mut self.behavior_rules {
            rule.id = rule.id.trim().to_string();
            if rule.id.is_empty() || !rule_ids.insert(rule.id.clone()) {
                return Err(RuleError::InvalidBehaviorPrimitive(
                    "behavior_rules must have non-empty unique ids".into(),
                ));
            }
            match &mut rule.trigger {
                RuleTrigger::OnKey { key } => {
                    *key = normalize_key_name(key)?;
                    let overlaps_control = chord_key_names(key)?.iter().try_fold(
                        false,
                        |overlaps, part| -> Result<bool, RuleError> {
                            let vk = canonical_vk(key_to_vk(part)?);
                            Ok(overlaps || vk == arm_vk || vk == shutdown_vk)
                        },
                    )?;
                    if overlaps_control {
                        return Err(RuleError::ControlHotkeyOverlap);
                    }
                }
                RuleTrigger::OnInterval { seconds } => {
                    if !seconds.is_finite()
                        || *seconds < 0.05
                        || *seconds > MAX_RULE_INTERVAL_SECONDS
                    {
                        return Err(RuleError::IntervalOutOfRange("behavior trigger interval"));
                    }
                }
                RuleTrigger::OnTimerExpire { pool_id } => {
                    if !pool_ids.contains(pool_id.trim()) {
                        return Err(RuleError::InvalidBehaviorPrimitive(format!(
                            "unknown timer_pool in trigger: {pool_id}"
                        )));
                    }
                }
                RuleTrigger::OnSignal {
                    signal,
                    operator,
                    value,
                } => {
                    if signal.trim().is_empty() || !value.is_finite() {
                        return Err(RuleError::InvalidBehaviorPrimitive(
                            "invalid signal trigger".into(),
                        ));
                    }
                    if !matches!(operator.as_str(), "eq" | "ne" | "lt" | "lte" | "gt" | "gte") {
                        return Err(RuleError::InvalidOperator);
                    }
                }
            }
            for guard in &rule.guards {
                match guard {
                    BehaviorGuard::VarCompare {
                        var,
                        operator,
                        value,
                    } => {
                        if !var_names.contains(var.as_str()) {
                            return Err(RuleError::InvalidBehaviorPrimitive(format!(
                                "unknown state_var in guard: {var}"
                            )));
                        }
                        if !matches!(operator.as_str(), "eq" | "ne" | "lt" | "lte" | "gt" | "gte") {
                            return Err(RuleError::InvalidOperator);
                        }
                        if !value.is_finite() {
                            return Err(RuleError::NonFinite("guard value"));
                        }
                    }
                    BehaviorGuard::WindowOpen { window_id }
                    | BehaviorGuard::WindowClosed { window_id } => {
                        if !window_ids.contains(window_id.as_str()) {
                            return Err(RuleError::InvalidBehaviorPrimitive(format!(
                                "unknown reaction_window in guard: {window_id}"
                            )));
                        }
                    }
                    BehaviorGuard::PoolActiveCount {
                        pool_id, operator, ..
                    } => {
                        if !pool_ids.contains(pool_id.as_str()) {
                            return Err(RuleError::InvalidBehaviorPrimitive(format!(
                                "unknown timer_pool in guard: {pool_id}"
                            )));
                        }
                        if !matches!(operator.as_str(), "eq" | "ne" | "lt" | "lte" | "gt" | "gte") {
                            return Err(RuleError::InvalidOperator);
                        }
                    }
                }
            }
            for effect in &mut rule.effects {
                match effect {
                    BehaviorEffect::CycleVar {
                        var,
                        min,
                        max,
                        step,
                    } => {
                        if !var_names.contains(var.as_str()) || min > max || *step == 0 {
                            return Err(RuleError::InvalidBehaviorPrimitive(
                                "invalid CycleVar effect".into(),
                            ));
                        }
                    }
                    BehaviorEffect::SetVar { var, value } => {
                        if !var_names.contains(var.as_str()) || !value.is_finite() {
                            return Err(RuleError::InvalidBehaviorPrimitive(
                                "invalid SetVar effect".into(),
                            ));
                        }
                    }
                    BehaviorEffect::AddVar { var, delta } => {
                        if !var_names.contains(var.as_str()) || !delta.is_finite() {
                            return Err(RuleError::InvalidBehaviorPrimitive(
                                "invalid AddVar effect".into(),
                            ));
                        }
                    }
                    BehaviorEffect::TriggerPool {
                        pool_id,
                        key_by_var,
                    } => {
                        if !pool_ids.contains(pool_id.as_str()) {
                            return Err(RuleError::InvalidBehaviorPrimitive(format!(
                                "unknown timer_pool in effect: {pool_id}"
                            )));
                        }
                        if let Some(v) = key_by_var {
                            if !var_names.contains(v.as_str()) {
                                return Err(RuleError::InvalidBehaviorPrimitive(format!(
                                    "unknown key_by_var in TriggerPool: {v}"
                                )));
                            }
                        }
                    }
                    BehaviorEffect::OpenWindow { window_id }
                    | BehaviorEffect::CancelWindow { window_id } => {
                        if !window_ids.contains(window_id.as_str()) {
                            return Err(RuleError::InvalidBehaviorPrimitive(format!(
                                "unknown reaction_window in effect: {window_id}"
                            )));
                        }
                    }
                    BehaviorEffect::DispatchKeys { keys } | BehaviorEffect::DispatchRandomKey { keys } => {
                        if keys.is_empty() {
                            return Err(RuleError::InvalidBehaviorPrimitive(
                                "DispatchKeys must not be empty".into(),
                            ));
                        }
                        let mut norm = Vec::with_capacity(keys.len());
                        for k in keys.iter() {
                            let canonical = normalize_key_name(k)?;
                            let overlaps_control = chord_key_names(&canonical)?.iter().try_fold(
                                false,
                                |overlaps, part| -> Result<bool, RuleError> {
                                    let vk = canonical_vk(key_to_vk(part)?);
                                    Ok(overlaps || vk == arm_vk || vk == shutdown_vk)
                                },
                            )?;
                            if overlaps_control {
                                return Err(RuleError::ControlHotkeyOverlap);
                            }
                            norm.push(canonical);
                        }
                        *keys = norm;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Checks multi-rule key intersection and cross-rule timing conflicts for overlapping rules.
pub fn validate_rule_set_consistency(rules: &[InputRule]) -> Result<(), RuleError> {
    // Check all unconditional rules together, plus pairwise/triple overlaps for conditional rules.
    let unconditional: Vec<&InputRule> = rules.iter().filter(|r| r.conditions.is_empty()).collect();
    if unconditional.len() >= 2 {
        check_overlapping_group(&unconditional)?;
    }

    for i in 0..rules.len() {
        for j in (i + 1)..rules.len() {
            if conditions_overlap(&[&rules[i], &rules[j]]) {
                check_overlapping_group(&[&rules[i], &rules[j]])?;
            }
            for k in (j + 1)..rules.len() {
                let triple = [&rules[i], &rules[j], &rules[k]];
                if conditions_overlap(&triple) {
                    check_overlapping_group(&triple)?;
                }
            }
        }
    }
    Ok(())
}

fn check_overlapping_group(group: &[&InputRule]) -> Result<(), RuleError> {
    let mut allowed: BTreeSet<&str> = group[0].keys.iter().map(String::as_str).collect();
    for rule in &group[1..] {
        let next: BTreeSet<&str> = rule.keys.iter().map(String::as_str).collect();
        allowed = allowed.intersection(&next).copied().collect();
    }
    if allowed.is_empty() {
        return Err(RuleError::ConflictingRuleKeys);
    }

    let mut min_intervals: HashMap<&str, f64> = HashMap::new();
    let mut refresh_intervals: HashMap<&str, f64> = HashMap::new();
    for rule in group {
        for key in &rule.keys {
            let entry = min_intervals.entry(key.as_str()).or_insert(0.0);
            *entry = entry.max(rule.minimum_interval_seconds);
            if let Some(refresh) = rule.refresh_interval_seconds {
                refresh_intervals
                    .entry(key.as_str())
                    .and_modify(|current| *current = current.min(refresh))
                    .or_insert(refresh);
            }
        }
    }
    for (key, refresh) in refresh_intervals {
        if min_intervals.get(key).copied().unwrap_or(0.0) > refresh {
            return Err(RuleError::ConflictingRuleTiming);
        }
    }
    Ok(())
}

pub fn conditions_overlap(rules: &[&InputRule]) -> bool {
    let mut grouped: HashMap<usize, Vec<&InputCondition>> = HashMap::new();
    for rule in rules {
        for cond in &rule.conditions {
            grouped.entry(cond.state_index).or_default().push(cond);
        }
    }
    for conditions in grouped.values() {
        let mut equals = Vec::new();
        let mut excluded = Vec::new();
        for cond in conditions {
            if cond.operator == "eq" {
                equals.push(cond.value);
            } else if cond.operator == "ne" {
                excluded.push(cond.value);
            }
        }
        if let Some(&first_eq) = equals.first() {
            if equals.iter().any(|&v| v != first_eq) {
                return false;
            }
            if excluded.contains(&first_eq) || !conditions.iter().all(|c| c.matches_value(first_eq))
            {
                return false;
            }
            continue;
        }
        let mut low = f64::NEG_INFINITY;
        let mut low_inc = true;
        let mut high = f64::INFINITY;
        let mut high_inc = true;
        for cond in conditions {
            match cond.operator.as_str() {
                "gt" => {
                    if cond.value > low || (cond.value == low && low_inc) {
                        low = cond.value;
                        low_inc = false;
                    }
                }
                "gte" => {
                    if cond.value > low {
                        low = cond.value;
                        low_inc = true;
                    }
                }
                "lt" => {
                    if cond.value < high || (cond.value == high && high_inc) {
                        high = cond.value;
                        high_inc = false;
                    }
                }
                "lte" => {
                    if cond.value < high {
                        high = cond.value;
                        high_inc = true;
                    }
                }
                _ => {}
            }
        }
        if low > high {
            return false;
        }
        if low == high && !(low_inc && high_inc && !excluded.contains(&low)) {
            return false;
        }
    }
    true
}

pub fn normalize_key_name(raw: &str) -> Result<String, RuleError> {
    let upper = raw.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return Err(RuleError::EmptyKey);
    }
    if upper.contains('+') && upper != "+" {
        return normalize_key_chord(&upper);
    }
    normalize_single_key_name(&upper, raw)
}

pub fn normalize_key_chord(raw: &str) -> Result<String, RuleError> {
    let parts: Vec<&str> = raw.split('+').map(str::trim).collect();
    if !(2..=4).contains(&parts.len()) || parts.iter().any(|part| part.is_empty()) {
        return Err(RuleError::UnsupportedKey(raw.to_string()));
    }
    let mut modifiers = BTreeSet::new();
    let mut modifier_identities = BTreeSet::new();
    let mut main_key = None;
    for part in parts {
        let canonical = normalize_single_key_name(&part.to_ascii_uppercase(), raw)?;
        if is_modifier_key(&canonical) {
            if !modifier_identities.insert(modifier_identity(&canonical)) {
                return Err(RuleError::UnsupportedKey(raw.to_string()));
            }
            modifiers.insert(canonical);
        } else if main_key.replace(canonical).is_some() {
            return Err(RuleError::UnsupportedKey(raw.to_string()));
        }
    }
    let main_key = main_key.ok_or_else(|| RuleError::UnsupportedKey(raw.to_string()))?;
    let mut ordered = Vec::with_capacity(modifiers.len() + 1);
    for modifier in [
        "CTRL", "LCTRL", "RCTRL", "ALT", "LALT", "RALT", "SHIFT", "LSHIFT", "RSHIFT",
    ] {
        if modifiers.contains(modifier) {
            ordered.push(modifier.to_string());
        }
    }
    ordered.push(main_key);
    Ok(ordered.join("+"))
}

pub fn chord_key_names(raw: &str) -> Result<Vec<String>, RuleError> {
    let canonical = normalize_key_name(raw)?;
    Ok(canonical.split('+').map(str::to_string).collect())
}

fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "SHIFT" | "CTRL" | "ALT" | "LSHIFT" | "RSHIFT" | "LCTRL" | "RCTRL" | "LALT" | "RALT"
    )
}

fn modifier_identity(key: &str) -> &'static str {
    match key {
        "SHIFT" | "LSHIFT" => "LSHIFT",
        "RSHIFT" => "RSHIFT",
        "CTRL" | "LCTRL" => "LCTRL",
        "RCTRL" => "RCTRL",
        "ALT" | "LALT" => "LALT",
        "RALT" => "RALT",
        _ => "",
    }
}

fn canonical_vk(vk: u16) -> u16 {
    match vk {
        0xA0 | 0xA1 => 0x10,
        0xA2 | 0xA3 => 0x11,
        0xA4 | 0xA5 => 0x12,
        _ => vk,
    }
}

fn normalize_single_key_name(upper: &str, raw: &str) -> Result<String, RuleError> {
    if special_key_vk(&upper).is_some() {
        return Ok(upper.to_string());
    }
    if let Some(name) = oem_key_name(upper) {
        return Ok(name.to_string());
    }
    let bytes = upper.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_uppercase() {
        return Ok((bytes[0] as char).to_ascii_lowercase().to_string());
    }
    if bytes.len() == 1 && bytes[0].is_ascii_digit() {
        return Ok(upper.to_string());
    }
    if let Some(rest) = upper.strip_prefix('F') {
        if let Ok(num) = rest.parse::<u8>() {
            if (1..=12).contains(&num) && rest == num.to_string() {
                return Ok(upper.to_string());
            }
        }
    }
    Err(RuleError::UnsupportedKey(raw.to_string()))
}

fn oem_key_name(key: &str) -> Option<&'static str> {
    match key {
        "`" | "~" | "GRAVE" => Some("GRAVE"),
        "-" | "_" | "MINUS" => Some("MINUS"),
        "=" | "+" | "EQUAL" => Some("EQUAL"),
        "[" | "{" | "LBRACKET" => Some("LBRACKET"),
        "]" | "}" | "RBRACKET" => Some("RBRACKET"),
        "\\" | "|" | "BACKSLASH" => Some("BACKSLASH"),
        ";" | ":" | "SEMICOLON" => Some("SEMICOLON"),
        "'" | "\"" | "APOSTROPHE" => Some("APOSTROPHE"),
        "," | "<" | "COMMA" => Some("COMMA"),
        "." | ">" | "PERIOD" => Some("PERIOD"),
        "/" | "?" | "SLASH" => Some("SLASH"),
        _ => None,
    }
}

pub fn key_to_vk(raw: &str) -> Result<u16, RuleError> {
    let canonical = normalize_key_name(raw)?;
    if canonical.contains('+') {
        return Err(RuleError::UnsupportedKey(raw.to_string()));
    }
    if let Some(vk) = special_key_vk(&canonical) {
        return Ok(vk);
    }
    let bytes = canonical.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_lowercase() {
        return Ok(bytes[0].to_ascii_uppercase() as u16);
    }
    if bytes.len() == 1 && bytes[0].is_ascii_digit() {
        return Ok(bytes[0] as u16);
    }
    if let Some(rest) = canonical.strip_prefix('F') {
        if let Ok(num) = rest.parse::<u16>() {
            return Ok(0x6F + num);
        }
    }
    Err(RuleError::UnsupportedKey(raw.to_string()))
}

pub fn vk_to_key_name(vk: u16) -> Option<String> {
    match vk {
        0xA0 => Some("LSHIFT".into()),
        0xA1 => Some("RSHIFT".into()),
        0xA2 => Some("LCTRL".into()),
        0xA3 => Some("RCTRL".into()),
        0xA4 => Some("LALT".into()),
        0xA5 => Some("RALT".into()),
        0x5B => Some("LWIN".into()),
        0x5C => Some("RWIN".into()),
        0x5D => Some("MENU".into()),
        0x2C => Some("PRINT_SCREEN".into()),
        0x91 => Some("SCROLL_LOCK".into()),
        0x90 => Some("NUM_LOCK".into()),
        0xC0 => Some("GRAVE".into()),
        0xBD => Some("MINUS".into()),
        0xBB => Some("EQUAL".into()),
        0xDB => Some("LBRACKET".into()),
        0xDD => Some("RBRACKET".into()),
        0xDC => Some("BACKSLASH".into()),
        0xBA => Some("SEMICOLON".into()),
        0xDE => Some("APOSTROPHE".into()),
        0xBC => Some("COMMA".into()),
        0xBE => Some("PERIOD".into()),
        0xBF => Some("SLASH".into()),
        0x20 => Some("SPACE".into()),
        0x0D => Some("ENTER".into()),
        0x1B => Some("ESC".into()),
        0x09 => Some("TAB".into()),
        0x10 => Some("SHIFT".into()),
        0x11 => Some("CTRL".into()),
        0x12 => Some("ALT".into()),
        0x08 => Some("BACKSPACE".into()),
        0x2E => Some("DELETE".into()),
        0x24 => Some("HOME".into()),
        0x23 => Some("END".into()),
        0x21 => Some("PAGE_UP".into()),
        0x22 => Some("PAGE_DOWN".into()),
        0x2D => Some("INSERT".into()),
        0x26 => Some("UP".into()),
        0x28 => Some("DOWN".into()),
        0x25 => Some("LEFT".into()),
        0x27 => Some("RIGHT".into()),
        0x14 => Some("CAPS_LOCK".into()),
        0x13 => Some("PAUSE".into()),
        0x15 => Some("HANGUL".into()),
        0x19 => Some("HANJA".into()),
        0x60..=0x69 => Some(format!("NUMPAD{}", vk - 0x60)),
        0x6A => Some("NUMPAD_MUL".into()),
        0x6B => Some("NUMPAD_ADD".into()),
        0x6D => Some("NUMPAD_SUB".into()),
        0x6E => Some("NUMPAD_DEC".into()),
        0x6F => Some("NUMPAD_DIV".into()),
        0x41..=0x5A => Some(((vk as u8 as char).to_ascii_lowercase()).to_string()),
        0x30..=0x39 => Some((vk as u8 as char).to_string()),
        0x70..=0x7B => Some(format!("F{}", vk - 0x6F)),
        _ => None,
    }
}

fn special_key_vk(name: &str) -> Option<u16> {
    match name {
        "LSHIFT" => Some(0xA0),
        "RSHIFT" => Some(0xA1),
        "LCTRL" => Some(0xA2),
        "RCTRL" => Some(0xA3),
        "LALT" => Some(0xA4),
        "RALT" => Some(0xA5),
        "LWIN" => Some(0x5B),
        "RWIN" => Some(0x5C),
        "MENU" => Some(0x5D),
        "PRINT_SCREEN" => Some(0x2C),
        "SCROLL_LOCK" => Some(0x91),
        "NUM_LOCK" => Some(0x90),
        "NUMPAD_ENTER" => Some(0x0D),
        "NUMPAD_MUL" => Some(0x6A),
        "NUMPAD_ADD" => Some(0x6B),
        "NUMPAD_SUB" => Some(0x6D),
        "NUMPAD_DEC" => Some(0x6E),
        "NUMPAD_DIV" => Some(0x6F),
        "NUMPAD0" => Some(0x60),
        "NUMPAD1" => Some(0x61),
        "NUMPAD2" => Some(0x62),
        "NUMPAD3" => Some(0x63),
        "NUMPAD4" => Some(0x64),
        "NUMPAD5" => Some(0x65),
        "NUMPAD6" => Some(0x66),
        "NUMPAD7" => Some(0x67),
        "NUMPAD8" => Some(0x68),
        "NUMPAD9" => Some(0x69),
        "GRAVE" => Some(0xC0),
        "MINUS" => Some(0xBD),
        "EQUAL" => Some(0xBB),
        "LBRACKET" => Some(0xDB),
        "RBRACKET" => Some(0xDD),
        "BACKSLASH" => Some(0xDC),
        "SEMICOLON" => Some(0xBA),
        "APOSTROPHE" => Some(0xDE),
        "COMMA" => Some(0xBC),
        "PERIOD" => Some(0xBE),
        "SLASH" => Some(0xBF),
        "SPACE" => Some(0x20),
        "ENTER" => Some(0x0D),
        "ESC" => Some(0x1B),
        "TAB" => Some(0x09),
        "SHIFT" => Some(0x10),
        "CTRL" => Some(0x11),
        "ALT" => Some(0x12),
        "BACKSPACE" => Some(0x08),
        "DELETE" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGE_UP" => Some(0x21),
        "PAGE_DOWN" => Some(0x22),
        "INSERT" => Some(0x2D),
        "UP" => Some(0x26),
        "DOWN" => Some(0x28),
        "LEFT" => Some(0x25),
        "RIGHT" => Some(0x27),
        "CAPS_LOCK" => Some(0x14),
        "PAUSE" => Some(0x13),
        "HANGUL" => Some(0x15),
        "HANJA" => Some(0x19),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_keymap_is_valid() {
        let mut km = KeymapConfig::default();
        assert!(km.normalize_and_validate().is_ok());
    }

    #[test]
    fn rejects_three_way_empty_intersection() {
        let mut km = KeymapConfig::default();
        km.input_rules = vec![
            InputRule {
                keys: vec!["d".into(), "w".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.0,
                refresh_interval_seconds: None,
            },
            InputRule {
                keys: vec!["w".into(), "q".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.0,
                refresh_interval_seconds: None,
            },
            InputRule {
                keys: vec!["d".into(), "q".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.0,
                refresh_interval_seconds: None,
            },
        ];
        assert!(matches!(
            km.normalize_and_validate(),
            Err(RuleError::ConflictingRuleKeys)
        ));
    }

    #[test]
    fn rejects_cross_rule_timing_conflict() {
        let mut km = KeymapConfig::default();
        km.input_rules = vec![
            InputRule {
                keys: vec!["d".into()],
                conditions: vec![],
                minimum_interval_seconds: 5.0,
                refresh_interval_seconds: None,
            },
            InputRule {
                keys: vec!["d".into()],
                conditions: vec![],
                minimum_interval_seconds: 0.5,
                refresh_interval_seconds: 2.0.into(),
            },
        ];
        assert!(matches!(
            km.normalize_and_validate(),
            Err(RuleError::ConflictingRuleTiming)
        ));
    }

    #[test]
    fn accepts_all_ansi_104_key_names_and_oem_symbol_aliases() {
        assert_eq!(ANSI_104_KEY_COUNT, 104);
        for key in [
            "GRAVE",
            "MINUS",
            "EQUAL",
            "LBRACKET",
            "RBRACKET",
            "BACKSLASH",
            "SEMICOLON",
            "APOSTROPHE",
            "COMMA",
            "PERIOD",
            "SLASH",
            "NUMPAD0",
            "NUMPAD9",
            "NUMPAD_MUL",
            "NUMPAD_ADD",
            "NUMPAD_SUB",
            "NUMPAD_DEC",
            "NUMPAD_DIV",
            "LSHIFT",
            "RSHIFT",
            "LCTRL",
            "RCTRL",
            "LALT",
            "RALT",
            "LWIN",
            "RWIN",
            "MENU",
            "PRINT_SCREEN",
            "SCROLL_LOCK",
            "NUM_LOCK",
            "NUMPAD_ENTER",
        ] {
            assert_eq!(normalize_key_name(key).unwrap(), key);
        }
        assert_eq!(normalize_key_name("-").unwrap(), "MINUS");
        assert_eq!(normalize_key_name("[").unwrap(), "LBRACKET");
        assert_eq!(normalize_key_name("+").unwrap(), "EQUAL");
        assert_eq!(key_to_vk("NUMPAD_DIV").unwrap(), 0x6F);
        assert_eq!(vk_to_key_name(0xA3).as_deref(), Some("RCTRL"));
    }

    #[test]
    fn canonicalizes_chords_and_detects_control_overlap_in_every_component() {
        assert_eq!(normalize_key_name(" shift + s ").unwrap(), "SHIFT+s");
        assert_eq!(normalize_key_name("s+ctrl").unwrap(), "CTRL+s");
        assert!(key_to_vk("CTRL+S").is_err());
        assert!(normalize_key_name("CTRL+CTRL+S").is_err());
        assert!(normalize_key_name("CTRL+LCTRL+S").is_err());
        assert!(normalize_key_name("CTRL+S+W").is_err());

        let mut km = KeymapConfig::default();
        km.action_keys.insert("BATTERY".into(), "CTRL+S".into());
        assert!(km.normalize_and_validate().is_ok());

        let mut conflicting = KeymapConfig::default();
        conflicting
            .action_keys
            .insert("BATTERY".into(), "CTRL+S".into());
        conflicting.arm_toggle_key = "CTRL".into();
        assert!(matches!(
            conflicting.normalize_and_validate(),
            Err(RuleError::ControlHotkeyOverlap)
        ));
    }
}
