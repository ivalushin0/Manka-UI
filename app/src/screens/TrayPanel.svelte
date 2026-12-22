<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Icon from "../lib/Icon.svelte";
  import { api } from "../lib/api";
  import { store } from "../lib/store.svelte";
  import { engineComponentId, engineTitle, fmtTime } from "../lib/utils";
  import { applyTheme } from "../lib/theme";
  import { t } from "../lib/i18n.svelte";

  $effect(() => {
    applyTheme(store.settings?.theme);
  });

  let panelEl = $state<HTMLElement | null>(null);

  const settings = $derived(store.settings);
  const active = $derived(store.activeStrategy);
  const engineComp = $derived(
    (store.data?.components ?? []).find((c) => c.id === engineComponentId(settings?.engine)),
  );
  const engineInstalled = $derived(engineComp?.installed ?? false);
  const tgws = $derived(store.data?.components.find((c) => c.id === "tgws"));
  const warp = $derived(store.data?.components.find((c) => c.id === "warp"));
  const proxyOn = $derived(store.data?.proxy.running ?? false);
  const warpOn = $derived(store.warp?.connected ?? false);
  const aiOn = $derived(!!settings?.ai_enabled);
  const aiAvailable = $derived(store.serviceActive || aiOn);
  const showTgTile = $derived(store.telegramInstalled && (tgws?.installed ?? false));
  const showWarpTile = $derived(store.warpInstalled && (warp?.installed ?? false));
  const showAiTile = $derived(aiAvailable);
  const showCheckTile = $derived(engineInstalled);

  const tileCount = $derived(
    (showTgTile ? 1 : 0) +
      (showAiTile ? 1 : 0) +
      (showWarpTile ? 1 : 0) +
      (showCheckTile ? 1 : 0),
  );

  const aiWorkingCount = $derived.by(() => {
    const selected = settings?.ai_services ?? [];
    if (!selected.length) return null;
    const ok = selected.filter((id) => store.chosenFor(id) !== null).length;
    return `${ok} / ${selected.length}`;
  });

  const engineName = $derived(engineTitle(settings?.engine ?? "zapret2"));
  const stateText = $derived(
    store.engineRunning
      ? t("home.stateOn")
      : settings?.enabled
        ? t("home.stateEngineStopped")
        : t("home.stateOff"),
  );
  const activeRate = $derived(
    settings?.last_check_rate != null && settings.last_check_rate >= 0
      ? settings.last_check_rate
      : active?.score ?? null,
  );
  const engineStrategies = $derived(
    store.strategies.filter((s) => s.engine === settings?.engine),
  );
  const roleLabel = $derived(
    store.elevated ? t("app.admin") : store.serviceActive ? t("app.service") : t("app.user"),
  );
  const lastCheckShort = $derived(
    settings?.last_check ? fmtTime(settings.last_check) : t("tray.quickCheck"),
  );

  function toggleTheme() {
    void store.saveSettings({ theme: settings?.theme === "light" ? "dark" : "light" });
  }

  async function toggleInternet() {
    await store.togglePower();
  }

  async function toggleTelegram() {
    await store.toggleProxy();
  }

  async function toggleAi() {
    if (!store.serviceActive) {
      await openMain("ai");
      return;
    }
    await store.aiSetEnabled(!aiOn);
  }

  async function toggleWarp() {
    await store.toggleWarp();
  }

  async function chooseStrategy(event: Event) {
    const select = event.target as HTMLSelectElement;
    const id = select.value;
    if (!id || id === active?.id) return;
    await store.applyStrategy(id);
    select.value = store.activeStrategy?.id ?? "";
  }

  async function openMain(screen?: string) {
    try {
      await api.showMain(screen);
    } catch (e) {
      store.fail(e);
    }
  }

  async function quit() {
    try {
      await api.quitApp();
    } catch (e) {
      store.fail(e);
    }
  }

  function syncHeight() {
    if (!panelEl) return;
    const h = Math.ceil(panelEl.scrollHeight);
    if (h > 100) {
      void api.resizeTrayPanel(h);
    }
  }

  $effect(() => {
    // Re-fit window height whenever modular tiles or banners change.
    void tileCount;
    void store.notice;
    void store.error;
    void engineInstalled;
    queueMicrotask(syncHeight);
  });

  onMount(() => {
    const offs: (() => void)[] = [];
    void store.init().then(() => {
      if (store.warpInstalled && !store.warp) void store.refreshWarp();
      if (store.serviceActive && !store.ai) void store.refreshAi();
      queueMicrotask(syncHeight);
    });
    void listen("status-changed", () => void store.refresh()).then((off) => offs.push(off));
    const timer = window.setInterval(() => void store.refreshStatus(), 3500);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        void getCurrentWindow().hide();
      }
    };
    window.addEventListener("keydown", onKey);
    void getCurrentWindow()
      .onFocusChanged(({ payload }) => {
        if (payload) {
          void store.refresh();
          queueMicrotask(syncHeight);
        }
      })
      .then((off) => offs.push(off));

    let ro: ResizeObserver | null = null;
    if (panelEl && typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(() => syncHeight());
      ro.observe(panelEl);
    }

    return () => {
      ro?.disconnect();
      window.removeEventListener("keydown", onKey);
      window.clearInterval(timer);
      offs.forEach((off) => off());
    };
  });
