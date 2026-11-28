# B1–B5 키스트로크 벤치마크 감사 보고서

**판정**

현재 B1–B5는 문서에 적힌 다섯 가지 독립 검정으로 구현되어 있지 않습니다. B1은 로그정규 적합 검정 대신 원자료 왜도를 계산하고, B4의 엔트로피 상한은 설정한 밴드보다 낮습니다. B5의 핵심 상관 지표 일부는 계산만 하고 판정에 반영하지 않습니다. 따라서 `human_likeness_score()`는 검증된 인간성 측정값이 아니라 임의 임계값을 합산한 휴리스틱입니다. 관련 코드는 [벤치마크 정의](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/harness/context/keystroke-benchmark-models.md), [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:55), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:274)에 있습니다.

**주요 결함**

1. **측정값과 실행값의 의미가 다릅니다.** `sample_key_timing()`은 `dwell`과 `flight`를 별도로 만들고 mutator는 `flight`만 벤치마크에 넣습니다. Win32 경로에서는 키를 누르고 dwell만큼 기다린 뒤 키를 놓습니다. runner는 그 후 `flight - rollover`만큼 기다립니다. 실제 runner 간격은 키 입력 처리와 rule 스케줄링까지 포함한 dispatch 시작 시각 간 차이입니다. 따라서 mutator가 평가하는 값과 실행 중 간격은 같은 측정량이 아닙니다. 문헌에서도 press-to-press, release-to-press 등 flight 정의가 구분됩니다. ([ietresearch.onlinelibrary.wiley.com](https://ietresearch.onlinelibrary.wiley.com/doi/full/10.1049/iet-bmt.2015.0101?utm_source=openai))

   `rollover_ms`는 키 이벤트를 겹쳐 보내지 않습니다. Win32 dispatch는 key-down, dwell 대기, key-up 순서로 끝난 다음 반환하고, runner가 후속 대기를 줄입니다. 따라서 지금 구현의 rollover는 중첩이 아니라 key-up 뒤의 대기시간 조정입니다. [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:260), [runner.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/runner.rs:763), [runner.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/runner.rs:877), [win32_io.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/win32_io.rs:599). Microsoft 문서도 `SendInput`이 입력 스트림에 이벤트를 순차 삽입한다고 설명합니다. ([learn.microsoft.com](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput?utm_source=openai))

   B1–B5 계산은 runner의 실제 telemetry에 적용되지 않습니다. `run_loop`는 일반 `analyze()`를 호출하며, 이는 350ms 고정 간격, 낮은 CV, 단일 action entropy 등을 확인합니다. 실제 간격은 loop 시작 시점끼리 측정합니다. B1–B5는 motor 내부의 생성 표본 평가와 테스트에서 사용됩니다. [runner.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/runner.rs:807), [runner.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/runner.rs:839).

2. **B1의 구현과 통계적 주장이 맞지 않습니다.** 문서는 `log(IKI)` 왜도와 로그정규 적합도(KS)를 설명하지만, `log_skewness()`는 값을 로그 변환하지 않고 원래 간격의 왜도를 계산합니다. 코드 주석도 이를 명시합니다. 왜도 하나로는 로그정규 분포 적합 여부를 판별할 수 없습니다. 로그정규 가정을 점검하려면 로그 간격의 정규성 검정을 포함한 적합도 평가가 필요합니다. 표본에서 정규분포의 평균과 분산을 추정한 뒤 표준 KS 임계값을 그대로 쓰면 검정 분포가 달라집니다. Lilliefors 보정이나 모수 재추정 부트스트랩이 필요한 이유입니다. Anderson–Darling도 명시된 연속분포와 독립 표본을 전제로 한 검정이므로, 이 시계열에 기본 임계값을 바로 적용할 수 없습니다. ([web.physics.utah.edu](https://web.physics.utah.edu/~belz/phys4730/lab18/1967_lilliefors_jasa.pdf?utm_source=openai))

   기본 mutator가 평가를 시작하는 표본 수는 후보를 포함해 9개입니다. N=8 정도의 왜도 추정은 불안정합니다. 정규 표본에 대한 표본 왜도의 근사 표준오차 `√(6/N)`은 N=8에서 약 0.87입니다. 임계값 0.15 주변 판정을 신뢰하기 어려운 크기입니다. [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:474), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:285).

3. **B2 임계값과 표본 조건이 문서와 구현에서 다릅니다.** 문서는 flight 표준편차 8ms, dwell 표준편차 5ms, N≥16을 제시합니다. 구현은 각각 5ms, 3ms를 쓰고 기본 최소 표본 수는 8입니다. 문서의 dwell 최소값 및 flight의 10ms 군집 비율 조건도 이 판정에는 없습니다. 반대로 점수는 분산이 커질수록 상한에 도달하고 큰 분산을 벌점 처리하지 않아, 과도한 변동도 높은 점수를 받을 수 있습니다. [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:67), [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:305).

4. **B3는 좁은 지연 범위의 ACF만 봅니다.** lag 2부터 최대 8까지만 검사하며 FFT나 periodogram은 없습니다. 짧은 반복주기 밖의 주기 성분, 변화하는 주기, rule별 반복 패턴을 포착하지 못할 수 있습니다. 임계값은 표본 수에 따른 불확실성이나 여러 lag를 동시에 검사하는 데 따른 오탐 보정을 반영하지 않습니다. 스펙트럼 분석도 창 함수와 잡음 기준을 고려해야 하며, periodogram의 봉우리만으로 주기성을 판정하면 안 됩니다. ([npg.copernicus.org](https://npg.copernicus.org/articles/25/145/2018/npg-25-145-2018.html?utm_source=openai))

5. **B4의 상한은 수학적으로 도달할 수 없습니다.** 구현은 16개 bin을 사용하므로 Shannon entropy의 최대값은 `log₂(16) = 4` bits입니다. 문서와 코드 주석의 상한 5.5 bits는 불가능한 기준이며, 이 상한 근처의 위험도는 탐지되지 않습니다. 또한 bin 경계는 관측된 최솟값과 최댓값에 따라 매 창 달라지는 동일 폭 구간입니다. 극단값 하나가 나머지 표본의 bin 배치까지 바꾸므로 점수가 불안정할 수 있습니다. 문서의 “adaptive bins” 정의와도 다릅니다. [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:506).

   action entropy는 nats 단위로 계산되지만 B1–B5 위험 margin이나 점수에 반영되지 않습니다. 현재 값은 key별 빈도만 집계하므로 digraph 전이 행렬이나 조건부 엔트로피를 검사하지 않습니다. B5도 문서에 적힌 digraph lag-1 상관을 계산하지 않습니다. [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:267).

6. **B5의 계산 결과 일부가 무시됩니다.** `b5_dwell_flight_corr`는 N≥12에서 계산되지만 margin, `danger_flags`, `all_human_band`, `human_likeness_score()`에 연결되지 않습니다. 실제 B5 margin은 QWERTY 거리와 flight 간 Spearman 상관뿐입니다. 최소 N=12와 서로 다른 거리 세 종류만으로는 상관의 불확실성을 평가하기 어렵고 신뢰구간도 없습니다. 좌표표가 제한된 키만 다루므로 지원하지 않는 키는 같은 기본 거리로 처리됩니다. [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:270), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:555).

7. **점수와 `all_human_band`는 데이터 부족을 성공처럼 표시할 수 있습니다.** N<8이면 margin 목록이 비어 있고 기본 `min_margin`은 1.0이어서 `all_human_band`가 true가 됩니다. B5를 계산할 데이터가 없을 때도 해당 점수 항목은 평균에서 빠집니다. 점수는 활성 항목 수에 따라 달라지고, breach 시 0.65를 곱하는 계수와 각 밴드의 가중치에는 보정 데이터 근거가 없습니다. B2는 상한 없는 분산을 높게 평가하고, 누락된 dwell-flight 상관이나 action entropy는 점수에 영향을 주지 않습니다. [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:55), [integrity.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/integrity.rs:356).

**Mutation 메타 시그니처**

`min_margin < 0.15`에서만 mutation 경로가 열립니다. 이 분기와 내부 metric별 분기 때문에 임계값 근처에서 조건부 분포가 달라집니다. 예를 들어 낮은 B1에서는 45% 확률의 큰 pause와 나머지의 비례 감소가 갈리고, 낮은 lag-1 ACF에서는 직전 flight를 0.38 비율로 섞습니다. 마지막 시도에는 별도의 110–450ms pause가 추가됩니다. 상태에 따라 달라지는 두꺼운 꼬리, 직전 값 의존성, pause burst가 새로운 시그니처가 될 수 있습니다. [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:300), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:312), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:335), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:361).

`clamp(22..480)`, `clamp(85..flight_cap)`, 정수 ms 반올림은 경계값에 표본을 쌓거나 이산적인 값의 흔적을 만들 수 있습니다. mutator는 최대 32개 이력에 후보 하나를 붙여 평가하므로 실제 평가 창은 최대 33개입니다. 4회 시도 중 `min_margin`만 개선되면 후보를 채택합니다. 그 과정에서 개별 benchmark margin은 악화될 수 있습니다. 추가로 calibration은 per-key 및 digraph 평균과 전역 표준편차를 저장합니다. dwell/flight의 경험적 공분산은 보존하지 않습니다. 생성 시 별도 난수와 tempo 상태가 일부 결합을 만들지만, 문서의 음의 상관 밴드를 보장하지 않습니다. [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:74), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:418).

