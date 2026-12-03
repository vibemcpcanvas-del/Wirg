# Wirg v4.0 Kernel ABI Contract (POSIX-Style Syscall Boundary)

이 문서는 **Wirg v4.0 ("GNU Userspace")**이 가상의 완벽한 **거버넌스 커널(Governance Kernel Oracle)** 위에서 동작하기 위해 준수하는 유일한 시스템 콜 경계(ABI)를 정의합니다.

## 1. 의존성 역전 불변식 (Hexagonal Boundary Rules)

1. **`wirg-abi` (POSIX 규격 헤더):**
   - 외부 런타임 의존성 **0개** (`std` 전용), `#![forbid(unsafe_code)]`.
   - 모든 OS, 네트워크, 파일시스템, UI 구현 디테일을 금지하며 오직 **값 타입(Value Types)**과 **5개 Port Trait**만 노출합니다.
2. **`wirg-core` (Pure Functional Core):**
   - 오직 `wirg-abi`에만 의존하며 `#![forbid(unsafe_code)]`를 강제합니다.
   - `std::time::Instant`, `std::fs`, `std::net`, Win32 API를 직접 호출하지 않고 반드시 주입된 `wirg-abi` Port를 통해서만 외부와 상호작용합니다.
3. **`wirg-adapters` (Sprint 2 예정):**
   - Win32 I/O, HTTP LLM, OS Keyring/Protected DACL 구현을 5개 Port 뒤에 격리합니다. `unsafe`는 오직 Win32 FFI 경계 내부로만 국한됩니다.
4. **`wirg-desktop` (Sprint 3 예정):**
   - 얇은 Tauri v2 + React 쉘로, 오직 `docs/USER_FLOW_CONTRACT.md`의 6단계 흐름에 필요한 IPC만 노출합니다.

## 2. 공식 5개 커널 시스템 콜 (Port Traits)

| Port Trait | 책임 | 프로덕션 어댑터 (Sprint 2) | 테스트 더블 (`wirg_abi::testing`) |
|---|---|---|---|
| `ClockPort` | 단조 시간 조회 및 결정론적 대기 | `SystemClockAdapter` | `VirtualClock` |
| `InputOutputPort` | 대상 창 목록, 포커스 검증, 입력 송신, 긴급 전체 키 해제 | `Win32IoAdapter` | `MockIoPort` |
| `LlmMappingPort` | 자연어 프롬프트 → 규칙 제안 (`max_tokens >= 4096` 강제) | `HttpLlmAdapter` | `StubLlmPort` |
| `SecureStoragePort` | 규칙·시크릿의 원자적 읽기/쓰기/삭제 | `KeyringDaclAdapter` | `InMemorySecureStore` |
| `AuditGatePort` | 권한 전이 및 무결성 이벤트 평가 (`Allow` / `Deny`) | `KernelAuditAdapter` | `RecordingAuditGate` |

## 3. Fail-Closed ABI 불변식

- **포커스 게이트:** `TargetKind::NativeWindow`에 대한 `InputOutputPort::dispatch`는 대상 창이 현재 포커스 상태가 아니면 즉시 `AbiError::FocusLost`를 반환해야 합니다.
- **최우선 킬 스위치:** `InputOutputPort::emergency_release_all`은 어떤 상태에서도 눌린 모든 가상 키를 원자적으로 해제해야 합니다.
- **LLM 절단 차단:** `LlmMappingRequest::new`는 `max_tokens < 4096` 요청을 생성 단계에서 거부하며, 어댑터가 `finish_reason == "length"`를 받으면 `LlmError::TruncatedOutput`으로 실패해야 합니다.
- **감사 게이트 우선권:** `AuditGatePort::record_and_evaluate`가 `GateVerdict::Deny`를 반환하면 `wirg-core`는 해당 상태 전이 또는 입력 송신을 즉시 중단하고 `Disarmed`로 복귀해야 합니다.
