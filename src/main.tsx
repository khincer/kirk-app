import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./app/App";
import { selectApi } from "./shared/api/selectApi";
import { currentZone } from "./shared/time/zones";
import "./shared/styles/tokens.css";
import "./shared/styles/app.css";

const { api, source } = selectApi();
const env = { api, zone: currentZone, now: () => new Date() };

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App env={env} sampleData={source === "memory"} />
  </React.StrictMode>,
);