`recent_flights_ms.len() < 8`에서는 변경 없이 반환합니다. 따라서 첫 8회 입력은 무변경이고, 9번째 후보부터 평가가 시작됩니다. B3/B4는 후보 포함 N≥10, B5는 N≥12에서야 margin에 들어갑니다. 테스트는 같은 motor 생성기와 같은 critic으로 만든 표본을 평가하므로, 독립적인 사람 표본에 대한 외부 검증 근거가 되지 않습니다. [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:285), [motor.rs](C:/Users/ROCmAdmin/tes/projects/adaptive_runner/desktop/src-tauri/src/motor.rs:626).

Windows 입력에는 timing feature 바깥의 provenance 신호도 있습니다. Microsoft 문서상 저수준 키보드 hook에서 `LLKHF_INJECTED`로 주입 이벤트를 식별할 수 있습니다. 따라서 B1–B5 점수만으로 입력 출처를 판정할 수 없습니다. ([learn.microsoft.com](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-kbdllhookstruct/?utm_source=openai))

**개선 및 검증 프로토콜**

1. **측정 계약을 먼저 고정합니다.** key-down과 key-up의 실제 시각을 기록하고 dwell, press-to-press, release-to-press를 별도 필드로 정의합니다. mutator 입력, runner telemetry, 보고서가 같은 정의를 쓰게 합니다. 실제 실행 검증은 가상 또는 mock controller를 사용합니다.

