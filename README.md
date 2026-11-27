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

## Offline workflow

Run sim to create deterministic JSONL traces. Fit a model with fit using training sessions, then use separate session traces with audit. Replay reports integrity metrics for both the input trace and the replayed sampled-action trace. Each mode accepts a keymap so configuration is validated consistently, although offline trace action IDs do not emit keyboard events.

## Live mode

Live mode requires all three explicit gates, --confirm-live, --authorized-window with the exact local window title, and --model with a fitted behavior model. It is available only on Windows.

Automated tests establish keymap validation, offline CLI behavior, replay diagnostics, and adapter dispatch and sampling through mocks. They do not establish physical keyboard delivery, real hook timing, foreground-window races, live application behavior, or hardware fidelity. No GUI event loop is needed for the offline workflow.
