# Adaptive Runner Canonical API & Data Specification (`API_SPEC.md`)

- **문서 버전**: `1.0.0` (대상 앱 버전: `v3.4.0+`)
- **적용 범위**: 프론트엔드(`desktop/src/**`), Tauri Rust 백엔드(`desktop/src-tauri/src/**`), 코어 도메인(`crates/adaptive-core/src/**`), OpenAPI 명세(`docs/openapi-v3.3.json`), Python 런타임/도구(`adaptive_runner/**`, `scripts/**`)
- **지위**: **단일 진실 공급원(Single Source of Truth)**. 프론트엔드와 백엔드의 모든 API 호출 주소, 메서드, 요청 파라미터, 응답/저장 JSON 필드명, 열거형(Enum) 문자열, 에러 형식은 오직 이 문서만 따른다.

---

## 1. 기준선 확정 결정 (최소 수정 원칙)

기존 코드베이스 전수 비교 결과, 전체 수정량을 최소화하기 위해 **백엔드(`Rust Serde snake_case` DTO + `commands.rs` 커맨드 체계)**를 정본(Canonical Baseline)으로 확정한다.

| 결정 영역 | 확정 기준 | 선정 근거 (최소 수정량) |
| :--- | :--- | :--- |
| **JSON 데이터 필드명 (DTO & 저장 파일)** | **백엔드 기준 (`snake_case`)** | Rust 26개 모듈, Python 24개 모듈, OpenAPI 명세, 디스크 저장 파일, 그리고 프론트엔드 `client.ts`의 28개 인터페이스까지 이미 `snake_case`를 사용 중임. 프론트 내부 `ChatProposal`(`types.ts`) 1개만 정리하면 전체 통일 가능. |
| **커맨드명 & 호출 인자 봉투** | **Tauri IPC 기준** (`snake_case` 커맨드명 + 최상위 인자 `camelCase`) | 프론트엔드 46개 함수와 Rust `commands.rs` 50개 핸들러가 이미 1:1 매칭되어 동작 중임. 미완성 OpenAPI URL 11개에 맞춰 46개 호출부를 재작성하는 대신 현행 커맨드 체계를 유지함. |
| **웹/브라우저 연동 전송 계층** | **Dual-Transport** (Tauri IPC 기본 + 로컬 HTTP RPC/SSE 브리지) | `window.__TAURI_INTERNALS__`가 없을 때 가짜 메모리로 빠지던 `client.ts` 디스패처 1곳만 로컬 HTTP 브리지(`http://127.0.0.1:18420/api/ipc/<command>`)로 연결하면 46개 API 전체가 코드 중복 없이 즉시 실백엔드와 연동됨. |
| **액션 응답 바디** | **백엔드 구현 기준** (`RuntimeSnapshot`, `PolicyObservabilityStats`, `NativeCalibrationReport`, `DriftReport` 반환) | 프론트엔드와 Rust 백엔드가 이미 해당 스냅샷 객체들을 주고받고 있으므로, 응답 스키마가 비어 있던 `docs/openapi-v3.3.json` 문서 쪽을 백엔드 구현에 맞춤. |

### 전 계층 필수 불변 규칙 (6대 원칙)
1. **무음 가짜 폴백 금지**: 일반 웹 브라우저/Vite 개발 서버(`__TAURI_INTERNALS__` 부재)에서 실행할 때 기본적으로 로컬 HTTP 백엔드(`127.0.0.1:18420`)를 호출해야 하며, 백엔드 미실행 시 가짜 성공 데이터를 반환하지 않고 명시적 연결 오류를 반환한다. (오프라인 데모 폴백은 `VITE_OFFLINE_FALLBACK=true`가 명시된 경우에만 허용한다.)
2. **단일 DTO 스키마**: API 송수신 JSON과 디스크 저장 JSON(`keymap.json`, `chat-history.jsonl`, `settings.json`, `manifest.json`)의 모든 객체 필드명은 반드시 **`snake_case`**만 사용한다. UI 전용 별도 케이스 변환 객체(`ChatProposal` 등)를 두지 않는다.
3. **필수 필드 생략 금지**: 스냅샷 및 상태 응답의 `state_seq`, `auto_pause_on_human_input`, `rotated_archive_count`, `dropped_events`, `motor_stats`, `flight_ms`, `rollover_ms`는 항상 명시적 값으로 직렬화한다. (단, 규칙 정의 객체의 선택 배열/기본값만 명시된 생략 규칙 허용.)
4. **정규 키 이름 단일화**: 키보드 입력·규칙·습관 샘플에 등장하는 모든 키 문자열은 반드시 3.1절의 **정규 키 식별자(`CanonicalKeyName`)**로 정규화하여 송수신·저장한다. 브라우저 `KeyboardEvent.code`(`"ArrowUp"`, `"ShiftLeft"` 등) 원시 문자열 전송을 금지한다.
5. **단조 시퀀스 펜싱(`state_seq`)**: `RuntimeSnapshot`, `CollectorStatusResponse`, `HubHealthResponse`를 수신하는 프론트엔드 상태 저장소는 반드시 `incoming.state_seq >= last_applied_seq`일 때만 상태를 갱신하여 폴링/이벤트 역전 현상을 차단한다.
6. **초기 활성 프로젝트 및 컬렉터 상태 단일화**: 앱 부팅 시 활성 프로젝트는 `list_projects()[0]`이 아닌 `get_active_project()` 결과(`active-project.json`)를 기준으로 설정한다. 백그라운드 수집기 ON/OFF 상태는 `collector_start` / `collector_pause` / `collector_status` 및 `collector://state` 스트림을 단일 진실 공급원으로 사용한다.

---

## 2. 전송 계층 및 프로토콜 규격 (Dual-Transport Contract)

### 2.1 실행 환경별 전송 경로

| 실행 환경 | 판별 조건 | 명령(Request/Response) 경로 | 실시간 이벤트(Push) 경로 |
| :--- | :--- | :--- | :--- |
| **Tauri Desktop WebView** | `typeof window !== "undefined" && "__TAURI_INTERNALS__" in window` | `@tauri-apps/api/core` `invoke(command, params)` (`ipc://localhost/<command>`) | `@tauri-apps/api/event` `listen(topic, handler)` |
| **Web Browser / Vite Preview** | 위 조건이 `false`이고 `VITE_OFFLINE_FALLBACK !== "true"` | `POST http://127.0.0.1:18420/api/ipc/{command}` (`Content-Type: application/json`) | `GET http://127.0.0.1:18420/api/events` (`text/event-stream`, SSE) |
| **External CLI / REST Tooling** | 로컬 자동화 스크립트 및 헬스체크 | `POST /api/ipc/{command}` 또는 5.6절의 `/v1/...` OpenAPI 호환 경로 | `GET /api/events` (SSE) |

- 로컬 HTTP 브리지 기본 주소는 `http://127.0.0.1:18420`이며, 프론트엔드는 `VITE_BACKEND_HTTP_URL` 환경변수가 지정된 경우 해당 루프백 주소를 우선 사용한다.
- 로컬 HTTP 브리지는 `127.0.0.1` / `localhost` 루프백 인터페이스에만 바인딩하며, 허용된 로컬 개발 오리진(`localhost`, `127.0.0.1`)에 대해서만 CORS를 허용한다.

### 2.2 요청(Request) JSON 인자 규칙

