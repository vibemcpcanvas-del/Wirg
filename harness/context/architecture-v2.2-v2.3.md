# Adaptive Runner v2.2 + v2.3 통합 설계 및 구현 지시서
**(풀 키보드·물리 좌표 운동학 + USB HID 하드웨어 어댑터 & Raw Input 장치 분리)**

- **대상 브랜치/스냅샷:** `phase-07-12-tauri-v2` (v2.1 이후 통합 후속)
- **작성일:** 2026-11-29
- **통합 목표:**
  1. **입력 도메인 & 물리 운동학 (v2.2):** ANSI 104키 확장, 19.05mm 키 피치 물리 좌표, 손가락·양손·마우스 전환 생체역학, 클라이언트/DPI 정규화 `PointerTarget` + Fitts's Law 마우스 궤적
  2. **하드웨어 신호 계층 & 장치 격리 (v2.3):** USB CDC 시리얼(COBS + CRC-16) → MCU(RP2040/ESP32-S3) 표준 USB HID 출력 어댑터, MCU 워치독 기반 키 고착 방지, Windows Raw Input `hDevice` 기반 자기 출력↔사람 입력 분리
  3. **v2.1 잔여 마감:** `SafetyGate::Halt` 훅 해제·브레이커 동기화 및 비-Windows `CrossPlatformEnigoController` 인스턴스 재사용

## 권장 구현 순서
1. **Part A (v2.2 코어):** `rules.rs` / `config.py` ANSI 104키 확장 → `motor.rs` 전체 물리 좌표 + Fitts's Law → `win32_io.rs` `PointerTarget` 경계 잠금 + v2.1 잔여 2건 수정
2. **Part B (v2.3 하드웨어 계층):** `hid_usage.rs` (104키 → USB HID Usage ID) → `hid_bridge.rs` (`SerialHidControllerAdapter` + `MockSerialTransport`) → `raw_input_guard.rs` (`hDevice` 분리) → `Adapters & Observers` UI 상태 반영

## 1. 풀 키보드 도메인 확장 (`rules.rs`, `win32_io.rs`, `platform_io.rs`, `config.py`)

