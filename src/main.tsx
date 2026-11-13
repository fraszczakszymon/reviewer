import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { installContextMenuGuard } from "./components/contextMenuGuard";
import { installModifierTracking } from "./components/modifierKeys";
import "./index.css";

installContextMenuGuard();
installModifierTracking();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