- **최상위 호출 인자 봉투(Argument Envelope)**: Tauri v2 `#[tauri::command]` 기본 역직렬화 규격과 100% 동일하게 **최상위 파라미터 키만 `camelCase`**를 사용한다. (HTTP `POST /api/ipc/{command}` 바디 역시 동일한 JSON 객체를 그대로 전송한다.)
  - 파라미터가 없는 커맨드: `{}` (빈 JSON 객체 또는 Tauri `invoke(cmd)`)
  - 파라미터가 있는 커맨드 예시 (`save_project_rules`):
    ```json
    {
      "projectId": "a1b2c3d4",
      "rules": [
        {
          "keys": ["d"],
          "minimum_interval_seconds": 0.5,
          "refresh_interval_seconds": 19.0
        }
      ]
    }
    ```
- **DTO 내부 필드명**: 최상위 파라미터 값으로 전달되는 모든 객체(`proposal`, `keymapData`, `settings`, `sample`, `telemetry`, `rules[]`) 내부의 필드명은 예외 없이 **`snake_case`**를 사용한다.

### 2.3 응답(Response) 및 에러(Error) 규격

| 구분 | Tauri IPC (`invoke`) | 로컬 HTTP 브리지 (`/api/ipc/*`, `/v1/*`) | 프론트엔드 처리 규칙 |
| :--- | :--- | :--- | :--- |
| **성공 (`void` 반환 커맨드)** | `null` resolve | `200 OK`, 바디 `null` (`application/json`) | `Promise<void>` 완료 처리 |
| **성공 (DTO 반환 커맨드)** | DTO JSON 객체/배열/원시값 resolve | `200 OK`, DTO JSON 바디 (`application/json`) | 선언된 TypeScript DTO로 수신 |
| **실패 / 검증 거부** | 에러 메시지 `string` reject | `400` / `404` / `409` / `500`, `application/problem+json` (`ProblemDetails`) | HTTP 응답이 `ProblemDetails`이면 `detail ?? title`을 추출하여 `new Error(message)`로 통일 throw |

#### 표준 HTTP 에러 객체 (`ProblemDetails` — RFC 9457)
```json
{
  "type": "https://adaptive-runner.local/problems/bad-request",
  "title": "Validation failed",
  "status": 400,
  "detail": "프로젝트 이름을 입력해 주세요.",
  "instance": "/api/ipc/create_project"
}
```

---

## 3. 공통 원시 타입 및 열거형(Enum) 확정 규격

### 3.1 정규 키 식별자 (`CanonicalKeyName`)

모든 키 문자열은 아래 정규 형식으로만 송수신·저장한다.

| 분류 | 정규 문자열 형식 | 예시 | 금지 형식 (전송 전 변환 필수) |
| :--- | :--- | :--- | :--- |
| **영문 알파벳 단일 키** | **소문자 1글자** (`a`–`z`) | `"a"`, `"d"`, `"q"`, `"w"` | `"KeyA"`, `"KeyD"`, `"A"`, `"D"` (단, 백엔드 수신 시 소문자로 정규화 허용) |
| **숫자열 단일 키** | 숫자 1글자 (`0`–`9`) | `"1"`, `"2"`, `"4"`, `"0"` | `"Digit1"`, `"Digit4"` |
| **방향키** | 대문자 방향명 | `"UP"`, `"DOWN"`, `"LEFT"`, `"RIGHT"` | `"ArrowUp"`, `"ArrowDown"`, `"ArrowLeft"`, `"ArrowRight"` |
| **기능키** | `F1`–`F24` (Python 호환 범위: `F1`–`F12`) | `"F1"`, `"F5"`, `"F12"` | `"f1"` |
| **모디파이어** | 대문자 약칭 | `"SHIFT"`, `"LSHIFT"`, `"RSHIFT"`, `"CTRL"`, `"LCTRL"`, `"RCTRL"`, `"ALT"`, `"LALT"`, `"RALT"`, `"LWIN"`, `"RWIN"` | `"ShiftLeft"`, `"ShiftRight"`, `"ControlLeft"`, `"AltLeft"`, `"MetaLeft"` |
| **편집/탐색/제어키** | 대문자 `SNAKE_CASE` | `"SPACE"`, `"ENTER"`, `"ESC"`, `"TAB"`, `"BACKSPACE"`, `"DELETE"`, `"INSERT"`, `"HOME"`, `"END"`, `"PAGE_UP"`, `"PAGE_DOWN"`, `"CAPS_LOCK"`, `"PAUSE"`, `"PRINT_SCREEN"`, `"SCROLL_LOCK"`, `"NUM_LOCK"`, `"MENU"`, `"HANGUL"`, `"HANJA"` | `" "`(공백), `"Escape"`, `"PageUp"`, `"PageDown"`, `"CapsLock"` |
| **문장부호 키** | 대문자 기호명 | `"GRAVE"`, `"MINUS"`, `"EQUAL"`, `"LBRACKET"`, `"RBRACKET"`, `"BACKSLASH"`, `"SEMICOLON"`, `"APOSTROPHE"`, `"COMMA"`, `"PERIOD"`, `"SLASH"` | `"Backquote"`, `"BracketLeft"` |
| **넘패드** | `NUMPAD0`–`NUMPAD9`, `NUMPAD_*` | `"NUMPAD0"`, `"NUMPAD_ENTER"`, `"NUMPAD_ADD"`, `"NUMPAD_SUB"`, `"NUMPAD_MUL"`, `"NUMPAD_DIV"`, `"NUMPAD_DEC"` | `"Numpad0"`, `"NumpadEnter"` |
| **키 조합(Chord)** | `CTRL` → `ALT` → `SHIFT` 순 + `+` + 주 키 (최대 4파트) | `"CTRL+SHIFT+d"`, `"ALT+UP"` | `"d+CTRL"`, 공백 포함 문자열 |

### 3.2 열거형(Enum) 문자열 상수 사전

| 타입명 | 허용 문자열 값 (정확히 일치해야 함) | 비고 / 금지 값 |
| :--- | :--- | :--- |
| `TargetMode` | `"virtual"` \| `"windows"` | 대문자 `"Virtual"` 금지 |
| `AuthorityStateLabel` | `"disarmed"` \| `"armed"` \| `"human_takeover"` \| `"handoff_cooldown"` \| `"shutdown"` | `RuntimeSnapshot.authority_state` 값 |
| `ProfilerCollectionState` | `"off"` \| `"collecting"` \| `"auto_paused_converged"` | **`"autopausedconverged"` 사용 절대 금지** (`CollectorStatusResponse.state`와 `HabitProfilerStatus.state` 모두 동일 값 사용) |
| `CollectorGateState` | `"armed"` \| `"draining"` \| `"disarmed_clean"` \| `"human_collectable"` | `CollectorStatusResponse.gate_state` 값 |
| `DriftStatus` | `"insufficient_data"` \| `"stable"` \| `"warn"` \| `"halt_drift"` | `DriftReport.status` 값 |
| `RuleOperator` | `"eq"` \| `"ne"` \| `"lt"` \| `"lte"` \| `"gt"` \| `"gte"` | 조건 및 가드 비교 연산자 |
| `PoolFullPolicy` | `"refresh_oldest"` \| `"drop_oldest"` \| `"reject"` | 기본값: `"refresh_oldest"` |
| `PoolRetriggerPolicy` | `"add_or_full_policy"` \| `"relocate_keep_expiry"` \| `"reset_all"` | 기본값: `"add_or_full_policy"` |
| `AssistantModel` | `"gpt-6-luna"` \| `"gemini-3-8-flash"` \| `"deepseek-v4-1-flash-1017"` | 기본값: `"gpt-6-luna"` |
| `KeySource` | `"none"` \| `"env"` \| `"keyring"` \| `"workspace_file"` \| `"memory"` | `AssistantStatus.key_source` 값 |
| `AdapterId` | `"visual_observer"` \| `"sensor_hook"` \| `"controller_adapter"` \| `"hardware_hid"` \| `"cadence_monitor"` | `AdapterStatusItem.id` 고정 식별자 5종 |

