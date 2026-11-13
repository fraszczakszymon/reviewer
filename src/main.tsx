import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { installContextMenuGuard } from "./components/contextMenuGuard";
import { installModifierTracking } from "./components/modifierKeys";
import "./index.css";

installContextMenuGuard();
installModifierTracking();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
