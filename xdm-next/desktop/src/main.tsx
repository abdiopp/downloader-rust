import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";

// Until the settings have loaded, so the window doesn't open in the wrong one.
document.documentElement.dataset.theme =
  localStorage.getItem("theme") ?? (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);
