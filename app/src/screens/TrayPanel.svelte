<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Icon from "../lib/Icon.svelte";
  import { api } from "../lib/api";
  import { store } from "../lib/store.svelte";
  import { t } from "../lib/i18n.svelte";

  const settings = $derived(store.settings);
  const active = $derived(store.activeStrategy);
  const engine = $derived(store.data?.engine);
  const tgws = $derived(store.data?.components.find((c) => c.id === "tgws"));
  const warp = $derived(store.data?.components.find((c) => c.id === "warp"));
  const proxyOn = $derived(store.data?.proxy.running ?? false);
  const warpOn = $derived(store.warp?.connected ?? false);
  const engineName = $derived(settings?.engine === "zapret2" ? "Zapret 2" : "Zapret 1");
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
      const name = active.engine === "zapret2" ? "Zapret 2" : "Zapret 1";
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
      disabled={store.busy || (!store.elevated && !store.engineRunning)}
      title={store.elevated ? t("home.powerOn") : t("home.needAdmin")}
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
    <span class="small dim">{store.elevated ? t("app.admin") : t("app.user")}</span>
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
    border-radius: 18px;
    border: 1px solid #2a3a59;
    background:
      radial-gradient(420px 220px at 100% 0%, rgba(124, 92, 255, 0.16), transparent 65%),
      linear-gradient(180deg, #172134, #0d1422);
    box-shadow: 0 18px 50px rgba(0, 0, 0, 0.55);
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
    color: white;
    background: linear-gradient(135deg, #7c5cff, #22d3ee);
    box-shadow: 0 6px 18px rgba(124, 92, 255, 0.35);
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
    border-radius: 14px;
    background: rgba(9, 14, 24, 0.45);
  }

  .hero.on {
    border-color: rgba(34, 197, 94, 0.3);
    background: linear-gradient(135deg, rgba(34, 197, 94, 0.1), rgba(9, 14, 24, 0.35));
  }

  .hero-power {
    width: 52px;
    height: 52px;
    border-radius: 50%;
    border: 1px solid var(--line);
    background: radial-gradient(circle at 35% 30%, #1f2b42, #101827);
    color: var(--muted);
    display: grid;
    place-items: center;
    flex: none;
    cursor: pointer;
    transition: 0.18s ease;
  }

  .hero-power.on {
    color: #04140a;
    border-color: #43eb8b;
    background: radial-gradient(circle at 35% 30%, #37e37b, #128a45);
    box-shadow: 0 0 24px rgba(34, 197, 94, 0.35);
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
    border-radius: 12px;
    background: rgba(23, 33, 52, 0.55);
    color: inherit;
    text-align: left;
    cursor: pointer;
    transition: 0.15s ease;
  }

  .toggle:hover:not(:disabled) {
    border-color: #33456a;
    background: rgba(28, 40, 64, 0.75);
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
    color: #9af0ba;
    background: rgba(34, 197, 94, 0.1);
    border: 1px solid rgba(34, 197, 94, 0.22);
  }

  .toggle-icon.tg {
    color: #a5f3fc;
    background: rgba(34, 211, 238, 0.1);
    border-color: rgba(34, 211, 238, 0.22);
  }

  .toggle-icon.warp {
    color: #ffc47a;
    background: rgba(245, 158, 11, 0.1);
    border-color: rgba(245, 158, 11, 0.24);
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
    background: #0e1626;
    flex: none;
    transition: 0.18s ease;
  }

  .switch span {
    display: block;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    background: #64748b;
    transition: 0.18s ease;
  }

  .switch.on {
    border-color: rgba(34, 197, 94, 0.45);
    background: rgba(34, 197, 94, 0.18);
  }

  .switch.on span {
    background: #4ade80;
    transform: translateX(15px);
    box-shadow: 0 0 10px rgba(34, 197, 94, 0.6);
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
    color: #ffb4b4;
    max-height: 54px;
    overflow: auto;
  }
</style>
