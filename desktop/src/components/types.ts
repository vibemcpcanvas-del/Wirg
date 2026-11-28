import type {
  BehaviorRule,
  InputRule,
  ReactionWindowDef,
  StateVarDef,
  TimerPoolDef,
} from "../ipc/client";

export interface ChatProposal {
  rules: InputRule[];
  stateVars?: StateVarDef[];
  timerPools?: TimerPoolDef[];
  reactionWindows?: ReactionWindowDef[];
  behaviorRules?: BehaviorRule[];
  modelUsed: string;
  usedRemote: boolean;
  resolved?: "applied" | "cancelled";
}

export interface ChatItem {
  id: string;
  role: "user" | "assistant";
  text: string;
  proposal?: ChatProposal;
}
