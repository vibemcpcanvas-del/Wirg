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

## Verification Studio (English)

Launch the GUI keymap customizer with `python -m adaptive_runner --mode sandbox` or, after installing the package, `adaptive-runner-sandbox`. Focus the target area and press a key to see its resolved action and timing. Select a binding and use **Capture Key** or enter a key, then **Apply**, **Test Key**, and **Save JSON...**. Load an existing map at startup with `--keymap keymap.json`. The studio includes the arm and shutdown hotkeys in its readout.

Export each sandbox event as a 14-value state row with `--state-output sandbox-state.jsonl`. `JsonlStateSource` reads this file directly, and `--state-source` can use it for a gated live run. The offline model workflow uses trace files and runs without a GUI:

~~~powershell
python -m adaptive_runner --mode sim --keymap keymap.json --steps 96 --output train.jsonl
python -m adaptive_runner --mode fit --keymap keymap.json --trace train.jsonl --output model.json
python -m adaptive_runner --mode sim --keymap keymap.json --seed 14 --steps 96 --output held-out.jsonl
python -m adaptive_runner --mode audit --keymap keymap.json --trace held-out.jsonl --model model.json --output audit.json
python -m adaptive_runner --mode replay --keymap keymap.json --trace held-out.jsonl --model model.json --output replay.json
~~~

The standalone, domain-neutral target remains available to other projects with `python -m io_simulator --title "I/O Verification Sandbox" --enable-ipc`. Its optional IPC server binds to loopback. It does not import Adaptive Runner or PyTorch.

Live mode is Windows-only and requires `--confirm-live`, `--authorized-window` with the exact authorized foreground-window title, and `--model`. Tests establish offline behavior, keymap handling, simulator event processing, and mocked adapter paths. Tests do not establish physical input delivery, real OS-hook timing, foreground-window race behavior, or behavior in an external application.

## 검증 스튜디오 (한국어)

GUI 키맵 편집기는 `python -m adaptive_runner --mode sandbox`로 실행합니다. 패키지를 설치한 경우 `adaptive-runner-sandbox` 명령도 사용할 수 있습니다. 대상 영역에 포커스를 두고 키를 누르면 해석된 동작과 입력 간격이 표시됩니다. 바인딩을 선택한 뒤 **Capture Key** 또는 키 입력란을 사용하고, **Apply**, **Test Key**, **Save JSON...** 순서로 확인하고 저장할 수 있습니다. 기존 키맵은 `--keymap keymap.json`으로 불러옵니다. Arm과 Shutdown 단축키도 화면에 표시됩니다.

샌드박스 이벤트의 14개 상태 값은 `--state-output sandbox-state.jsonl`로 저장합니다. `JsonlStateSource`에서 바로 읽을 수 있으며, 승인된 라이브 실행에서는 `--state-source` 입력으로 사용할 수 있습니다. 오프라인 `sim`, `fit`, `audit`, `replay` 흐름은 위 명령처럼 별도의 trace 파일로 실행하며 GUI가 필요하지 않습니다.

Adaptive Runner와 독립된 범용 입력 검증 창은 `python -m io_simulator --title "I/O Verification Sandbox" --enable-ipc`로 실행합니다. IPC는 loopback 주소에 바인딩됩니다. 이 패키지는 Adaptive Runner나 PyTorch를 가져오지 않습니다.

라이브 모드는 Windows 전용이며 `--confirm-live`, 정확히 일치하는 승인된 전경 창 제목을 지정하는 `--authorized-window`, 학습된 `--model`이 모두 필요합니다. 테스트로 확인된 범위는 오프라인 처리, 키맵, 시뮬레이터 이벤트, 모의 어댑터 경로입니다. 실제 키 입력 전달, 운영체제 훅의 실시간 동작, 전경 창 경합, 외부 프로그램 동작은 검증하지 않았습니다.

## Offline workflow

Run sim to create deterministic JSONL traces. Fit a model with fit using training sessions, then use separate session traces with audit. Replay reports integrity metrics for both the input trace and the replayed sampled-action trace. Each mode accepts a keymap so configuration is validated consistently, although offline trace action IDs do not emit keyboard events.

## Live mode

Live mode requires all three explicit gates, --confirm-live, --authorized-window with the exact local window title, and --model with a fitted behavior model. It is available only on Windows.

Automated tests establish keymap validation, offline CLI behavior, replay diagnostics, and adapter dispatch and sampling through mocks. They do not establish physical keyboard delivery, real hook timing, foreground-window races, live application behavior, or hardware fidelity. No GUI event loop is needed for the offline workflow.