---

## 4. 표준 JSON 데이터 스키마 사전 (Canonical DTOs)

### 4.1 프로젝트 · 규칙 · 채팅 스키마

#### `InputCondition`
```json
{
  "state_index": 0,
  "operator": "gte",
  "value": 0.5
}
```
- `state_index`: `integer` (`0` ~ `13`, 필수)
- `operator`: `RuleOperator` (필수)
- `value`: `number` (유한 실수, 필수)

#### `InputRule`
```json
{
  "keys": ["d"],
  "conditions": [],
  "minimum_interval_seconds": 0.5,
  "refresh_interval_seconds": 19.0
}
```
- `keys`: `CanonicalKeyName[]` (비어 있지 않은 고유 배열, 필수)
- `conditions`: `InputCondition[]` (선택, 기본값 `[]`, 비어 있을 때 직렬화 생략 가능)
- `minimum_interval_seconds`: `number` (`0.0` ~ `3600.0`, 선택, 기본값 `0.0`, `0.0`일 때 직렬화 생략 가능)
- `refresh_interval_seconds`: `number | null` (`> 0.0` 및 `>= minimum_interval_seconds`, `<= 3600.0`, 선택, `null`/미지정 시 생략 가능)

#### 상태 기반 행동 프리미티브 (`StateVarDef`, `TimerPoolDef`, `ReactionWindowDef`, `BehaviorRule`)
- **`StateVarDef`**: `{ "name": string, "initial": number }` (`initial` 기본값 `0.0`)
- **`TimerPoolDef`**: `{ "id": string, "duration_seconds": number, "max_slots": integer (1..32), "on_full": PoolFullPolicy, "on_retrigger": PoolRetriggerPolicy }`
- **`ReactionWindowDef`**: `{ "id": string, "duration_seconds": number, "cancel_keys": CanonicalKeyName[], "suppress_target_on_cancel": boolean }` (기본값 `true`)
- **`RuleTrigger`** (`kind` 태그 유니온):
  - `{ "kind": "on_key", "key": CanonicalKeyName }`
  - `{ "kind": "on_interval", "seconds": number (>= 0.05) }`
  - `{ "kind": "on_timer_expire", "pool_id": string }`
  - `{ "kind": "on_signal", "signal": string, "operator": RuleOperator, "value": number }`
- **`BehaviorGuard`** (`kind` 태그 유니온):
  - `{ "kind": "var_compare", "var": string, "operator": RuleOperator, "value": number }`
  - `{ "kind": "window_open", "window_id": string }`
  - `{ "kind": "window_closed", "window_id": string }`
  - `{ "kind": "pool_active_count", "pool_id": string, "operator": RuleOperator, "value": integer }`
- **`BehaviorEffect`** (`kind` 태그 유니온):
  - `{ "kind": "cycle_var", "var": string, "min": integer, "max": integer, "step": integer (기본 1) }`
  - `{ "kind": "set_var", "var": string, "value": number }`
  - `{ "kind": "add_var", "var": string, "delta": number }`
  - `{ "kind": "trigger_pool", "pool_id": string, "key_by_var": string | null }`
  - `{ "kind": "open_window", "window_id": string }`
  - `{ "kind": "cancel_window", "window_id": string }`
  - `{ "kind": "dispatch_keys", "keys": CanonicalKeyName[] }`
  - `{ "kind": "dispatch_random_key", "keys": CanonicalKeyName[] }`
- **`BehaviorRule`**:
  ```json
  {
    "id": "cycle_pos_0001",
    "priority": 10,
    "trigger": { "kind": "on_key", "key": "UP" },
    "guards": [],
    "effects": [{ "kind": "cycle_var", "var": "pos", "min": 1, "max": 3, "step": 1 }]
  }
  ```
  (단일 프로젝트당 `input_rules` 최대 64개, `behavior_rules` 최대 64개.)

#### `KeymapConfig`
```json
{
  "action_keys": {
    "TELEPORT": "UP",
    "BATTERY": "d",
    "SNACK": "x",
    "REST": "w",
    "SHOWBOAT": "q",
    "TURN_BACK": "s",
    "TURN_LEFT": "LEFT",
    "TURN_RIGHT": "RIGHT"
  },
  "noise_keys": ["4", "2", "e", "w", "a", "t", "PAGE_DOWN", "f", "g"],
  "arm_toggle_key": "CAPS_LOCK",
  "shutdown_key": "PAUSE",
  "tracked_keys": ["w", "a", "s", "d", "q", "e", "r", "f", "SHIFT", "SPACE", "ENTER"],
  "input_rules": [],
  "state_vars": [],
  "timer_pools": [],
  "reaction_windows": [],
  "behavior_rules": []
}
```
- `action_keys`: 8개 필수 액션 키 매핑 (`TELEPORT`, `BATTERY`, `SNACK`, `REST`, `SHOWBOAT`, `TURN_BACK`, `TURN_LEFT`, `TURN_RIGHT`)
- `tracked_keys`: 정확히 11개의 단일 `CanonicalKeyName`
- **디스크 저장 및 Python 호환 규칙**: `state_vars`, `timer_pools`, `reaction_windows`, `behavior_rules`가 비어 있을 때는 파일 직렬화 시 생략(`skip_serializing_if = "Vec::is_empty"`)하며, 역직렬화 시 누락되어 있으면 빈 배열(`[]`)로 기본 처리한다. Python `adaptive_runner/config.py` 역시 이 4개 필드가 존재할 경우 에러를 발생시키지 않고 허용해야 한다.

#### `ChatEntry` (`Project.chat_history` 원소 표준 스키마)
기존 프론트 전용 `ChatProposal`(`camelCase`)을 폐지하고 `AssistantProposal`(`snake_case`) 구조를 그대로 사용한다.
```json
{
  "id": "a-1733000000001",
  "role": "assistant",
  "text": "D 키를 19초 주기로 실행하는 규칙을 준비했습니다.",
  "proposal": {
    "explanation": "D 키를 19초 주기로 실행하는 규칙을 준비했습니다.",
    "proposed_rules": [
      { "keys": ["d"], "minimum_interval_seconds": 0.5, "refresh_interval_seconds": 19.0 }
    ],
    "used_remote_llm": false,
    "model_used": "gpt-6-luna",
    "resolved": "applied"
  }
}
```
- `id`: `string` (필수)
- `role`: `"user"` \| `"assistant"` (필수)
- `text`: `string` (정본 본문 키, 필수. 레거시 파일 읽기 시 `text`가 없으면 `content`를 읽으며, Python `llm_chat.py`도 `text`를 우선 읽고 없으면 `content`로 폴백한다.)
- `proposal`: `AssistantProposal & { resolved?: "applied" | "cancelled" }` (선택. 레거시 파일의 `proposal.rules` 등은 로드 시 1회 `proposed_rules`로 마이그레이션 허용하되 저장은 항상 `snake_case` 정본으로 수행한다.)

#### `Project`, `ProjectMeta`, `ProjectSettings`, `ProjectContextMemory`, `PortableProjectBundle`
- **`ProjectMeta`**: `{ "project_id": string (1..64 영숫자/`_`/`-`), "title": string, "order": integer }`
- **`ProjectSettings`**: `{ "target_mode": TargetMode, "target_window": string, "assistant_model": AssistantModel }`
- **`ProjectContextMemory`**: `{ "rolling_summary": string, "summarized_turn_count": integer, "domain_notes": string[] }`
- **`Project`** (런타임/API 응답 정본 — 6개 필드 모두 필수):
  ```json
  {
    "meta": { "project_id": "default", "title": "기본 프로젝트", "order": 0 },
    "keymap_data": { "...": "KeymapConfig" },
    "graph_data": {},
    "chat_history": [],
    "settings": {
      "target_mode": "virtual",
      "target_window": "Sandbox (Virtual)",
      "assistant_model": "gpt-6-luna"
    },
    "context_memory": {
      "rolling_summary": "",
      "summarized_turn_count": 0,
      "domain_notes": []
    }
  }
  ```
