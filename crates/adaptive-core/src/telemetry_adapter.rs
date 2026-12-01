//! Extensible adapter for `maple-telemetry` v1 state-transition batches (`Info + Event`).
//! Preserves all dynamic signals, cooldowns, attributes, and events without fixed-dimension limits.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;

pub const MAPLE_TELEMETRY_SCHEMA_VERSION: u16 = 1;

#[derive(Debug, Error)]
pub enum TelemetryAdapterError {
    #[error("invalid telemetry JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported schema_version {0} (expected {MAPLE_TELEMETRY_SCHEMA_VERSION})")]
    UnsupportedSchema(u16),
    #[error("non-finite numeric value in telemetry field: {0}")]
    NonFinite(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameMetadata {
    pub sequence: u64,
    pub tick: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerInfo {
    pub x: f64,
    pub y: f64,
    pub hp: u32,
    pub max_hp: u32,
    pub mp: u32,
    pub max_mp: u32,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobInfo {
    pub entity_id: u64,
    pub x: f64,
    pub y: f64,
    pub hp: u32,
    pub max_hp: u32,
    pub state: String,
    #[serde(default)]
    pub attributes: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameInfo {
    pub schema_version: u16,
    pub frame: FrameMetadata,
    pub player: PlayerInfo,
    #[serde(default)]
    pub cooldowns: BTreeMap<String, u32>,
    #[serde(default)]
    pub mobs: Vec<MobInfo>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryEventPayload {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryEventRecord {
    pub schema_version: u16,
    pub sequence: u64,
    pub tick: u64,
    pub event: TelemetryEventPayload,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryBatchV1 {
    pub info: GameInfo,
    #[serde(default)]
    pub events: Vec<TelemetryEventRecord>,
}

/// Extensible, dimensionless hub envelope capable of carrying arbitrary named signals and events.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HubTelemetryFrame {
    pub sequence: u64,
    pub tick: u64,
    pub signals: BTreeMap<String, f64>,
    pub state_labels: BTreeMap<String, String>,
    pub events: Vec<TelemetryEventPayload>,
    pub extra: BTreeMap<String, Value>,
}

pub trait TelemetrySourceAdapter: Send + Sync {
    fn decode(&self, raw: &str) -> Result<HubTelemetryFrame, TelemetryAdapterError>;
}

#[derive(Debug, Default)]
pub struct MapleTelemetryAdapter;

impl TelemetrySourceAdapter for MapleTelemetryAdapter {
    fn decode(&self, raw: &str) -> Result<HubTelemetryFrame, TelemetryAdapterError> {
        let batch = TelemetryBatchV1::from_json_str(raw)?;
        batch.to_hub_frame()
    }
}

impl TelemetryBatchV1 {
    pub fn from_json_str(raw: &str) -> Result<Self, TelemetryAdapterError> {
        let batch: Self = serde_json::from_str(raw)?;
        batch.validate()?;
        Ok(batch)
    }

    pub fn validate(&self) -> Result<(), TelemetryAdapterError> {
        if self.info.schema_version != MAPLE_TELEMETRY_SCHEMA_VERSION {
            return Err(TelemetryAdapterError::UnsupportedSchema(
                self.info.schema_version,
            ));
        }
        if !self.info.player.x.is_finite() || !self.info.player.y.is_finite() {
            return Err(TelemetryAdapterError::NonFinite("player.{x,y}".into()));
        }
        for mob in &self.info.mobs {
            if !mob.x.is_finite() || !mob.y.is_finite() {
                return Err(TelemetryAdapterError::NonFinite(format!(
                    "mob.{}.{{x,y}}",
                    mob.entity_id
                )));
            }
            for (attr, val) in &mob.attributes {
                if !val.is_finite() {
                    return Err(TelemetryAdapterError::NonFinite(format!(
                        "mob.{}.attributes.{attr}",
                        mob.entity_id
                    )));
                }
            }
        }
        for ev in &self.events {
            if ev.schema_version != MAPLE_TELEMETRY_SCHEMA_VERSION {
                return Err(TelemetryAdapterError::UnsupportedSchema(ev.schema_version));
            }
        }
        Ok(())
    }

    /// Converts without truncating into arbitrary named signals + preserved transitions.
    pub fn to_hub_frame(&self) -> Result<HubTelemetryFrame, TelemetryAdapterError> {
        self.validate()?;
        let p = &self.info.player;
        let mut signals = BTreeMap::new();
        signals.insert("player.x".into(), p.x);
        signals.insert("player.y".into(), p.y);
        signals.insert("player.hp".into(), p.hp as f64);
        signals.insert("player.max_hp".into(), p.max_hp as f64);
        signals.insert(
            "player.hp_ratio".into(),
            (p.hp as f64 / (p.max_hp.max(1) as f64)).clamp(0.0, 1.0),
        );
        signals.insert("player.mp".into(), p.mp as f64);
        signals.insert("player.max_mp".into(), p.max_mp as f64);
        signals.insert(
            "player.mp_ratio".into(),
            (p.mp as f64 / (p.max_mp.max(1) as f64)).clamp(0.0, 1.0),
        );

        for (skill, cd) in &self.info.cooldowns {
            signals.insert(format!("cooldown.{skill}"), *cd as f64);
        }

        let alive_count = self
            .info
            .mobs
            .iter()
            .filter(|m| m.hp > 0 && !m.state.eq_ignore_ascii_case("dead"))
            .count();
        signals.insert("mob.total_count".into(), self.info.mobs.len() as f64);
        signals.insert("mob.alive_count".into(), alive_count as f64);

        for mob in &self.info.mobs {
            let prefix = format!("mob.{}", mob.entity_id);
            signals.insert(format!("{prefix}.x"), mob.x);
            signals.insert(format!("{prefix}.y"), mob.y);
            signals.insert(format!("{prefix}.hp"), mob.hp as f64);
            for (attr, val) in &mob.attributes {
                signals.insert(format!("{prefix}.{attr}"), *val);
            }
        }

        let mut state_labels = BTreeMap::new();
        state_labels.insert("player.state".into(), p.state.clone());

        let events: Vec<TelemetryEventPayload> =
            self.events.iter().map(|r| r.event.clone()).collect();
        for ev in &events {
            let key = format!("event.{}", ev.kind);
            *signals.entry(key).or_insert(0.0) += 1.0;
        }

        Ok(HubTelemetryFrame {
            sequence: self.info.frame.sequence,
            tick: self.info.frame.tick,
            signals,
            state_labels,
            events,
            extra: self.info.extra.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_arbitrary_signals_cooldowns_attributes_and_events() {
        let fixture = r#"{"events":[{"event":{"payload":{"foothold_id":8101,"x":145.5,"y":320.0},"type":"foothold_land"},"schema_version":1,"sequence":91,"tick":418},{"event":{"payload":{"custom":42},"type":"custom_transition"},"schema_version":1,"sequence":92,"tick":420}],"info":{"cooldowns":{"attack_1":3,"heal":0,"new_skill_slot":7},"custom_map_metric":12.5,"frame":{"sequence":42,"tick":420},"mobs":[{"attributes":{"level":12.0,"speed":1.25},"entity_id":7001,"hp":12,"max_hp":20,"state":"alive","x":150.25,"y":319.5}],"player":{"hp":85,"max_hp":100,"max_mp":80,"mp":52,"state":"attacking","x":145.5,"y":320.0},"schema_version":1}}"#;

        let adapter = MapleTelemetryAdapter;
        let frame = adapter.decode(fixture).unwrap();
        assert_eq!(frame.tick, 420);
        assert_eq!(frame.signals["cooldown.new_skill_slot"], 7.0);
        assert_eq!(frame.signals["mob.7001.speed"], 1.25);
        assert_eq!(frame.signals["event.foothold_land"], 1.0);
        assert_eq!(frame.signals["event.custom_transition"], 1.0);
        assert_eq!(frame.state_labels["player.state"], "attacking");
        assert!(frame.extra.contains_key("custom_map_metric"));
    }

    #[test]
    fn rejects_unsupported_schema_version() {
        let bad = r#"{"events":[],"info":{"cooldowns":{},"frame":{"sequence":1,"tick":1},"mobs":[],"player":{"hp":10,"max_hp":10,"max_mp":10,"mp":10,"state":"idle","x":0.0,"y":0.0},"schema_version":99}}"#;
        assert!(matches!(
            MapleTelemetryAdapter.decode(bad),
            Err(TelemetryAdapterError::UnsupportedSchema(99))
        ));
    }
}
