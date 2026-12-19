import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./index.css";
import { readStoredLanguage, translate } from "./lib/i18n";

interface ErrorBoundaryState {
  error: Error | null;
}

class ErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { error: null };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch() {
    document.getElementById("boot-splash")?.remove();
  }

  render() {
    if (this.state.error) {
      const lang = readStoredLanguage();
      return (
        <div
          dir={lang === "ar" ? "rtl" : "ltr"}
          className="flex h-screen w-screen flex-col items-center justify-center bg-[#0b0e14] p-8 text-slate-200"
        >
          <div className="max-w-lg rounded-2xl border border-rose-500/30 bg-[#141926] p-6 space-y-3">
            <h1 className="text-base font-semibold text-rose-300">
              {translate(lang, "app.errorTitle")}
            </h1>
            <pre
              dir="ltr"
              className="overflow-auto rounded-lg bg-black/40 p-3 text-xs text-rose-200 whitespace-pre-wrap text-left"
            >
              {this.state.error.stack || this.state.error.message}
            </pre>
            <button
              onClick={() => window.location.reload()}
              className="db-press rounded-lg bg-indigo-600 hover:bg-indigo-500 px-4 py-2 text-xs font-semibold text-white cursor-pointer"
            >
              {translate(lang, "app.reload")}
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>
);