2. **B1을 적합도 검정으로 재정의합니다.** 로그 간격에 정규분포를 적합하고, 매 부트스트랩 반복마다 파라미터를 다시 추정해 KS/AD 통계량의 귀무분포를 구합니다. 관측 표본의 자기상관을 보존하는 block bootstrap이나 명시적 시계열 귀무모형을 사용하고, 최소 창 크기는 검정력 분석으로 정합니다. 왜도는 보조 기술통계로 남깁니다. ([web.physics.utah.edu](https://web.physics.utah.edu/~belz/phys4730/lab18/1967_lilliefors_jasa.pdf?utm_source=openai))

3. **B2–B4를 표본 크기와 추정 오차에 맞춥니다.** 문서와 코드의 임계값을 일치시키고 표준편차의 상한, clamp 경계 질량, dwell 최소 조건을 명시합니다. entropy는 고정 bin 경계와 가능한 최대 엔트로피를 기준으로 해석하며, action entropy의 단위도 일관되게 표시합니다. B3는 lag ACF와 사전 지정한 주파수 범위의 스펙트럼 검정을 병행하고, 여러 lag·주파수 검사에 대한 오탐률을 보정합니다. ([npg.copernicus.org](https://npg.copernicus.org/articles/25/145/2018/npg-25-145-2018.html?utm_source=openai))

4. **B5를 실제로 판정에 연결합니다.** 거리 상관과 dwell-flight 상관에 신뢰구간을 붙이고, key unigram entropy와 digraph 전이·조건부 timing 지표를 별도로 보고합니다. 키보드 배열 및 입력 장치별 층화를 둡니다. 키스트로크 연구의 데이터셋은 사용자·세션·작업 특성이 서로 다릅니다. CMU 자료는 고정 문자열 반복 데이터이고 Aalto 자료는 대규모 자유 입력 데이터이므로, 한 데이터셋의 밴드를 일반 기준으로 사용하지 않는 편이 타당합니다. ([cs.cmu.edu](https://www.cs.cmu.edu/~keystroke/?utm_source=openai))

5. **점수를 보정하고 데이터 부족을 별도 상태로 둡니다.** N 부족, 필수 feature 누락, 검정 불확실성을 `insufficient_data` 같은 명시적 상태로 반환합니다. 점수는 독립 사용자와 세션을 분리한 holdout 데이터에서만 보정하고, 점수와 함께 신뢰구간 및 측정 창 크기를 표시합니다. 현재 `all_human_band`는 활성된 몇몇 임계값을 통과했다는 뜻으로만 해석해야 합니다.

6. **검증은 생성기 자기평가에서 분리합니다.** 사람의 여러 세션, 키보드 배열, 고정·자유 입력을 포함한 레이블 데이터와 고정 주기·독립 난수·AR형·clamp가 있는 synthetic control을 비교합니다. 사용자 단위로 train/test를 분리하고, 세션 단위 holdout과 block bootstrap을 사용합니다. 임계값 바로 위·아래에서 점프하는지, 반복 주기가 있는지, clamp 경계에 표본이 몰리는지, rule별 주기와 전체 스트림 주기가 다른지 사전 정의한 검사로 확인합니다. 결과는 ROC/PR 및 false-positive/false-negative와 함께 보고하고, 단일 “human likeness” 숫자만으로 검증 완료를 선언하지 않습니다.

검토 범위는 요청하신 다섯 파일로 한정했습니다. 소스 파일은 수정하지 않았습니다.