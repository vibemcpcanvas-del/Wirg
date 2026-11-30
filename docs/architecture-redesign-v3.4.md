# Adaptive Runner v3.4 아키텍처 재설계 및 적대적 레드팀(Red-Team) 감사 보고서
**(컴포넌트별 독립 IPC 직렬화 · 백그라운드 상시 수집 분리 · Data/Control/Safety Plane 해체)**

- **작성일:** 2026-11-30
- **감사 대상 기준선:** `adaptive-runner-v3.3.2` (`desktop/src-tauri/src/*.rs`, `desktop/src/**/*.tsx`, `desktop/src/ipc/client.ts`)
- **핵심 진단:** v3.3.2에서 백엔드 `ProvenanceBarrier`, `security_io`, `rt_affinity`, `hub_contract`가 구축되었으나, **UI 계층과 실시간 디스패치 계층이 여전히 구 모놀리식 `RunnerRuntime`과 단일 `RuntimeSnapshot`에 묶여 있어**, `Run` 버튼을 누르지 않으면 시스템 전체가 `"Standby"`(올스톱)로 표시되고, **레드팀 감사 결과 6건의 구조적 결함·경합·오염 우회 경로**가 실제 코드라인에서 식별되었다.

---

## 1. 현행 코드라인 디버깅 및 적대적 레드팀(Red-Team) 감사 결과

### [RT-01] 모놀리식 `RuntimeSnapshot` 전파로 인한 "올스톱(Standby)" 착시 및 수집기 푸시 부재
- **식별 코드라인:**
  - `desktop/src-tauri/src/commands.rs:48–63` (`RuntimeSnapshot`: `authority_state`, `active`, `status_detail`, `dispatched_count` 등 단일 구조체)
  - `desktop/src-tauri/src/lib.rs:81–91` (`rt.set_observers`: `runner://tick`과 `runner://state`만 등록, `collector://state` 이벤트 푸시 부재)
  - `desktop/src/App.tsx:280–304` (`getProfilerStatus()`가 `ribbonTab === "profiler" || ribbonTab === "archive"`일 때만 2.5초 폴링)
  - `desktop/src/components/KeyboardReactor.tsx:81–87`, `desktop/src/components/AdapterStrip.tsx` (`!running` 시 `"Standby"` 고정 표시)
- **공격/실패 시나리오:** 사용자가 앱을 켜고 `Run`을 누르지 않은 채 일상 타이핑을 하면, 백그라운드에서 `Sensor Hook`과 `HabitProfilerService`가 실제로 동작 중임에도(또는 표본이 늘어나도) UI에 즉시 푸시되지 않으며, 상단 `Run / Pause` 버튼과 `"Standby"` 문구 때문에 시스템 전체가 정지된 것처럼 보인다.

### [RT-02] `WH_KEYBOARD_LL` 하드코딩 `device_handle: 1` 및 Virtual 모드 `HOOK_ACTIVE` 비동기 경합
- **식별 코드라인:**
  - `desktop/src-tauri/src/runner.rs:859` (`EventProvenance::HumanPhysical { device_handle: 1 }`)
  - `desktop/src-tauri/src/runner.rs:994` (`self.set_hook_armed(target.mode == TargetMode::Windows);`)
  - `desktop/src-tauri/src/win32_io.rs:1148, 1164, 1180` (`!HOOK_ACTIVE.load(Ordering::Relaxed)` 검사)
