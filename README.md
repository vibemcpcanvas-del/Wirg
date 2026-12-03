# Adaptive Runner

Adaptive Runner provides an offline-first workflow for simulated input traces, empirical behavior fitting, integrity audits, and replay. Live input remains an explicitly gated Windows path.

## Entrypoints

- python -m adaptive_runner
- adaptive-runner after installing the project
- python "7월 22일.py" for the compatibility entrypoint

Print the default keymap template, edit it, then pass it with --keymap <PATH> to sim, fit, audit, replay, or live.

~~~powershell
python -m adaptive_runner --print-default-keymap --output keymap.json
python -m adaptive_runner --mode sim --keymap keymap.json --steps 96 --seed 13 --output train.jsonl
python -m adaptive_runner --mode fit --keymap keymap.json --trace train.jsonl --output behavior-model.json
python -m adaptive_runner --mode sim --keymap keymap.json --steps 96 --seed 14 --output held-out.jsonl
python -m adaptive_runner --mode audit --keymap keymap.json --trace held-out.jsonl --model behavior-model.json --output audit.json
python -m adaptive_runner --mode replay --keymap keymap.json --trace held-out.jsonl --model behavior-model.json --output replay.json
~~~

The keymap JSON contains action_keys, noise_keys, arm_toggle_key, shutdown_key, and exactly 11 tracked_keys. Supported key names include letters, digits, F1–F12, common editing/navigation keys, modifiers, and arrows. The loader validates every key and rejects hotkey conflicts with action or noise bindings.

Add an optional `input_rules` array to the same JSON file to constrain live key selection. Each rule requires `keys`, which must refer to an action or noise binding. Its optional `conditions` are combined with AND and use a zero-based `state_index` from 0 through 13, one of `eq`, `ne`, `lt`, `lte`, `gt`, or `gte`, and a finite numeric `value`. For example, both conditions below must match before the runner can select the `d` key.

~~~json
{
  "input_rules": [{
    "keys": ["d"],
    "conditions": [
      {"state_index": 0, "operator": "gte", "value": 0.5},
      {"state_index": 1, "operator": "lt", "value": 4}
    ],
    "minimum_interval_seconds": 0.5,
    "refresh_interval_seconds": 2.0
  }]
}
~~~

All listed keys are constrained while a rule applies. Multiple active rules intersect their key sets. Inapplicable rules have no effect. Invalid configurations are rejected while loading, and conflicting active rules stop the armed runner through its existing circuit breaker. A minimum interval prevents the same key from being dispatched too soon. A refresh interval makes each listed key due at the configured interval from runner start or its previous dispatch, and the runner selects a due key before other actions. Interval values must be finite and no greater than 3600 seconds. The minimum interval may be zero, while a refresh interval must be positive and at least the minimum interval. When refresh rules exist, sampled dwell and action delays are bounded so behavior-model timing cannot postpone a refresh. Existing keymaps without `input_rules` retain their prior selection and dispatch behavior.

Rules are loaded through `--keymap`. They constrain `RunnerApplication` action selection in live mode. Offline `sim`, `fit`, `audit`, and `replay` continue to process action IDs and traces without keyboard dispatch.

## Consumer launch (English)

On Windows, double-click **Adaptive Runner.cmd** in the repository folder. The launcher locates Python and starts the consumer directly. User key bindings and `input_rules` are saved automatically to `.adaptive-runner/consumer-keymap.json` and restored at the next launch.

The consumer builds and calibrates its BehaviorModel, adapts a DualStreamOnlineAgent, and runs integrity and lifecycle preflight checks entirely in memory. It does not need a `.pth` checkpoint, `--model`, or recorded trace files. The initial execution target is the virtual sandbox. Windows target-window execution requires selecting Windows mode, checking its explicit confirmation, and entering a non-empty exact window title.

The consumer window has four components: **실행** (Run), **일시정지** (Pause/Resume), **중단** (Stop), and **유저 커스텀 설정** (bindings, execution target, and the Blueprint rule editor). The editor uses a horizontal split with the Blueprint canvas on the left and Blueprint Chat on the right. Bindings use the supported key dropdown. Add a wired rule lane with **새 규칙 노드**, then select its target, timer, or condition node to edit configured keys, timing, and condition values in the collapsible inspector. **조건 노드 추가** inserts a condition into the active lane. The inspector offers state indexes 0–13, comparison operators, and numeric presets. Connect a green output port to a red input port, use **연결 끊기** to remove the selected connection, **선택 노드 삭제** to remove a condition, extra target, or whole lane, and **그래프 적용** to validate, compile, persist, and activate the rules. Invalid or incomplete graphs leave the active profile unchanged. Windows mode enumerates visible window titles only after selection and still requires explicit confirmation plus a selected title. A single status line shows runtime state, active hotkeys, and validation errors.

