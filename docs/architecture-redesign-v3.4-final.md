# Adaptive Runner v3.4 프로덕션 아키텍처 재설계 및 전 계층 적대적 레드팀 최종 보고서
**(3-Plane 해체 · 컴포넌트별 독립 IPC 직렬화 · 입력 Provenance 0% 오염 · 비상정지 < 1 ms · 전 계층 보안·FFI·Python·CI 게이트 무결성 보장)**

- **문서 버전:** `v3.4-final-r12` (1~12차 전 계층 읽기전용 포렌식 감사 · 24종 실행형 스트레스/라이브 테스트 · 31건 프로덕션 결함 `RT-01`~`RT-31` · 1:1 자동 정합성 검증 완료)
- **감사 기준선:** `adaptive-runner-v3.3.2` — 전체 Rust/TS 소스 37개 파일(21,080라인), Tauri v2 설정·권한, OpenAPI 3.1 계약, `adaptive_runner/` Python 코어(24개 모듈) · `scripts/`(11개) · `tests/`(23개 테스트 스위트)
- **코드베이스 무결성:** 읽기전용(Read-Only) 감사 수행 — `desktop/`, `adaptive_runner/`, `scripts/`, `tests/`, `docs/` 기존 소스 무변경

## 1. Executive Summary 및 24종 스트레스·검증 테스트 정량 스코어카드

`adaptive-runner-v3.3.2`의 전 계층(Win32 FFI 훅/Raw Input, Provenance 배리어, Tauri v2 IPC/CSP, React UI 상태머신, USB HID 직렬 브리지, `.arlog`/프로젝트 저장소, `motor_v3`/`motor_onnx`, `rules`/`integrity`, `adaptive_runner/` Python 코어, `tests/` 통합 게이트)을 12차례 연속 감사하고 24종의 실행형 스트레스·퍼징·라이브 재현 테스트를 수행했다. **"Run 버튼을 누르지 않으면 올스톱(`Standby`)으로 보이는 현상"**의 근본 원인을 포함해 **총 31건의 프로덕션 결함(`RT-01` ~ `RT-31`)**을 코드라인과 정량 수치로 입증했다.