</script>

<div class="tray" bind:this={panelEl}>
  <header class="head">
    <div class="mark">M</div>
    <div class="grow" style="min-width:0">
      <div class="brand">Manka</div>
      <div class="meta">{engineName} · {roleLabel}</div>
    </div>
    <button
      class="theme-pill"
      onclick={toggleTheme}
      title={settings?.theme === "light" ? t("settings.themeDark") : t("settings.themeLight")}
      aria-label={settings?.theme === "light" ? t("settings.themeDark") : t("settings.themeLight")}
    >
      <Icon name={settings?.theme === "light" ? "moon" : "sun"} size={14} />
    </button>
  </header>

  {#if engineInstalled}
    <section class="hero" class:on={store.engineRunning}>
      <button
        class="power-orb"
        class:on={store.engineRunning}
        onclick={toggleInternet}
        disabled={store.busy || (!store.canControl && !store.engineRunning)}
        title={store.canControl ? t("home.powerOn") : t("home.needAdmin")}
        aria-label={store.engineRunning ? t("simple.turnOff") : t("simple.turnOn")}
      >
        <Icon name="power" size={20} />
      </button>

      <div class="hero-copy">
        <div class="hero-top">
          <span class="hero-state">{stateText}</span>
          {#if activeRate != null}
            <span class="rate-pill" class:ok={activeRate >= 60} class:warn={activeRate < 60}>
              {activeRate}%
            </span>
          {/if}
        </div>
        <div class="strategy-inline">
          <select
            value={active?.id ?? ""}
            onchange={chooseStrategy}
            disabled={store.busy || store.autoBusy || !engineStrategies.length}
            title={active?.name ?? t("tray.noStrategy")}
            aria-label={t("tray.strategy")}
          >
            {#if !active}
              <option value="">{t("tray.noStrategy")}</option>
            {/if}
            {#each engineStrategies as item (item.id)}
              <option value={item.id}>{item.name}</option>
            {/each}
          </select>
        </div>
      </div>
    </section>
  {:else}
    <button class="hero install-cta" onclick={() => openMain("components")}>
      <span class="power-orb"><Icon name="download" size={18} /></span>
      <span class="hero-copy">
        <span class="hero-state">{t("tray.noEngine")}</span>
        <span class="meta">{t("simple.moreComponents")}</span>
      </span>
      <Icon name="chevron" size={15} />
    </button>
  {/if}

  {#if tileCount > 0}
    <section class="tiles" class:odd={tileCount % 2 === 1}>
      {#if showTgTile}
        <button class="tile sky" class:on={proxyOn} onclick={toggleTelegram} disabled={store.busy}>
          <span class="tile-top">
            <span class="tile-ico"><Icon name="send" size={16} /></span>
            <span class="tile-state">{proxyOn ? t("ai.onShort") : t("ai.offShort")}</span>
          </span>
          <span class="tile-bottom">
            <span class="tile-title">Telegram</span>
            <span class="tile-sub mono">127.0.0.1:{settings?.tgws_port ?? 1443}</span>
          </span>
        </button>
      {/if}

      {#if showAiTile}
        <button
          class="tile lav"
          class:on={aiOn}
          onclick={toggleAi}
          disabled={store.aiBusy || store.busy}
        >
          <span class="tile-top">
            <span class="tile-ico"><Icon name="sparkles" size={16} /></span>
            <span class="tile-state">
              {#if aiOn && aiWorkingCount}
                {aiWorkingCount}
              {:else}
                {aiOn ? t("ai.onShort") : t("ai.offShort")}
              {/if}
            </span>
          </span>
          <span class="tile-bottom">
            <span class="tile-title">{t("ai.title")}</span>
            <span class="tile-sub">
              {!store.serviceActive ? t("tray.aiNoService") : aiOn ? t("tray.aiOn") : t("tray.aiOff")}
            </span>
          </span>
        </button>
      {/if}

      {#if showWarpTile}
        <button class="tile amber" class:on={warpOn} onclick={toggleWarp} disabled={store.warpBusy}>
          <span class="tile-top">
            <span class="tile-ico"><Icon name="cloud" size={16} /></span>
            <span class="tile-state">{warpOn ? t("ai.onShort") : t("ai.offShort")}</span>
          </span>
          <span class="tile-bottom">
            <span class="tile-title">WARP</span>
            <span class="tile-sub">
              {store.warpBusy
                ? warpOn
                  ? t("warp.disconnecting")
                  : t("warp.connecting")
                : warpOn
                  ? t("warp.connected")
                  : t("warp.disconnected")}
            </span>
          </span>
        </button>
      {/if}

      {#if showCheckTile}
        <button
          class="tile check"
          class:on={store.watchdogBusy}
          onclick={() => store.watchdogCheckNow()}
          disabled={store.watchdogBusy || store.busy || !store.engineRunning}
          title={t("tray.checkHint")}
        >
          <span class="tile-top">
            <span class="tile-ico">
              {#if store.watchdogBusy}
                <span class="spinner tiny"></span>
              {:else}
                <Icon name="activity" size={16} />
              {/if}
            </span>
            <span class="tile-state">{store.watchdogBusy ? t("tray.checking") : lastCheckShort}</span>
          </span>
          <span class="tile-bottom">
            <span class="tile-title">{t("tray.check")}</span>
            <span class="tile-sub">{t("tray.quickCheck")}</span>
          </span>
        </button>
      {/if}
    </section>
  {/if}

  {#if store.notice}
    <div class="tray-notice">{store.notice}</div>
  {/if}

  {#if store.error}
    <div class="tray-error">{store.error}</div>
  {/if}

  <nav class="icon-bar">
    <button class="bar-btn pri" onclick={() => openMain()}>
      <Icon name="external" size={13} />
      <span>{t("tray.openShort")}</span>
    </button>
    <button class="bar-btn" onclick={() => openMain("monitor")}>
      <Icon name="activity" size={13} />
      <span>{t("nav.monitor")}</span>
    </button>
    <button class="bar-btn" onclick={() => openMain("settings")}>
      <Icon name="sliders" size={13} />
      <span>{t("tray.settingsShort")}</span>
    </button>
    <button class="bar-btn danger" onclick={quit}>
      <Icon name="power" size={13} />
      <span>{t("tray.quit")}</span>
    </button>
  </nav>
</div>

<style>
  .tray {
    width: 100%;
    padding: 13px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    border-radius: 22px;
    border: 1px solid var(--window-border);
    background: var(--tray-grad);
    box-shadow: inset 0 1px 0 var(--card-sheen), 0 18px 46px rgba(0, 0, 0, 0.34);
    overflow: hidden;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 2px;
  }

  .mark {
    width: 30px;
    height: 30px;
    border-radius: 10px;
    display: grid;
    place-items: center;
    flex: none;
    font-weight: 800;
    font-size: 15px;
    color: var(--on-accent);
    background: var(--primary-grad);
  }

  .brand {
    font-weight: 760;
    font-size: 14px;
    line-height: 1.15;
  }

  .meta {
    font-size: 10.5px;
    color: var(--dim);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .theme-pill {
    width: 30px;
    height: 30px;
    border-radius: 999px;
    border: 1px solid var(--line-soft);
    background: var(--panel-bg);
    color: var(--muted);
    display: grid;
    place-items: center;
    cursor: pointer;
    flex: none;
    transition: 0.16s ease;
  }

  .theme-pill:hover {
    color: var(--text);
    border-color: var(--accent-line);
    background: var(--accent-soft);
  }

  /* Hero power capsule */
  .hero {
    display: flex;
    align-items: center;
    gap: 11px;
    width: 100%;
    padding: 11px 12px;
    border-radius: 18px;
    border: 1px solid var(--line-soft);
    background: var(--surface-2, var(--panel-bg));
    text-align: left;
    color: inherit;
    transition: border-color 0.2s ease, background 0.2s ease;
  }

  .hero.on {
    border-color: color-mix(in srgb, var(--good) 40%, transparent);
    background: linear-gradient(
      135deg,
      color-mix(in srgb, var(--good) 16%, var(--surface-1, var(--card))),
      color-mix(in srgb, var(--good) 6%, var(--surface-2, var(--card-2)))
    );
  }

  .hero.install-cta {
    cursor: pointer;
  }

  .hero.install-cta:hover {
    border-color: var(--accent-line);
  }

  .power-orb {
    width: 44px;
    height: 44px;
    border-radius: 50%;
    border: 1px solid var(--line);
    background: var(--surface-1, var(--card));
    color: var(--muted);
    display: grid;
    place-items: center;
    flex: none;
    cursor: pointer;
    transition: transform 0.18s ease, box-shadow 0.2s ease, background 0.2s ease;
  }

  .power-orb.on {
    color: var(--on-good);
    border-color: color-mix(in srgb, var(--good) 70%, transparent);
    background: radial-gradient(circle at 32% 28%, #e4fff2, var(--good) 58%, #1d9a6c);
    box-shadow: 0 0 22px color-mix(in srgb, var(--good) 38%, transparent);
  }

  .power-orb:hover:not(:disabled) {
    transform: translateY(-1px);
  }

  .power-orb:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .hero-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .hero-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .hero-state {
    font-weight: 740;
    font-size: 13.5px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .rate-pill {
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 750;
    flex: none;
  }

  .rate-pill.ok {
    background: color-mix(in srgb, var(--good) 18%, transparent);
    color: var(--good-ink);
  }

  .rate-pill.warn {
    background: color-mix(in srgb, var(--warn) 18%, transparent);
    color: var(--warn-ink);
  }

  .strategy-inline select {
    width: 100%;
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--line-soft);
    border-radius: 9px;
    background: var(--inset-bg);
    color: var(--text);
    font-size: 11px;
    font-weight: 600;
    text-overflow: ellipsis;
    cursor: pointer;
  }

  .strategy-inline select:focus {
    outline: none;
    border-color: var(--accent-line);
  }

  /* M3 Quick Settings Tiles 2x2 (modular & self-balancing) */
  .tiles {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px;
  }

  .tiles.odd > .tile:last-child {
    grid-column: 1 / -1;
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .tiles.odd > .tile:last-child .tile-top {
    order: 2;
    gap: 8px;
  }

  .tiles.odd > .tile:last-child .tile-bottom {
    order: 1;
  }

  .tile {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 11px;
    border-radius: 16px;
    border: 1px solid var(--line-soft);
    background: var(--surface-2, var(--panel-bg));
    color: inherit;
    text-align: left;
    cursor: pointer;
    min-width: 0;
    transition: transform 0.14s ease, border-color 0.18s ease, background 0.18s ease;
  }

  .tile:hover:not(:disabled) {
    border-color: var(--accent-line);
    transform: translateY(-1px);
  }

  .tile:disabled {
    opacity: 0.52;
    cursor: default;
  }

  .tile.sky.on {
    border-color: var(--accent-2-line);
    background: linear-gradient(
      145deg,
      color-mix(in srgb, var(--accent-2) 19%, var(--surface-1, var(--card))),
      color-mix(in srgb, var(--accent-2) 7%, var(--surface-2, var(--card-2)))
    );
  }

  .tile.lav.on {
    border-color: var(--accent-line);
    background: linear-gradient(
      145deg,
      color-mix(in srgb, var(--accent) 20%, var(--surface-1, var(--card))),
      color-mix(in srgb, var(--accent) 7%, var(--surface-2, var(--card-2)))
    );
  }

  .tile.amber.on {
    border-color: color-mix(in srgb, var(--accent-3) 36%, transparent);
    background: linear-gradient(
      145deg,
      color-mix(in srgb, var(--accent-3) 18%, var(--surface-1, var(--card))),
      color-mix(in srgb, var(--accent-3) 6%, var(--surface-2, var(--card-2)))
    );
  }

  .tile.check.on {
    border-color: color-mix(in srgb, var(--good) 36%, transparent);
  }

  .tile-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .tile-ico {
    display: grid;
    place-items: center;
    color: var(--muted);
  }

  .tile.sky.on .tile-ico { color: var(--accent-2); }
  .tile.lav.on .tile-ico { color: var(--accent); }
  .tile.amber.on .tile-ico { color: var(--accent-3); }
  .tile.check .tile-ico { color: var(--good); }

  .tile-state {
    font-size: 9.5px;
    font-weight: 750;
    letter-spacing: 0.03em;
    color: var(--dim);
    white-space: nowrap;
  }

  .tile.sky.on .tile-state { color: var(--accent-2); }
  .tile.lav.on .tile-state { color: var(--accent-ink); }
  .tile.amber.on .tile-state { color: var(--accent-3); }

  .tile-bottom {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .tile-title {
    font-size: 12px;
    font-weight: 720;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tile-sub {
    font-size: 10px;
    color: var(--dim);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .icon-bar {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 6px;
    padding-top: 8px;
    border-top: 1px solid var(--line-soft);
  }

  .bar-btn {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    padding: 7px 4px;
    border-radius: 12px;
    border: 1px solid transparent;
    background: var(--panel-bg);
    color: var(--muted);
    font-size: 10px;
    font-weight: 650;
    cursor: pointer;
    transition: 0.14s ease;
  }

  .bar-btn:hover {
    color: var(--text);
    background: var(--hover);
    border-color: var(--line-soft);
  }

  .bar-btn.pri {
    background: var(--accent-soft-2);
    color: var(--accent-ink);
    border-color: var(--accent-line);
  }

  .bar-btn.danger:hover {
    color: var(--bad-ink);
    background: color-mix(in srgb, var(--bad) 12%, transparent);
    border-color: color-mix(in srgb, var(--bad) 30%, transparent);
  }

  .tray-notice,
  .tray-error {
    font-size: 11px;
    line-height: 1.4;
    padding: 7px 9px;
    border-radius: 10px;
  }

  .tray-notice {
    color: var(--good-ink);
    border: 1px solid color-mix(in srgb, var(--good) 30%, transparent);
    background: color-mix(in srgb, var(--good) 9%, transparent);
  }

  .tray-error {
    color: var(--bad-ink);
    border: 1px solid color-mix(in srgb, var(--bad) 32%, transparent);
    background: color-mix(in srgb, var(--bad) 8%, transparent);
  }

  .spinner {
    display: inline-block;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid currentColor;
    border-right-color: transparent;
    animation: tray-turn 0.8s linear infinite;
  }

  .spinner.tiny {
    width: 13px;
    height: 13px;
    border-width: 1.8px;
  }

  @keyframes tray-turn {
    to {
      transform: rotate(360deg);
    }
  }
</style>
