# Adaptive Runner v3.4 사용자 흐름 · 상태 전이 계약서 (1-Page SSOT)

이 문서는 **사용자가 실제로 체감하는 동작**과 **시스템이 절대 깨뜨리면 안 되는 불변 조건(Invariant)**을 고정합니다.

## 1. 6대 원자적 경계와 상태 전이 규칙

| 영역 | 현재 상태 → 사건 | 허용 조건 (Guard) | 다음 상태 / 보장 결과 |
|---|---|---|---|
| **Project** | 대기 → 프로젝트 전환·생성·삭제·불러오기 | 자동 실행(`Runner`)이 꺼져 있어야 함 | 변경 반영 후 실제 창 `실행 확인` 자동 초기화 |
| **Authoring** | 대기 → AI 규칙 제안 요청 | `max_tokens >= 4096`으로 복합 규칙 응답 보장 | JSON 제안 카드 생성(즉시 적용 금지). 응답이 길이 제한으로 잘리면(`finish_reason == "length"`) 명확한 분할 안내 반환 |
| **Authority** | 대기 → `실행` 또는 토글 키(`CAPS_LOCK`) | 실제 Windows 창이면 `실행 확인` 체크 필수 | `실행 중(Armed)` 진입. `PAUSE`(킬 스위치) 또는 사람 입력 감지 시 즉시 제어권 반납(`Disarmed`) |
| **Execution** | 실행 중 → 스케줄 틱 발생 | 정상 리듬·대상 창 포커스 유지 | 입력 실행 + 메모리 `Monitor Graph` 갱신. **프로그램 출력은 `.arlog` 습관 아카이브에 절대 기록하지 않음 (0% 오염)** |
| **Collection** | 대기 중 → 물리 키보드·마우스 입력 | `Runner` 꺼짐 + 쿨다운(500ms) 경과 + 물리 입력 | 한글 IME(`VK_PROCESSKEY`) 포함 물리 키 정상 수집. **1건 입력 시 즉시 누적 표본 수 `+1` 반영** (이전 세션 수치에 얼어붙지 않음). `.arlog Archive`에는 검증된 인간 입력만 기록 |
| **Calibration** | 대기 중 → `Auto-Calibrate` / `Rollback` | SHA-256 일치 + 16 MiB 이하 + `.armtpp` 검증 | Protected DACL/`0600` 원자적 저장. 실패 시 직전 정상 상태로 보상 복구 (Split-Brain 0%) |

## 2. 카운터 단일 진실 기준 (SSOT)
- **상단 Hub `Human`:** `KB 표본 / Mouse 표본`을 모두 표시하며, 리본 `Habit Profiler` 숫자와 항상 1:1 일치해야 합니다.
- **`.arlog Archive` 레코드 수:** 검증된 인간 습관 기록(`HabitKey`, `HabitMouse`)만 포함합니다. 자동 실행 출력(`CadenceMetric`)은 포함하지 않습니다.