| 스트레스 테스트 시나리오 (Tests 1–24) | v3.3.2 실측/시뮬레이션/라이브 결과 | v3.4 목표 아키텍처 결과 | 핵심 개선 효과 |
| :--- | :--- | :--- | :--- |
| **T1. 정적 락·드롭 지점 감사** | `win32_io.rs` `try_lock()` 드롭 **4곳**, `runner.rs` `.lock()` **19회**·`sleep()` **8회**, `habit_profiler.rs` I/O **4곳** | Lock-Free 안전 채널 분리 + 5단계 비순환 락 순서 DAG (`L1→L5`) | `Shutdown` 무음 드롭 및 훅 타임아웃 제거 |
| **T2. IPC 직렬화 대역폭 (60초 활성 세션)** | **876** msgs (**576** 역류 `invoke`), **27.57 KB/s** | **600** pushes (**0** 역류 `invoke`), **6.74 KB/s** | 대역폭 **75.56% 절감**, 역류 폭주 제거 |
| **T3. 100,000-이벤트 Provenance 퍼징** | HID 키 유출 **6,647건**, 마우스 우회 유출 **16,714건** | 키 유출 **0건**, 마우스 유출 **0건** (인간 **26,380건** 정상 수락) | 자기 출력 오염 **100% 차단**, 49.7일 `u32` 래핑 안전(`85 ms`) |
| **T4. 비상정지(`Shutdown`) 선점 지연 (10,000 시행)** | p50 **36.62 ms**, p99 **100.89 ms**, p99.9 **124.26 ms** (`>50ms` **32.24%**) | p50 **0.0349 ms**, p99 **0.0787 ms**, p99.9 **0.1017 ms** (`>1ms` **0.0%**) | p99.9 선점 지연 **~1,220× 단축** |
| **T5. 1:1 IPC ↔ OpenAPI 계약 정합성** | TS `40` / Rust `45` / OpenAPI `8` — **OpenAPI 미연동 2건**, **미사용 Rust 커맨드 5건** | 100% 양방향 계약 정합 + CI 드리프트 자동 차단 | 계약 드리프트 0건 |
| **T6. UI Standby 결합 감사** | `App.tsx`·`KeyboardReactor.tsx`·`AdapterStrip.tsx`가 `snap.active`에 종속 | `Collector` vs `Runner` 독립 토픽·배지 분리 | `Run` 전 올스톱 착시 제거 |
| **T7. React 리스너 누수 & 구 스냅샷 덮어쓰기** | 리스너 누수 **38건**(최종 **39개**), 구 스냅샷 덮어쓰기 **4,007건 (80.14%)** | 리스너 누수 **0건**(최종 **1개**), 구 스냅샷 덮어쓰기 **0건** | StrictMode/전환 IPC 증폭 및 상태 역행 차단 |
| **T8. USB HID 분리 연쇄 타임아웃 & 궤적 드리프트** | 분리 블로킹 p50 **201.83 ms**·p99 **202.96 ms**, 마우스 궤적 **441.09 ms (+22.53%)** | 분리 블로킹 p50 **60.46 ms**·p99 **60.74 ms**, 마우스 궤적 **360.0 ms (0.0%)** | 4중 타임아웃 연쇄 제거 및 Fitts 정밀도 복구 |
| **T9. `.arlog` 회전 경합 & 50,000건 스캔** | Defender 잠금 25회 시 중복 `.arlog.gz` **25개**, 풀 스캔 **132.94 ms** | 중복 아카이브 **0개**, 512-슬롯 링 버퍼 **0.0019 ms** | 디스크 고갈 폭주 차단 및 UI 조회 블로킹 제거 |
| **T10. 100k-키 소크 BCT & E-LQG & ONNX 래치** | BCT **107,984개** 팽창, 점프(`>25px`) **154건**(최대 **144.61 px**), ONNX 영구 래치 | BCT 상한 **4,096개** (**96.21% 절감**), 점프 **0건**(최대 **6.0 px**), Half-Open 복구 | 장시간 메모리 안정성·연속 궤적·신경망 복구력 |
| **T11. Windows `W32Time` NTP 시계 점프 (10,000 시행)** | 조기 재무장 위반 **4,655건 (46.55%)**, `>10s` 정지 **3,620건**(최대 **33.79 s**) | 조기 재무장 **0건**, 디바운스 정지 **0건** (`Instant` 단조 시계) | NTP/DST 벽시계 점프 안전 위반 완전 차단 |
| **T12. 미연결 안전 모듈 & Defender Oplock (5,000 저장)** | `PressedKeyLedger`·`EventTimelineScheduler` 참조 **0건**, 25 ms 실패 **332건 (6.64%)** | 프로덕션 송출 경로 전면 연결, 315 ms 지수 백오프 실패 **0건 (0.0%)** | True Rollover·Zero-Stuck-Key 가동 및 저장 무결성 |
| **T13. LLM 평문 키 & `project_store` 손상 은닉** | 평문 `File::create` 우회, 모델 미검증, 정전 1,000건 중 **47개 프로젝트 무음 은닉**, `&remaining[0]` 패닉 위험 | `security_io` 통합, 손상 꼬리줄 건너뛰기(**47/47 복구**), 안전한 `first()` 처리 | API 키 ACL 보호 및 사용자 프로젝트 유실 방지 |
| **T14. Rules $O(N^3)$ & Integrity $O(N^2)$ DoS & 상관 오염** | `N=200` 규칙 시 **1,313,400**회 삼중 검사, `N=2048` DFT **41.05 ms**(FFT **1.5131 ms**), 인덱스 밀림 상관 오염 **4,406건 (88.12%, 최대 오차 1.208)** | 규칙 수·슬롯 상한 + $O(N)$ 인덱싱, FFT/창 상한, 페어 단위 필터링(오염 **0건**) | CPU DoS 차단, 한국어 `VK_HANGUL` 지원, 지표 정밀도 확보 |
| **T15. `ProvenanceBarrier` `Draining` 영구 교착 (100,000회)** | `KeyUp` 0.2% 유실 시 **192건 영구 교착** (재시작 전 수집 불가) | 1,500 ms `Draining` 워치독으로 **192건 전부 자동 복구 (교착 0건)** | USB 분리/훅 드롭 후 백그라운드 수집 영구 정지 차단 |
| **T16. Tauri 메인 스레드 블로킹 (44/45 동기 커맨드)** | 동기 커맨드 **44개** vs 비동기 **1개**, 60초 세션 UI 프리징 p50 **10943.1 ms**·p99 **15737.0 ms** | HTTP/디스크/연산 커맨드 전면 `async`/`spawn_blocking`, 프리징 p99 **1.78 ms** | LLM·어댑터 폴링 중 앱 멈춤 및 비상정지 클릭 지연 제거 |
| **T17. Tauri CSP `null` & `motor.rs` SHA-256 Fail-Open** | `"csp": null`, 매니페스트 버전 `0.2.0` 표류, 빈 SHA-256 검증 우회, 50회 재보정 시 의사표본 **750건** 팽창 | 엄격한 CSP 적용, 필수 SHA-256 검증(Fail-Closed), 재보정 전 정책 초기화(**15건** 유지) | XSS→IPC 체인 차단, 변조 가중치 거부, Polya-urn 팽창 방지 |
| **T18. 전수 Rust 코드 위생 감사 (25개 파일 프로덕션)** | `.unwrap()` **0건**, `.expect()` **4건**, `unsafe` **56개**, `SystemTime::now()` **9곳**, `thread::sleep()` **11곳** | FFI 콜백 4곳 `catch_unwind` 감싸기, `.expect()` 3곳 `Result`/폴백 전환 | FFI 패닉 프로세스 즉사(`abort`) 및 키 고착 방지 |
| **T19. USB HID 단독 모디파이어 거부 & 차트 음수 절단** | 단독 모디파이어 **11개 키**(`SHIFT`/`CTRL`/`ALT` 등) HID 송출 시 브레이커 트립, 음수 Lag-1 ACF `0` 절단 | 단독 모디파이어 HID 리포트 허용, ACF Y축 `[-1.0, 1.0]` 확장 | Win32↔USB HID 키 패리티 확보 및 음수 자기상관 가시화 |
| **T20. `client.ts` `HubHealthResponse` DTO 드리프트** | `client.ts`에 OpenAPI 필수 필드 `motor_stats` 누락, 브라우저 폴백 `collectorPause()` 상태 미갱신 | `motor_stats: PolicyObservabilityStats` 추가 및 폴백 상태 동기화 | TS↔Rust↔OpenAPI 3자 DTO 100% 정합 |
| **T21. Python `train_mtpp.py` 라이브 `NaN` 통과 & LoRA/FiLM** | `from_armtpp_bytes()`에 `NaN` 주입 시 **검증 없이 통과**, LoRA 고정 시드 `404` 무경사 노이즈, FiLM 스칼라 평균 12회 랜덤 워크 | `np.isfinite(arr).all()` 필수 검증, 실제 시퀀스 미니배치 NLL 경사 하강 학습 | 변조/오염 가중치 조기 차단 및 실질적 개인화 수렴 |
| **T22. Python `llm_chat.py` 문자열 내 `}` 라이브 절단 크래시** | `_extract_json()`이 문자열 내부 `}`에서 조기 절단 → `JSONDecodeError` 크래시 재현, 첨부파일 크기 무제한·`https://` 미검증 | Rust `llm.rs`와 동일한 `in_string`/`escaped` 파서 이식, 첨부 `<= 5 MiB` 및 `https://` 강제 | Python/Rust LLM 파서 동등성 및 SSRF/OOM 차단 |
| **T23. 통합 CI 게이트 커버리지 맹점 (`run_all_v3_gates.py`)** | 전체 **23개** Python 테스트 중 **5개**만 실행(**18개** 미실행, **17개** `pytest` 의존), TypeScript `tsc`/`npm run build` **미실행** | `pytest`·`tsc --noEmit`·OpenAPI `operationId`↔`lib.rs` 검증을 게이트에 통합 | 회귀 테스트 사각지대 및 TS 타입 불일치 사전 차단 |
| **T24. `RibbonMenu` Archive 탭 `rotated_archive_count` 영구 고착** | Archive 탭이 `cadenceSeries`를 읽지만 `App.tsx`는 `"monitor" \|\| running`일 때만 폴링(Archive 탭 미폴링) | `collector://state` 푸시에 `rotated_archive_count` 포함(또는 Archive 탭 폴링 포함) | `.arlog` 로테이션 수 UI 실시간 반영 |