- **지원 키 확장 (68개 → 표준 ANSI 104키):**
  - **OEM 기호 키 (11개):** `GRAVE`(`` ` ``, `0xC0`), `MINUS`(`-`, `0xBD`), `EQUAL`(`=`, `0xBB`), `LBRACKET`(`[`, `0xDB`), `RBRACKET`(`]`, `0xDD`), `BACKSLASH`(`\`, `0xDC`), `SEMICOLON`(`;`, `0xBA`), `APOSTROPHE`(`'`, `0xDE`), `COMMA`(`,`, `0xBC`), `PERIOD`(`.`, `0xBE`), `SLASH`(`/`, `0xBF`). 단축 기호 문자(`"-"`, `"["`, `"/"` 등)도 `normalize_key_name()`에서 정준 이름으로 정규화합니다.
  - **넘패드 키 (15개):** `NUMPAD0`–`NUMPAD9`(`0x60`–`0x69`), `NUMPAD_MUL`(`0x6A`), `NUMPAD_ADD`(`0x6B`), `NUMPAD_SUB`(`0x6D`), `NUMPAD_DEC`(`0x6E`), `NUMPAD_DIV`(`0x6F`).
  - **좌·우 수식키 구분 (6개) + 기존 호환:** `LSHIFT`(`0xA0`), `RSHIFT`(`0xA1`), `LCTRL`(`0xA2`), `RCTRL`(`0xA3`), `LALT`(`0xA4`), `RALT`(`0xA5`). 기존 `SHIFT`/`CTRL`/`ALT`는 하위 호환 별칭으로 유지합니다.
- **Win32 스캔코드 & 확장키 매핑 (`win32_io.rs`):** `fallback_scan_code()`와 `is_extended_key()`(`RCTRL`, `RALT`, `NUMPAD_DIV`, `INSERT`, `DELETE`, `HOME`, `END`, `PAGE_UP`, `PAGE_DOWN`, 방향키)를 신규 키 전체에 맞게 확장합니다.
- **조합키(Chord) 지원:** `"CTRL+S"`, `"SHIFT+D"` 형식을 파싱해 `modifier_down → (12~35ms stagger) → main_key_down → dwell → main_key_up → (10~28ms stagger) → modifier_up` 순으로 인간형 시차를 두고 전송합니다.
- **Python 스키마 동기화:** `adaptive_runner/config.py`의 `_SPECIAL_KEY_CODES`와 `normalize_key_name()`을 동일 도메인으로 맞춰 계약 테스트 정합성을 유지합니다.

## 2. 키보드 물리 좌표 및 손/손가락 생체역학 모델 (`motor.rs`)

### 2.1 전체 ANSI 104키 물리 좌표 테이블 (단위: `1u = 19.05mm`)
기존 16개 키만 정의된 `qwerty_coords()`를 전체 104키 좌표 구조체로 교체합니다.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandZone {
    LeftHand,    // ESC, 1-5, Q-T, A-G, Z-B, LShift/LCtrl/LAlt, Tab, Caps
    RightHand,   // 6-0, Y-P, H-', N-/, RShift/RCtrl/RAlt, Enter, Backspace, Nav, Arrows, Numpad
    EitherThumb, // SPACE
}

#[derive(Debug, Clone, Copy)]
pub struct PhysicalKeySpec {
    pub x_u: f64,       // 좌상단(ESC) 기준 가로 위치 (1u = 19.05mm)
    pub y_u: f64,       // 세로 행 위치 (F열=-1.25, 숫자열=0.0, Q열=1.0, A열=2.0, Z열=3.0, Space열=4.0)
    pub width_u: f64,   // 키 너비 (일반=1.0, Tab=1.5, LShift=2.25, Space=6.25 등)
    pub hand: HandZone,
    pub finger_id: u8,  // 0..=9 (왼새끼~오른새끼)
}
```

- **물리 거리 계산:** 두 키의 중심 `(x_u + width_u * 0.5, y_u)` 간 유클리드 거리(mm 환산: `dist_u * 19.05`)를 사용해 모든 지원 키에서 B5(물리 거리–이동 시간 상관)가 정확히 작동하도록 합니다.

### 2.2 손가락·양손 교대 및 키보드↔마우스 손 전환 페널티
- **같은 손가락 연속 이동(`same_finger`):** 동일 `finger_id`로 서로 다른 키를 누를 때 이동 시간 계수 상향(`1.18~1.32x`), 롤오버 금지(`rollover_ms = 0`).
- **양손 교대(`LeftHand ↔ RightHand`):** 이동 시간 계수 단축(`0.82~0.92x`), 자연스러운 키 롤오버 허용.
- **오른손 키보드 ↔ 마우스 전환 지연(`hand_transfer_ms`):**
  - 직전 입력이 **오른손 키**(방향키, 넘패드, `ENTER`, `Y–P`, `H–L` 등)였는데 다음 동작이 **마우스 이동/클릭**이거나 그 반대인 경우, 손 전환 시간(`lognormal(240ms, 55ms)`)을 자동 반영합니다.
  - **왼손 키**(`WASD`, `Q/E/R`, `1–5`, `LSHIFT`, `SPACE`)와 마우스 조작 사이는 동시 조작이 가능하므로 전환 페널티를 `0ms`로 처리합니다.

## 3. 마우스 물리 좌표계 및 Fitts's Law 운동학 (`win32_io.rs`, `motor.rs`)

### 3.1 좌표계 정규화 & 대상 창 경계 잠금 (`win32_io.rs`)

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "space", rename_all = "snake_case")]
pub enum PointerTarget {
    WindowNormalized { u: f64, v: f64, target_width_px: f64 },
    WindowClient { x: i32, y: i32, target_width_px: f64 },
    Relative { dx: i32, dy: i32, target_width_px: f64 },
}
```

- **Win32 좌표 변환 및 DPI 보정:** `GetClientRect` + `ClientToScreen`으로 대상 창의 화면 영역을 조회하고 `GetCursorPos`로 현재 커서 위치를 읽어 목표까지 필요한 `(target_dx, target_dy)`를 계산합니다. HiDPI(125%/150%/200%) 스케일(`dpi / 96.0`)을 반영해 물리 이동 거리를 보정합니다.
- **Fail-Closed 경계 검사:** 계산된 최종 목표 화면 좌표가 인가된 대상 창의 클라이언트 영역 밖이면 즉시 `Err(IoError::OutOfTargetBounds)`로 차단합니다.

### 3.2 Fitts's Law 자동 이동 시간 & 물리 궤적 고도화 (`motor.rs`)
- 고정 `duration_ms` 대신 목표 거리 $A$와 목표 폭 $W$로부터 인간형 이동 시간을 산출하는 `plan_mouse_movement(dx, dy, target_width_px, dpi)`를 추가합니다.
- 장거리 오버슈트($A > 250\text{px}$) 2–5% + 미세 보정 포함, 최종 정수 `(dx, dy)` 합은 1px 오차 없이 일치.
- 마우스 클릭 시 `mousedown → lognormal(72ms, 18ms) → mouseup` dwell 적용.

## 4. USB HID 하드웨어 어댑터 & 시리얼 프로토콜 (`hid_bridge.rs`, `hid_usage.rs`)
- 전송 계층: USB CDC-ACM 시리얼 + COBS 프레이밍(`0x00` 종단) + CRC-16/CCITT
- OpCode: `0x01 PING`, `0x10 KEY_DOWN` (`max_hold_ms` 워치독), `0x11 KEY_UP`, `0x20 MOUSE_REL`, `0xFF EMERGENCY_RELEASE_ALL`
- `hid_usage.rs`: ANSI 104키 → USB HID Usage Page `0x07` + 수식키 비트마스크 1:1 매핑
- Fail-Closed: CRC 불일치/타임아웃(`>50ms`)/포트 끊김 시 `IoError::HardwareLinkLost` + `ControlAuthority::fail_closed()` + `CircuitBreaker::trip()`

## 5. Windows Raw Input `hDevice` 장치 분리 & UI 연동 (`raw_input_guard.rs`)
- `GetRawInputDeviceList` + `GetRawInputDeviceInfoW(RIDI_DEVICENAME)`로 HID 어댑터 `hDevice` 핸들 집합(`adapter_handles`) 등록 (비어 있거나 모호하면 `Err(IoError::DeviceAttributionUnavailable)`)
- `WM_INPUT` + `RIDEV_INPUTSINK`: `adapter_handles` 일치 시 자기 출력 무시, 그 외 물리 장치 입력 시 즉시 `rt.process_human_input(vk, now_seconds())` + `EMERGENCY_RELEASE_ALL`
- UI `Adapters & Observers` 타일 상태 반영 (`AdapterStrip.tsx` 등)

## 6. v2.1 리뷰 잔여 경미 개선 2건 동시 반영
1. `SafetyGate::Halt` 시 `self.set_hook_armed(false)`와 `self.breaker.trip(detail)` 함께 호출 (`runner.rs`)
2. 비-Windows `native-io` 컨트롤러(`CrossPlatformEnigoController::new()`)를 `run_loop()` 진입 시 1회 초기화해 재사용 (`runner.rs`)

## 7. 통합 회귀 테스트 & 완료 검증 게이트
- `rules.rs`/`hid_usage.rs`, `motor.rs`, `win32_io.rs`, `hid_bridge.rs`/`raw_input_guard.rs`, `runner.rs` 전수 테스트 (MockSerialTransport 사용, 실제 OS 입력 주입 금지)
- 검증 명령 7종 실행 후 `harness/build-log.md` 기록 (커밋/푸시 금지)
