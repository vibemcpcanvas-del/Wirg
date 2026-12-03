# Wirg v4.0 (Adaptive Runner) 상태 전이 계약서 (State Transition / FSM Contract)

이 문서는 **기계(시스템)의 시선**에서 사용자 조작과 예외 상황이 들어올 때 시스템 상태가 어떻게 전이되고 차단(Fail-Closed)되어야 하는지를 정의합니다.

## 1. 실행 제어 상태 기계 (Authority FSM)

| 현재 상태 (State) | 발생 사건 (Event) | 허용 조건 (Guard) | 다음 상태 (Next State) / 보장 동작 |
|---|---|---|---|
| `Disarmed` (대기) | `Run` 클릭 또는 `CAPS_LOCK` | 대상이 `Sandbox (Virtual)`이거나, 실제 Windows 창이면서 `실행 확인 == true` | `Armed` (실행 중) 진입 |
| `Disarmed` (대기) | `Run` 클릭 또는 `CAPS_LOCK` | 실제 Windows 창인데 `실행 확인 == false` | **`Disarmed` 유지** (Fail-Closed 차단 + 안내) |
| `Armed` (실행 중) | 스케줄 틱 발생 | 대상 창 포커스 일치(또는 Sandbox) 및 정상 리듬 | 내장 휴머니스틱 모터로 입력 출력 + 메모리 `Monitor Graph` 갱신 |
| `Armed` (실행 중) | 대상 창 포커스 이탈 | 대상이 실제 Windows 창 | `Armed` 유지하되 입력 전송 **즉시 보류(`waiting_for_focus = true`)** |
| `Armed` (실행 중) | `Pause` 클릭 또는 `CAPS_LOCK` | 무조건 허용 | `Disarmed` (대기) 복귀 + 눌린 키 전부 해제 |
| `Armed` (실행 중) | 사람 물리 입력 감지 | `수동 입력 시 자동 일시정지 == true` | `HumanTakeoverDebounce` → `Disarmed` (즉시 제어권 반납) |
| `Armed` (실행 중) | 이상 리듬(Integrity Breaker) 감지 | `robotic_risk` 또는 주기성 임계 초과 | `Disarmed` (Fail-Closed 차단 + 서킷 브레이커 트립) |
| 임의의 상태 | `PAUSE` (킬 스위치) 입력 | 무조건 허용 (최우선) | 모든 눌린 키 원자적 해제 + 타임라인 비움 + **`Disarmed` 즉시 정지** |

## 2. 규칙 저작 및 프로젝트 상태 전이

| 현재 상태 (State) | 발생 사건 (Event) | 허용 조건 (Guard) | 다음 상태 (Next State) / 보장 동작 |
|---|---|---|---|
| `Disarmed` (대기) | AI 규칙 제안 요청 | `max_tokens >= 4096` | JSON 제안 카드 생성(미적용 상태). `finish_reason == "length"`로 잘리면 분할 안내 오류 반환 |
| `Disarmed` (대기) | 제안 카드 **적용** 클릭 | 키 정규화 및 충돌 검증 통과 | 프로젝트 키맵 저장 + 대기열 미리보기 갱신 |
| `Disarmed` (대기) | 프로젝트 전환·생성·삭제·가져오기 | `Runner`가 `Disarmed` 상태여야 함 | 프로젝트 변경 반영 + 실제 Windows 창 `실행 확인` 자동 `false` 초기화 |
| `Armed` (실행 중) | 프로젝트 전환·생성·삭제·가져오기 | 차단 | 변경 거부 + `"먼저 Pause해 주세요"` 안내 |

## 3. 시스템 수명주기 및 백그라운드 정책
- **창 닫기(X) / `트레이로 최소화`:** 프로세스를 종료하지 않고 트레이로 숨김(전역 `CAPS_LOCK`/`PAUSE` 훅 유지).
- **트레이 `완전 종료`:** 실행 중이면 즉시 정지 후 프로세스 완전 종료.
- **백그라운드 습관 수집:** 부팅 시 기본 `OFF` (`.arlog` 파일 기록 비활성화, 메모리 `Monitor Graph`만 동작).
