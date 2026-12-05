import { mount } from "svelte";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App.svelte";
import TrayPanel from "./screens/TrayPanel.svelte";
import { applyTheme, storedTheme } from "./lib/theme";
import "./app.css";

// Apply the last known theme before the first paint: settings load asynchronously
// and a dark flash on every launch would be worse than a slightly stale choice.
applyTheme(storedTheme());

const isTray = getCurrentWindow().label === "tray";
if (isTray) document.documentElement.classList.add("tray-window");

const target = document.getElementById("app")!;
const app = isTray ? mount(TrayPanel, { target }) : mount(App, { target });

export default app;
