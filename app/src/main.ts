import { mount } from "svelte";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App.svelte";
import TrayPanel from "./screens/TrayPanel.svelte";
import "./app.css";

const isTray = getCurrentWindow().label === "tray";
if (isTray) document.documentElement.classList.add("tray-window");

const target = document.getElementById("app")!;
const app = isTray ? mount(TrayPanel, { target }) : mount(App, { target });

export default app;