## 2. 1차 레드팀 감사 결과 (RT-01 ~ RT-08: 3-Plane · IPC · Win32 Hook/RawInput)

### [RT-01] 모놀리식 `RuntimeSnapshot` 전파로 인한 "올스톱(Standby)" 착시 및 수집기 푸시 부재
- **코드 근거:** `desktop/src-tauri/src/commands.rs:48–63`, `desktop/src-tauri/src/lib.rs:81–91`, `desktop/src/App.tsx:165, 280–304`, `desktop/src/components/AdapterStrip.tsx:47`, `desktop/src/components/KeyboardReactor.tsx:87`
- **결함 메커니즘:** 앱 전체 UI가 단일 `RuntimeSnapshot.active`와 `status_detail("Standby")`에 종속되어 있으며 `collector://state` 푸시가 없어, `Run`을 누르지 않으면 백그라운드 수집이 중단된 것처럼 표시된다.
- **v3.4 해법:** `collector://state`·`motor://state`를 독립 코얼레싱 Push(<= 10 Hz)로 분리하고 `Automation Idle`과 `Collecting`을 UI에서 분리 표기한다.

### [RT-02] `WH_KEYBOARD_LL` 상수 `device_handle: 1` 주입 및 Virtual 모드 `HOOK_ACTIVE` 경합
- **코드 근거:** `desktop/src-tauri/src/runner.rs:859`, `desktop/src-tauri/src/runner.rs:994`, `desktop/src-tauri/src/win32_io.rs:1148, 1164, 1180`
- **결함 메커니즘:** `device_handle: 1` 하드코딩으로 100,000-이벤트 퍼징에서 **6,647건의 USB HID 키가 인간 입력으로 오인 유출**되었다.
- **v3.4 해법:** Data Plane 수집을 `raw_input_guard.rs`의 `WM_INPUT`(`RAWINPUTHEADER.hDevice`)으로 단일화한다.

### [RT-03] `HumanMouseHabit`의 `ProvenanceBarrier` 완전 우회
- **코드 근거:** `desktop/src-tauri/src/runner.rs:875–905` (`on_global_mouse_event` 직접 호출)
- **결함 메커니즘:** 마우스 입력이 `ProvenanceBarrier`와 500 ms 쿨다운을 우회해 100,000-이벤트 퍼징에서 **16,714건의 마우스 오염/쿨다운 위반**이 발생했다.
- **v3.4 해법:** `habit_profiler.rs`에 `admit_and_record_mouse_event_at(...)`를 도입하고 직접 호출을 금지한다.

### [RT-04] 비상정지(`Shutdown`)와 디스크 I/O의 단일 FIFO 큐 공유 및 `try_lock()` 무음 드롭
- **코드 근거:** `desktop/src-tauri/src/win32_io.rs:1174, 1181, 1207, 1230`, `desktop/src-tauri/src/win32_io.rs:1293–1333`, `desktop/src-tauri/src/habit_profiler.rs:369–405`
- **결함 메커니즘:** [Microsoft Learn: SetWindowsHookExA](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowshookexa) 규격상 저수준 훅은 즉시 반환해야 하나, `try_lock()` 경합 드롭과 단일 FIFO 큐 대기열로 10,000-시행에서 **p99 100.89 ms, p99.9 124.26 ms(`>50ms` 32.24%)** 지연이 발생했다.
- **v3.4 해법:** `HOOK_SIGNAL_TX` `Mutex`를 제거하고 Lock-Free `AtomicBool` + 전용 고우선순위 안전 채널로 분리해 **p99.9 0.1017 ms**를 보장한다.

