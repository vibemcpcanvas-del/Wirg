import type { Dispatch, FormEvent, SetStateAction } from "react";
import { X } from "lucide-react";
import type {
  BehaviorEffect,
  BehaviorRule,
  InputRule,
  Project,
  ReactionWindowDef,
  StateVarDef,
  TimerPoolDef,
} from "../ipc/client";

export type ManualRuleKind = "periodic" | "cycle" | "pool" | "gate";
export type ManualPoolPolicy = "refresh_oldest" | "relocate_keep_expiry";
export type PrimitiveKind = "state_vars" | "timer_pools" | "reaction_windows" | "behavior_rules";

export function formatRuleLabel(rule: InputRule): string {
  const keys = rule.keys.join(", ").toUpperCase();
  const timing = rule.refresh_interval_seconds
    ? `every ${rule.refresh_interval_seconds}s`
    : `min ${rule.minimum_interval_seconds ?? 0}s`;
  return `${keys} · ${timing}`;
}

export function formatBehaviorRuleLabel(rule: BehaviorRule): string {
  const trig =
    rule.trigger.kind === "on_key"
      ? `ON ${rule.trigger.key.toUpperCase()}`
      : rule.trigger.kind === "on_interval"
      ? `EVERY ${rule.trigger.seconds}s`
      : rule.trigger.kind === "on_timer_expire"
      ? `EXPIRE ${rule.trigger.pool_id}`
      : `SIG ${rule.trigger.signal}`;
  const eff = (rule.effects ?? [])
    .map((e: BehaviorEffect) => {
      if (e.kind === "cycle_var") return `Cycle(${e.var} ${e.min}..${e.max})`;
      if (e.kind === "trigger_pool") return `Pool(${e.pool_id}${e.key_by_var ? `@${e.key_by_var}` : ""})`;
      if (e.kind === "cancel_window") return `Cancel(${e.window_id})`;
      if (e.kind === "open_window") return `Open(${e.window_id})`;
      if (e.kind === "dispatch_keys") return `Key(${e.keys.join("+").toUpperCase()})`;
      if (e.kind === "dispatch_random_key") return `Random(${e.keys.join("/").toUpperCase()})`;
      return e.kind;
    })
    .join(", ");
  return eff ? `${trig} → ${eff}` : trig;
}

interface RuleEditorModalProps {
  activeProject: Project | undefined;
  errorText: string | null;
  manualKey: string;
  manualParamA: string;
  manualParamB: string;
  manualPoolPolicy: ManualPoolPolicy;
  manualRefresh: string;
  manualRuleKind: ManualRuleKind;
  onAddManualRule: (event: FormEvent<HTMLFormElement>) => void;
  onRemovePrimitive: (kind: PrimitiveKind, index: number) => void;
  onRemoveRule: (index: number) => void;
  setManualKey: Dispatch<SetStateAction<string>>;
  setManualParamA: Dispatch<SetStateAction<string>>;
  setManualParamB: Dispatch<SetStateAction<string>>;
  setManualPoolPolicy: Dispatch<SetStateAction<ManualPoolPolicy>>;
  setManualRefresh: Dispatch<SetStateAction<string>>;
  setManualRuleKind: Dispatch<SetStateAction<ManualRuleKind>>;
  setShowAddRule: Dispatch<SetStateAction<boolean>>;
  showAddRule: boolean;
}

