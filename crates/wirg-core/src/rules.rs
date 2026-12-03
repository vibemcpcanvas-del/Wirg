//! Rule validation, normalization, conflict detection, and Disarmed-only mutation guards.

use std::collections::BTreeSet;
use std::fmt;

use wirg_abi::{AuthorityState, LlmMappingProposal, RuleMapping};

/// Minimum allowed rule interval in milliseconds (prevents zero-delay robotic spam).
pub const MIN_RULE_INTERVAL_MS: u64 = 10;

/// Maximum allowed rule interval in milliseconds (1 hour).
pub const MAX_RULE_INTERVAL_MS: u64 = 3_600_000;

/// Reserved global control hotkeys that user rules may never override.
pub const RESERVED_CONTROL_KEYS: [&str; 2] = ["CAPS_LOCK", "PAUSE"];

/// Errors produced during rule validation or state-guarded project mutations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleValidationError {
    /// Mutation attempted while the runner is not `Disarmed`.
    MustDisarmFirst,
    /// Rule ID is empty or duplicated within the rule set.
    InvalidRuleId(String),
    /// Rule references a reserved global hotkey (`CAPS_LOCK` or `PAUSE`).
    ReservedControlKey(String),
    /// Interval bounds are out of range or `min > max`.
    InvalidInterval {
        /// Rule identifier.
        rule_id: String,
        /// Minimum interval.
        min_ms: u64,
        /// Maximum interval.
        max_ms: u64,
    },
    /// Two rules share the exact same trigger key.
    DuplicateTrigger(String),
}

impl fmt::Display for RuleValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MustDisarmFirst => write!(f, "먼저 Pause해 주세요"),
            Self::InvalidRuleId(id) => write!(f, "invalid or duplicate rule id: {id}"),
            Self::ReservedControlKey(key) => {
                write!(f, "rule cannot bind reserved control key: {key}")
            }
            Self::InvalidInterval {
                rule_id,
                min_ms,
                max_ms,
            } => write!(
                f,
                "invalid interval for rule {rule_id}: min={min_ms}ms, max={max_ms}ms"
            ),
            Self::DuplicateTrigger(key) => write!(f, "conflicting duplicate trigger key: {key}"),
        }
    }
}

impl std::error::Error for RuleValidationError {}

/// Validated, conflict-free collection of active project rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidatedRuleSet {
    rules: Vec<RuleMapping>,
}

impl ValidatedRuleSet {
    pub(crate) const fn empty() -> Self {
        Self { rules: Vec::new() }
    }

    /// Validates a candidate slice of [`RuleMapping`] items for consistency and safety.
    ///
    /// # Errors
    /// Returns [`RuleValidationError`] if any rule violates bounds, conflicts, or reserves hotkeys.
    pub fn validate(candidates: &[RuleMapping]) -> Result<Self, RuleValidationError> {
        let mut seen_ids = BTreeSet::new();
        let mut seen_triggers = BTreeSet::new();

        for rule in candidates {
            let trimmed_id = rule.id.trim();
            if trimmed_id.is_empty() || !seen_ids.insert(trimmed_id.to_string()) {
                return Err(RuleValidationError::InvalidRuleId(rule.id.clone()));
            }

            for key in [&rule.trigger, &rule.output] {
                if RESERVED_CONTROL_KEYS.contains(&key.as_str()) {
                    return Err(RuleValidationError::ReservedControlKey(
                        key.as_str().to_string(),
                    ));
                }
            }

            if rule.min_interval_ms < MIN_RULE_INTERVAL_MS
                || rule.max_interval_ms > MAX_RULE_INTERVAL_MS
                || rule.min_interval_ms > rule.max_interval_ms
            {
                return Err(RuleValidationError::InvalidInterval {
                    rule_id: rule.id.clone(),
                    min_ms: rule.min_interval_ms,
                    max_ms: rule.max_interval_ms,
                });
            }

            if !seen_triggers.insert(rule.trigger.as_str().to_string()) {
                return Err(RuleValidationError::DuplicateTrigger(
                    rule.trigger.as_str().to_string(),
                ));
            }
        }

        Ok(Self {
            rules: candidates.to_vec(),
        })
    }

    /// Validates and applies an LLM proposal only when the authority FSM is `Disarmed`.
    ///
    /// # Errors
    /// Returns [`RuleValidationError::MustDisarmFirst`] if `state != AuthorityState::Disarmed`.
    pub fn from_proposal_guarded(
        state: AuthorityState,
        proposal: &LlmMappingProposal,
    ) -> Result<Self, RuleValidationError> {
        if state != AuthorityState::Disarmed {
            return Err(RuleValidationError::MustDisarmFirst);
        }
        Self::validate(&proposal.rules)
    }

    /// Returns the validated rule slice.
    #[must_use]
    pub fn rules(&self) -> &[RuleMapping] {
        &self.rules
    }
}