- **`PortableProjectBundle`** (`export_project_json` 출력 / `import_project_json` 입력 정본):
  - `Project`와 동일하되 `meta`는 `{ "title": string, "order": integer }`로 직렬화한다(`project_id` 제외; 가져오기 시 항상 신규 `project_id` 발급). 단, 가져오기 파서는 입력 JSON의 `meta`에 `project_id`가 포함되어 있어도 무시하고 통과시킨다.

---

### 4.2 런타임 · 어댑터 · 입력 큐 DTO

#### `WindowTarget`
```json
{ "title": "Sandbox (Virtual)", "is_virtual": true }
```

#### `ExecutedKeyEvent`
```json
{
  "id": "ev-104",
  "key": "d",
  "dwell_ms": 61,
  "interval_ms": 412,
  "target": "Sandbox (Virtual)",
  "is_virtual": true,
  "timestamp_ms": 12840,
  "status": "ok"
}
```

#### `RuntimeSnapshot` (모든 필드 필수)
```json
{
  "authority_state": "disarmed",
  "active": false,
  "waiting_for_focus": false,
  "status_detail": "Standby",
  "breaker_tripped": false,
  "breaker_reason": "",
  "dispatched_count": 0,
  "target_mode": "virtual",
  "target_window": "Sandbox (Virtual)",
  "target_confirmed": true,
  "recent_events": [],
  "auto_pause_on_human_input": false,
  "state_seq": 1
}
```

#### `AdapterStatusItem`
```json
{
  "id": "visual_observer",
  "label": "Visual Observer",
  "detail": "Focus Only · Vision Offline",
  "connected": false
}
```

#### `HidSerialPortItem`
```json
{
  "port_name": "COM3",
  "vendor_id": 9025,
  "product_id": 32822
}
```

#### `PlatformCapabilities`
```json
{
  "os": "windows",
  "display_server": "win32",
  "uinput_available": false,
  "native_io_compiled": true,
  "recommended_backend": "Windows (enigo/SendInput)"
}
```

#### `PlannedKeyEvent` (`preview_input_queue` 응답 정본 — 프론트 구 `QueuedInputItem` 대체)
```json
{
  "id": "plan-0",
  "key": "d",
  "dwell_ms": 58,
  "flight_ms": 320,
  "rollover_ms": 0,
  "offset_seconds": 0.0
}
```
- 6개 필드(`id`, `key`, `dwell_ms`, `flight_ms`, `rollover_ms`, `offset_seconds`) 모두 필수이다. (프론트엔드는 타입 별칭 `type QueuedInputItem = PlannedKeyEvent`를 둘 수 있으나 필드는 위 6개를 모두 포함한다.)

#### `PointerStep` (`preview_mouse_trajectory` 응답 정본)
```json
{ "dx": 14, "dy": -6, "dt_ms": 8 }
```

---

### 4.3 AI 어시스턴트 DTO

#### `AssistantProposal`
```json
{
  "explanation": "D 키 19초 주기 규칙을 추가했습니다.",
  "proposed_rules": [],
  "proposed_state_vars": [],
  "proposed_timer_pools": [],
  "proposed_reaction_windows": [],
  "proposed_behavior_rules": [],
  "remove_rule_keys": [],
  "remove_state_vars": [],
  "remove_timer_pools": [],
  "remove_reaction_windows": [],
  "remove_behavior_rules": [],
  "used_remote_llm": true,
  "model_used": "gpt-6-luna"
}
```
- 필수 필드: `explanation`, `proposed_rules`, `used_remote_llm`, `model_used`
- 선택 필드(비어 있을 때 직렬화 생략 가능, 수신 측 기본값 `[]`): `proposed_state_vars`, `proposed_timer_pools`, `proposed_reaction_windows`, `proposed_behavior_rules`, `remove_rule_keys`, `remove_state_vars`, `remove_timer_pools`, `remove_reaction_windows`, `remove_behavior_rules`

#### `AssistantStatus`
```json
{
  "has_api_key": false,
  "key_source": "none",
  "selected_model": "gpt-6-luna",
  "available_models": ["gpt-6-luna", "gemini-3-8-flash", "deepseek-v4-1-flash-1017"]
}
```

---

### 4.4 습관 프로파일러 · 케이던스 모니터 · `.arlog` DTO

#### `KeystrokeSample` / `MouseTrajectorySample`
- **`KeystrokeSample`**:
  `{ "key": CanonicalKeyName, "prev_key": CanonicalKeyName | null, "dwell_ms": number, "flight_ms": number }`
- **`MouseTrajectorySample`**:
  `{ "distance_px": number, "target_width_px": number, "duration_ms": number, "curvature_ratio": number, "overshoot_ratio": number, "click_dwell_ms": number }`

#### `HabitCalibration` / `MouseHabitProfile` / `HabitProfilerStatus`
- **`HabitCalibration`**:
  `{ "custom": boolean, "sample_count": integer, "mean_dwell_ms": number, "std_dwell_ms": number, "mean_flight_ms": number, "std_flight_ms": number, "per_key_dwell_ms": Record<string, number>, "digraph_flight_ms": Record<string, number> }`
- **`MouseHabitProfile`**:
  `{ "custom": boolean, "sample_count": integer, "fitts_a_ms": number, "fitts_b_ms_per_bit": number, "mean_curvature": number, "mean_overshoot": number, "mean_click_dwell_ms": number }`
- **`HabitProfilerStatus`**:
  ```json
  {
    "enabled": true,
    "state": "collecting",
    "logging_enabled": true,
    "keyboard_samples": 12,
    "mouse_samples": 4,
    "convergence_progress": 0.25,
    "profile_path": ".adaptive-runner/habit-profile.arprof",
    "log_path": ".adaptive-runner/telemetry/session.arlog",
    "log_record_count": 16,
    "keyboard_calibration": { "...": "HabitCalibration" },
    "mouse_profile": { "...": "MouseHabitProfile" }
  }
  ```

#### `CadenceThresholds` / `CadenceMetricPoint` / `ArlogStats` / `CadenceSeriesSnapshot`
- **`CadenceThresholds`**:
  `{ "robotic_risk_max": number, "interval_cv_min": number, "autocorr_max": number, "dwell_entropy_min": number }`
- **`CadenceMetricPoint`**:
  `{ "index": integer, "ts_ms": integer, "interval_cv": number, "autocorr_lag1": number, "dwell_entropy": number, "robotic_risk_score": number }`
- **`ArlogStats`** (6개 필드 모두 필수):
  `{ "file_path": string, "record_count": integer, "skipped_corrupt_lines": integer, "enabled": boolean, "dropped_events": integer, "rotated_archive_count": integer }`
- **`CadenceSeriesSnapshot`**:
  `{ "thresholds": CadenceThresholds, "points": CadenceMetricPoint[], "log_stats": ArlogStats }`

---

### 4.5 Hub · 프로비넌스 · 모터 정책 · 캘리브레이션 · 드리프트 · 무결성 DTO

#### `ProvenanceStats`
```json
{
  "admitted_human_events": 0,
  "rejected_synthetic_software": 0,
  "rejected_synthetic_hid": 0,
  "rejected_during_armed_or_cooldown": 0,
  "digraph_gaps_marked": 0
}
```

