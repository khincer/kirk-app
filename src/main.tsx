import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./app/App";
import { selectApi } from "./shared/api/selectApi";
import { currentZone } from "./shared/time/zones";
// Latin subsets keep the bundle small; the Japanese labels only use Shippori Mincho 700.
import "@fontsource/shippori-mincho/latin-700.css";
import "@fontsource/shippori-mincho/latin-800.css";
import "@fontsource/shippori-mincho/japanese-700.css";
import "@fontsource/zen-kaku-gothic-new/latin-400.css";
import "@fontsource/zen-kaku-gothic-new/latin-500.css";
import "@fontsource/zen-kaku-gothic-new/latin-700.css";
import "./shared/styles/tokens.css";
import "./shared/styles/app.css";

const { api, source } = selectApi();
const env = { api, zone: currentZone, now: () => new Date() };

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App env={env} sampleData={source === "memory"} />
  </React.StrictMode>,
);
