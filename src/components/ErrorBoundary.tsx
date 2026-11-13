/**
 * A rendering error never leaves a blank window: the app (or the part that failed) shows what
 * went wrong, with Reload and Copy details. Wraps the whole app in `main.tsx`.
 */
import { Component, type ErrorInfo, type ReactNode } from "react";

interface State {
  error: Error | null;
  stack: string | null;
}

export class ErrorBoundary extends Component<{ children: ReactNode }, State> {
  state: State = { error: null, stack: null };

  static getDerivedStateFromError(error: unknown): State {
    return { error: error instanceof Error ? error : new Error(String(error)), stack: null };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    console.error("Reviewer failed to render", error, info.componentStack);
    this.setState({ stack: info.componentStack ?? null });
  }

  render() {
    const { error, stack } = this.state;
    if (!error) return this.props.children;
    const details = [
      `${error.name}: ${error.message}`,
      error.stack ?? "",
      stack ? `Components:${stack}` : "",
    ]
      .filter(Boolean)
      .join("\n\n");
    return (
      <div className="flex h-full flex-col items-center justify-center gap-4 bg-window p-8 text-fg">
        <div data-tauri-drag-region className="fixed inset-x-0 top-0 h-11" />
        <h1 className="text-lg font-semibold">Something went wrong while drawing Reviewer</h1>
        <p className="max-w-xl text-center text-sm text-muted">
          Your reviews, drafts and data are safe on this Mac. Reload to try again; if it happens
          again, the details below say where it broke.
        </p>
        <div className="flex gap-2">
          <button
            type="button"
            className="h-7 rounded-md bg-accent px-3 text-sm font-medium text-on-accent hover:bg-accent/90"
            onClick={() => window.location.reload()}
          >
            Reload
          </button>
          <button
            type="button"
            className="h-7 rounded-md border border-separator bg-raised px-3 text-sm font-medium hover:bg-surface"
            onClick={() => void navigator.clipboard?.writeText(details).catch(() => {})}
          >
            Copy details
          </button>
        </div>
        <pre className="selectable max-h-[50vh] w-full max-w-4xl overflow-auto rounded-lg border border-separator bg-surface p-3 font-mono text-xs text-muted">
          {details}
        </pre>
      </div>
    );
  }
}