#### `CollectorStatusResponse` (모든 필드 필수)
```json
{
  "enabled": true,
  "state": "collecting",
  "gate_state": "human_collectable",
  "keyboard_samples": 0,
  "mouse_samples": 0,
  "convergence_progress": 0.0,
  "provenance_stats": { "...": "ProvenanceStats" },
  "rotated_archive_count": 0,
  "state_seq": 2
}
```
- `state`: 반드시 `ProfilerCollectionState`(`"off"` \| `"collecting"` \| `"auto_paused_converged"`) 중 하나여야 한다.

#### `PolicyObservabilityStats`
```json
{
  "neural_calls": 0,
  "fallback_calls": 0,
  "circuit_breaker_trips": 0,
  "last_latency_us": 0,
  "circuit_open": false
}
```

#### `HubModuleSummary` & `HubHealthResponse` (모든 필드 필수)
```json
{
  "version": "3.4.0",
  "runner_armed": false,
  "collector_enabled": true,
  "motor_stats": { "...": "PolicyObservabilityStats" },
  "modules": [
    { "name": "hub", "status": "healthy", "independent_lifecycle": true },
    { "name": "collector", "status": "collecting", "independent_lifecycle": true },
    { "name": "runner", "status": "disarmed", "independent_lifecycle": true },
    { "name": "motor", "status": "ready", "independent_lifecycle": true },
    { "name": "calibration", "status": "ready", "independent_lifecycle": true }
  ],
  "state_seq": 3
}
```

#### `NeuralPolicyManifest` (`.adaptive-runner/models/manifest.json` 및 `promote_calibration_artifact` 정본)
```json
{
  "architecture": "gru_mixlognorm_h64_l2_k8",
  "param_count": 74616,
  "precision": "fp32",
  "artifact_sha256": "<64-char lowercase hex sha256>",
  "min_samples_required": 50,
  "user_film_embedding": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
  "lora_merged": false
}
```
- 동반 바이너리 파일(`mtpp_v3_fp32.armtpp`)은 반드시 **`ARMT` 4바이트 매직 헤더 + `u32` LE 포맷 버전(`1`) + `u32` LE 파라미터 개수 + FP32 리틀엔디언 가중치 배열** 규격을 따른다 (`ARMTPP3\0` 헤더는 내부 스테이징 외 프로덕션 승격 아티팩트로 사용하지 않는다).
- `CalibrationManifest`의 부가 진단 필드(`artifact_file`, `artifact_bytes`, `film_loss_before`, `film_loss_after`, `pointer_closed_loop_params`)는 선택 메타데이터로 포함될 수 있으며 파서는 이를 무시하지 않고 허용한다.

#### `NativeCalibrationReport` (`run_native_calibration` 응답 정본)
```json
{
  "artifact_sha256": "<64-char lowercase hex>",
  "artifact_bytes": 298476,
  "human_samples_used": 64,
  "rejected_synthetic": 0,
  "lora_merged": false,
  "w2_fit_ms": 4.2,
  "policy_stats": { "...": "PolicyObservabilityStats" }
}
```

#### `DriftReport` (`check_calibration_drift` 응답 정본)
```json
{
  "psi_ln": 0.032,
  "status": "stable",
  "baseline_n": 32,
  "candidate_n": 32,
  "recommendation": "Cadence distribution is stable (PSI < 0.10)."
}
```

#### `IntegrityTelemetry` & `IntegrityReport` (`evaluate_cadence_guard` 입출력 정본)
- **`IntegrityTelemetry`**:
  `{ "intervals": number[], "actions": string[], "feeder_statuses": string[], "lock_jitter": number[], "step_jitter": number[], "model_values": number[], "dwells_ms"?: number[], "key_distances"?: number[] }`
- **`IntegrityReport`**:
  `{ "periodic_collapse": boolean, "fixed_035_artifact": boolean, "fixed_interval_fraction": number, "action_entropy": number, "entropy_collapse": boolean, "missing_stale_rate": number, "max_lock_step_jitter": number, "model_divergence": boolean, "trip": boolean, "reasons": string[] }`

---

## 5. 전수 API 엔드포인트(50개 커맨드) 명세표

모든 커맨드는 Tauri에서는 `invoke("<command>", params)`, 웹/HTTP에서는 `POST /api/ipc/<command>`로 호출한다. OpenAPI 별칭 경로가 있는 11개 커맨드는 해당 REST 경로도 함께 제공한다.

- **지위 구분**:
  - `Active`: 프론트엔드 UI 및 백엔드 런타임 핵심 사용 API
  - `Diagnostic`: 진단·테스트·외부 도구용 정식 API (`client.ts`에도 타입 안전 래퍼 유지)
  - `Deprecated-Alias`: 하위 호환을 위해 백엔드 핸들러는 유지하되, 신규 UI 코드는 대체 API를 사용해야 하는 별칭

### 5.1 프로젝트 관리 (11개)

| # | 표준 커맨드명 (`command`) | HTTP 경로 | 요청 JSON 파라미터 (`camelCase`) | 성공 응답 DTO | 지위 | 필수 동작 규칙 |
| :-: | :--- | :--- | :--- | :--- | :---: | :--- |
| 1 | `list_projects` | `POST /api/ipc/list_projects` | `{}` | `Project[]` | `Active` | 기본 프로젝트 보장 후 `meta.order` 오름차순 반환. 활성 탭 결정은 반드시 `get_active_project`와 동기화할 것. |
| 2 | `get_active_project` | `POST /api/ipc/get_active_project` | `{}` | `Project` | `Active` | `.adaptive-runner/active-project.json` 기준 현재 활성 프로젝트를 반환하고 런타임에 적용. **앱 초기 마운트 시 필수 호출.** |
| 3 | `create_project` | `POST /api/ipc/create_project` | `{ "title": string }` | `Project` | `Active` | 공백 제거 후 빈 문자열이면 에러 반환. 생성 즉시 활성 프로젝트로 전환. |
| 4 | `set_active_project` | `POST /api/ipc/set_active_project` | `{ "projectId": string }` | `Project` | `Active` | 지정 프로젝트를 로드하여 `active-project.json` 및 런타임에 즉시 반영(실행 확인 `confirmed`는 Windows 모드일 때 `false`로 리셋). |
| 5 | `rename_project` | `POST /api/ipc/rename_project` | `{ "projectId": string, "title": string }` | `Project` | `Active` | 공백 제거 후 빈 문자열 거부. |
| 6 | `delete_project` | `POST /api/ipc/delete_project` | `{ "projectId": string }` | `Project[]` | `Active` | 마지막 1개 프로젝트 삭제 시도 시 에러 반환. 삭제 후 남은 프로젝트 배열 전체 반환 및 차순위 활성 프로젝트 자동 지정. |
| 7 | `save_project` | `POST /api/ipc/save_project` | `{ "projectId": string, "title"?: string, "rules"?: InputRule[], "keymapData"?: KeymapConfig, "graphData"?: object, "chatHistory"?: ChatEntry[], "settings"?: ProjectSettings }` | `Project` | `Active` | 전달된 선택 필드만 부분 갱신(Patch) 후 원자적 저장. `chatHistory` 전달 시 `context_memory` 자동 압축. |
| 8 | `export_project_json` | `POST /api/ipc/export_project_json` | `{ "projectId": string }` | `string` | `Active` | `PortableProjectBundle` 포맷의 들여쓰기된 JSON 문자열 반환 (`meta`에 `project_id` 미포함). |
| 9 | `import_project_json` | `POST /api/ipc/import_project_json` | `{ "rawJson": string }` | `Project` | `Active` | 최대 `2 MiB` 제한. `PortableProjectBundle` 검증 후 신규 `project_id`로 생성·활성화 (`graph_data`, `settings`, `context_memory` 모두 보존). |
| 10 | `save_project_rules` | `POST /api/ipc/save_project_rules` | `{ "projectId": string, "rules": InputRule[] }` | `Project` | `Active` | `normalize_and_validate_studio_lanes` 검증 통과 시에만 저장 및 활성 런타임 반영. |
| 11 | `save_project_chat` | `POST /api/ipc/save_project_chat` | `{ "projectId": string, "chatHistory": ChatEntry[] }` | `Project` | `Active` | `ChatEntry` 정본(`text` + `snake_case` `proposal`) 배열을 `chat-history.jsonl`에 원자적 저장. |

