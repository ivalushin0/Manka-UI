<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { store, type Screen } from "./lib/store.svelte";
  import Icon from "./lib/Icon.svelte";
  import Wizard from "./lib/Wizard.svelte";
  import SimpleHome from "./screens/SimpleHome.svelte";
  import Home from "./screens/Home.svelte";
  import Bypass from "./screens/Bypass.svelte";
  import Telegram from "./screens/Telegram.svelte";
  import Warp from "./screens/Warp.svelte";
  import Ai from "./screens/Ai.svelte";
  import Monitor from "./screens/Monitor.svelte";
  import SettingsScreen from "./screens/Settings.svelte";
  import Doctor from "./screens/Doctor.svelte";
  import type { AutoState, HostlistCheckProgress, HostlistCheckReport, Progress } from "./lib/types";
  import { api } from "./lib/api";
  import { applyTheme } from "./lib/theme";
  import { locale, t } from "./lib/i18n.svelte";

  const nav = $derived(
    (
      [
        { id: "home", label: t("nav.home"), icon: "home" },
        { id: "bypass", label: t("nav.bypass"), icon: "wand" },
        { id: "telegram", label: t("nav.telegram"), icon: "send" },
        { id: "ai", label: t("nav.ai"), icon: "sparkles" },
        { id: "warp", label: t("nav.warp"), icon: "cloud" },
        { id: "monitor", label: t("nav.monitor"), icon: "activity" },
        { id: "doctor", label: t("nav.doctor"), icon: "stethoscope" },
        { id: "settings", label: t("nav.settings"), icon: "sliders" },
      ] as { id: Screen; label: string; icon: string }[]
    ).filter((item) => {
      // A proxy button for an app the user does not have is only confusing.
      if (item.id === "telegram") return store.telegramInstalled;
      if (item.id === "warp") return store.warpInstalled;
      return true;
    }),
  );

  const appWindow = getCurrentWindow();
  let maximized = $state(false);
  let relaunching = $state(false);
  let sidebarCollapsed = $state(savedSidebarCollapsed());

  function savedSidebarCollapsed(): boolean {
    try {
      return localStorage.getItem("manka.sidebarCollapsed") === "1";
    } catch {
      return false;
    }
  }

  function toggleSidebar() {
    sidebarCollapsed = !sidebarCollapsed;
    try {
      localStorage.setItem("manka.sidebarCollapsed", sidebarCollapsed ? "1" : "0");
    } catch {
      /* storage may be disabled; the current session still toggles */
    }
  }

  // Settings load asynchronously; until then main.ts has already applied the
  // last known theme from localStorage, so there is no dark flash.
  $effect(() => {
    applyTheme(store.settings?.theme);
  });

  // Old tray entries, deep links and Home buttons still address the former
  // standalone screens. They now live inside the combined section or Settings.
  $effect(() => {
    if (store.screen === "auto" || store.screen === "strategies") {
      store.setBypassTab(store.screen);
      store.screen = "bypass";
    } else if (store.screen === "components" || store.screen === "logs") {
      store.settingsTab = store.screen;
      store.screen = "settings";
    }
  });

  function toggleTheme() {
    void store.saveSettings({ theme: store.settings?.theme === "light" ? "dark" : "light" });
  }

  function scrollSimpleTop() {
    document.querySelector(".main")?.scrollTo({ top: 0, behavior: "smooth" });
  }

  async function relaunch() {
    relaunching = true;
    try {
      await api.relaunchElevated();
    } catch (e) {
      store.fail(e);
      relaunching = false;
    }
  }

  async function minimize() {
    try {
      await appWindow.minimize();
    } catch {
      /* ignore a closing window */
    }
  }

  async function toggleMaximize() {
    try {
      await appWindow.toggleMaximize();
      maximized = await appWindow.isMaximized();
    } catch {
      /* ignore a closing window */
    }
  }

  async function close() {
    try {
      await appWindow.close();
    } catch {
      /* the backend may hide the window instead */
    }
  }

  onMount(() => {
    const offs: (() => void)[] = [];
    let lastFocusCheck = 0;

    void appWindow.isMaximized().then((v) => (maximized = v));
    const offResize = appWindow.onResized(() => {
      void appWindow.isMaximized().then((v) => (maximized = v));
    });

    function autoCheckConfigured() {
      const s = store.settings;
      if (!s?.update_repo?.trim() || !s.auto_update_check) return;
      const interval = Math.max(1, s.app_update_interval_hours || 24) * 3600_000;
      if (Date.now() - (s.last_app_update_check || 0) > interval) void store.checkAppUpdate(true);
    }

    function autoCheckNow() {
      const s = store.settings;
      if (!s?.update_repo?.trim() || !s.auto_update_check) return;
      lastFocusCheck = Date.now();
      void store.checkAppUpdate(true);
    }

    store.init().then(() => {
      const s = store.settings;
      if (!s) return;
      const interval = Math.max(1, s.update_interval_hours || 6) * 3600_000;
      if (Date.now() - (s.last_update_check || 0) > interval) {
        store.checkUpdates();
      }
      // Always look for a new app version at launch, regardless of the saved
      // interval: otherwise a release lands silently and the user never sees
      // the toast or the update card.
      autoCheckNow();
    });

    const statusTimer = window.setInterval(() => store.refreshStatus(), 3000);
    const updateTimer = window.setInterval(autoCheckConfigured, 15 * 60_000);
    const onFocus = () => {
      if (Date.now() - lastFocusCheck < 30 * 60_000) return;
      autoCheckNow();
    };
    window.addEventListener("focus", onFocus);
    (async () => {
      offs.push(
        await listen<Progress>("component-progress", (e) => store.onProgress(e.payload)),
        await listen<Progress>("store-progress", (e) => store.onProgress(e.payload)),
        await listen<AutoState>("auto-progress", (e) => store.onAuto(e.payload)),
        await listen<HostlistCheckProgress>("list-check-progress", (e) =>
          store.onListCheckProgress(e.payload),
        ),
        await listen<HostlistCheckReport>("list-check-done", (e) =>
          store.onListCheckDone(e.payload),
        ),
        await listen<{ done: number; total: number }>("ai-progress", (e) =>
          store.onAiProgress(e.payload),
        ),
        await listen<{ downloaded: number; total: number | null }>("app-update-progress", (e) =>
          store.onAppUpdateProgress(e.payload),
        ),
        await listen("components-changed", () => store.refresh()),
        await listen("store-changed", () => store.refresh()),
        await listen("status-changed", () => store.refresh()),
        await listen<import("./lib/types").WatchdogReport>("watchdog", (e) => store.onWatchdog(e.payload)),
        await listen<{ name: string; percent: number }>("watchdog-fixed", (e) => store.onWatchdogFixed(e.payload)),
        await listen("watchdog-failed", () => store.onWatchdogFailed()),
        await listen<{ name: string }>("watchdog-rollback", (e) => store.onWatchdogRolledBack(e.payload)),
        await listen<import("./lib/types").ListsReport>("lists-updated", (e) => store.onListsUpdated(e.payload)),
        await listen<string>("navigate", (e) => {
          const target = e.payload;
          if (target === "services" || target === "apps" || target === "auto" || target === "strategies") {
            store.setMode("advanced");
            store.openBypass(target);
            return;
          }
          const allowed: Screen[] = [
            "home",
            "bypass",
            "components",
            "telegram",
            "warp",
            "ai",
            "monitor",
            "doctor",
            "settings",
            "logs",
          ];
          const screen = target as Screen;
          if (!allowed.includes(screen)) return;
          if (screen === "components" || screen === "logs") {
            store.setMode("advanced");
            store.openSettings(screen === "logs" ? "system" : screen);
          } else if (screen === "home") {
            store.screen = "home";
          } else {
            store.setMode("advanced");
            store.screen = screen;
          }
        }),
      );
    })();
    return () => {
      window.clearInterval(statusTimer);
      window.clearInterval(updateTimer);
      window.removeEventListener("focus", onFocus);
      offResize.then((off) => off());
      offs.forEach((off) => off());
    };
  });
