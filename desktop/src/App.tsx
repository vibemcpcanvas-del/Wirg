import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface RuleDto {
  id: string;
  trigger: string;
  output: string;
  min_interval_ms: number;
  max_interval_ms: number;
}

interface ProposalDto {
  summary: string;
  rules: RuleDto[];
}

interface WindowDto {
  id: string;
  title: string;
  process_name: string;
}

interface MonitorSampleDto {
  timestamp_ms: number;
  interval_ms: number;
  hold_ms: number;
  cv_milli: number;
}

interface EngineSnapshotDto {
  state: string;
  target_kind: string;
  target_id: string | null;
  target_title: string;
  native_confirmed: boolean;
  waiting_for_focus: boolean;
  llm_configured: boolean;
  rules: RuleDto[];
  monitor_samples: MonitorSampleDto[];
}

const DEFAULT_SNAPSHOT: EngineSnapshotDto = {
  state: "Disarmed",
  target_kind: "sandbox",
  target_id: null,
  target_title: "Sandbox (Virtual)",
  native_confirmed: false,
  waiting_for_focus: false,
  llm_configured: false,
  rules: [],
  monitor_samples: [],
};

function MonitorGraph({ samples }: { samples: MonitorSampleDto[] }) {
  if (samples.length === 0) {
    return <p className="hint">실행 시 실시간 휴머니스틱 간격(ms)이 메모리에만 표시됩니다.</p>;
  }
  const width = 600;
  const height = 110;
  const maxVal = Math.max(...samples.map((s) => s.interval_ms), 200);
  const points = samples
    .map((s, i) => {
      const x = samples.length === 1 ? width / 2 : (i / (samples.length - 1)) * width;
      const y = height - (s.interval_ms / maxVal) * (height - 16) - 8;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");

  const latest = samples[samples.length - 1];
  return (
    <div>
      <svg viewBox={`0 0 ${width} ${height}`} width="100%" height="110">
        <polyline fill="none" stroke="#3b82f6" strokeWidth="2" points={points} />
      </svg>
      <div className="hint">
        최근 간격: {latest.interval_ms}ms · 홀드: {latest.hold_ms}ms · CV:{" "}
        {(latest.cv_milli / 1000).toFixed(3)} · 표본: {samples.length}
      </div>
    </div>
  );
}

export default function App() {
  const [snapshot, setSnapshot] = useState<EngineSnapshotDto>(DEFAULT_SNAPSHOT);
  const [windows, setWindows] = useState<WindowDto[]>([]);
  const [autoPause, setAutoPause] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [endpointUrl, setEndpointUrl] = useState("https://api.openai.com/v1/chat/completions");
  const [model, setModel] = useState("gpt-4o-mini");
  const [apiKey, setApiKey] = useState("");
  const [showLlmConfig, setShowLlmConfig] = useState(false);

  const [prompt, setPrompt] = useState("");
  const [proposal, setProposal] = useState<ProposalDto | null>(null);
  const [loadingAi, setLoadingAi] = useState(false);

  const refreshSnapshot = useCallback(async () => {
    try {
      const next = await invoke<EngineSnapshotDto>("get_snapshot");
      setSnapshot(next);
    } catch {
      // Browser preview without Tauri runtime stays on default snapshot.
    }
  }, []);

  const refreshWindows = useCallback(async () => {
    try {
      const list = await invoke<WindowDto[]>("list_windows");
      setWindows(list);
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    void refreshSnapshot();
    const timer = window.setInterval(() => {
      void refreshSnapshot();
    }, 500);
    return () => window.clearInterval(timer);
  }, [refreshSnapshot]);

  const handleTargetChange = async (value: string) => {
    setError(null);
    try {
      if (value === "sandbox") {
        setSnapshot(
          await invoke<EngineSnapshotDto>("select_target", {
            targetKind: "sandbox",
            windowId: null,
            windowTitle: null,
          }),
        );
      } else {
        const chosen = windows.find((w) => w.id === value);
        setSnapshot(
          await invoke<EngineSnapshotDto>("select_target", {
            targetKind: "native",
            windowId: value,
            windowTitle: chosen?.title ?? "Windows App",
          }),
        );
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const handleConfirmToggle = async (checked: boolean) => {
    setError(null);
    try {
      setSnapshot(await invoke<EngineSnapshotDto>("set_native_confirmed", { confirmed: checked }));
    } catch (e) {
      setError(String(e));
    }
  };

  const handleAutoPauseToggle = async (checked: boolean) => {
    setAutoPause(checked);
    try {
      await invoke("set_auto_pause_on_human", { enabled: checked });
    } catch (e) {
      setError(String(e));
    }
  };

  const handleSaveLlmConfig = async () => {
    setError(null);
    try {
      setSnapshot(
        await invoke<EngineSnapshotDto>("configure_llm", {
          endpointUrl,
          model,
          apiKey,
        }),
      );
      setShowLlmConfig(false);
    } catch (e) {
      setError(String(e));
    }
  };

  const handleRequestMapping = async () => {
    if (!prompt.trim()) return;
    setError(null);
    setLoadingAi(true);
    try {
      const result = await invoke<ProposalDto>("request_ai_mapping", { prompt });
      setProposal(result);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoadingAi(false);
    }
  };

  const handleApplyProposal = async () => {
    if (!proposal) return;
    setError(null);
    try {
      setSnapshot(await invoke<EngineSnapshotDto>("apply_mapping_proposal", { proposal }));
      setProposal(null);
    } catch (e) {
      setError(String(e));
    }
  };

  const handleToggleCaps = async () => {
    setError(null);
    try {
      setSnapshot(await invoke<EngineSnapshotDto>("toggle_caps_lock"));
    } catch (e) {
      setError(String(e));
    }
  };

  const handleEmergencyKill = async () => {
    setError(null);
    try {
      setSnapshot(await invoke<EngineSnapshotDto>("emergency_kill"));
    } catch (e) {
      setError(String(e));
    }
  };

  const handleMinimizeToTray = async () => {
    try {
      await invoke("minimize_to_tray");
    } catch (e) {
      setError(String(e));
    }
  };

  const badgeClass =
    snapshot.state === "Armed"
      ? snapshot.waiting_for_focus
        ? "badge warn"
        : "badge armed"
      : snapshot.state === "CircuitBroken"
        ? "badge danger"
        : "badge";

  const statusText =
    snapshot.state === "Armed" && snapshot.waiting_for_focus ? "포커스 대기 중" : snapshot.state;

  const selectedValue = snapshot.target_kind === "native" && snapshot.target_id ? snapshot.target_id : "sandbox";

  return (
    <div className="shell">
      <header className="ribbon">
        <span className="brand">Wirg v4.0</span>
        <span className={badgeClass}>{statusText}</span>

        <select
          aria-label="대상 창 선택"
          value={selectedValue}
          onChange={(e) => void handleTargetChange(e.target.value)}
        >
          <option value="sandbox">Sandbox (Virtual)</option>
          {windows.map((w) => (
            <option key={w.id} value={w.id}>
              {w.title}
            </option>
          ))}
        </select>

        <button type="button" onClick={() => void refreshWindows()}>
          창 새로고침
        </button>

        {snapshot.target_kind === "native" && (
          <label className="check-label">
            <input
              type="checkbox"
              checked={snapshot.native_confirmed}
              onChange={(e) => void handleConfirmToggle(e.target.checked)}
            />
            실행 확인
          </label>
        )}

        <label className="check-label">
          <input
            type="checkbox"
            checked={autoPause}
            onChange={(e) => void handleAutoPauseToggle(e.target.checked)}
          />
          수동 입력 시 자동 일시정지
        </label>

        <span className="spacer" />

        <button type="button" className="primary" onClick={() => void handleToggleCaps()}>
          CAPS_LOCK 실행/정지
        </button>
        <button type="button" className="danger" onClick={() => void handleEmergencyKill()}>
          PAUSE 긴급정지
        </button>
        <button type="button" onClick={() => void handleMinimizeToTray()}>
          트레이로 최소화
        </button>
      </header>

      {error && <div className="error-banner">{error}</div>}

      <main className="workspace">
        <div className="main-col">
          <section className="card" style={{ flex: 1 }}>
            <h2 className="section-title">활성 매핑 규칙 ({snapshot.rules.length})</h2>
            {snapshot.rules.length === 0 ? (
              <p className="hint">오른쪽 AI 매핑 창에서 자연어로 규칙을 요청하고 적용해 주세요.</p>
            ) : (
              <table>
                <thead>
                  <tr>
                    <th>ID</th>
                    <th>트리거</th>
                    <th>출력 키</th>
                    <th>간격 (ms)</th>
                  </tr>
                </thead>
                <tbody>
                  {snapshot.rules.map((r) => (
                    <tr key={r.id}>
                      <td>{r.id}</td>
                      <td>{r.trigger}</td>
                      <td>{r.output}</td>
                      <td>
                        {r.min_interval_ms} ~ {r.max_interval_ms}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </section>

          <section className="card">
            <h2 className="section-title">실시간 Monitor Graph (메모리 전용)</h2>
            <MonitorGraph samples={snapshot.monitor_samples} />
          </section>
        </div>

        <aside className="card">
          <div className="row">
            <h2 className="section-title">AI 매핑 어시스턴트</h2>
            <span className="spacer" />
            <button type="button" onClick={() => setShowLlmConfig((v) => !v)}>
              {snapshot.llm_configured ? "API 설정됨" : "API 설정"}
            </button>
          </div>

          {showLlmConfig && (
            <div className="proposal-box">
              <input
                value={endpointUrl}
                onChange={(e) => setEndpointUrl(e.target.value)}
                placeholder="Endpoint URL"
              />
              <input value={model} onChange={(e) => setModel(e.target.value)} placeholder="Model" />
              <input
                type="password"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder="API Key"
              />
              <button type="button" className="primary" onClick={() => void handleSaveLlmConfig()}>
                설정 저장
              </button>
            </div>
          )}

          <textarea
            rows={5}
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            placeholder="예: Q를 트리거로 W 키를 120~180ms 간격으로 눌러줘"
          />

          <button
            type="button"
            className="primary"
            disabled={loadingAi}
            onClick={() => void handleRequestMapping()}
          >
            {loadingAi ? "제안 생성 중..." : "AI 매핑 제안 요청"}
          </button>

          {proposal && (
            <div className="proposal-box">
              <strong>제안 요약: {proposal.summary}</strong>
              <span className="hint">규칙 {proposal.rules.length}건 (승인 전 미적용)</span>
              <div className="row">
                <button type="button" className="primary" onClick={() => void handleApplyProposal()}>
                  적용
                </button>
                <button type="button" onClick={() => setProposal(null)}>
                  취소
                </button>
              </div>
            </div>
          )}

          <span className="spacer" />
          <p className="hint">
            공식 흐름: AI 매핑 승인 → 대상 창 선택(+실행 확인) → 트레이 최소화 → 목표 창 포커스 →
            CAPS_LOCK 실행/정지 (긴급: PAUSE)
          </p>
        </aside>
      </main>
    </div>
  );
}
