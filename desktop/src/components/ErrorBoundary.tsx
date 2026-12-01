import React from "react";

interface ErrorBoundaryState {
  hasError: boolean;
  errorMessage: string;
}

export class ErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { hasError: false, errorMessage: "" };
  }

  static getDerivedStateFromError(error: unknown): ErrorBoundaryState {
    const msg = error instanceof Error ? error.message : String(error);
    return { hasError: true, errorMessage: msg };
  }

  componentDidCatch(error: unknown) {
    console.error("[AdaptiveRunner ErrorBoundary]", error);
  }

  render() {
    if (this.state.hasError) {
      return (
        <div className="h-screen w-screen bg-[#0A0A0B] text-zinc-100 flex items-center justify-center p-6">
          <div className="max-w-lg w-full rounded-xl border border-rose-800/70 bg-zinc-950 p-6 flex flex-col gap-4">
            <div className="text-sm font-semibold text-rose-300">
              UI 렌더링 오류가 발생했습니다 (Fail-Closed)
            </div>
            <pre className="text-xs text-zinc-300 bg-zinc-900/90 border border-zinc-800 rounded-lg p-3 overflow-x-auto whitespace-pre-wrap select-text">
              {this.state.errorMessage || "Unknown rendering error"}
            </pre>
            <div className="flex items-center justify-end gap-2">
              <button
                type="button"
                onClick={() => window.location.reload()}
                className="h-8 px-4 rounded-lg bg-white text-black text-xs font-semibold hover:bg-zinc-200 transition"
              >
                다시 불러오기
              </button>
            </div>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}
