import type { FormEvent, RefObject } from "react";
import { Check, KeyRound, Send } from "lucide-react";
import type { AssistantStatus } from "../ipc/client";
import { formatRuleLabel } from "./RuleEditorModal";
import type { ChatItem } from "./types";

interface AssistantDrawerProps {
  apiKeyDraft: string;
  assistantStatus: AssistantStatus;
  chatBusy: boolean;
  chatInput: string;
  chatEndRef: RefObject<HTMLDivElement>;
  messages: ChatItem[];
  onApiKeyDraftChange: (value: string) => void;
  onApplyProposal: (messageId: string) => void;
  onCancelProposal: (messageId: string) => void;
  onChatInputChange: (value: string) => void;
  onModelChange: (model: string) => void;
  onSaveApiKey: (event: FormEvent<HTMLFormElement>) => void;
  onSendChat: (event: FormEvent<HTMLFormElement>) => void;
  onToggleSettings: () => void;
  showAiSettings: boolean;
}

export function AssistantDrawer({
  apiKeyDraft,
  assistantStatus,
  chatBusy,
  chatInput,
  chatEndRef,
  messages,
  onApiKeyDraftChange,
  onApplyProposal,
  onCancelProposal,
  onChatInputChange,
  onModelChange,
  onSaveApiKey,
  onSendChat,
  onToggleSettings,
  showAiSettings,
}: AssistantDrawerProps) {
  return (
    <aside className="w-80 flex flex-col bg-[#0C0C0E] shrink-0">
      <div className="h-12 px-4 border-b border-zinc-800/90 flex items-center justify-between gap-2">
        <div className="flex items-center gap-2 min-w-0">
          <span className="text-xs font-semibold text-zinc-200">Assistant</span>
          <span
            className={`inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-[10px] border ${
              assistantStatus.has_api_key
                ? "border-emerald-800/60 text-emerald-400 bg-emerald-950/30"
                : "border-zinc-800 text-zinc-500 bg-zinc-900"
            }`}
          >
            {assistantStatus.has_api_key ? assistantStatus.selected_model : "offline"}
          </span>
        </div>
        <button
          type="button"
          onClick={onToggleSettings}
          className="w-7 h-7 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-400 hover:text-white flex items-center justify-center transition"
          title="API 키 및 모델 설정"
        >
          <KeyRound className="w-3.5 h-3.5" />
        </button>
      </div>

      {showAiSettings && (
        <div className="p-3.5 border-b border-zinc-800/90 bg-[#111114] flex flex-col gap-2.5 text-xs">
          <div className="flex items-center justify-between text-[11px] text-zinc-400">
            <span>CoArena API Key ({assistantStatus.key_source})</span>
            <span className={assistantStatus.has_api_key ? "text-emerald-400" : "text-amber-400"}>
              {assistantStatus.has_api_key ? "연결됨" : "미설정"}
            </span>
          </div>
          <select
            value={assistantStatus.selected_model}
            onChange={(event) => onModelChange(event.target.value)}
            className="h-8 px-2.5 rounded-lg bg-zinc-900 border border-zinc-800 text-xs text-zinc-200"
          >
            {assistantStatus.available_models.map((model) => (
              <option key={model} value={model}>
                {model}
              </option>
            ))}
          </select>
          <form onSubmit={onSaveApiKey} className="flex gap-1.5">
            <input
              type="password"
              value={apiKeyDraft}
              onChange={(event) => onApiKeyDraftChange(event.target.value)}
              placeholder="coa_... (빈 값 저장 시 삭제)"
              className="flex-1 h-8 px-2.5 rounded-lg bg-zinc-900 border border-zinc-800 text-xs text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-zinc-600"
            />
            <button
              type="submit"
              className="h-8 px-3 rounded-lg bg-white text-black hover:bg-zinc-200 text-xs font-semibold flex items-center gap-1"
            >
              <Check className="w-3 h-3" />
              저장
            </button>
          </form>
        </div>
      )}

      <div className="flex-1 overflow-y-auto p-4 flex flex-col gap-3">
        {messages.map((msg) => (
          <div
            key={msg.id}
            className={`rounded-xl border px-3.5 py-2.5 text-xs leading-relaxed ${
              msg.role === "user"
                ? "self-end bg-zinc-800 border-zinc-700 text-white max-w-[85%]"
                : "self-start bg-[#141417] border-zinc-800 text-zinc-300 w-full"
            }`}
          >
            <p>{msg.text}</p>
            {msg.proposal &&
              (() => {
                const p = msg.proposal;
                const removalLabels = [
                  ...(p.remove_rule_keys ?? []).map((k) => `키 ${k.toUpperCase()}`),
                  ...(p.remove_state_vars ?? []).map((v) => `변수 ${v}`),
                  ...(p.remove_timer_pools ?? []).map((id) => `풀 ${id}`),
                  ...(p.remove_reaction_windows ?? []).map((id) => `반응창 ${id}`),
                  ...(p.remove_behavior_rules ?? []).map((id) => `규칙 ${id}`),
                ];
                const totalChanges =
                  (p.proposed_rules?.length ?? 0) +
                  (p.proposed_behavior_rules?.length ?? 0) +
                  removalLabels.length;
                const hasAnyChange =
                  totalChanges > 0 ||
                  (p.proposed_state_vars?.length ?? 0) > 0 ||
                  (p.proposed_timer_pools?.length ?? 0) > 0 ||
                  (p.proposed_reaction_windows?.length ?? 0) > 0;
                if (!hasAnyChange) return null;
                return (
                <div className="mt-2.5 pt-2.5 border-t border-zinc-800 flex flex-col gap-2">
                  <div className="flex flex-col gap-1">
                    {(p.proposed_rules ?? []).map((rule, ruleIndex) => (
                      <div
                        key={ruleIndex}
                        className="text-[11px] font-mono text-zinc-100 bg-zinc-900/90 border border-zinc-800 rounded px-2 py-1"
                      >
                        + {formatRuleLabel(rule)}
                      </div>
                    ))}
                    {((p.proposed_behavior_rules?.length ?? 0) > 0 ||
                      (p.proposed_state_vars?.length ?? 0) > 0 ||
                      (p.proposed_timer_pools?.length ?? 0) > 0 ||
                      (p.proposed_reaction_windows?.length ?? 0) > 0) && (
                      <div className="text-[11px] font-mono text-emerald-300 bg-zinc-900/90 border border-zinc-800 rounded px-2 py-1">
                        상태 규칙 {p.proposed_behavior_rules?.length ?? 0}개 · 변수{" "}
                        {p.proposed_state_vars?.length ?? 0} · 타이머 풀{" "}
                        {p.proposed_timer_pools?.length ?? 0} · 반응창{" "}
                        {p.proposed_reaction_windows?.length ?? 0}
                      </div>
                    )}
                    {removalLabels.length > 0 && (
                      <div className="text-[11px] font-mono text-rose-300 bg-rose-950/30 border border-rose-900/60 rounded px-2 py-1">
                        - 제거: {removalLabels.join(", ")}
                      </div>
                    )}
                  </div>
                  {!p.resolved ? (
                    <div className="flex gap-2">
                      <button
                        type="button"
                        onClick={() => onApplyProposal(msg.id)}
                        className="flex-1 h-7 rounded-lg bg-white text-black hover:bg-zinc-200 text-xs font-semibold transition"
                      >
                        {totalChanges > 1 ? `Apply All (${totalChanges})` : "Apply"}
                      </button>
                      <button
                        type="button"
                        onClick={() => onCancelProposal(msg.id)}
                        className="flex-1 h-7 rounded-lg border border-zinc-700 text-zinc-300 hover:bg-zinc-900 text-xs font-medium transition"
                      >
                        Cancel
                      </button>
                    </div>
                  ) : (
                    <span className="text-[11px] text-zinc-500">
                      {p.resolved === "applied" ? "적용됨" : "취소됨"}
                    </span>
                  )}
                </div>
                );
              })()}
          </div>
        ))}
        <div ref={chatEndRef} />
      </div>

      <form onSubmit={onSendChat} className="p-3 border-t border-zinc-800/90 flex gap-2">
        <input
          value={chatInput}
          onChange={(event) => onChatInputChange(event.target.value)}
          disabled={chatBusy}
          placeholder={chatBusy ? "분석 중..." : "Type a message..."}
          className="flex-1 h-9 px-3 rounded-lg bg-[#111113] border border-zinc-800 text-xs text-zinc-100 placeholder:text-zinc-600 focus:outline-none focus:border-zinc-600 disabled:opacity-50"
        />
        <button
          type="submit"
          disabled={chatBusy}
          className="w-9 h-9 rounded-lg border border-zinc-800 hover:border-zinc-600 text-zinc-300 flex items-center justify-center disabled:opacity-40 transition"
        >
          <Send className="w-3.5 h-3.5" />
        </button>
      </form>
    </aside>
  );
}