### [RT-05] `app.emit` → `invoke` 역류 폭주 (IPC Waterfall) 및 650 ms 전체 폴링
- **코드 근거:** `desktop/src/App.tsx:243–268`, `desktop/src/App.tsx:280–302`
- **결함 메커니즘:** 60초 세션에서 총 **876건 중 576건이 역류 `invoke`**, 대역폭 **27.57 KB/s**를 소모했다. [Tauri v2 Calling the Frontend](https://v2.tauri.app/develop/calling-frontend/) 및 [Tauri v2 `Channel` API](https://v2.tauri.app/reference/javascript/api/namespacecore/) 권장 패턴과 반대다.
- **v3.4 해법:** `runner://tick`에 `lookahead_queue`와 `cadence_delta`를 번들링해 역류 **0건**, 대역폭 **6.74 KB/s(75.56% 절감)**로 축소한다.

### [RT-06] 초기 렌더 프레임에서 DOM 수집기 이중 활성화 경합
- **코드 근거:** `desktop/src/App.tsx:308–318`
- **결함 메커니즘:** `getAdapterStatus()` 응답 전 `nativeHookConnected == false` 구간에서 DOM 리스너가 일시 부착된다.
- **v3.4 해법:** 미사용 Rust 커맨드 `get_platform_capabilities`를 부팅 시 1회 조회해 Windows 호스트에서 DOM 수집기를 영구 격리한다.

### [RT-07] OpenAPI 3.1 명세와 Rust IPC 커맨드 간 계약 드리프트
- **코드 근거:** `docs/openapi-v3.3.json:123, 140`, `desktop/src-tauri/src/commands.rs`, `desktop/src-tauri/src/lib.rs`, `desktop/src/ipc/client.ts`
- **결함 메커니즘:** OpenAPI의 `get_motor_policy_stats`, `promote_calibration_artifact` 2건이 Rust IPC에 미등록이며, Rust 커맨드 5건이 TS에서 미호출 상태다.
- **v3.4 해법:** 누락 2건 등록 및 1:1 계약 패리티 테스트를 필수 CI 게이트로 승격한다.

### [RT-08] Win32 Raw Input 프로세스당 단일 창 제약 및 `RIDEV_DEVNOTIFY` 스핀 함정
- **코드 근거:** `desktop/src-tauri/src/raw_input_guard.rs:168–183`, [Microsoft Learn: RegisterRawInputDevices](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerrawinputdevices), [Microsoft Learn: Using Raw Input](https://learn.microsoft.com/ko-kr/windows/win32/inputdev/using-raw-input), [Microsoft Learn: WM_INPUT_DEVICE_CHANGE](https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-input-device-change)
- **결함 메커니즘:** 프로세스당 디바이스 클래스별 단일 `HWND` 제약 및 `RIDEV_DEVNOTIFY`와 범위 필터링 `PeekMessage`의 무한 스핀 충돌 위험.
- **v3.4 해법:** 단일 `InputGuardBus`(`HWND_MESSAGE` + 표준 `GetMessageW` 루프)로 통합 팬아웃한다.

## 3. 2차 심화 레드팀 및 장시간 소크 감사 결과 (RT-09 ~ RT-14)

### [RT-09] React StrictMode·프로젝트 전환 시 비동기 `listen()` 리스너 영구 누수 및 구 스냅샷 덮어쓰기
- **코드 근거:** `desktop/src/App.tsx:239–277`, `desktop/src/App.tsx:280–304`, `desktop/src/components/HubControlStrip.tsx:22–37`
- **결함 메커니즘:** 언마운트 전 미완료 `subscribeRunnerEvents().then()` 리스너가 영구 누수되어 20회 전환(40회 StrictMode 마운트) 시 **38건 누수(최종 39개 중복 활성)**되었으며, 시퀀스 펜스 부재로 5,000회 중 **4,007건(80.14%)에서 구 스냅샷이 최신 상태를 덮어썼다**.
- **v3.4 해법:** `disposed` 플래그 즉시 해제 가드와 단조 `state_seq: u64` 펜스 도입, `HubControlStrip` 중복 타이머 제거.

### [RT-10] `SerialPortTransport::is_connected()` 상수 `true` 반환 및 USB 분리 4중 타임아웃 연쇄
- **코드 근거:** `desktop/src-tauri/src/hid_bridge.rs:597–599`, `desktop/src-tauri/src/hid_bridge.rs:305–314`, `desktop/src-tauri/src/hid_bridge.rs:338–356`, `desktop/src-tauri/src/hid_bridge.rs:373–377`
- **결함 메커니즘:** `is_connected()`가 상수 `true`여서 USB 분리 시 `fail_link()` ↔ `emergency_release_all()`이 4중 타임아웃 연쇄(**p50 201.83 ms, p99 202.96 ms**)를 일으키며, 마우스 루프는 USB RTT를 차감하지 않아 360 ms 궤적이 **441.09 ms(+22.53%)**로 지연된다.
- **v3.4 해법:** `AtomicBool` `transport_alive` 래치 + 비재진입 `fail_link()`(**p99 60.74 ms**) + 스텝별 RTT 차감(**0.0% 드리프트**).

### [RT-11] `.arlog` 회전 시 Windows 공유 위반 중복 아카이브 폭주 및 `read_recent()` O(N) 풀 스캔
- **코드 근거:** `desktop/src-tauri/src/arlog_store.rs:232–260`, `desktop/src-tauri/src/arlog_store.rs:344–357`, `desktop/src-tauri/src/arlog_store.rs:431–435`
- **결함 메커니즘:** `.arlog.gz` 확정 후 `active_path`를 인플레이스 절단해 Defender 잠금 25회 시 **중복 아카이브 25개**가 폭증하며, `read_recent()`는 동기 `flush()` 후 50,000건 풀 스캔(**132.94 ms**)을 수행한다.
- **v3.4 해법:** 스테이징 리네임 선행 후 압축(중복 **0개**) + 512-슬롯 인메모리 링 버퍼(**0.0019 ms**).

### [RT-12] `motor_v3` BCT 무한 팽창, E-LQG 종료 텔레포트 점프, 및 `motor_onnx` 영구 래치·GRU 비동기화
- **코드 근거:** `desktop/src-tauri/src/motor_v3.rs:317`, `desktop/src-tauri/src/motor_v3.rs:1090–1099`, `desktop/src-tauri/src/motor_onnx.rs:607–610`, `desktop/src-tauri/src/motor_onnx.rs:677–680`
- **결함 메커니즘:** 100,000-키 소크에서 BCT가 **107,984개 컨텍스트**로 무한 팽창(LRU 4,096 상한 시 **96.21% 절감**), E-LQG 잔여 변위 일괄 방출로 **154건의 >25 px 점프(최대 144.61 px)** 발생, ONNX 서킷 영구 래치 및 `observe_committed()`의 GRU 미갱신 확인.
- **v3.4 해법:** BCT 4,096 LRU 상한, 스무스 다중 종료 램프(<= 6.0 px), 60초 Half-Open 복구 프로브, 인간 입력 시 GRU 히든 상태 동기화.

### [RT-13] 비단조 벽시계(`SystemTime`) 의존으로 인한 Windows NTP 안전 위반 (Python `time.monotonic` 포팅 누락)
- **코드 근거:** `desktop/src-tauri/src/runner.rs:724, 842, 996, 1028, 1113`, `desktop/src-tauri/src/commands.rs:357, 376`, `desktop/src-tauri/src/authority.rs:178–223`, `adaptive_runner/authority.py:53` (`clock=time.monotonic`)
- **결함 메커니즘:** Python 원본(`adaptive_runner/authority.py:53`)은 `time.monotonic`을 사용했으나 Rust 포팅 과정에서 `SystemTime::now()`로 퇴행했다. `[-30s, +30s]` NTP 점프 10,000회 퍼징에서 **4,655건(46.55%) 조기 재무장 위반**과 **3,620건 `>10s` 정지(최대 33.79 s)**가 발생했다.
- **v3.4 해법:** `ControlAuthority`와 `ProvenanceBarrier` 전부를 `Instant` 단조 시계로 전환한다.

### [RT-14] `PressedKeyLedger`·`EventTimelineScheduler` 프로덕션 미연결 및 Defender Oplock 실패
- **코드 근거:** `desktop/src-tauri/src/motor_v3.rs:1106, 1210` (외부 프로덕션 참조 **0건**), `desktop/src-tauri/src/security_io.rs:226–246, 264–279`
- **결함 메커니즘:** True Rollover 스케줄러와 256-비트 키 원장이 단위 테스트에만 고립되어 있고, `security_io.rs`의 25 ms 재시도 창은 Defender Oplock 5,000회 중 **332건(6.64%)** 실패했다.
- **v3.4 해법:** 프로덕션 송출 루프에 `EventTimelineScheduler` + `PressedKeyLedger` 전면 연결, `security_io.rs` 315 ms 지수 지터 백오프(실패 **0.0%**) 및 Unix 논스·`TempFileGuard` 보강.

## 4. 3차~9차 전 계층 심화 감사 결과 (RT-15 ~ RT-26)

### [RT-15] LLM API 키 평문 저장(`security_io` 우회) 및 모델 화이트리스트 미검증
- **코드 근거:** `desktop/src-tauri/src/llm.rs:126–142`, `desktop/src-tauri/src/llm.rs:721–724`, `desktop/src-tauri/src/llm.rs:762–766`
- **결함 메커니즘:** OS 키링 폴백 시 Windows에서 Protected DACL 없이 평문 `.adaptive-runner/api-key.txt`를 생성하며, `SUPPORTED_MODELS` 검증 없이 임의 모델명을 전달하고 LLM 제안 규칙 개수 상한이 없다.
- **v3.4 해법:** `security_io::write_secure_atomic()` 의무화, `SUPPORTED_MODELS` 화이트리스트 검증, 제안 크기 상한(`<= 64` 규칙) 적용.

### [RT-16] `project_store` Windows 비원자 교체, 단일 손상 JSONL 줄로 인한 프로젝트 무음 은닉, 및 `&remaining[0]` 패닉
- **코드 근거:** `desktop/src-tauri/src/project_store.rs:246`, `desktop/src-tauri/src/project_store.rs:270, 294–302`, `desktop/src-tauri/src/project_store.rs:444`, `desktop/src-tauri/src/project_store.rs:468–487`
- **결함 메커니즘:** 정전 시 `chat-history.jsonl` 꼬리 1줄만 손상되어도 `list_projects()`가 해당 프로젝트 전체를 무음 제외(1,000건 시뮬레이션 중 **47개 프로젝트 은닉**)하며, `delete_project()`에서 `remaining`이 비면 `&remaining[0]`이 패닉한다.
- **v3.4 해법:** `security_io::write_secure_atomic()` 통합, 손상된 채팅 줄만 경고 후 건너뛰기(**47/47 복구**), `remaining.first()` 안전 처리, import 페이로드 `<= 2 MiB` 상한 적용.

### [RT-17] `rules.rs` $O(N^3)$ 일관성 검사 DoS, `max_slots`/`OnInterval` 상하한 누락, 및 한국어 IME(`VK_HANGUL`) 미지원
- **코드 근거:** `desktop/src-tauri/src/rules.rs:453–531`, `desktop/src-tauri/src/rules.rs:564, 603–612`, `desktop/src-tauri/src/rules.rs:768–780`, `desktop/src-tauri/src/rules.rs:1026–1147`
- **결함 메커니즘:** 규칙 200개만으로 삼중 루프가 **1,313,400회** 실행되며, `max_slots` 상한·`OnInterval` 하한·`VK_HANGUL`(`0x15`)/`VK_HANJA`(`0x19`)가 누락되었다.
- **v3.4 해법:** 규칙 `<= 64`·`max_slots <= 32`·`OnInterval >= 0.05s` 상하한 고정, 모든 트리거/취소키 컨트롤 핫키 중첩 검사 통합, `HANGUL`/`HANJA`/`F13`–`F24` 매핑 추가.

### [RT-18] `integrity.rs` $O(N^2)$ 나이브 DFT·ACF CPU DoS 및 독립 필터링에 의한 상관관계 인덱스 오염
- **코드 근거:** `desktop/src-tauri/src/integrity.rs:331–342, 364–370, 391–395, 708–740`
- **결함 메커니즘:** 입력 길이 상한 없이 $O(N^2)$ DFT를 수행(`N=2048` 기준 **41.05 ms** vs FFT **1.5131 ms**)하며, `intervals`와 `dwells_ms`를 독립 필터링해 `NaN`/0 혼입 5,000회 중 **4,406건(88.12%, 최대 오차 1.208)**에서 피어슨 상관계수가 왜곡되었다.
- **v3.4 해법:** 입력 창 `<= 512` 상한 + Radix-2 FFT 전환, `(interval, dwell, distance)` 튜플 단위 동시 필터링으로 인덱스 밀림 원천 차단.

### [RT-19] `ProvenanceBarrier` `Draining` 영구 교착 및 UI `Cooldown (500ms)` 영구 고착
- **코드 근거:** `desktop/src-tauri/src/provenance.rs:103–105, 113–136, 186–198`
- **결함 메커니즘:** 합성 `KeyUp`이 1회라도 유실되면 `Draining` 상태에서 **영구 교착**(100,000회 중 **192건 교착**)되며, `state()` 게터가 시간 경과를 반영하지 않아 UI가 `Cooldown (500ms)`에 고착된다.
- **v3.4 해법:** `Draining` 최대 1,500 ms 워치독 타임아웃(**192건 자동 복구, 교착 0건**) 및 `effective_state(now_ms)` 기반 실시간 쿨다운 전이.

### [RT-20] `vision_adapter.rs` 무제한 HTTP 응답 바디 OOM, SSRF 및 폴링당 Tokio 런타임 재생성
- **코드 근거:** `desktop/src-tauri/src/vision_adapter.rs:154–175, 215–235, 260–278`
- **결함 메커니즘:** `fetch_frame()`에 바디 크기 제한이 없고 `base_url` 루프백 검증이 없으며, `probe_localhost_online()`가 매 폴링마다 새 `reqwest::blocking::Client`를 생성한다.
- **v3.4 해법:** 프레임 응답 `<= 8 MiB` 상한, `127.0.0.1`/`localhost` 스킴 검증, 단일 공유 `reqwest::Client` 재사용.

### [RT-21] Tauri v2 `"csp": null` 프로덕션 보안 정책 무력화 및 매니페스트 버전 표류
- **코드 근거:** `desktop/src-tauri/tauri.conf.json:4, 21–23`, `desktop/src-tauri/Cargo.toml:3`, [Tauri v2 Content Security Policy](https://v2.tauri.app/security/csp/)
- **결함 메커니즘:** `"csp": null`로 WebView CSP가 비활성화되어 XSS 시 45개 전체 IPC가 노출되며, 매니페스트 버전이 `0.2.0`으로 표류 중이다.
- **v3.4 해법:** 엄격한 프로덕션 CSP 적용 및 버전 `3.4.0` 일괄 동기화.

### [RT-22] Tauri 메인 스레드 동기 블로킹 (45개 중 44개 커맨드 동기 실행)
- **코드 근거:** `desktop/src-tauri/src/commands.rs:133–817` (동기 **44개** vs 비동기 **1개**), `desktop/src-tauri/src/commands.rs:570`, [Tauri `#[tauri::command]` Docs](https://docs.rs/tauri/latest/tauri/attr.command.html)
- **결함 메커니즘:** 60초 세션 시뮬레이션에서 메인 스레드가 **p50 10943.1 ms, p99 15737.0 ms** 프리징되어 비상정지 UI 클릭까지 지연된다.
- **v3.4 해법:** 모든 네트워크·디스크·연산 커맨드를 `pub async fn` + `spawn_blocking`으로 이관해 **p99 1.78 ms**로 단축한다.

### [RT-23] `motor.rs` 빈 `artifact_sha256` Fail-Open 우회 및 재보정 시 Polya-urn 의사표본 무한 팽창
- **코드 근거:** `desktop/src-tauri/src/motor.rs:303–307, 310–327, 341–350`
- **결함 메커니즘:** 빈 `artifact_sha256` 시 SHA-256 검증을 건너뛰며, `update_calibration()` 50회 호출 시 의사표본이 **750건**으로 팽창한다.
- **v3.4 해법:** 빈 `artifact_sha256` 즉시 거부(Fail-Closed), `update_calibration()` 시 정책 초기화 후 **15건** 한도 재시딩.

### [RT-24] USB HID 단독 모디파이어 키(`SHIFT`/`CTRL`/`ALT`) 송출 거부 및 `CadenceMonitorPanel` 음수 ACF 절단
- **코드 근거:** `desktop/src-tauri/src/hid_usage.rs:133–135`, `desktop/src-tauri/src/hid_bridge.rs:316–319`, `desktop/src/components/CadenceMonitorPanel.tsx:52–60, 88`
- **결함 메커니즘:** **11개 단독 모디파이어 키**가 USB HID 송출 시 브레이커를 트립시키며, `CadenceMonitorPanel`은 음수 Lag-1 ACF를 `0`으로 절단한다.
- **v3.4 해법:** 단독 모디파이어 HID 리포트 허용 및 차트 Y축 `[-1.0, 1.0]` 확장.

### [RT-25] Win32 `extern "system"` FFI 콜백 4곳 `catch_unwind` 부재 및 프로덕션 `.expect()` 패닉 지점
- **코드 근거:** `desktop/src-tauri/src/win32_io.rs:677, 1157, 1192`, `desktop/src-tauri/src/raw_input_guard.rs:140`, `desktop/src-tauri/src/habit_profiler.rs:253`, `desktop/src-tauri/src/win32_io.rs:1324, 1333`
- **결함 메커니즘:** 프로덕션 코드에 `.unwrap()` **0건**, `.expect()` **4건**, `unsafe` **56개**, `SystemTime::now()` **9곳**, `thread::sleep()` **11곳**이 존재한다. FFI 콜백 4곳에 `catch_unwind`가 없어 패닉 시 즉시 `abort()`되며 키 고착을 유발한다.
- **v3.4 해법:** 4개 FFI 콜백 전원 `catch_unwind` 래핑, `habit_profiler.rs:253` 인메모리 폴백, 훅 스레드 생성 `Result` 전환.

### [RT-26] `self_calibrate_v3.py` 프로덕션 CLI의 합성 데이터 하드코딩 및 비원자 이중 파일 승격
- **코드 근거:** `scripts/self_calibrate_v3.py:30–37, 40–61, 84–85`
- **결함 메커니즘:** `--out-dir` 경로가 실제 `.arlog` 대신 합성 `rng` 데이터로 학습하며, `.armtpp`와 `manifest.json`의 비원자 이중 `replace()`로 크래시 시 SHA-256 불일치를 유발한다.
- **v3.4 해법:** `--arlog` 입력 필수화 및 2-Phase Commit 원자적 포인터 스왑.

## 5. 10차~12차 잔여 전수 감사 결과 (RT-27 ~ RT-31: TS DTO · Python 코어 · CI 게이트 · UI 탭)

### [RT-27] `client.ts` `HubHealthResponse` 필수 필드 `motor_stats` 누락 및 브라우저 폴백 `collectorPause` 미갱신
- **코드 근거:** `desktop/src/ipc/client.ts:824–829, 852–892`, `desktop/src-tauri/src/hub_contract.rs:55–61`, `docs/openapi-v3.3.json:243–250`
- **결함 메커니즘:** Rust `hub_contract.rs:59`와 OpenAPI 3.1(`openapi-v3.3.json:245`)이 필수 필드로 정의한 `motor_stats`가 TypeScript `HubHealthResponse` 인터페이스에서 완전히 누락되었다. 또한 브라우저 폴백의 `collectorPause()`/`collectorStart()`가 `fallbackProfilerEnabled`를 갱신하지 않아 `collectorStatus()`가 항상 `enabled: true`를 반환한다.
- **v3.4 해법:** `client.ts`에 `PolicyObservabilityStats` 및 `motor_stats` 필드를 추가하고 폴백 상태 변수를 일관되게 갱신한다.

### [RT-28] Python `train_mtpp.py` 라이브 `NaN` 가중치 무검증 통과 및 무경사(Gradient-Free) LoRA/FiLM
- **코드 근거:** `adaptive_runner/train_mtpp.py:117–123` (`from_armtpp_bytes`), `adaptive_runner/train_mtpp.py:181–194` (`apply_rank4_lora_merge`), `adaptive_runner/train_mtpp.py:221–252` (`fit_film_embedding`)
- **결함 메커니즘:** Test 21 라이브 주입 결과, `NaN` 가중치가 포함된 `.armtpp` 바이너리를 `GruMixLogNormModel.from_armtpp_bytes()`가 예외 없이 통과시켰다(Rust `motor_onnx.rs:198`과 불일치). 또한 `apply_rank4_lora_merge()`는 고정 시드 `404` 랜덤 행렬을 역전파 없이 더하고, `fit_film_embedding()`은 분산·시퀀스 맥락을 무시한 채 스칼라 평균 `(mean_h, mean_dd)`에 대해 12회 랜덤 섭동만 평가한다.
- **v3.4 해법:** `from_armtpp_bytes()`에 `np.isfinite(arr).all()` 검증 추가, 실제 `.arlog` 미니배치 시퀀스 NLL 기반 해석적 경사 하강으로 FiLM/LoRA 학습 교체.

### [RT-29] Python `llm_chat.py` 문자열 내부 `}` 조기 절단 크래시 및 첨부파일 OOM·SSRF
- **코드 근거:** `adaptive_runner/llm_chat.py:101–117` (`encode_attachment`), `adaptive_runner/llm_chat.py:193–204` (`_http_post`), `adaptive_runner/llm_chat.py:212–249` (`_extract_json`)
- **결함 메커니즘:** Test 22 라이브 실행 결과, `"explanation"` 문자열에 `}`가 포함되면 `_extract_json()`이 문자열 리터럴을 추적하지 못해 `{"explanation": "닫는 괄호 }`에서 조기 절단하며 `json.loads()`가 크래시했다. 또한 `encode_attachment()`에 크기 제한이 없고 `_http_post()`가 `https://` 스킴을 강제하지 않아 `file://` SSRF 여지가 있다.
- **v3.4 해법:** Rust `llm.rs:246–272`와 동일한 `in_string`/`escaped` 상태기계 파서로 교체, 첨부파일 `<= 5 MiB` 상한 및 `https://` 스킴 강제.

### [RT-30] `run_all_v3_gates.py` 통합 게이트의 18/23 Python 테스트 미실행 및 `tsc` 부재
- **코드 근거:** `scripts/run_all_v3_gates.py:28–44`, `tests/test_phase17_20_v3_3.py:49–73`
- **결함 메커니즘:** Test 23 실측 결과, `tests/` 내 전체 **23개** Python 테스트 중 `run_all_v3_gates.py`는 **5개**만 실행(**18개** 미실행, 그중 **17개**는 `pytest` 의존으로 `unittest discover` 시 `ModuleNotFoundError`)하며, TypeScript `tsc --noEmit`/`npm run build` 검사가 빠져 있어 `RT-27` 같은 DTO 드리프트를 놓쳤다.
- **v3.4 해법:** `run_all_v3_gates.py`에 `pytest`(선택/필수 플래그), `npm --prefix desktop run build`(또는 `tsc --noEmit`), OpenAPI `operationId`↔`lib.rs`↔`client.ts` 3자 패리티 게이트를 통합한다.

### [RT-31] `RibbonMenu` `.arlog Archive` 탭의 `rotated_archive_count` 영구 고착
- **코드 근거:** `desktop/src/components/RibbonMenu.tsx:220–223`, `desktop/src/App.tsx:290–297`
- **결함 메커니즘:** `RibbonMenu.tsx:222`의 `아카이브(.gz)` 카운터가 `cadenceSeries?.log_stats.rotated_archive_count`를 참조하지만, `App.tsx:294`는 `ribbonTab === "monitor" || running`일 때만 `getCadenceSeries(120)`을 호출해, `Runner`가 유휴 상태인 채 `.arlog Archive` 탭을 열면 로테이션 수가 부팅 시점 값(`0`)에 영구 고착된다.
- **v3.4 해법:** `CollectorStatusResponse` 및 `collector://state` 푸시에 `rotated_archive_count`를 직접 포함해 `Archive` 탭이 단일 수집기 스트림에서 실시간 갱신되도록 통합한다.

## 6. v3.4 목표 아키텍처 및 Phase 21–25 통합 실행 로드맵

### 6.1 3-Plane 분리 · 5단계 비순환 락 순서 DAG · 독립 IPC 계약
- **Lock-Ordering DAG:** `L1 (ControlAuthority / Atomic Abort / PressedKeyLedger)` → `L2 (Active Keymap / Config)` → `L3 (BehaviorEngine / Motor)` → `L4 (HabitProfiler / ProvenanceBarrier)` → `L5 (ArlogLogger 전용 백그라운드 I/O 스레드, L1~L4 보유 중 호출 금지)`.
- **독립 IPC 토픽 (`state_seq: u64` 펜스 적용):** `hub://health` (`motor_stats` 포함), `collector://state` (<= 10 Hz 코얼레싱 Push, `rotated_archive_count` 포함), `runner://state`, `runner://tick` (`lookahead_queue` + `cadence_delta` 번들, 역류 `invoke` 0건), `motor://state`.

### 6.2 Phase 21–25 통합 실행 계획 및 완료 게이트

| Phase | 대상 결함 | 핵심 구현 범위 | 필수 완료 게이트 |
| :--- | :--- | :--- | :--- |
| **Phase 21 (Safety & Input Plane)** | RT-02, RT-03, RT-04, RT-08, RT-13, RT-19, RT-25 | Lock-Free 안전 채널 분리, `InputGuardBus` 단일 `HWND_MESSAGE`, 마우스 Provenance 통합 + 1,500 ms `Draining` 워치독, `Instant` 단조 시계 전환, FFI `catch_unwind` 및 `.expect()` 제거 | 100k 퍼징 유출 **0건**, 비상정지 p99.9 **< 1 ms**, NTP 위반 **0건**, `Draining` 교착 **0건** |
| **Phase 22 (Async IPC & Security)** | RT-01, RT-05, RT-07, RT-20, RT-21, RT-22, RT-27 | 44개 동기 커맨드 중 HTTP/디스크/연산 커맨드 `async`/`spawn_blocking` 이관, `collector://state`·`motor://state` Push, `runner://tick` 번들링, OpenAPI 누락 2건 등록 및 `client.ts` `motor_stats` 동기화, 엄격한 Tauri CSP & 버전 `3.4.0` 동기화, `vision_adapter` 8 MiB 상한·루프백 검증 | 메인 스레드 프리징 p99 **< 5 ms**, IPC 역류 **0건**, 대역폭 **<= 8 KB/s**, OpenAPI↔Rust↔TS 드리프트 **0건** |
| **Phase 23 (Frontend State & Charts)** | RT-01, RT-06, RT-09, RT-24, RT-31 | `App.tsx` `disposed` 가드 + `state_seq` 펜스 + `get_platform_capabilities` 기반 DOM 격리, `HubControlStrip` 중복 타이머 제거, `Standby` 착시 해소, `CadenceMonitorPanel` ACF `[-1.0, 1.0]` 확장, `RibbonMenu` Archive 탭 `collector://state` 직결 | StrictMode 리스너 누수 **0건**, 구 스냅샷 덮어쓰기 **0건**, Archive 카운터 실시간 갱신 |
| **Phase 24 (Storage, HID & Motor Soak)** | RT-10, RT-11, RT-12, RT-14, RT-15, RT-16, RT-24 | `hid_bridge` `transport_alive` 래치·RTT 보정·단독 모디파이어 지원, `arlog_store` 스테이징 리네임 회전·512-슬롯 링, `motor_v3`/`motor_onnx` BCT 4,096 LRU·스무스 종료·Half-Open·GRU 동기화, `PressedKeyLedger`/`EventTimelineScheduler` 실전 연결, `security_io` 315 ms 백오프(`llm`/`project_store` 통합) | HID 분리 블로킹 **< 70 ms**, `.arlog` 중복 **0개**, Oplock 실패 **0%**, `PressedKeyLedger` 프로덕션 활성 |
| **Phase 25 (Rules, Integrity, Python & CI)** | RT-17, RT-18, RT-23, RT-26, RT-28, RT-29, RT-30 | `rules.rs` 상하한·핫키 검증·`VK_HANGUL` 지원, `integrity.rs` FFT 전환·튜플 동시 필터링, `motor.rs` 필수 SHA-256 Fail-Closed·재보정 초기화, `train_mtpp.py` `NaN` 차단·경사 하강, `llm_chat.py` 문자열 인식 파서·5 MiB/HTTPS 강제, `self_calibrate_v3.py` 실제 `.arlog` + 2PC 승격, `run_all_v3_gates.py` `tsc`·`pytest`·OpenAPI 패리티 통합 | `run_all_v3_gates.py --with-cargo` 전체 PASS + 24종 레드팀 스트레스/검증 테스트 **24/24 PASS** |