### 5.2 타깃 설정 · 러너 제어 · 안전 가드 (8개)

| # | 표준 커맨드명 (`command`) | HTTP 경로 (및 OpenAPI 별칭) | 요청 JSON 파라미터 (`camelCase`) | 성공 응답 DTO | 지위 | 필수 동작 규칙 |
| :-: | :--- | :--- | :--- | :--- | :---: | :--- |
| 12 | `enumerate_windows` | `POST /api/ipc/enumerate_windows` | `{}` | `WindowTarget[]` | `Active` | 첫 항목에 가상 샌드박스(`is_virtual: true`)를 포함하고 표시 가능한 창 목록 반환. |
| 13 | `configure_target` | `POST /api/ipc/configure_target` | `{ "mode": TargetMode, "title": string, "confirmed": boolean }` | `RuntimeSnapshot` | `Active` | 타깃 모드·창 제목·명시적 확인 여부를 런타임과 활성 프로젝트 `settings`에 반영. |
| 14 | `start_runner` | `POST /api/ipc/start_runner`<br>별칭: `POST /v1/runner/arm` | `{}` | `RuntimeSnapshot` | `Active` | `windows` 모드에서 `confirmed == false` 또는 빈 창 제목이면 Fail-Closed 에러 반환. 성공 시 `ProvenanceBarrier` 즉시 `armed` 전환. |
| 15 | `pause_runner` | `POST /api/ipc/pause_runner`<br>별칭: `POST /v1/runner/disarm` | `{}` | `RuntimeSnapshot` | `Active` | 러너를 즉시 정지하고 잔여 합성 키 해제 후 `ProvenanceBarrier`를 `draining`/`disarmed_clean`으로 전환. |
| 16 | `trigger_human_override` | `POST /api/ipc/trigger_human_override` | `{}` | `RuntimeSnapshot` | `Diagnostic` | 수동 개입 감지 상태(`human_takeover`)를 강제 트리거하고 최신 스냅샷 반환. |
| 17 | `evaluate_cadence_guard` | `POST /api/ipc/evaluate_cadence_guard` | `{ "telemetry": IntegrityTelemetry }` | `IntegrityReport` | `Diagnostic` | 케이던스 무결성 분석 수행; `report.trip == true`이면 서킷 브레이커 트립 및 Fail-Closed 정지. |
| 18 | `get_runtime_snapshot` | `POST /api/ipc/get_runtime_snapshot` | `{}` | `RuntimeSnapshot` | `Active` | 단조 시계 기준 권한 상태를 갱신하고 단조 증가 `state_seq`가 포함된 스냅샷 반환. |
| 19 | `set_auto_pause_on_human_input` | `POST /api/ipc/set_auto_pause_on_human_input` | `{ "enabled": boolean }` | `RuntimeSnapshot` | `Active` | 인간 입력 시 자동 일시정지 여부를 변경하고 `auto_pause_on_human_input`이 반영된 `RuntimeSnapshot` 반환. |

### 5.3 어댑터 · USB HID · 플랫폼 · 큐/마우스 프리뷰 (8개)

| # | 표준 커맨드명 (`command`) | HTTP 경로 | 요청 JSON 파라미터 (`camelCase`) | 성공 응답 DTO | 지위 | 필수 동작 규칙 |
| :-: | :--- | :--- | :--- | :--- | :---: | :--- |
| 20 | `get_adapter_status` | `POST /api/ipc/get_adapter_status` | `{}` | `AdapterStatusItem[]` | `Active` | 5개 고정 어댑터(`visual_observer`, `sensor_hook`, `controller_adapter`, `hardware_hid`, `cadence_monitor`) 상태 배열 반환. |
| 21 | `get_hid_serial_ports` | `POST /api/ipc/get_hid_serial_ports` | `{}` | `HidSerialPortItem[]` | `Active` | 연결 가능한 USB CDC 시리얼 포트 목록 반환 (미지원 환경에서는 `[]`). |
| 22 | `connect_hid_adapter` | `POST /api/ipc/connect_hid_adapter` | `{ "portName": string }` | `string` | `Active` | 지정 포트 연결 및 Raw Input 디바이스 격리 등록 후 상태 요약 문자열 반환. |
| 23 | `disconnect_hid_adapter` | `POST /api/ipc/disconnect_hid_adapter` | `{}` | `void` (`null`) | `Active` | HID 어댑터 연결을 안전하게 해제. |
| 24 | `get_platform_capabilities` | `POST /api/ipc/get_platform_capabilities` | `{}` | `PlatformCapabilities` | `Active` | OS·디스플레이 서버·`native_io_compiled` 여부 반환 (Windows 네이티브 훅 활성 시 프론트 DOM 중복 수집 차단 기준). |
| 25 | `preview_input_queue` | `POST /api/ipc/preview_input_queue` | `{ "projectId": string }` | `PlannedKeyEvent[]` | `Active` | 프로젝트의 `input_rules` 및 `behavior_rules`(`dispatch_keys`/`dispatch_random_key`)에서 대상 키를 추출해 최대 5개 예정 이벤트를 `PlannedKeyEvent`(6필드)로 반환. |
| 26 | `record_habit_calibration` | `POST /api/ipc/record_habit_calibration` | `{ "samples": KeystrokeSample[] }` | `HabitCalibration` | `Diagnostic` | 최소 4개 이상의 정규화된 키 샘플로 즉시 `HabitCalibration`을 적합하고 모터 엔진에 반영. |
| 27 | `preview_mouse_trajectory` | `POST /api/ipc/preview_mouse_trajectory` | `{ "targetDx": integer, "targetDy": integer, "durationMs": integer }` | `PointerStep[]` | `Diagnostic` | 폐루프 마우스 궤적 스텝 배열 반환. |

### 5.4 AI 어시스턴트 (6개)

| # | 표준 커맨드명 (`command`) | HTTP 경로 | 요청 JSON 파라미터 (`camelCase`) | 성공 응답 DTO | 지위 | 필수 동작 규칙 |
| :-: | :--- | :--- | :--- | :--- | :---: | :--- |
| 28 | `propose_rules_from_chat` | `POST /api/ipc/propose_rules_from_chat` | `{ "projectId": string, "prompt": string, "model"?: AssistantModel }` | `AssistantProposal` | `Active` | 현재 키맵·대화 맥락을 바탕으로 증분 규칙 패치 제안 반환(실제 프로젝트에 즉시 반영하지 않음). |
| 29 | `apply_assistant_proposal` | `POST /api/ipc/apply_assistant_proposal` | `{ "projectId": string, "proposal": AssistantProposal }` | `Project` | `Active` | 삭제 목록 제거 후 `keys` + `conditions` 일치 기준으로 규칙을 Upsert하고 검증·저장·런타임 반영. |
| 30 | `set_assistant_api_key` | `POST /api/ipc/set_assistant_api_key` | `{ "apiKey": string }` | `AssistantStatus` | `Active` | 빈 문자열이면 저장된 키 삭제; 비어 있지 않으면 OS 키링(실패 시 보안 원자 파일 `.adaptive-runner/api-key.txt`)에 저장 후 `AssistantStatus` 반환. |
| 31 | `has_assistant_api_key` | `POST /api/ipc/has_assistant_api_key` | `{}` | `boolean` | `Deprecated-Alias` | UI는 `get_assistant_status().has_api_key`를 우선 사용. |
| 32 | `get_assistant_status` | `POST /api/ipc/get_assistant_status` | `{}` | `AssistantStatus` | `Active` | API 키 유무, 출처(`key_source`), 선택 모델, 지원 모델 목록 반환. |
| 33 | `set_assistant_model` | `POST /api/ipc/set_assistant_model` | `{ "model": AssistantModel }` | `AssistantStatus` | `Active` | `AssistantModel` 화이트리스트 외 모델명 거부. 활성 프로젝트 `settings.assistant_model`에도 동기 저장. |

