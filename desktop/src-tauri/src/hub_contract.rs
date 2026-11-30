//! Phase 19 (T5): Single-Source Control Plane DTOs & RFC 9457 Problem Details.
//!
//! Shared between Tauri v2 IPC (`commands.rs`) and the OpenAPI 3.1 specification
//! (`docs/openapi-v3.3.json`) for the 5 independent v3.3 Hub resources:
//! `Hub`, `Collector`, `Runner`, `Motor`, `Calibration`.

use crate::motor_onnx::PolicyObservabilityStats;
use crate::provenance::{CollectorGateState, ProvenanceStats};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

static HUB_STATE_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn next_hub_state_seq() -> u64 {
    HUB_STATE_SEQ.fetch_add(1, Ordering::AcqRel)
}

/// RFC 9457 Problem Details standard error envelope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProblemDetails {
    #[serde(rename = "type")]
    pub problem_type: String,
    pub title: String,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
}

impl ProblemDetails {
    pub fn bad_request(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            problem_type: "https://adaptive-runner.local/problems/bad-request".to_string(),
            title: title.into(),
            status: 400,
            detail: Some(detail.into()),
            instance: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectorStatusResponse {
    pub enabled: bool,
    pub state: String,
    pub gate_state: CollectorGateState,
    pub keyboard_samples: usize,
    pub mouse_samples: usize,
    pub convergence_progress: f64,
    pub provenance_stats: ProvenanceStats,
    #[serde(default)]
    pub rotated_archive_count: u64,
    #[serde(default)]
    pub state_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubModuleSummary {
    pub name: String,
    pub status: String,
    pub independent_lifecycle: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubHealthResponse {
    pub version: String,
    pub runner_armed: bool,
    pub collector_enabled: bool,
    pub motor_stats: PolicyObservabilityStats,
    pub modules: Vec<HubModuleSummary>,
    #[serde(default)]
    pub state_seq: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc9457_problem_details_serializes_with_standard_type_field() {
        let err = ProblemDetails::bad_request("Invalid state", "Runner must be disarmed");
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["status"], 400);
        assert_eq!(
            json["type"],
            "https://adaptive-runner.local/problems/bad-request"
        );
        assert_eq!(json["title"], "Invalid state");
    }
}
