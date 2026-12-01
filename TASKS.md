# 프론트엔드 ↔ 백엔드 `API_SPEC.md` 기준 통합 체크리스트 (`TASKS.md`)

기준 문서: [`API_SPEC.md`](./API_SPEC.md)
진행 원칙: 1회 1기능 수정 → 터미널/타입/통합 자가 검증 통과 → `[x]` 체크 후 즉시 다음 태스크 진행.

## 1단계: 기본 연결 · 인증 · 상태 조회 (Auth & Read)
- [x] **Task 1. Dual-Transport 통신 계층 및 로컬 HTTP/SSE 브리지 구축**
  - Rust(`desktop/src-tauri/src/http_bridge.rs`) 및 Python(`adaptive_runner/http_bridge.py`) 루프백 HTTP/SSE 서버(`127.0.0.1:18420`, `/api/ipc/<command>`, `/api/events`, `/v1/*`, RFC 9457 `ProblemDetails`) 구현, `desktop/vite.config.ts` 프록시/자동 기동 연결, `desktop/src/ipc/client.ts` 무음 가짜 폴백 기본 해제 및 Dual-Transport 전환.
- [x] **Task 2. AI 어시스턴트 인증/모델 조회 및 초기 활성 프로젝트(`get_active_project`) 동기화**
  - 부팅 시 `list_projects()[0]` 임의 선택을 제거하고 `get_active_project()` 결과(`active-project.json`)로 활성 프로젝트를 동기화하며, `get_assistant_status` / `set_assistant_api_key` / `set_assistant_model` 인증·모델 상태 연동을 검증.
- [x] **Task 3. Hub · 런타임 · 어댑터 · 컬렉터 상태 조회 및 열거형/필수 필드 정합성 확보**
  - `CollectorStatusResponse.state`의 `"autopausedconverged"` 버그를 `"auto_paused_converged"`로 수정하고, `RuntimeSnapshot`·`CollectorStatusResponse`·`HubHealthResponse`·`ArlogStats`의 필수 필드(`state_seq`, `auto_pause_on_human_input`, `rotated_archive_count`, `dropped_events`, `motor_stats`) 및 `state_seq` 단조 펜스를 일치시킴.

## 2단계: 생성 · 수정 · 실행 제어 (Create, Update & Control)
- [x] **Task 4. 프로젝트 CRUD · 규칙 저장 · 내보내기/가져오기(`PortableProjectBundle`) 및 Python `keymap.json` 호환**
  - `save_project`의 `graphData`(`graph_data`) 지원, `KeymapConfig` 빈 확장 배열 직렬화 생략 및 Python `adaptive_runner/config.py` 확장 4필드 허용, `PortableProjectBundle` 기준 Export/Import 무손실 연동.
- [x] **Task 5. AI 어시스턴트 규칙 제안·적용 및 채팅 내역(`ChatEntry` `snake_case`) 스키마 단일화**
  - 프론트 전용 `ChatProposal`(`camelCase`)을 폐기하고 `ChatEntry`(`text` + `AssistantProposal` `snake_case` + `resolved?`)로 일원화하며, Python `llm_chat.py`의 `text ?? content` 읽기 호환 및 `apply_assistant_proposal` 조건 포함 Upsert 통일.
- [x] **Task 6. 실행 타깃 설정 · 러너 시작/일시정지 및 입력 대기열 프리뷰(`PlannedKeyEvent` 6필드) 연동**
  - `preview_input_queue`를 6필드 `PlannedKeyEvent`(`flight_ms`, `rollover_ms` 포함 + `behavior_rules` 대상 키 반영)로 통일하고, `configure_target` · `start_runner` · `pause_runner` · `set_auto_pause_on_human_input` 및 `runner://tick`, `runner://state` 실시간 스트림을 연결.

## 3단계: 부가 기능 · 캘리브레이션 · 전수 패리티 완성 (Advanced & Parity)
- [x] **Task 7. 백그라운드 컬렉터 단일 상태 동기화 및 습관 샘플 정규 키(`CanonicalKeyName`) 수집 연동**
  - 브라우저 `KeyboardEvent` → `CanonicalKeyName` 변환기 적용 및 백엔드 `normalize_key_name` 정규화 반영, `RibbonMenu` 토글을 `collector_start`/`collector_pause`로 통합하고 `collector://state` 스트림으로 상단 Hub 바와 하단 리본 메뉴 상태를 단일 동기화.
- [x] **Task 8. 네이티브 캘리브레이션(`ARMT` v1) · 롤백 · 드리프트 · 진단 API 4종 연결 및 OpenAPI 100% 패리티 확정**
  - `promote_calibration_artifact` / `run_native_calibration` / `rollback_calibration_artifact` / `check_calibration_drift` 정합성 검증, 미연결 백엔드 `Diagnostic` 커맨드 4종을 `client.ts`에 추가해 50:50 1:1 매칭 달성, `docs/openapi-v3.3.json` 스키마 보완 및 통합 패리티 테스트 검증.

## 자율 설계 결정 기록 (Exception & Design Log)
- **[Task 1] Dual-Transport + 동일 출처 Vite 프록시 채택**: Tauri 네이티브 환경에서는 기존 `tauriInvoke`/`listen`을 그대로 사용하고, 브라우저/프리뷰 환경에서는 Vite `/api`·`/v1` 프록시를 통해 루프백 서버(`127.0.0.1:18420`)와 동일 스펙으로 통신하도록 구성함. 또한 Cargo 외부 의존성 추가 없이 Rust(`std::net::TcpListener`)와 Python 표준 라이브러리(`http.server`) 양쪽에 동일한 HTTP/SSE 브리지를 제공하여 Rust 미설치 웹 개발 환경에서도 실디스크(`.adaptive-runner/`) 연동이 동작하도록 보장함.
- **[Task 5] 레거시 채팅 히스토리 무중단 마이그레이션**: 저장 시에는 `API_SPEC.md` 정본인 `ChatEntry`(`text` + `AssistantProposal` `snake_case`)만 기록하되, 기존 사용자 디스크 파일에 남아 있을 수 있는 구 `camelCase` 제안(`rules`, `stateVars`) 및 Python `content` 필드는 로드 시점에 1회 정규화하여 기존 데이터 유실을 방지함.
- **[Task 8] 네이티브 자기 보정 아티팩트 `ARMT` v1 단일화**: `adaptive_core::self_calibrate`의 산출물도 `motor_onnx` 런타임 로더 및 `promote_calibration_artifact`와 동일한 `ARMT` v1(74,616 FP32 파라미터 + SHA-256 검증 + `.prev` 원자 백업) 포맷을 생성하도록 단일화하고, 미연결 진단용 4개 API를 `client.ts`에 정식 추가하여 프론트엔드 50개 ↔ 백엔드 50개 1:1 완전 정합을 확정함.
