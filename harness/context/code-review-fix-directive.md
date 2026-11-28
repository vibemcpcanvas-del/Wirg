# Adaptive Runner v2 — 코드 리뷰 및 수정 지시서

- **대상 브랜치/스냅샷:** `phase-07-12-tauri-v2`
- **작성일:** 2026-11-29
- **목적:** 실전 Win32/Tauri v2 런타임 투입 전 안전·로직·정밀도 결함 6건 수정 및 회귀 테스트 보강

## 2. 필수 수정 항목 (High)
- **[H-1]** `runner.rs`: `HookSignal::HumanInput` 처리 시 바깥의 `== AuthorityState::Armed` 가드를 제거하여 `HumanTakeoverDebounce`/`HandoffCooldown` 중에도 연속 입력 시 `rt.authority.human_input(now)`로 데드라인 연장. 테스트 추가.
- **[H-2]** `vision_adapter.rs`, `adaptive_runner/vision_bridge.py`, `runner.rs`: `HttpWatcherGateAdapter`에 `fail_closed_on_error: bool` (기본 `true`) 적용, 네트워크/HTTP/추론 실패 시 `GateDecision::Halt` / `halt=True` 반환. `RunnerRuntime`에 선택적 `SafetyGateAdapter` 및 최신 `HubTelemetryFrame.signals` 버퍼를 연결해 `run_loop` 매 디스패치 전 게이트 검사 및 `engine.step(..., Some(&signals))` 배선. 테스트 추가.
- **[H-3]** `runner.rs`: `DispatchSource { BehaviorRule, InputRule(usize) }` 분리로 `BehaviorRule`이 `input_rules[0]` 쿨다운을 덮어쓰지 않게 수정. `rule.keys.len() > 1`일 때 라운드로빈/RNG로 모든 키가 고르게 선택되도록 수정. 테스트 추가.

## 3. 정밀도 및 구조 개선 항목 (Medium)
- **[M-1]** `runner.rs`: `flight_sleep_ms` 30ms 고정 슬라이스 양자화 오차 제거 (`remaining <= 30ms`일 때 `win32_io::precise_sleep(remaining)`).
- **[M-2]** `commands.rs`, `runner.rs`: `RunnerRuntime`에 `total_dispatched: AtomicUsize` 추가하여 Windows 모드 `dispatched_count` 24개 상한 버그 수정.
- **[M-3]** `desktop/src/App.tsx` 컴포넌트 분리 (`components/AdapterStrip.tsx`, `components/KeyboardReactor.tsx`, `components/InputQueueBar.tsx`, `components/RuleEditorModal.tsx`, `components/AssistantDrawer.tsx`) 및 `runner.rs` 비-Windows `native-io` 분기 연결.

## 4. 완료 검증 게이트
`cargo test`, `cargo check --no-default-features`, `npm run build`, `unittest`, `pytest`, `verify_workspace.py --strict`, `git diff --check` 실행 후 `harness/build-log.md` 기록 (커밋/푸시 금지).