Projects appear as tabs along the bottom of the editor. Create one with `+`, double-click a tab to rename it, and drag tabs to reorder them. Each project is stored under `.adaptive-runner/projects/<project-id>/` with its keymap, Blueprint graph, metadata, and chat history; the active tab is restored from the workspace on the next launch. Blueprint Chat sends the current graph and configured keys to the selected model, then shows graph edits as a preview that must be approved before activation. Set `ADAPTIVE_RUNNER_API_KEY` or save the key in `.adaptive-runner/api-key.txt` before sending a request.

The separate developer CLI remains available for offline experiments:

~~~powershell
python -m adaptive_runner --mode sim --keymap keymap.json --steps 96 --output train.jsonl
python -m adaptive_runner --mode fit --keymap keymap.json --trace train.jsonl --output model.json
python -m adaptive_runner --mode sim --keymap keymap.json --seed 14 --steps 96 --output held-out.jsonl
python -m adaptive_runner --mode audit --keymap keymap.json --trace held-out.jsonl --model model.json --output audit.json
python -m adaptive_runner --mode replay --keymap keymap.json --trace held-out.jsonl --model model.json --output replay.json
~~~

The standalone, domain-neutral target remains available to other projects with `python -m io_simulator --title "I/O Verification Sandbox" --enable-ipc`. Its optional IPC server binds to loopback. It does not import Adaptive Runner or PyTorch.

Live mode is Windows-only and requires `--confirm-live`, `--authorized-window` with the exact authorized foreground-window title, and `--model`. Tests establish offline behavior, keymap handling, simulator event processing, and mocked adapter paths. Tests do not establish physical input delivery, real OS-hook timing, foreground-window race behavior, or behavior in an external application.

## 소비자 실행 (한국어)

Windows에서는 저장소 폴더의 **Adaptive Runner.cmd**를 더블클릭합니다. 실행기가 Python을 찾아 소비자 화면을 엽니다. 사용자 단축키와 `input_rules`는 `.adaptive-runner/consumer-keymap.json`에 자동 저장되며 다음 실행 때 복원됩니다.

소비자 실행은 BehaviorModel을 보정하고 DualStreamOnlineAgent를 적응시키며 무결성 및 수명주기 사전 검사를 메모리 안에서 수행합니다. `.pth` 체크포인트, `--model`, 기록된 trace 파일은 필요하지 않습니다. 기본 실행 대상은 가상 샌드박스입니다. Windows 대상 창 모드는 Windows 선택, 명시적 확인 체크, 비어 있지 않은 정확한 창 제목이 모두 있어야 시작됩니다.

화면에는 네 가지 구성 요소가 있습니다. **실행**, **일시정지**(재개 포함), **중단**, **유저 커스텀 설정**(단축키, 실행 대상, Blueprint 규칙 편집기)입니다. 편집기는 왼쪽 Blueprint 캔버스와 오른쪽 Blueprint Chat을 가로로 나눠 보여 줍니다. 단축키는 지원 키 드롭다운에서 고릅니다. **새 규칙 노드**로 연결된 규칙 레인을 만든 뒤 대상, 간격, 조건 노드를 선택하면 접을 수 있는 인스펙터에서 키, 시간 간격, 조건 값을 즉시 편집할 수 있습니다. **조건 노드 추가**는 활성 레인에 조건을 삽입합니다. 조건 인스펙터에서는 상태 인덱스 0–13, 비교 연산자, 숫자 프리셋을 선택합니다. 초록색 출구 포트를 빨간색 입구 포트에 연결하고, **연결 끊기**로 연결을 제거하거나 **선택 노드 삭제**로 조건, 추가 대상 또는 규칙 레인을 삭제합니다. **그래프 적용**으로 검증, 컴파일, 저장, 런타임 반영을 수행합니다. 연결이 불완전하거나 충돌하면 기존 프로필은 바뀌지 않습니다. Windows 모드에서만 표시 가능한 창 제목을 열거하며, 명시적 확인과 창 제목 선택이 모두 있어야 시작됩니다. 한 줄 상태 표시줄에서 실행 상태, 활성 단축키, 입력 오류를 확인할 수 있습니다.

편집기 아래의 탭에서 프로젝트를 선택합니다. `+`로 새 프로젝트를 만들고, 탭을 두 번 눌러 이름을 바꾸며, 드래그해서 순서를 바꿀 수 있습니다. 각 프로젝트는 키맵, Blueprint 그래프, 메타데이터, 채팅 기록과 함께 `.adaptive-runner/projects/<project-id>/`에 저장되고 다음 실행 때 활성 탭이 복원됩니다. Blueprint Chat은 현재 그래프와 설정된 키를 선택한 모델에 전달한 뒤 그래프 변경을 미리 보기로 제안하며, 승인해야 적용됩니다. 요청을 보내기 전에 `ADAPTIVE_RUNNER_API_KEY` 환경 변수 또는 `.adaptive-runner/api-key.txt`를 설정하세요.

