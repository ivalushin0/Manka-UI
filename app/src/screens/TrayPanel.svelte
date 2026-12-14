<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Icon from "../lib/Icon.svelte";
  import { api } from "../lib/api";
  import { store } from "../lib/store.svelte";
  import { engineTitle } from "../lib/utils";
  import { applyTheme } from "../lib/theme";
  import { t } from "../lib/i18n.svelte";

  $effect(() => {
    applyTheme(store.settings?.theme);
  });

  const settings = $derived(store.settings);
  const active = $derived(store.activeStrategy);
  const engine = $derived(store.data?.engine);
  const tgws = $derived(store.data?.components.find((c) => c.id === "tgws"));
  const warp = $derived(store.data?.components.find((c) => c.id === "warp"));
  const proxyOn = $derived(store.data?.proxy.running ?? false);
  const warpOn = $derived(store.warp?.connected ?? false);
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
  const activeLabel = $derived.by(() => {
    if (!active) return t("tray.noStrategy");
    const modes = [
      ...new Set(
        [...active.template.matchAll(/--(?:lua|dpi)-desync=([a-z_]+)/g)].map((m) => m[1]),
      ),
    ];
    if (active.source === "auto" && modes.length) {
      const name = engineTitle(active.engine);
      return `${name} · ${modes.slice(0, 2).join(" + ")}`;
    }
    return active.name;
  });

  async function toggleInternet() {
    await store.togglePower();
  }

  async function toggleTelegram() {
    await store.toggleProxy();
  }

  async function toggleWarp() {
    await store.toggleWarp();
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

  onMount(() => {
    const offs: (() => void)[] = [];
    void store.init().then(() => {
      if (store.warpInstalled && !store.warp) void store.refreshWarp();
    });
    void listen("status-changed", () => void store.refresh()).then((off) => offs.push(off));
    const timer = window.setInterval(() => void store.refreshStatus(), 3000);
    void getCurrentWindow()
      .onFocusChanged(({ payload }) => {
        if (payload) void store.refresh();
      })
      .then((off) => offs.push(off));
    return () => {
      window.clearInterval(timer);
      offs.forEach((off) => off());
    };
  });
</script>

<div class="tray">
  <header class="head">
    <div class="mark">M</div>
    <div class="grow" style="min-width:0">
      <div class="brand">Manka</div>
      <div class="small dim">{engineName} · v{store.data?.version ?? ""}</div>
    </div>
  </header>

  <div class="hero" class:on={store.engineRunning}>
    <button
      class="hero-power"
      class:on={store.engineRunning}
      onclick={toggleInternet}
      disabled={store.busy || (!store.canControl && !store.engineRunning)}
      title={store.canControl ? t("home.powerOn") : t("home.needAdmin")}
    >
      <Icon name="power" size={24} />
    </button>
    <div class="grow" style="min-width:0">
      <div class="hero-state">{stateText}</div>
      <div class="small dim clamp" title={active?.name ?? activeLabel}>{activeLabel}</div>
    </div>
    {#if activeRate != null}
      <span class="badge" class:ok={activeRate >= 60} class:warn={activeRate < 60}>{activeRate}%</span>
    {/if}
  </div>

  <div class="toggles">
    {#if store.telegramInstalled}
      <button class="toggle" onclick={toggleTelegram} disabled={store.busy || !tgws?.installed}>
        <span class="toggle-icon tg"><Icon name="send" size={17} /></span>
        <span class="grow" style="min-width:0">
          <span class="toggle-title">{t("engines.tgProxy")}</span>
          <span class="small dim clamp">
            {tgws?.installed ? `127.0.0.1:${settings?.tgws_port ?? 1443}` : t("tray.notInstalled")}
          </span>
        </span>
        <span class="switch" class:on={proxyOn}><span></span></span>
      </button>
    {/if}

    {#if warp?.installed}
      <button class="toggle" onclick={toggleWarp} disabled={store.warpBusy}>
        <span class="toggle-icon warp"><Icon name="cloud" size={17} /></span>
        <span class="grow" style="min-width:0">
          <span class="toggle-title">Cloudflare WARP</span>
          <span class="small dim clamp">
            {store.warpBusy
              ? warpOn
                ? t("warp.disconnecting")
                : t("warp.connecting")
              : warpOn
                ? t("warp.connected")
                : t("warp.disconnected")}
          </span>
        </span>
        <span class="switch" class:on={warpOn}><span></span></span>
      </button>
    {/if}
  </div>

  <div class="actions">
    <button class="btn primary open-main" onclick={() => openMain()}>
      <Icon name="external" size={15} /> {t("tray.open")}
    </button>
    <div class="quick">
      <button class="btn small ghost" onclick={() => openMain("auto")}>
        <Icon name="wand" size={14} /> {t("tray.pick")}
      </button>
      <button class="btn small ghost" onclick={() => openMain("monitor")}>
        <Icon name="activity" size={14} /> {t("nav.monitor")}
      </button>
      <button class="btn small ghost" onclick={() => openMain("settings")}>
        <Icon name="sliders" size={14} /> {t("tray.settings")}
      </button>
    </div>
  </div>

  <footer class="foot">
    <span class="small dim">{store.elevated ? t("app.admin") : store.serviceActive ? t("app.service") : t("app.user")}</span>
    <button class="btn small ghost" onclick={quit}>{t("tray.quit")}</button>
  </footer>

  {#if store.error}
    <div class="tray-error">{store.error}</div>
  {/if}
</div>

<style>
  .tray {
    /* Fill the whole borderless window. An 8px transparent margin exposed
       desktop icons/text around the panel and looked like rendering
       artifacts; only the four rounded corners are transparent now. */
    height: 100%;
    margin: 0;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 11px;
    border-radius: 20px;
    border: 1px solid var(--window-border);
    background: var(--tray-grad);
    box-shadow: 0 18px 50px rgba(0, 0, 0, 0.32);
    overflow: hidden;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .mark {
    width: 36px;
    height: 36px;
    border-radius: 12px;
    display: grid;
    place-items: center;
    flex: none;
    font-weight: 800;
    font-size: 18px;
    color: var(--on-accent);
    background: linear-gradient(135deg, var(--accent), var(--accent-2));
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.2);
  }

  .brand {
    font-weight: 700;
    font-size: 15px;
    letter-spacing: 0.2px;
  }

  .hero {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 16px;
    background: var(--inset-bg);
  }

  .hero.on {
    border-color: color-mix(in srgb, var(--good) 30%, transparent);
    background: linear-gradient(
      135deg,
      color-mix(in srgb, var(--good) 10%, transparent),
      var(--inset-bg)
    );
  }

  .hero-power {
    width: 52px;
    height: 52px;
    border-radius: 50%;
    border: 1px solid var(--line);
    background: radial-gradient(circle at 35% 30%, var(--card-2), var(--card));
    color: var(--muted);
    display: grid;
    place-items: center;
    flex: none;
    cursor: pointer;
    transition: 0.18s ease;
  }

  .hero-power.on {
    color: var(--on-accent);
    border-color: var(--good);
    background: radial-gradient(circle at 35% 30%, var(--accent-2), var(--good));
    box-shadow: 0 0 24px color-mix(in srgb, var(--good) 35%, transparent);
  }

  .hero-power:hover {
    transform: translateY(-1px);
  }

  .hero-state {
    font-weight: 650;
    font-size: 14.5px;
  }

  .toggles {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .toggle {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 9px 10px;
    border: 1px solid var(--line-soft);
    border-radius: 14px;
    background: var(--panel-bg);
    color: inherit;
    text-align: left;
    cursor: pointer;
    transition: 0.15s ease;
  }

  .toggle:hover:not(:disabled) {
    border-color: var(--accent-line);
    background: var(--hover);
  }

  .toggle:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .toggle-icon {
    width: 32px;
    height: 32px;
    border-radius: 10px;
    display: grid;
    place-items: center;
    flex: none;
    color: var(--good-ink);
    background: color-mix(in srgb, var(--good) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--good) 22%, transparent);
  }

  .toggle-icon.tg {
    color: var(--accent-2);
    background: var(--accent-2-soft);
    border-color: var(--accent-2-line);
  }

  .toggle-icon.warp {
    color: var(--accent-3);
    background: color-mix(in srgb, var(--accent-3) 10%, transparent);
    border-color: color-mix(in srgb, var(--accent-3) 24%, transparent);
  }

  .toggle-title {
    display: block;
    font-size: 12.5px;
    font-weight: 600;
    margin-bottom: 1px;
  }

  .clamp {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .switch {
    width: 36px;
    height: 21px;
    padding: 2px;
    border-radius: 999px;
    border: 1px solid var(--line);
    background: var(--line-soft);
    flex: none;
    transition: 0.18s ease;
  }

  .switch span {
    display: block;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    background: var(--dim);
    transition: 0.18s ease;
  }

  .switch.on {
    border-color: color-mix(in srgb, var(--good) 45%, transparent);
    background: color-mix(in srgb, var(--good) 18%, transparent);
  }

  .switch.on span {
    background: var(--good);
    transform: translateX(15px);
    box-shadow: 0 0 10px color-mix(in srgb, var(--good) 60%, transparent);
  }

  .actions {
    margin-top: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .open-main {
    width: 100%;
  }

  .quick {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 6px;
  }

  .quick .btn {
    padding-left: 6px;
    padding-right: 6px;
    font-size: 11px;
    gap: 4px;
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--line-soft);
  }

  .tray-error {
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--bad-ink);
    max-height: 54px;
    overflow: auto;
  }
</style>