### 5.5 습관 프로파일러 · 케이던스 모니터 · 트레이 (8개)

| # | 표준 커맨드명 (`command`) | HTTP 경로 | 요청 JSON 파라미터 (`camelCase`) | 성공 응답 DTO | 지위 | 필수 동작 규칙 |
| :-: | :--- | :--- | :--- | :--- | :---: | :--- |
| 34 | `get_profiler_status` | `POST /api/ipc/get_profiler_status` | `{}` | `HabitProfilerStatus` | `Active` | 상세 보정 통계(`keyboard_calibration`, `mouse_profile`, 경로, 로그 수) 조회용. `state`는 `ProfilerCollectionState` 정본을 따른다. |
| 35 | `set_profiler_enabled` | `POST /api/ipc/set_profiler_enabled` | `{ "enabled": boolean }` | `HabitProfilerStatus` | `Deprecated-Alias` | 신규 UI 토글은 `collector_start` / `collector_pause`로 일원화한다. 호출 시 백엔드는 `collector://state`도 함께 발행해야 한다. |
| 36 | `set_telemetry_logging_enabled` | `POST /api/ipc/set_telemetry_logging_enabled` | `{ "enabled": boolean }` | `HabitProfilerStatus` | `Active` | `.arlog` 파일 기록 활성화/일시중지 전환. |
| 37 | `ingest_habit_key_sample` | `POST /api/ipc/ingest_habit_key_sample` | `{ "sample": KeystrokeSample }` | `HabitProfilerStatus` | `Active` | 프론트는 반드시 `CanonicalKeyName`으로 정규화하여 전송하고, 백엔드도 수신 시 `normalize_key_name` 정규화 후 러너 비무장 상태에서만 반영한다. |
| 38 | `ingest_habit_mouse_sample` | `POST /api/ipc/ingest_habit_mouse_sample` | `{ "sample": MouseTrajectorySample }` | `HabitProfilerStatus` | `Active` | 러너 비무장 상태에서만 마우스 궤적 표본을 반영한다. |
| 39 | `reset_habit_profiler` | `POST /api/ipc/reset_habit_profiler` | `{}` | `HabitProfilerStatus` | `Active` | 수집 표본 및 수렴 상태를 초기화하고 수집 재개(`collecting`), `collector://state` 즉시 발행. |
| 40 | `get_cadence_series` | `POST /api/ipc/get_cadence_series` | `{ "limit"?: integer }` | `CadenceSeriesSnapshot` | `Active` | 기본 `limit = 120`. 패시브 케이던스 시계열 포인트, 임계치, `ArlogStats` 반환. |
| 41 | `minimize_to_tray` | `POST /api/ipc/minimize_to_tray` | `{}` | `void` (`null`) | `Active` | Tauri 데스크톱 창을 시스템 트레이로 숨김 (웹 브라우저 모드에서는 no-op `null` 반환). |

### 5.6 Hub 컨트롤 플레인 · 네이티브 캘리브레이션 · 드리프트 (9개 — OpenAPI 1:1 정합)

| # | 표준 커맨드명 (`command`) | HTTP 경로 및 OpenAPI 3.1 경로 | 요청 JSON 파라미터 (`camelCase`) | 성공 응답 DTO | 지위 | 필수 동작 규칙 |
| :-: | :--- | :--- | :--- | :--- | :---: | :--- |
| 42 | `collector_start` | `POST /api/ipc/collector_start`<br>별칭: `POST /v1/collector/start` | `{}` | `CollectorStatusResponse` | `Active` | 러너와 독립적으로 인간 습관 수집 활성화 후 `collector://state` 발행. |
| 43 | `collector_pause` | `POST /api/ipc/collector_pause`<br>별칭: `POST /v1/collector/pause` | `{}` | `CollectorStatusResponse` | `Active` | 러너에 영향 없이 인간 습관 수집 일시중지 후 `collector://state` 발행. |
| 44 | `collector_status` | `POST /api/ipc/collector_status`<br>별칭: `GET /v1/collector/status` | `{}` | `CollectorStatusResponse` | `Active` | 프로비넌스 배리어 상태(`gate_state`), 통계, `rotated_archive_count`, `state_seq` 반환 (`state`는 `"auto_paused_converged"` 스네이크 케이스 준수). |
| 45 | `hub_health` | `POST /api/ipc/hub_health`<br>별칭: `GET /v1/hub/health` | `{}` | `HubHealthResponse` | `Active` | 5개 모듈(`hub`, `collector`, `runner`, `motor`, `calibration`) 독립 상태와 `motor_stats`, `state_seq` 반환. |
| 46 | `get_motor_policy_stats` | `POST /api/ipc/get_motor_policy_stats`<br>별칭: `GET /v1/motor/policy` | `{}` | `PolicyObservabilityStats` | `Active` | 신경망/폴백 호출 횟수, 최근 추론 지연(`last_latency_us`), 서킷 오픈 여부 반환. |
| 47 | `promote_calibration_artifact` | `POST /api/ipc/promote_calibration_artifact`<br>별칭: `POST /v1/calibration/promote` | `{ "artifactPath": string, "manifestJson": string }` | `PolicyObservabilityStats` | `Diagnostic` | `ARMT` v1 바이너리 및 `NeuralPolicyManifest`의 비어 있지 않은 `artifact_sha256`을 대조 검증한 뒤 원자적으로 승격 및 핫로드. |
| 48 | `run_native_calibration` | `POST /api/ipc/run_native_calibration`<br>별칭: `POST /v1/calibration/run` | `{}` | `NativeCalibrationReport` | `Active` | 검증된 인간 `.arlog` 표본으로 네이티브 보정을 수행하고 `.prev` 백업과 함께 `ARMT` v1 아티팩트를 핫로드 후 결과 리포트 반환. |
| 49 | `rollback_calibration_artifact` | `POST /api/ipc/rollback_calibration_artifact`<br>별칭: `POST /v1/calibration/rollback` | `{}` | `PolicyObservabilityStats` | `Active` | 직전 `.prev` 아티팩트와 매니페스트를 복원하고 SHA-256 검증 통과 시 핫로드. 백업이 없으면 에러 반환. |
| 50 | `check_calibration_drift` | `POST /api/ipc/check_calibration_drift`<br>별칭: `GET /v1/calibration/drift` | `{}` | `DriftReport` | `Active` | 자연로그(`ln`) 기반 PSI 드리프트 지수와 상태(`DriftStatus`) 반환. |

---

## 6. 실시간 푸시 이벤트 스트림(Push Topics) 규격

Tauri에서는 `app.emit(topic, payload)` / `listen(topic)`, 로컬 HTTP 브리지에서는 `GET /api/events` SSE 스트림(`event: <topic>\ndata: <json>\n\n`)으로 동일하게 전달한다.

