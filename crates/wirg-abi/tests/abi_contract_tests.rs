//! Contract tests for the 5 POSIX-style `wirg-abi` Syscall Ports.

use wirg_abi::testing::{
    InMemorySecureStore, MockIoPort, RecordingAuditGate, StubLlmPort, VirtualClock,
};
use wirg_abi::{
    AbiError, AuditEvent, AuditGatePort, AuthorityState, ClockPort, GateVerdict, InputAction,
    InputOutputPort, KeyCode, LlmError, LlmMappingPort, LlmMappingProposal, LlmMappingRequest,
    MonotonicMs, SecureStoragePort, StorageError, StorageKey, TargetKind, TargetWindowId,
    TargetWindowInfo, MIN_LLM_MAX_TOKENS,
};

#[test]
fn clock_port_is_strictly_monotonic_and_saturating() {
    let mut clock = VirtualClock::new(1_000);
    assert_eq!(clock.now_ms(), MonotonicMs(1_000));
    clock.sleep_ms(250);
    assert_eq!(clock.now_ms(), MonotonicMs(1_250));
    assert_eq!(clock.now_ms().saturating_sub(MonotonicMs(1_000)), 250);
    assert_eq!(MonotonicMs(100).saturating_sub(MonotonicMs(500)), 0);
}

#[test]
fn io_port_blocks_native_dispatch_when_unfocused_and_releases_on_emergency() {
    let win_id = TargetWindowId::new("hwnd-42").unwrap_or_else(|e| panic!("{e}"));
    let target = TargetKind::NativeWindow {
        id: win_id.clone(),
        title: "Target App".to_string(),
    };
    let key_a = KeyCode::new("a").unwrap_or_else(|e| panic!("{e}"));

    let mut io = MockIoPort::default();
    io.add_window(TargetWindowInfo {
        id: win_id.clone(),
        title: "Target App".to_string(),
        process_name: "target.exe".to_string(),
    });

    // Fail-Closed: unfocused native window must reject dispatch.
    let err = io.dispatch(&target, InputAction::KeyDown(key_a.clone()));
    assert_eq!(err, Err(AbiError::FocusLost));
    assert!(io.held_keys().is_empty());

    // Focused native window accepts dispatch and tracks held keys.
    io.set_focused_window(Some(win_id));
    assert_eq!(
        io.dispatch(&target, InputAction::KeyDown(key_a.clone())),
        Ok(())
    );
    assert!(io.held_keys().contains(&key_a));

    // Emergency kill-switch clears all held keys unconditionally.
    assert_eq!(io.emergency_release_all(), Ok(()));
    assert!(io.held_keys().is_empty());
    assert_eq!(io.emergency_releases(), 1);
}

#[test]
fn llm_request_enforces_4096_token_floor_and_handles_truncation() {
    let too_small = LlmMappingRequest::new("map Q to W", MIN_LLM_MAX_TOKENS - 1);
    assert!(matches!(too_small, Err(LlmError::InvalidRequest(_))));

    let valid =
        LlmMappingRequest::new("map Q to W", MIN_LLM_MAX_TOKENS).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(valid.max_tokens(), 4096);

    let truncated_port = StubLlmPort::new(Err(LlmError::TruncatedOutput));
    assert_eq!(
        truncated_port.propose_rules(&valid),
        Err(LlmError::TruncatedOutput)
    );

    let ok_port = StubLlmPort::new(Ok(LlmMappingProposal {
        summary: "1 rule".to_string(),
        rules: Vec::new(),
    }));
    assert!(ok_port.propose_rules(&valid).is_ok());
}

#[test]
fn secure_storage_rejects_path_traversal_and_roundtrips_bytes() {
    assert!(matches!(
        StorageKey::new("../secret"),
        Err(StorageError::InvalidKey(_))
    ));
    assert!(matches!(
        StorageKey::new("dir/key"),
        Err(StorageError::InvalidKey(_))
    ));

    let key = StorageKey::new("active_project").unwrap_or_else(|e| panic!("{e}"));
    let mut store = InMemorySecureStore::default();
    assert_eq!(store.read_bytes(&key), Err(StorageError::NotFound));

    assert_eq!(store.write_bytes_atomic(&key, b"payload"), Ok(()));
    assert_eq!(store.read_bytes(&key), Ok(b"payload".to_vec()));
    assert_eq!(store.delete(&key), Ok(()));
    assert_eq!(store.read_bytes(&key), Err(StorageError::NotFound));
}

#[test]
fn audit_gate_records_events_and_supports_fail_closed_denial() {
    let mut gate = RecordingAuditGate::deny_all("policy lock");
    let verdict = gate.record_and_evaluate(AuditEvent::AuthorityTransition {
        from: AuthorityState::Disarmed,
        to: AuthorityState::Armed,
        reason: "user pressed CAPS_LOCK".to_string(),
        at: MonotonicMs(10),
    });

    assert_eq!(
        verdict,
        GateVerdict::Deny {
            reason: "policy lock".to_string(),
        }
    );
    assert_eq!(gate.events().len(), 1);
}