- **공격/실패 시나리오:**
  1. `WH_KEYBOARD_LL`은 `hDevice` 핸들을 제공하지 않으므로 `runner.rs:859`가 임의 상수 `1`을 주입하고 있다. USB HID 하드웨어 어댑터(`hid_bridge.rs`)가 송출한 키는 Windows에서 `LLKHF_INJECTED == 0`이므로, `raw_input_guard.rs`의 실제 `RAWINPUTHEADER.hDevice` 매칭 없이 `WH_KEYBOARD_LL`만 믿으면 물리 입력과 USB HID 출력의 하드웨어 출처 구분이 깨진다.
  2. `TargetMode::Virtual`일 때 `runner.rs:994`가 `HOOK_ACTIVE`를 `false`로 두기 때문에, `win32_io.rs`는 계속 `HumanKeyHabit`을 방출하고 `runner.rs:849`의 `rt.authority.state() != AuthorityState::Armed` 체크만 이에 맞서게 된다. `HumanTakeoverDebounce` / `HandoffCooldown` 전환 찰나에 `win32_io`와 `runner`의 상태가 어긋날 수 있다.

### [RT-03] `HumanMouseHabit`의 `ProvenanceBarrier` 완전 우회 경로 (Self-Contamination Hole)
- **식별 코드라인:**
  - `desktop/src-tauri/src/runner.rs:875–905` (`HookSignal::HumanMouseHabit` 처리부)
- **공격/실패 시나리오:** `HumanKeyHabit`(`runner.rs:858`)은 `profiler.admit_and_record_key_event(...)`를 통해 `ProvenanceBarrier`와 500 ms 쿨다운을 거치도록 수정되었으나, 바로 아래의 `HumanMouseHabit`(`runner.rs:895`)은 여전히 `profiler.on_global_mouse_event(...)`를 **직접 호출**한다. `Runner`가 `Disarmed`로 전환된 직후 `500 ms` 이내에 잔여 마우스 이동/클릭 에코가 들어오거나 USB HID 마우스가 움직이면 포인터 학습 데이터(`.arprof` E-LQG/Fitts 파라미터)가 즉시 오염된다.

### [RT-04] 비상정지(`Shutdown`)와 디스크 I/O(`HabitProfiler`)의 단일 직렬 큐 공유 및 `try_lock` 드롭
- **식별 코드라인:**
  - `desktop/src-tauri/src/win32_io.rs:1174–1178, 1293–1333` (`HOOK_SIGNAL_TX: Mutex<Option<Sender<HookSignal>>>`, `try_lock()`, 단일 `adaptive-hook-dispatcher` 스레드)
  - `desktop/src-tauri/src/habit_profiler.rs:369–373` (`ArlogLogger::append` 디스크 쓰기)
- **공격/실패 시나리오:**
  1. `ll_keyboard_proc` 콜백은 Windows `LowLevelHooksTimeout`(기본 300 ms 초과 시 OS가 훅 자동 해제; [Microsoft Learn: SetWindowsHookEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowshookexa)) 제약을 받는다. 현재 `HOOK_SIGNAL_TX.try_lock()`이 경합 시 조용히 `Shutdown`이나 `ArmToggle` 시그널을 드롭할 위험이 있다.
  2. `adaptive-hook-dispatcher` 단일 스레드가 `HookSignal::Shutdown`과 `HumanKeyHabit`(내부에서 `ArlogLogger` 파일 I/O + `HabitCalibration::fit` 수행)을 **동일한 `mpsc` FIFO 큐**에서 순차 처리한다. 고속 타이핑·마우스 이동 버스트 중 `Shutdown` 핫키를 누르면 앞선 습관 프로파일링 I/O가 끝날 때까지 비상정지가 지연된다.

### [RT-05] Tauri v2 `app.emit` → `invoke` 역류 폭주 (IPC Waterfall)
- **식별 코드라인:**
  - `desktop/src/App.tsx:243–268` (`runner://tick` 수신 시마다 `previewInputQueue()` `invoke`, `runner://state` 수신 시마다 `getAdapterStatus()` `invoke`)