| 토픽 이름 (`topic`) | 페이로드 DTO | 발행 주기 / 조건 | 프론트엔드 반영 규칙 |
| :--- | :--- | :--- | :--- |
| `runner://tick` | `ExecutedKeyEvent` | 러너가 키 이벤트를 실제/가상 디스패치할 때마다 즉시 발행 | `KeyboardReactor` 하이라이트 및 `recentEvents` 갱신 |
| `runner://state` | `RuntimeSnapshot` | 러너 무장/해제, 포커스 대기 전환, 서킷 브레이커 트립, 핫키 토글 시 즉시 발행 | `state_seq` 펜스 검사 후 `snapshot` 및 `recentEvents` 갱신 |
| `collector://state` | `CollectorStatusResponse` | 수집기 시작/정지/리셋 시 즉시 발행 + 수집 수치 변동 시 최대 `4 Hz` 코얼레싱 발행 | `state_seq` 펜스 검사 후 `HubControlStrip`뿐 아니라 `App.tsx`/`RibbonMenu`의 수집 활성·표본·아카이브 카운트까지 단일 상태로 동기화 |

> 참고: 설계 문서의 `hub://health`, `motor://state`는 향후 확장 예약 토픽으로 두며, 현재 버전에서는 `hub_health` 및 `get_motor_policy_stats` 조회 결과를 사용한다.

---

## 7. 디스크 영속 데이터 및 언어 간 호환 규격

`<workspace>/.adaptive-runner/` 아래 저장되는 파일은 Rust 백엔드와 Python `adaptive_runner` 양쪽에서 손실·오류 없이 읽혀야 한다.

| 경로 | 포맷 | 정본 스키마 및 상호 호환 규칙 |
| :--- | :--- | :--- |
| `.adaptive-runner/active-project.json` | JSON | `{ "active": "<project_id>" }` |
| `.adaptive-runner/projects/<id>/meta.json` | JSON | `{ "title": string, "order": integer }` |
| `.adaptive-runner/projects/<id>/keymap.json` | JSON | `KeymapConfig` (`state_vars` 등 확장 배열이 비어 있으면 생략; Python 로더는 확장 4개 키가 존재해도 거부하지 않고 허용) |
| `.adaptive-runner/projects/<id>/graph.json` | JSON | 임의 JSON 객체 (`{}` 기본값, 가져오기/저장 시 유실 금지) |
| `.adaptive-runner/projects/<id>/chat-history.jsonl` | JSONL | 줄당 1개의 `ChatEntry` (`text` 정본 + `snake_case` `proposal`). 손상된 꼬리 줄은 건너뛰며, Python 로더는 `entry.get("text") or entry.get("content", "")`로 읽는다. |
| `.adaptive-runner/projects/<id>/settings.json` | JSON | `ProjectSettings` (없으면 기본값으로 초기화) |
| `.adaptive-runner/projects/<id>/context-memory.json` | JSON | `ProjectContextMemory` (없으면 기본값으로 초기화) |
| `.adaptive-runner/models/mtpp_v3_fp32.armtpp` | Binary | `ARMT` 매직(4B) + 버전 `1`(`u32` LE) + 파라미터 수(`u32` LE) + FP32 가중치 |
| `.adaptive-runner/models/manifest.json` | JSON | `NeuralPolicyManifest` (`artifact_sha256` 필수, 빈 문자열 금지) |
| `.adaptive-runner/telemetry/session.arlog` | WAL Text | 헤더 `ARLOG\t1\tadaptive-runner-telemetry` + 레코드 `ARLOG1\|<seq>\|<crc32_hex>\|<ArlogRecord JSON>` |

---

## 8. 기존 12개 충돌 항목에 대한 최종 확정 판정표

앞선 전수 조사에서 발견된 모든 충돌은 아래 확정안대로 수정·통일한다.

| 충돌 # | 항목 | 폐기 대상 (금지) | 최종 채택 정본 (필수 준수) |
| :-: | :--- | :--- | :--- |
| **1** | 브라우저 실행 시 통신 방식 | `isTauriRuntime() == false`일 때 무조건 인메모리 `FALLBACK_*` 사용 | 로컬 HTTP 브리지(`POST http://127.0.0.1:18420/api/ipc/<cmd>` + SSE `/api/events`) 호출 |
| **2** | `CollectorStatusResponse.state` | `"autopausedconverged"` (`Debug` 포맷 소문자 변환) | **`"auto_paused_converged"`** (`ProfilerCollectionState` `snake_case`) |
| **3** | `preview_input_queue` 응답 DTO | 4필드 `QueuedInputItem` 및 `behavior_rules` 누락 | **6필드 `PlannedKeyEvent`** (`flight_ms`, `rollover_ms` 포함) + `behavior_rules` 키 포함 |
| **4** | OpenAPI 스키마 공백 & 에러 포맷 | `openapi-v3.3.json`의 빈 `200` 응답 및 `promote` 요청 바디 누락 | 백엔드 DTO(`RuntimeSnapshot`, `PolicyObservabilityStats`, `NativeCalibrationReport`, `DriftReport`) 명시 + HTTP 에러 `ProblemDetails` 통일 |
| **5** | 상태 응답 선택(`?`) 필드 누락 | 폴백/OpenAPI에서 `state_seq`, `rotated_archive_count`, `dropped_events`, `auto_pause_on_human_input` 생략 | 모든 상태/통계 응답에서 **필수 필드로 항상 반환** |
| **6** | 채팅 내역 및 제안 스키마 | 프론트 `ChatProposal`(`camelCase`: `rules`, `stateVars`, `usedRemote`) 및 Python `content` 전용 읽기 | **`ChatEntry.text` + `AssistantProposal`(`snake_case`: `proposed_rules` 등) + `resolved?`** 단일화 (Python은 `text ?? content` 읽기) |
| **7** | `keymap.json` 확장 필드 | 빈 확장 배열 무조건 출력 및 Python `config.py`의 확장 필드 거부 | 빈 확장 배열 직렬화 생략 + Python `config.py`에서 확장 4필드 허용 |
| **8** | 프로젝트 Export / Import 번들 | 폴백 Export의 `meta.project_id` 포함 및 Import 시 `graph_data`/`context_memory` 유실 | **`PortableProjectBundle`** (`meta: { title, order }`, 모든 하위 데이터 보존) |
| **9** | `KeystrokeSample.key` 이름 | 브라우저 `KeyboardEvent.code` 원시값(`"ArrowUp"`, `"ShiftLeft"`) | **`CanonicalKeyName`** (`"UP"`, `"LSHIFT"`, `"a"` 등 전/후단 정규화) |
| **10** | 신경망 아티팩트 바이너리 헤더 | `promote_calibration_artifact`에 `ARMTPP3\0` 전달 | 프로덕션 승격/로드 아티팩트 **`ARMT` v1 + `NeuralPolicyManifest`** 단일화 |
| **11** | 초기 프로젝트 & 컬렉터 UI 동기화 | `list_projects()[0]` 강제 선택 및 `set_profiler_enabled` / `collector_start` 이원화 | 부팅 시 **`get_active_project()`** 기준 선택 + **`collector_*` / `collector://state`** 단일 상태 동기화 |
| **12** | 미연결 백엔드 커맨드 4종 | 명세 외 방치 (`trigger_human_override`, `evaluate_cadence_guard`, `record_habit_calibration`, `preview_mouse_trajectory`) | 5절의 **`Diagnostic` 정식 커맨드**로 확정하고 `client.ts` 래퍼까지 50개 1:1 패리티 유지 |
