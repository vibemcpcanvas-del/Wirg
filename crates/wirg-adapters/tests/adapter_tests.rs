//! Behavioral and integration tests for `wirg-adapters` (Sprint 2).

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use wirg_abi::{
    AuditGatePort, ClockPort, GateVerdict, InputOutputPort, KeyCode, LlmError, SecureStoragePort,
    StorageError, StorageKey, TargetKind,
};
use wirg_adapters::llm::parse_chat_completion_json;
use wirg_adapters::storage::AtomicFileSecureStore;
use wirg_adapters::win32_io::{
    classify_low_level_key, key_code_to_vk, resolve_vk_with_ime_fallback, Win32IoAdapter,
    VK_PROCESSKEY,
};
use wirg_adapters::{LocalAuditGateAdapter, SystemClockAdapter};
use wirg_core::CoreEngine;

#[test]
fn atomic_file_store_roundtrips_with_strict_permissions() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("wirg_v4_store_test_{nanos}"));

    let mut store = AtomicFileSecureStore::open(&dir).unwrap_or_else(|e| panic!("{e}"));
    let key = StorageKey::new("project_main").unwrap_or_else(|e| panic!("{e}"));

    assert_eq!(store.read_bytes(&key), Err(StorageError::NotFound));
    assert_eq!(store.write_bytes_atomic(&key, b"{\"rules\":[]}"), Ok(()));
    assert_eq!(store.read_bytes(&key), Ok(b"{\"rules\":[]}".to_vec()));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(dir.join("project_main.dat")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }

    assert_eq!(store.delete(&key), Ok(()));
    assert_eq!(store.read_bytes(&key), Err(StorageError::NotFound));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llm_parser_rejects_truncated_finish_reason_and_parses_fenced_json() {
    let truncated = r#"{
        "choices": [{
            "finish_reason": "length",
            "message": { "content": "{\"summary\":\"partial\"" }
        }]
    }"#;
    assert_eq!(
        parse_chat_completion_json(truncated),
        Err(LlmError::TruncatedOutput)
    );

    let valid = r#"{
        "choices": [{
            "finish_reason": "stop",
            "message": {
                "content": "```json\n{\"summary\":\"1 rule\",\"rules\":[{\"id\":\"r1\",\"trigger\":\"q\",\"output\":\"w\",\"min_interval_ms\":80,\"max_interval_ms\":140}]}\n```"
            }
        }]
    }"#;
    let proposal = parse_chat_completion_json(valid).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(proposal.rules.len(), 1);
    assert_eq!(proposal.rules[0].trigger.as_str(), "Q");
    assert_eq!(proposal.rules[0].output.as_str(), "W");
}

#[test]
fn ime_processkey_resolves_via_scancode_fallback_and_roundtrips_vk() {
    // Korean IME masks 'Q' as VK_PROCESSKEY (0xE5); scan code fallback recovers 0x51 ('Q').
    let resolved = resolve_vk_with_ime_fallback(VK_PROCESSKEY, Some(0x51));
    assert_eq!(resolved.as_ref().map(KeyCode::as_str), Some("Q"));

    // Unrecoverable 0xE5 returns None safely.
    assert_eq!(resolve_vk_with_ime_fallback(VK_PROCESSKEY, None), None);
    assert_eq!(
        resolve_vk_with_ime_fallback(VK_PROCESSKEY, Some(VK_PROCESSKEY)),
        None
    );

    let caps = KeyCode::new("caps_lock").unwrap_or_else(|e| panic!("{e}"));
    let pause = KeyCode::new("pause").unwrap_or_else(|e| panic!("{e}"));
    let f12 = KeyCode::new("f12").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(key_code_to_vk(&caps), Some(0x14));
    assert_eq!(key_code_to_vk(&pause), Some(0x13));
    assert_eq!(key_code_to_vk(&f12), Some(0x7B));
}

#[test]
fn production_adapters_wire_cleanly_into_core_engine_on_sandbox_target() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("wirg_v4_engine_test_{nanos}"));

    let clock = SystemClockAdapter::new();
    let _t0 = clock.now_ms();
    let io = Win32IoAdapter::new();
    assert!(io
        .is_target_focused(&TargetKind::VirtualSandbox)
        .unwrap_or(false));

    let store = AtomicFileSecureStore::open(&dir).unwrap_or_else(|e| panic!("{e}"));
    let mut audit = LocalAuditGateAdapter::new(32);
    audit.set_lock(Some("policy test lock".to_string()));
    assert!(matches!(
        audit.record_and_evaluate(wirg_abi::AuditEvent::EmergencyKillSwitch {
            at: wirg_abi::MonotonicMs(0),
        }),
        GateVerdict::Deny { .. }
    ));
    audit.set_lock(None);

    let dummy_llm = wirg_abi::testing::StubLlmPort::new(Err(LlmError::Unauthorized));
    let mut engine = CoreEngine::new(clock, io, dummy_llm, store, audit);
    assert_eq!(engine.toggle_caps_lock(), Ok(()));
    assert_eq!(engine.emergency_kill(), Ok(()));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn low_level_hook_classifier_filters_injected_echo_and_routes_hotkeys() {
    // Synthetic SendInput echoes must be ignored so the bot never self-triggers human takeover.
    assert_eq!(classify_low_level_key(0x51, Some(0x51), true), None);

    assert_eq!(
        classify_low_level_key(0x14, None, false),
        Some(wirg_abi::GlobalInputEvent::CapsLockPressed)
    );
    assert_eq!(
        classify_low_level_key(0x13, None, false),
        Some(wirg_abi::GlobalInputEvent::PauseKillSwitchPressed)
    );
    assert_eq!(
        classify_low_level_key(VK_PROCESSKEY, Some(0x51), false),
        Some(wirg_abi::GlobalInputEvent::HumanPhysicalInput {
            key: Some(KeyCode::new("Q").unwrap_or_else(|e| panic!("{e}"))),
        })
    );
}
