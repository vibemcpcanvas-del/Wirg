//! Deterministic in-memory test doubles for all 5 `wirg-abi` Syscall Ports.
//!
//! These doubles let `wirg-core` and downstream tests execute 100% deterministically
//! without touching real clocks, Win32 APIs, HTTP networks, or OS filesystems.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    AbiError, AuditEvent, AuditGatePort, ClockPort, GateVerdict, GlobalInputEvent, InputAction,
    InputOutputPort, KeyCode, LlmError, LlmMappingPort, LlmMappingProposal, LlmMappingRequest,
    MonotonicMs, SecureStoragePort, StorageError, StorageKey, TargetKind, TargetWindowId,
    TargetWindowInfo,
};

/// Deterministic virtual clock for `ClockPort`.
#[derive(Debug, Default, Clone)]
pub struct VirtualClock {
    now: MonotonicMs,
}

impl VirtualClock {
    /// Creates a new virtual clock starting at `initial_ms`.
    #[must_use]
    pub const fn new(initial_ms: u64) -> Self {
        Self {
            now: MonotonicMs(initial_ms),
        }
    }
}

impl ClockPort for VirtualClock {
    fn now_ms(&self) -> MonotonicMs {
        self.now
    }

    fn sleep_ms(&mut self, duration_ms: u64) {
        self.now = self.now.saturating_add(duration_ms);
    }
}

/// Deterministic mock I/O adapter enforcing focus gates and held-key tracking.
#[derive(Debug, Default, Clone)]
pub struct MockIoPort {
    windows: Vec<TargetWindowInfo>,
    focused_window: Option<TargetWindowId>,
    held_keys: BTreeSet<KeyCode>,
    dispatched: Vec<(TargetKind, InputAction)>,
    pending_global_events: Vec<GlobalInputEvent>,
    emergency_releases: u64,
}

impl MockIoPort {
    /// Registers a simulated OS window.
    pub fn add_window(&mut self, info: TargetWindowInfo) {
        self.windows.push(info);
    }

    /// Sets the currently focused native window (or `None` if unfocused).
    pub fn set_focused_window(&mut self, id: Option<TargetWindowId>) {
        self.focused_window = id;
    }

    /// Returns currently held synthetic keys.
    #[must_use]
    pub fn held_keys(&self) -> &BTreeSet<KeyCode> {
        &self.held_keys
    }

    /// Returns all dispatched `(TargetKind, InputAction)` events in order.
    #[must_use]
    pub fn dispatched(&self) -> &[(TargetKind, InputAction)] {
        &self.dispatched
    }

    /// Queues a simulated global OS keyboard event for deterministic tests.
    pub fn push_global_event(&mut self, event: GlobalInputEvent) {
        self.pending_global_events.push(event);
    }

    /// Returns the number of times `emergency_release_all` was invoked.
    #[must_use]
    pub const fn emergency_releases(&self) -> u64 {
        self.emergency_releases
    }
}

impl InputOutputPort for MockIoPort {
    fn list_windows(&self) -> Result<Vec<TargetWindowInfo>, AbiError> {
        Ok(self.windows.clone())
    }

    fn is_target_focused(&self, target: &TargetKind) -> Result<bool, AbiError> {
        match target {
            TargetKind::VirtualSandbox => Ok(true),
            TargetKind::NativeWindow { id, .. } => Ok(self.focused_window.as_ref() == Some(id)),
        }
    }

    fn dispatch(&mut self, target: &TargetKind, action: InputAction) -> Result<(), AbiError> {
        if !self.is_target_focused(target)? {
            return Err(AbiError::FocusLost);
        }
        match &action {
            InputAction::KeyDown(code) => {
                self.held_keys.insert(code.clone());
            }
            InputAction::KeyUp(code) => {
                self.held_keys.remove(code);
            }
            InputAction::ReleaseAllKeys => {
                self.held_keys.clear();
            }
        }
        self.dispatched.push((target.clone(), action));
        Ok(())
    }

    fn drain_global_events(&mut self) -> Result<Vec<GlobalInputEvent>, AbiError> {
        Ok(std::mem::take(&mut self.pending_global_events))
    }

    fn emergency_release_all(&mut self) -> Result<(), AbiError> {
        self.held_keys.clear();
        self.emergency_releases = self.emergency_releases.saturating_add(1);
        Ok(())
    }
}

/// Deterministic stub for `LlmMappingPort`.
#[derive(Debug, Clone)]
pub struct StubLlmPort {
    next_result: Result<LlmMappingProposal, LlmError>,
}

impl StubLlmPort {
    /// Creates a stub returning a fixed result.
    #[must_use]
    pub const fn new(next_result: Result<LlmMappingProposal, LlmError>) -> Self {
        Self { next_result }
    }
}

impl LlmMappingPort for StubLlmPort {
    fn propose_rules(&self, _req: &LlmMappingRequest) -> Result<LlmMappingProposal, LlmError> {
        self.next_result.clone()
    }
}

/// In-memory atomic key-value store for `SecureStoragePort`.
#[derive(Debug, Default, Clone)]
pub struct InMemorySecureStore {
    entries: BTreeMap<String, Vec<u8>>,
}

impl SecureStoragePort for InMemorySecureStore {
    fn read_bytes(&self, key: &StorageKey) -> Result<Vec<u8>, StorageError> {
        self.entries
            .get(key.as_str())
            .cloned()
            .ok_or(StorageError::NotFound)
    }

    fn write_bytes_atomic(&mut self, key: &StorageKey, bytes: &[u8]) -> Result<(), StorageError> {
        self.entries
            .insert(key.as_str().to_string(), bytes.to_vec());
        Ok(())
    }

    fn delete(&mut self, key: &StorageKey) -> Result<(), StorageError> {
        self.entries
            .remove(key.as_str())
            .map(|_| ())
            .ok_or(StorageError::NotFound)
    }
}

/// Recording audit gate double with configurable allow/deny policy.
#[derive(Debug, Clone)]
pub struct RecordingAuditGate {
    verdict: GateVerdict,
    events: Vec<AuditEvent>,
}

impl Default for RecordingAuditGate {
    fn default() -> Self {
        Self::allow_all()
    }
}

impl RecordingAuditGate {
    /// Creates an audit gate that allows all events while recording them.
    #[must_use]
    pub const fn allow_all() -> Self {
        Self {
            verdict: GateVerdict::Allow,
            events: Vec::new(),
        }
    }

    /// Creates an audit gate that denies all events with `reason`.
    #[must_use]
    pub fn deny_all(reason: impl Into<String>) -> Self {
        Self {
            verdict: GateVerdict::Deny {
                reason: reason.into(),
            },
            events: Vec::new(),
        }
    }

    /// Returns all recorded audit events.
    #[must_use]
    pub fn events(&self) -> &[AuditEvent] {
        &self.events
    }
}

impl AuditGatePort for RecordingAuditGate {
    fn record_and_evaluate(&mut self, event: AuditEvent) -> GateVerdict {
        self.events.push(event);
        self.verdict.clone()
    }
}