오프라인 실험용 개발자 CLI는 별도로 유지됩니다. GUI 없이 `sim`, `fit`, `audit`, `replay`를 실행할 수 있습니다.

## Offline workflow

Run sim to create deterministic JSONL traces. Fit a model with fit using training sessions, then use separate session traces with audit. Replay reports integrity metrics for both the input trace and the replayed sampled-action trace. Each mode accepts a keymap so configuration is validated consistently, although offline trace action IDs do not emit keyboard events.

## Live mode

Live mode requires all three explicit gates, --confirm-live, --authorized-window with the exact local window title, and --model with a fitted behavior model. It is available only on Windows.

Automated tests establish keymap validation, offline CLI behavior, replay diagnostics, and adapter dispatch and sampling through mocks. They do not establish physical keyboard delivery, real hook timing, foreground-window races, live application behavior, or hardware fidelity. No GUI event loop is needed for the offline workflow.

## 버전 변경 이력 (자동 기록)

<!-- AUTO-LOG:START -->
| 날짜 | 커밋 | 구분 | 변경 내용 |
| :--- | :--- | :--- | :--- |
| 2026-12-03 | `a814799` | `test(pbt)` | add official proptest reference-model stateful property tests for FSM contracts |
| 2026-12-03 | `57dc3f4` | `feat(ux,contracts)` | add State-Transition & User-Flow contracts and simplify UI to core execution flow |
| 2026-12-03 | `b3abd3a` | `fix(collection,llm)` | add 1-page User Flow contract and resolve 4 runtime regressions |
| 2026-12-03 | `8f9b419` | `ci(security)` | grant checks:write to rustsec-audit job for check-run reporting |
| 2026-12-03 | `81ad9c8` | `ci(security)` | adopt OpenSSF Scorecard, Rust Clippy & RustSec CVE gates and prune legacy audit artifacts |
| 2026-12-02 | `0d507b4` | `test(collection,hygiene)` | remove test theater and harden Collection provenance tests |
| 2026-12-02 | `f208322` | `fix(security,atomic)` | resolve v3.4.0 release-gate red-team audit findings |
| 2026-12-02 | `e9b58f9` | `feat(v3.4.0)` | hybrid hardening + core/contract parity integration |
| 2026-12-01 | `c2f0f95` | `feat(hardening,parity)` | enforce fail-closed rollback, 50/50 3-way contract parity, SSRF guard & React ErrorBoundary |
| 2026-12-01 | `d8d4a03` | `fix(runner)` | restore sample_key_timing Option<f64> signature |
| 2026-12-01 | `9e72a5f` | `fix(core,desktop,ui)` | apply Wave 1 Critical/High red-team audit fixes |
| 2026-12-01 | `04dd3e1` | `chore(ci)` | pin all GitHub Actions to 40-char SHAs, enforce minimal permissions, and use draft-first release |
| 2026-12-01 | `9b0cb34` | `docs(plans)` | sync Phase 08-25 and M4 status with verified v3.4.0 implementation |
| 2026-12-01 | `403ff71` | `feat(wirg)` | add bounded synchronous idle guard with fallback recursion and circuit breaker |
| 2026-12-01 | `3fcd537` | `fix(self-calibrate)` | write rollback temp file with write handle before sync_all for Windows compatibility |
| 2026-12-01 | `7a65cca` | `fix(ci)` | pass RUSTFLAGS via workflow env block for Windows PowerShell compatibility |
| 2026-12-01 | `0068a19` | `fix(ci)` | align Windows installer bundle and rust-cache paths with workspace root |
| 2026-12-01 | `2baa6c8` | `feat(drift)` | add natural-log PSI cadence drift monitor & Hub badge, eliminate final manifest warning (0 warnings on Linux & Windows) |
| 2026-12-01 | `7a1f81a` | `feat(calibration)` | adapt neural timing head from Empirical-Bayes posterior, add one-click Rollback UI, and verify 10k soak |
| 2026-12-01 | `f75b8be` | `feat(native-calibration)` | wire zero-Python one-click calibration, SHA-256 tamper guard, startup auto-load, and Hub UI |
| 2026-12-01 | `d1d52db` | `fix(debug)` | harden K-13 self-calibration fail-closed gates, fix bootstrap dpkg status check, wire 18/18 unified gates |
| 2026-12-01 | `bb4b709` | `feat(K-13)` | port offline self-calibration & atomic rollback to native Rust adaptive-core |
| 2026-12-01 | `4f0bc70` | `feat(K-12)` | split pure OS/GUI-free adaptive-core crate into Cargo workspace |
| 2026-11-30 | `e43d6e4` | `feat(K-15)` | add automated Windows GitHub Release workflow (Stable/RC + SHA256) and codify policies in AGENTS.md |
| 2026-11-30 | `9ec74f5` | `feat(K-08,K-09)` | lift atomic emergency shutdown to platform-neutral path and add OS parity tests |
<!-- AUTO-LOG:END -->