</script>

{#if store.loading}
  <div class="boot">
    <div class="brand-logo" style="width:64px;height:64px;font-size:32px;border-radius:20px">M</div>
    <div>
      <div style="font-weight:650;font-size:18px">Manka</div>
      <div class="dim small">{t("app.loading")}</div>
    </div>
  </div>
{:else}
  <div class="shell">
    <div class="titlebar" role="banner" data-tauri-drag-region ondblclick={() => toggleMaximize()}>
      <div class="title-brand" data-tauri-drag-region>
        <span class="brand-logo sm">M</span>
        <span class="brand-name">Manka</span>
        <span class="brand-tag">DPI bypass</span>
      </div>

      <div class="title-status" data-tauri-drag-region>
        <span class="dot" class:ok={store.engineRunning} class:warn={!store.engineRunning && store.settings?.enabled}></span>
        <span>{store.engineRunning ? t("app.bypassOn") : t("app.bypassOff")}</span>
      </div>

      <div class="mode-switch" role="group" aria-label={t("mode.simple")}>
        <button class:on={store.mode === "simple"} onclick={() => store.setMode("simple")}>
          {t("mode.simple")}
        </button>
        <button class:on={store.mode === "advanced"} onclick={() => store.setMode("advanced")}>
          {t("mode.advanced")}
        </button>
      </div>

      <button
        class="theme-toggle"
        onclick={toggleTheme}
        aria-label={t("settings.theme")}
        title={store.settings?.theme === "light" ? t("settings.themeDark") : t("settings.themeLight")}
      >
        <Icon name={store.settings?.theme === "light" ? "moon" : "sun"} size={16} />
      </button>

      <div class="window-controls">
        <button onclick={minimize} aria-label="Minimize" title="Minimize">
          <Icon name="minus" size={16} />
        </button>
        <button
          onclick={toggleMaximize}
          aria-label={maximized ? "Restore" : "Maximize"}
          title={maximized ? "Restore" : "Maximize"}
        >
          <Icon name={maximized ? "restore" : "maximize"} size={15} />
        </button>
        <button class="close" onclick={close} aria-label="Close" title="Close">
          <Icon name="x" size={16} />
        </button>
      </div>
    </div>

    <div class="app-body">
      {#if store.mode === "advanced"}
        <aside class="sidebar" class:collapsed={sidebarCollapsed}>
          <div class="sidebar-head">
            <button
              class="sidebar-toggle"
              onclick={toggleSidebar}
              aria-label={sidebarCollapsed ? t("nav.expandSidebar") : t("nav.collapseSidebar")}
              aria-expanded={!sidebarCollapsed}
              title={sidebarCollapsed ? t("nav.expandSidebar") : t("nav.collapseSidebar")}
            >
              <Icon name="panel-left" size={17} />
            </button>
          </div>
          <nav class="nav" aria-label={t("nav.sidebarAria")}>
            {#each nav as item (item.id)}
              <button
                class:active={store.screen === item.id || (item.id === "bypass" && (store.screen === "auto" || store.screen === "strategies"))}
                onclick={() => (item.id === "bypass" ? store.openBypass() : (store.screen = item.id))}
                aria-label={item.label}
                title={sidebarCollapsed ? item.label : undefined}
              >
                <span class="icon"><Icon name={item.icon} /></span>
                <span class="nav-label">{item.label}</span>
                {#if (item.id === "settings" || item.id === "home") && store.appUpdate}
                  <span class="nav-dot" title={t("app.updateAvailable", { version: store.appUpdate.version })}></span>
                {/if}
              </button>
            {/each}
          </nav>

          <div class="sidebar-foot">
            <div class="sidebar-status" title={store.engineRunning ? t("app.bypassOn") : t("app.bypassOff")}>
              <span class="dot" class:ok={store.engineRunning} class:warn={!store.engineRunning && store.settings?.enabled}></span>
              <span class="text">{store.engineRunning ? t("app.bypassOn") : t("app.bypassOff")}</span>
              <span class="mini">{t("app.bypassMini")}</span>
            </div>
            {#if store.telegramInstalled}
              <div class="sidebar-status" title={store.data?.proxy.running ? t("app.proxyPort", { port: store.settings?.tgws_port ?? "" }) : t("app.proxyOff")}>
                <span class="dot" class:ok={store.data?.proxy.running}></span>
                <span class="text">
                  {store.data?.proxy.running ? t("app.proxyPort", { port: store.settings?.tgws_port ?? "" }) : t("app.proxyOff")}
                </span>
                <span class="mini">TG</span>
              </div>
            {/if}
            <div class="text sidebar-version">
              v{store.data?.version} · {store.elevated ? t("app.admin") : store.serviceActive ? t("app.service") : t("app.user")}
            </div>
          </div>
        </aside>
      {/if}

      <main class="main" class:simple={store.mode === "simple"}>
        {#if !store.canControl}
          <div class="banner" style="max-width:1000px;margin:0 auto 14px">
            <Icon name="shield" size={20} />
            <span class="grow">{t("app.noAdmin")}</span>
            <button class="btn small primary" onclick={relaunch} disabled={relaunching}>
              {relaunching ? t("app.relaunching") : t("app.relaunchAdmin")}
            </button>
          </div>
        {/if}

        {#if store.data?.settings_recovery}
          <div class="banner bad" style="max-width:1000px;margin:0 auto 14px">
            <Icon name="info" size={20} />
            <span class="grow">
              {t("settingsRecovery.title")}
              <div class="small" style="margin-top:4px;opacity:0.9">
                {t("settingsRecovery.desc")}
              </div>
            </span>
            {#if store.data.settings_recovery.backup_path}
              <button
                class="btn small primary"
                onclick={() => store.recoverSettings(true)}
                disabled={store.busy}
              >
                {t("settingsRecovery.restore")}
              </button>
            {/if}
            <button
              class="btn small danger"
              onclick={() => store.recoverSettings(false)}
              disabled={store.busy}
            >
              {t("settingsRecovery.reset")}
            </button>
          </div>
        {/if}

        {#if store.appUpdate && store.screen !== "home"}
          <div class="banner update" style="max-width:1000px;margin:0 auto 14px">
            <Icon name="download" size={20} />
            <span class="grow">
              {t("app.updateBanner")} <b>{store.appUpdate.version}</b>
              {#if store.appUpdate.date}
                {t("app.updateFrom", { date: new Date(store.appUpdate.date).toLocaleDateString(locale()) })}.
              {/if}
            </span>
            <button class="btn small ghost" onclick={() => store.openSettings("updates")}>
              {t("app.whatsNew")}
            </button>
            <button class="btn small primary" onclick={() => store.installAppUpdate()} disabled={store.appUpdateInstalling}>
              {store.appUpdateInstalling ? t("app.updating") : t("app.update")}
            </button>
          </div>
        {/if}

        {#if store.mode === "simple"}
          <div class="simple-top-nav" aria-label={t("dock.overview")}>
            <button class="on" onclick={scrollSimpleTop}><Icon name="shield" size={15} /> {t("dock.overview")}</button>
            <button onclick={() => store.openAdvanced("monitor")}><Icon name="activity" size={15} /> {t("nav.monitor")}</button>
            <button onclick={() => store.openAdvanced("doctor")}><Icon name="stethoscope" size={15} /> {t("nav.doctor")}</button>
            <button onclick={() => store.openSettings()}><Icon name="sliders" size={15} /> {t("nav.settings")}</button>
            <button onclick={() => store.openAdvanced("auto")}><Icon name="wand" size={15} /> {t("simple.pick")}</button>
          </div>
          <SimpleHome />
          <div class="simple-dock" aria-label={t("dock.overview")}>
            <nav>
              <button class="on" onclick={scrollSimpleTop}>
                <Icon name="shield" size={18} /> {t("dock.overview")}
              </button>
              <button onclick={() => store.openAdvanced("monitor")}>
                <Icon name="activity" size={18} /> {t("nav.monitor")}
              </button>
              <button onclick={() => store.openAdvanced("doctor")}>
                <Icon name="stethoscope" size={18} /> {t("nav.doctor")}
              </button>
              <button onclick={() => store.openSettings()}>
                <Icon name="sliders" size={18} /> {t("nav.settings")}
              </button>
            </nav>
            <button
              class="dock-fab"
              onclick={() => store.openAdvanced("auto")}
              title={t("simple.pick")}
              aria-label={t("simple.pick")}
            >
              <Icon name="wand" size={22} />
            </button>
          </div>
        {:else if store.screen === "home" || (store.screen === "telegram" && !store.telegramInstalled) || (store.screen === "warp" && !store.warpInstalled)}
          <Home />
        {:else if store.screen === "bypass" || store.screen === "auto" || store.screen === "strategies"}
          <Bypass />
        {:else if store.screen === "telegram"}
          <Telegram />
        {:else if store.screen === "warp"}
          <Warp />
        {:else if store.screen === "ai"}
          <Ai />
        {:else if store.screen === "monitor"}
          <Monitor />
        {:else if store.screen === "doctor"}
          <Doctor />
        {:else if store.screen === "settings" || store.screen === "components" || store.screen === "logs"}
          <SettingsScreen />
        {/if}
      </main>
    </div>
  </div>
{/if}

{#if store.settings && !store.settings.setup_completed && !store.data?.settings_recovery}
  <Wizard />
{/if}

{#if store.error}
  <div class="toast err">{store.error}</div>
{:else if store.notice}
  <div class="toast">{store.notice}</div>
{/if}

<style>
  .boot {
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 18px;
  }

  .nav-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--good);
    box-shadow: 0 0 10px var(--good);
    margin-left: auto;
    flex: none;
  }

  .theme-toggle {
    width: 34px;
    height: 32px;
    display: grid;
    place-items: center;
    border: 1px solid var(--line-soft);
    border-radius: 10px;
    background: var(--panel-bg);
    color: var(--muted);
    cursor: pointer;
    transition: 0.16s ease;
    flex: none;
  }

  .theme-toggle:hover {
    color: var(--text);
    border-color: var(--accent-line);
    background: var(--hover);
  }

  .simple-dock {
    position: fixed;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    z-index: 20;
    display: flex;
    align-items: center;
    gap: 9px;
  }

  .simple-dock nav {
    display: flex;
    align-items: center;
    gap: 3px;
    padding: 5px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--glass);
    backdrop-filter: blur(20px);
    box-shadow: 0 16px 38px rgba(0, 0, 0, 0.28);
  }

  .simple-dock nav button {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 9px 14px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--muted);
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    white-space: nowrap;
    transition: 0.18s cubic-bezier(0.2, 0.8, 0.2, 1);
  }

  .simple-dock nav button:hover {
    color: var(--text);
    background: var(--hover);
  }

  .simple-dock nav button.on {
    color: var(--accent-ink);
    background: var(--accent-soft-2);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .dock-fab {
    width: 52px;
    height: 52px;
    display: grid;
    place-items: center;
    border: 1px solid var(--line);
    border-radius: 50%;
    background: linear-gradient(135deg, var(--accent), var(--accent-2));
    color: var(--on-accent);
    box-shadow: 0 12px 26px var(--accent-soft-2);
    cursor: pointer;
    transition: 0.2s cubic-bezier(0.2, 1.2, 0.3, 1);
  }

  .dock-fab:hover {
    transform: translateY(-2px) scale(1.03);
  }

  .banner.update {
    border-color: color-mix(in srgb, var(--good) 38%, transparent);
    background: color-mix(in srgb, var(--good) 9%, transparent);
    color: var(--good-ink);
  }

  @media (max-width: 900px) {
    .theme-toggle {
      width: 30px;
      height: 30px;
      border-color: transparent;
      background: transparent;
    }

    .simple-dock nav button {
      padding: 8px 9px;
      font-size: 11px;
    }

    .simple-dock {
      gap: 6px;
      max-width: calc(100vw - 20px);
    }

    .dock-fab {
      width: 46px;
      height: 46px;
    }
  }

  @media (max-height: 620px) {
    .simple-dock {
      bottom: 10px;
    }

    .simple-dock nav button {
      padding: 7px 10px;
    }
  }

  .simple-top-nav { display: none; }

  /* 780x520: instead of overlapping the content with a floating dock, the
     simple-mode navigation moves into a slim row under the titlebar. */
  @media (max-width: 980px) and (max-height: 700px) {
    .simple-top-nav {
      display: flex;
      align-items: center;
      justify-content: center;
      gap: 3px;
      padding: 5px 10px;
      background: var(--bg-soft);
      border-bottom: 1px solid var(--line-soft);
      overflow-x: auto;
      scrollbar-width: none;
      flex: none;
    }
    .simple-top-nav::-webkit-scrollbar { display: none; }
    .simple-top-nav button {
      display: inline-flex;
      align-items: center;
      gap: 5px;
      border: 0;
      background: transparent;
      color: var(--muted);
      border-radius: 999px;
      padding: 6px 11px;
      font-size: 11px;
      font-weight: 650;
      white-space: nowrap;
      cursor: pointer;
    }
    .simple-top-nav button.on {
      background: var(--accent);
      color: var(--on-accent);
    }
    .simple-dock { display: none; }
    :global(.main.simple) { padding-bottom: 14px; }
  }
</style>