- **공격/실패 시나리오:** v3.0의 True Rollover 및 100 Hz 이벤트 환경에서 틱마다 프론트엔드가 다시 Rust로 `invoke`를 날리면 WebView2 브릿지 직렬화 왕복이 기하급수적으로 증가해 UI 스레드 프레임 드랍을 유발한다. ([Tauri v2 Calling the Frontend from Rust](https://v2.tauri.app/develop/calling-frontend/) 및 [Tauri v2 IPC Channel](https://v2.tauri.app/reference/javascript/api/namespacecore/) 권고: 고빈도 스트림은 단방향 `Channel` 또는 코얼레싱된 스냅샷 푸시 사용)

### [RT-06] 프론트엔드 DOM 수집기와 Win32 훅의 이중 전환 경합
- **식별 코드라인:**
  - `desktop/src/App.tsx:308–318` (`!nativeHookConnected && !running`)
- **공격/실패 시나리오:** `adapters` 폴링 중 일시적으로 `sensor_hook` 상태가 갱신되기 전 초기 렌더 프레임에서 `nativeHookConnected === false`로 평가되면, Windows에서도 DOM `window.addEventListener("keydown", ...)` 수집기가 잠깐 활성화되어 앱 창 내부 입력을 이중 수집할 수 있다.

---

## 2. v3.4 목표 아키텍처: 컴포넌트별 독립 IPC 직렬화 및 3-Plane 분리

### 2.1 3-Plane 백엔드 분리 (Safety / Data / Control)
현행 `RunnerRuntime` 단일 God-Object와 단일 `mpsc` 디스패처를 다음 3개 독립 평면으로 해체한다.

1. **Safety / Preemption Plane (무손실·무블로킹 직결 경로)**
   - `WH_KEYBOARD_LL`은 **오직 글로벌 단축키(`ArmToggle`, `Shutdown`)와 비상 오버라이드 감지 전용**으로 최소화한다.
   - `HOOK_SIGNAL_TX`의 `Mutex<Option<Sender>>`를 제거하고 Lock-Free 채널(`crossbeam-channel` 또는 `OnceLock` 고정 채널)로 교체하며, **`Shutdown` / `HumanInput`은 `AtomicBool::store(SeqCst)` + `PressedKeyLedger::atomic_drain_all()`을 훅 디스패처 최우선 경로에서 10 µs 이내에 직접 실행**한다(디스크 I/O 큐와 완전 분리).
2. **Data Plane (`InputGuardBus` + `ProvenanceBarrier`)**
   - Windows에서는 `raw_input_guard.rs`의 `WM_INPUT`(`RIDEV_INPUTSINK`)을 단일 물리 입력 소스로 승격해 실제 `RAWINPUTHEADER.hDevice`를 판별하고, `HumanKeyHabit`과 `HumanMouseHabit` **양쪽 모두** `ProvenanceBarrier`를 통과한 `VerifiedHumanInput`만 `CollectorService`로 전달한다.
   - `CollectorService`는 `RunnerService`의 `start()`/`pause()`와 **완전 독립된 백그라운드 서비스**로 상시 가동된다.
3. **Control & Presentation Plane (정규화된 컴포넌트별 독립 IPC 직렬화)**
   - 단일 `RuntimeSnapshot`을 4개 독립 직렬화 도메인 스냅샷으로 분해하고, Rust가 Push(`app.emit` 또는 `tauri::ipc::Channel`)를 주도해 프론트엔드 역류 `invoke` 폭주를 제거한다.

### 2.2 모듈별 독립 IPC 직렬화 계약 (Normalized Per-Module IPC)

| IPC 토픽 / 커맨드 | 직렬화 페이로드 (Rust ↔ TS 1:1) | 발행 주체 및 주기 | 구독 UI 컴포넌트 | `Runner` 비활성 시 상태 표시 |
| :--- | :--- | :--- | :--- | :--- |
| **`hub://health`** | `HubHealthResponse` (5대 모듈 상태) | 상태 전이 시 Push + 초기 Pull | 상단 허브 헤더 (`HubControlStrip`) | `Collector: ON · Runner: IDLE` |
| **`collector://state`** | `CollectorStatusResponse` (KB/Mouse 표본, `gate_state`, `provenance_stats`) | **표본 입수·게이트 전이 시 코얼레싱 Push (최대 10 Hz)** | `RibbonMenu(Habit Profiler)`, `Sensor Hook` 타일 | **`AUTO · 백그라운드 수집 중 (실시간 카운트 증가)`** |
| **`runner://state`** | `RunnerStateSnapshot` (`authority_state`, `active`, `target`, `dispatched_count`) | `Runner` 상태 전이 시 Push | `Controller Adapter`, `KeyboardReactor`, `InputQueueBar` | `Automation Idle` (앱 정지가 아닌 송출 대기) |
| **`runner://tick`** | `ExecutedKeyEvent` + `lookahead_queue` 번들 | 합성 송출 시 Push (역류 `invoke` 제거) | `KeyboardReactor`, `InputQueueBar` | 송출 없음 (이전 이력만 유지) |
| **`motor://state`** | `MotorPolicySnapshot` (`backend_kind`, `last_latency_us`, `circuit_open`, `arprof_v2_sha`) | 정책 전환·보정 완료 시 Push | `CadenceMonitorPanel`, 모터 배지 | `Ready (EB-BCT / Neural)` |

---

## 3. v3.4 단계별 구현 체크리스트 (Phase 21–23)

1. **Phase 21 — Data/Safety Plane 해체 및 레드팀 결함(RT-02, RT-03, RT-04) 박멸**
   - [RT-04] `win32_io.rs`: `HOOK_SIGNAL_TX` `Mutex` 제거 + `Shutdown`/`HumanInput` 전용 고우선순위 무블로킹 채널 분리 (디스크 I/O와 격리).
   - [RT-03] `provenance.rs` & `habit_profiler.rs`: `admit_and_record_mouse_event` 추가, `runner.rs`의 `HumanMouseHabit` 직접 호출 제거로 키·마우스 100% `ProvenanceBarrier` 통과 강제.
   - [RT-02] `raw_input_guard.rs` & `runner.rs`: `WM_INPUT` 기반 실제 `hDevice` 핸들을 `EventProvenance::HumanPhysical { device_handle }`에 연결하고, `Virtual` 모드에서도 `AuthorityState`와 `HOOK_ACTIVE` 불일치 제거.
2. **Phase 22 — 독립 IPC 직렬화 및 코얼레싱 Push 버스(RT-01, RT-05)**
   - [RT-01] `lib.rs` & `habit_profiler.rs`: `collector://state` 및 `motor://state` 실시간 코얼레싱 Push(최대 10 Hz / 상태 전이 즉시) 연결.
   - [RT-05] `runner.rs` & `App.tsx`: `runner://tick` 페이로드에 `lookahead_queue`를 포함해 프론트엔드 `previewInputQueue()` / `getAdapterStatus()` 역류 `invoke` 폭주 제거.
3. **Phase 23 — Hub UI 완전 분리 및 적대적 리플레이 검증(RT-01, RT-06)**
   - [RT-06] `App.tsx`: 플랫폼 capability 조회(`getPlatformCapabilities()`) 기반으로 Windows 네이티브 훅 환경에서는 DOM 수집기를 영구 비활성화해 초기 프레임 이중 수집 차단.
   - [RT-01] `App.tsx`, `RibbonMenu.tsx`, `AdapterStrip.tsx`, `KeyboardReactor.tsx`: 모놀리식 `Standby` 제거, 상단 `Run/Pause`를 `Runner` 전용 제어로 격리하고 `Collector`의 실시간 수집 상태를 앱 최상위에서 상시 가시화.
   - 검증 게이트: `tests/test_phase21_23_v3_4.py` + `e2e_safety_and_motor.rs`에 RT-01~RT-06 회귀 테스트 추가 후 `python scripts/run_all_v3_gates.py --with-cargo` 전체 통과 확인.