export function RuleEditorModal({
  activeProject,
  errorText,
  manualKey,
  manualParamA,
  manualParamB,
  manualPoolPolicy,
  manualRefresh,
  manualRuleKind,
  onAddManualRule,
  onRemovePrimitive,
  onRemoveRule,
  setManualKey,
  setManualParamA,
  setManualParamB,
  setManualPoolPolicy,
  setManualRefresh,
  setManualRuleKind,
  setShowAddRule,
  showAddRule,
}: RuleEditorModalProps) {
  const stateVars: StateVarDef[] = activeProject?.keymap_data.state_vars ?? [];
  const timerPools: TimerPoolDef[] = activeProject?.keymap_data.timer_pools ?? [];
  const reactionWindows: ReactionWindowDef[] = activeProject?.keymap_data.reaction_windows ?? [];
  const behaviorRules: BehaviorRule[] = activeProject?.keymap_data.behavior_rules ?? [];

  function handleKindChange(kind: ManualRuleKind) {
    setManualRuleKind(kind);
    if (kind === "cycle") {
      setManualKey("UP");
      setManualParamA("pos");
      setManualParamB("3");
    } else if (kind === "pool") {
      setManualKey("d");
      setManualParamA("d_pool");
      setManualParamB("3");
      setManualRefresh("30");
    } else if (kind === "gate") {
      setManualParamA("breather");
      setManualParamB("a,d");
      setManualRefresh("5");
    } else {
      setManualKey("d");
      setManualRefresh("15");
    }
  }

  return (
    <section className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-xs font-medium text-zinc-300 mr-1">Behavior Rules</span>
        {(activeProject?.keymap_data.input_rules ?? []).map((rule, idx) => (
          <span
            key={`ir-${idx}`}
            className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-zinc-800 bg-zinc-900/90 text-xs text-zinc-200"
          >
            <span>{formatRuleLabel(rule)}</span>
            <button
              type="button"
              onClick={() => onRemoveRule(idx)}
              className="text-zinc-500 hover:text-rose-400 transition"
              title="규칙 삭제"
            >
              <X className="w-3 h-3" />
            </button>
          </span>
        ))}
        {stateVars.map((sv, idx) => (
          <span
            key={`sv-${idx}`}
            className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-emerald-800/70 bg-emerald-950/40 text-xs text-emerald-200"
          >
            <span>{`VAR ${sv.name}=${sv.initial}`}</span>
            <button
              type="button"
              onClick={() => onRemovePrimitive("state_vars", idx)}
              className="text-emerald-400/70 hover:text-rose-400 transition"
              title="상태 변수 삭제"
            >
              <X className="w-3 h-3" />
            </button>
          </span>
        ))}
        {timerPools.map((tp, idx) => (
          <span
            key={`tp-${idx}`}
            className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-sky-800/70 bg-sky-950/40 text-xs text-sky-200"
          >
            <span>{`POOL ${tp.id} (${tp.duration_seconds}s × ${tp.max_slots} · ${
              tp.on_retrigger === "relocate_keep_expiry"
                ? "위치이전유지"
                : tp.on_full === "drop_oldest"
                ? "선입교체"
                : "선입갱신"
            })`}</span>
            <button
              type="button"
              onClick={() => onRemovePrimitive("timer_pools", idx)}
              className="text-sky-400/70 hover:text-rose-400 transition"
              title="타이머 풀 삭제"
            >
              <X className="w-3 h-3" />
            </button>
          </span>
        ))}
        {reactionWindows.map((rw, idx) => (
          <span
            key={`rw-${idx}`}
            className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-amber-800/70 bg-amber-950/40 text-xs text-amber-200"
          >
            <span>{`GATE ${rw.id} (${rw.duration_seconds}s · ${rw.cancel_keys
              .map((k) => k.toUpperCase())
              .join("/")})`}</span>
            <button
              type="button"
              onClick={() => onRemovePrimitive("reaction_windows", idx)}
              className="text-amber-400/70 hover:text-rose-400 transition"
              title="반응창 삭제"
            >
              <X className="w-3 h-3" />
            </button>
          </span>
        ))}
        {behaviorRules.map((br, idx) => (
          <span
            key={`br-${idx}`}
            className="inline-flex items-center gap-1.5 px-3 py-1 rounded-full border border-violet-800/70 bg-violet-950/40 text-xs text-violet-200"
          >
            <span>{formatBehaviorRuleLabel(br)}</span>
            <button
              type="button"
              onClick={() => onRemovePrimitive("behavior_rules", idx)}
              className="text-violet-400/70 hover:text-rose-400 transition"
              title="상태 규칙 삭제"
            >
              <X className="w-3 h-3" />
            </button>
          </span>
        ))}
        <button
          type="button"
          onClick={() => setShowAddRule((value) => !value)}
          className="px-2.5 py-1 rounded-full border border-dashed border-zinc-700 hover:border-zinc-500 text-[11px] text-zinc-400 hover:text-white transition"
        >
          + Rule
        </button>
        {errorText && <span className="text-xs text-amber-400">{errorText}</span>}
      </div>

      {showAddRule && (
        <form
          onSubmit={onAddManualRule}
          className="flex flex-wrap items-center gap-2 p-2.5 rounded-xl border border-zinc-800 bg-[#111113] w-fit"
        >
          <select
            value={manualRuleKind}
            onChange={(event) => handleKindChange(event.target.value as ManualRuleKind)}
            className="h-7 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
          >
            <option value="periodic">주기 키 입력</option>
            <option value="cycle">상태 순환 (Cycle)</option>
            <option value="pool">타이머 풀 (Pool)</option>
            <option value="gate">반응창 (Gate)</option>
          </select>
          {manualRuleKind !== "gate" && (
            <input
              value={manualKey}
              onChange={(event) => setManualKey(event.target.value)}
              placeholder="Key (예: d, UP, 2)"
              className="h-7 w-24 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
            />
          )}
          {manualRuleKind !== "periodic" && (
            <>
              <input
                value={manualParamA}
                onChange={(event) => setManualParamA(event.target.value)}
                placeholder={manualRuleKind === "cycle" ? "변수명" : "ID"}
                className="h-7 w-24 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
              />
              <input
                value={manualParamB}
                onChange={(event) => setManualParamB(event.target.value)}
                placeholder={
                  manualRuleKind === "cycle"
                    ? "최대값"
                    : manualRuleKind === "pool"
                    ? "슬롯수"
                    : "취소키(a,d)"
                }
                className="h-7 w-20 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
              />
            </>
          )}
          {manualRuleKind !== "cycle" && (
            <>
              <input
                type="number"
                step="any"
                min="0.1"
                value={manualRefresh}
                onChange={(event) => setManualRefresh(event.target.value)}
                className="h-7 w-16 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
              />
              <span className="text-xs text-zinc-500">초</span>
            </>
          )}
          {manualRuleKind === "pool" && (
            <select
              value={manualPoolPolicy}
              onChange={(event) => setManualPoolPolicy(event.target.value as ManualPoolPolicy)}
              className="h-7 px-2 rounded bg-zinc-900 border border-zinc-700 text-xs text-zinc-100"
            >
              <option value="refresh_oldest">선입 갱신</option>
              <option value="relocate_keep_expiry">위치 이전(만료 유지)</option>
            </select>
          )}
          <button
            type="submit"
            className="h-7 px-3 rounded bg-white text-black text-xs font-semibold hover:bg-zinc-200"
          >
            추가
          </button>
        </form>
      )}
    </section>
  );
}
