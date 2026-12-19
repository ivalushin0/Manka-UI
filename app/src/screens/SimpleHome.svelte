<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { copyText, engineComponentId, engineTitle, fmtBytes, fmtTime, fmtUptime } from "../lib/utils";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import type { TrafficSnapshot } from "../lib/types";

  const settings = $derived(store.settings);
  const zapret = $derived(
    (store.data?.components ?? []).find((c) => c.id === engineComponentId(settings?.engine)),
  );
  const tgws = $derived(store.data?.components.find((c) => c.id === "tgws"));
  const warp = $derived(store.data?.components.find((c) => c.id === "warp"));
  const active = $derived(store.activeStrategy);
  const proxyOn = $derived(store.data?.proxy.running ?? false);
  const aiOn = $derived(!!settings?.ai_enabled);
  const running = $derived(store.engineRunning);
  const zapretInstalled = $derived(zapret?.installed ?? false);
  const tgwsInstalled = $derived(tgws?.installed ?? false);
  const warpInstalled = $derived(warp?.installed ?? false);
  const engineName = $derived(engineTitle(settings?.engine ?? "zapret2"));
  const score = $derived(
    settings?.last_check_rate != null && settings.last_check_rate >= 0
      ? settings.last_check_rate
      : (active?.score ?? null),
  );

  let traffic = $state<TrafficSnapshot | null>(null);

  const title = $derived(running ? t("simple.titleOn") : t("simple.titleOff"));
  const subtitle = $derived(running ? t("simple.subtitleOn") : t("simple.subtitleOff"));

  const zapretState = $derived(
    running
      ? t("simple.running")
      : store.busy
        ? t("simple.starting")
        : settings?.enabled
          ? t("simple.notRunning")
          : t("simple.off"),
  );

  const tgLink = $derived(
    settings
      ? `tg://proxy?server=127.0.0.1&port=${settings.tgws_port}&secret=dd${settings.tgws_secret}`
      : "",
  );

  const warpState = $derived(
    store.warpBusy
      ? store.warp?.connected
        ? t("warp.disconnecting")
        : t("warp.connecting")
      : store.warp?.connected
        ? t("warp.connected")
        : store.warp?.detail === "Connecting"
          ? t("warp.connecting")
          : t("warp.disconnected"),
  );

  const warpRoute = $derived(
    store.warp?.mode === "proxy" ? t("warp.modeProxy") : t("warp.modeWarp"),
  );

  // The probes are the only source of a real latency figure. Before the first
  // check the card says "—" instead of inventing a number.
  const latency = $derived.by(() => {
    const results = store.serviceResults?.filter((r) => r.ok > 0 && r.avg_ms > 0) ?? [];
    if (!results.length) return null;
    return Math.round(results.reduce((sum, r) => sum + r.avg_ms, 0) / results.length);
  });

  const network = $derived.by(() => {
    const key = settings?.network_key ?? "";
    const [name, gateway] = key.split("|");
    const nic = name.replace(/\b\w/g, (c) => c.toUpperCase());
    return nic || gateway || t("simple.unknownNetwork");
  });

  const networkFull = $derived.by(() => {
    const [name, gateway] = (settings?.network_key ?? "").split("|");
    const nic = name.replace(/\b\w/g, (c) => c.toUpperCase());
    return nic && gateway ? `${nic} · ${gateway}` : network;
  });

  const lastCheck = $derived(
    settings?.last_check
      ? t("simple.checkedAt", { time: fmtTime(settings.last_check) })
      : t("simple.notChecked"),
  );

  async function copyLink() {
    if (await copyText(tgLink)) store.notify(t("common.linkCopied"));
    else store.fail(t("home.copyLinkFailed"));
  }

  onMount(() => {
    if (store.warpInstalled && !store.warp) void store.refreshWarp();
    let alive = true;
    async function tick() {
      try {
        const next = await api.trafficSnapshot();
        if (alive) traffic = next;
      } catch {
        /* the monitor is a convenience; never turn it into a page error */
      }
    }
    void tick();
    const timer = window.setInterval(tick, 3000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  });
</script>

<div class="simple-page">
  {#if !store.canControl}
    <div class="banner">
      <Icon name="shield" size={18} />
      <span class="grow small">{t("simple.needAdmin")}</span>
    </div>
  {/if}

  {#if settings?.enabled && !running && store.data?.engine_error}
    <div class="banner bad">
      <Icon name="bolt" size={18} />
      <span class="grow small">{store.data.engine_error}</span>
    </div>
  {/if}

  <section class="hero">
    <div class="hero-main" class:on={running}>
      <div class="orb"><Icon name="shield" size={38} /></div>
      <div class="hero-copy">
        <div class="kicker">{t("simple.kicker")}</div>
        <h1>{title}</h1>
        <p>{subtitle}</p>
        <div class="hero-actions">
          <button
            class="btn primary"
            onclick={() => store.togglePower()}
            disabled={store.busy || (!store.canControl && !running) || !zapretInstalled}
          >
            <Icon name="power" size={15} />
            {running ? t("simple.turnOff") : t("simple.turnOn")}
          </button>
          <button class="btn tonal" onclick={() => store.openAdvanced("auto")}>
            <Icon name="wand" size={15} /> {t("simple.pickStrategy")}
          </button>
        </div>
      </div>
    </div>

    <aside class="hero-aside">
      <div class="aside-top">
        <div class="eyebrow">{t("simple.currentStrategy")}</div>
        <div class="strategy-name" title={active?.name ?? ""}>
          {active?.name || t("simple.noStrategy")}
        </div>
        <div class="muted small">{lastCheck}</div>
      </div>

      <div class="aside-metrics">
        <div>
          <span>{t("simple.latency")}</span>
          <b>{latency != null ? `${latency} ${t("common.ms")}` : "—"}</b>
        </div>
        <div>
          <span>{t("simple.network")}</span>
          <b title={networkFull}>{network}</b>
        </div>
        <div>
          <span>{t("simple.monitor")}</span>
          <b>{traffic ? `${fmtBytes(traffic.download_bps)}/s` : "—"}</b>
        </div>
      </div>

      <div class="score-row">
        <div class="score">{score ?? "—"}<small>%</small></div>
        <div class="split">
          <button onclick={() => store.openAdvanced("strategies")}>{t("simple.change")}</button>
          <button
            aria-label={t("nav.strategies")}
            onclick={() => store.openAdvanced("strategies")}
          >
            <Icon name="chevron" size={14} />
          </button>
        </div>
      </div>
    </aside>
  </section>

  <div class="section-head">
    <div>
      <h2>{t("simple.components")}</h2>
      <p>{t("simple.componentsHint")}</p>
    </div>
    <button class="text-btn" onclick={() => store.openAdvanced("components")}>
      {t("simple.moreComponents")} <Icon name="chevron" size={14} />
    </button>
  </div>

  <section class="component-grid" class:single={!warpInstalled}>
    <section class="card comp-card zapret" class:on={running}>
      <div class="comp-head">
        <span class="comp-icon zapret"><Icon name="shield" size={20} /></span>
        <div class="grow">
          <div class="comp-title">{engineName}</div>
          <div class="comp-sub">{t("simple.zapretDesc")}</div>
        </div>
        {#if zapretInstalled}
          <button
            class="switch"
            class:on={running}
            aria-pressed={running}
            aria-label={running ? t("simple.off") : t("simple.on")}
            disabled={store.busy || (!store.canControl && !running)}
            onclick={() => store.togglePower()}
          ></button>
        {/if}
      </div>

      {#if zapretInstalled}
        <div class="comp-state">
          <span class="dot" class:ok={running} class:warn={!running && settings?.enabled}></span>
          <span>{zapretState}</span>
          {#if running && store.data?.engine.uptime_sec}
            <span class="dim">· {fmtUptime(store.data.engine.uptime_sec)}</span>
          {/if}
          {#if score != null}
            <span class="badge" class:ok={score >= 90} class:warn={score < 90}>
              {score}%
            </span>
          {/if}
        </div>

        <div class="strategy-box">
          <span class="k">{t("simple.strategy")}</span>
          <span class="v" title={active?.name ?? ""}>
            {active?.name || t("simple.noStrategy")}
          </span>
        </div>

        <div class="comp-actions">
          <button class="mini" onclick={() => store.openAdvanced("strategies")}>
            <Icon name="layers" size={14} /> {t("simple.configure")}
          </button>
          <button class="mini" onclick={() => store.openAdvanced("auto")}>
            <Icon name="wand" size={14} /> {t("simple.pick")}
          </button>
          <button class="mini" onclick={() => store.runDiagnostics()} disabled={store.diagnosticsBusy}>
            <Icon name="stethoscope" size={14} />
            {store.diagnosticsBusy ? t("simple.checking") : t("simple.check")}
          </button>
        </div>
      {:else}
        <div class="comp-actions">
          <button
            class="btn primary"
            onclick={() => store.installComponent(engineComponentId(settings?.engine))}
            disabled={store.busy}
          >
            <Icon name="download" size={15} /> {t("simple.install")}
          </button>
        </div>
      {/if}
    </section>

    {#if warpInstalled}
      <section class="card comp-card warp" class:on={store.warp?.connected ?? false}>
        <div class="comp-head">
          <span class="comp-icon warp"><Icon name="cloud" size={20} /></span>
          <div class="grow">
            <div class="comp-title">Cloudflare WARP</div>
            <div class="comp-sub">{t("simple.warpDesc")}</div>
          </div>
          <button
            class="switch"
            class:on={store.warp?.connected ?? false}
            aria-pressed={store.warp?.connected ?? false}
            aria-label={store.warp?.connected ? t("warp.disconnect") : t("warp.connect")}
            disabled={store.warpBusy}
            onclick={() => store.toggleWarp()}
          ></button>
        </div>

        <div class="comp-state">
          <span class="dot" class:ok={store.warp?.connected}></span>
          <span>{warpState}</span>
          {#if store.warp?.mode === "proxy" && store.warp.proxy_port}
            <span class="dim">· {t("warp.proxyPort", { port: store.warp.proxy_port })}</span>
          {/if}
        </div>

        <div class="strategy-box">
          <span class="k">{t("warp.mode")}</span>
          <span class="v">{warpRoute}</span>
        </div>

        <div class="comp-actions">
          <button class="mini" onclick={() => store.openAdvanced("warp")}>
            <Icon name="sliders" size={14} /> {t("simple.configure")}
          </button>
        </div>
      </section>
    {/if}
  </section>

  <div class="strip ai-strip">
    <button class="strip-open" onclick={() => store.openAdvanced("ai")}>
      <span class="comp-icon ai"><Icon name="sparkles" size={20} /></span>
      <span class="strip-copy">
        <span class="comp-title">{t("ai.title")}</span>
        <span class="comp-sub">
          {aiOn ? t("ai.heroOnTitle") : t("ai.heroOffTitle")} · {t("ai.heroOffSub")}
        </span>
      </span>
    </button>
    <span class="badge" class:ok={aiOn} class:muted={!aiOn}>{aiOn ? t("ai.onShort") : t("ai.offShort")}</span>
    <button class="chev" aria-label={t("ai.title")} onclick={() => store.openAdvanced("ai")}>
      <Icon name="chevron" size={15} />
    </button>
  </div>

  {#if store.telegramInstalled}
    <div class="strip telegram-strip">
      <button class="strip-open" onclick={() => store.openAdvanced("telegram")}>
        <span class="comp-icon tg"><Icon name="send" size={20} /></span>
        <span class="strip-copy">
          <span class="comp-title">Telegram</span>
          <span class="comp-sub">
            {proxyOn ? t("simple.proxyOn") : t("simple.proxyOff")}
          </span>
        </span>
      </button>

      {#if tgwsInstalled}
        <span class="endpoint">127.0.0.1:{settings?.tgws_port ?? 1443}</span>
        <button class="mini-icon" onclick={copyLink} title={t("simple.copyLink")}>
          <Icon name="copy" size={15} />
        </button>
        <button
          class="switch"
          class:on={proxyOn}
          aria-pressed={proxyOn}
          aria-label={proxyOn ? t("simple.off") : t("simple.on")}
          disabled={store.busy}
          onclick={() => store.toggleProxy()}
        ></button>
      {:else}
        <button
          class="btn small"
          onclick={() => store.installComponent("tgws")}
          disabled={store.busy}
        >
          <Icon name="download" size={14} /> {t("simple.install")}
        </button>
      {/if}

      <button
        class="chev"
        aria-label={t("simple.openTelegram")}
        onclick={() => store.openAdvanced("telegram")}
      >
        <Icon name="chevron" size={15} />
      </button>
    </div>
  {/if}
</div>

<style>
  .simple-page {
    max-width: 1020px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .hero {
    display: grid;
    grid-template-columns: minmax(0, 1.32fr) minmax(280px, 0.68fr);
    gap: 14px;
  }

  .hero-main {
    position: relative;
    overflow: hidden;
    min-height: 206px;
    padding: 23px 26px;
    display: flex;
    align-items: center;
    gap: 22px;
    border: 1px solid var(--accent-line);
    border-radius: var(--radius-xl);
    background:
      radial-gradient(520px 300px at 14% 18%, var(--accent-soft-2), transparent 62%),
      var(--hero-grad);
    box-shadow: var(--shadow);
  }

  .hero-main::after {
    content: "";
    position: absolute;
    right: -100px;
    bottom: -150px;
    width: 330px;
    height: 330px;
    border-radius: 50%;
    background: conic-gradient(from 10deg, var(--accent-2), var(--accent), var(--accent-3), var(--accent-2));
    opacity: 0.1;
    filter: blur(3px);
  }

  .orb {
    width: 104px;
    height: 104px;
    flex: none;
    display: grid;
    place-items: center;
    position: relative;
    border-radius: 50%;
    color: var(--on-accent);
    background: radial-gradient(circle at 34% 28%, #fff, var(--accent) 38%, var(--accent-2) 100%);
    box-shadow: 0 0 56px var(--accent-soft-2), inset 0 0 18px rgba(255, 255, 255, 0.26);
    animation: float 5.5s ease-in-out infinite;
  }

  .orb::before {
    content: "";
    position: absolute;
    inset: -13px;
    border-radius: 50%;
    border: 1px dashed var(--accent-line);
    animation: spin 20s linear infinite;
  }

  .hero-copy {
    position: relative;
    z-index: 1;
    min-width: 0;
  }

  .kicker {
    font-size: 10.5px;
    letter-spacing: 0.15em;
    text-transform: uppercase;
    color: var(--accent-2);
    font-weight: 750;
  }

  .hero-copy h1 {
    font-size: clamp(28px, 3.1vw, 40px);
    line-height: 1.03;
    letter-spacing: -0.04em;
    font-weight: 800;
    margin: 7px 0 8px;
    max-width: 520px;
  }

  .hero-copy p {
    margin: 0;
    color: var(--muted);
    font-size: 13px;
    line-height: 1.5;
    max-width: 480px;
  }

  .hero-actions {
    display: flex;
    gap: 8px;
    margin-top: 15px;
    flex-wrap: wrap;
  }

  .btn.tonal {
    color: var(--ok-ink);
    background: var(--accent-2-soft);
    border-color: var(--accent-2-line);
  }

  .hero-aside {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 10px;
    padding: 18px;
    border: 1px solid var(--line-soft);
    border-radius: var(--radius-lg);
    background: var(--card-grad);
    box-shadow: var(--shadow);
  }

  .eyebrow {
    font-size: 9.5px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--muted);
    font-weight: 750;
  }

  .strategy-name {
    font-size: 15px;
    font-weight: 750;
    line-height: 1.3;
    margin: 5px 0 3px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .aside-metrics {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 6px;
    padding: 8px 0;
    border-top: 1px solid var(--line-soft);
    border-bottom: 1px solid var(--line-soft);
  }

  .aside-metrics span {
    display: block;
    font-size: 8.5px;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    color: var(--muted);
    font-weight: 750;
    white-space: nowrap;
  }

  .aside-metrics b {
    display: block;
    font-size: 11.5px;
    font-weight: 740;
    letter-spacing: -0.02em;
    margin-top: 3px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .score-row {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 10px;
  }

  .score {
    font-size: 36px;
    font-weight: 820;
    letter-spacing: -0.05em;
    line-height: 1;
  }

  .score small {
    font-size: 12px;
    font-weight: 650;
    color: var(--muted);
    letter-spacing: 0;
  }

  .split {
    display: flex;
    border-radius: 999px;
    overflow: hidden;
    border: 1px solid var(--accent-line);
    background: var(--accent-soft);
  }

  .split button {
    border: 0;
    background: transparent;
    color: var(--accent-ink);
    padding: 8px 11px;
    font-size: 11px;
    font-weight: 700;
    cursor: pointer;
  }

  .split button:first-child {
    background: var(--accent-soft-2);
  }

  .split button:last-child {
    border-left: 1px solid var(--accent-line);
  }

  .section-head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 14px;
    padding: 2px 1px 0;
  }

  .section-head h2 {
    font-size: 19px;
    font-weight: 790;
    letter-spacing: -0.025em;
  }

  .section-head p {
    margin-top: 3px;
    color: var(--muted);
    font-size: 12px;
  }

  .text-btn {
    border: 0;
    background: transparent;
    color: var(--accent-2);
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: 11.5px;
    font-weight: 720;
    cursor: pointer;
    white-space: nowrap;
  }

  .component-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 14px;
  }

  .component-grid.single {
    grid-template-columns: minmax(0, 1fr);
  }

  .comp-card {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px;
    border-radius: var(--radius-lg);
    text-align: left;
  }

  .comp-card.on {
    border-color: color-mix(in srgb, var(--good) 32%, transparent);
  }

  .comp-head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  .comp-icon {
    width: 44px;
    height: 44px;
    flex: none;
    display: grid;
    place-items: center;
    border-radius: 14px;
    background: var(--hover);
    border: 1px solid var(--line-soft);
  }

  .comp-icon.zapret {
    color: var(--accent);
    background: var(--accent-soft);
    border-color: var(--accent-line);
  }

  .comp-icon.tg {
    color: var(--accent-2);
    background: var(--accent-2-soft);
    border-color: var(--accent-2-line);
  }

  .comp-icon.warp {
    color: var(--accent-3);
    background: color-mix(in srgb, var(--accent-3) 10%, transparent);
    border-color: color-mix(in srgb, var(--accent-3) 24%, transparent);
  }

  .comp-icon.ai {
    color: var(--accent-2);
    background: color-mix(in srgb, var(--accent-2) 10%, transparent);
    border-color: color-mix(in srgb, var(--accent-2) 26%, transparent);
  }

  .comp-title {
    font-size: 14.5px;
    font-weight: 750;
    letter-spacing: -0.01em;
  }

  .comp-sub {
    margin-top: 3px;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.45;
  }

  .comp-head .switch {
    margin-left: auto;
  }

  .comp-state {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    color: var(--muted);
    font-size: 12px;
  }

  .comp-state .badge {
    margin-left: auto;
  }

  .strategy-box {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: 9px 11px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--inset-bg);
  }

  .strategy-box .k {
    color: var(--dim);
    font-size: 9px;
    font-weight: 750;
    letter-spacing: 0.1em;
    text-transform: uppercase;
  }

  .strategy-box .v {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    font-weight: 650;
  }

  .comp-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 7px;
    margin-top: auto;
  }

  .mini {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 6px 10px;
    border: 1px solid var(--line-soft);
    border-radius: 999px;
    background: transparent;
    color: var(--muted);
    font-size: 11px;
    font-weight: 650;
    cursor: pointer;
    transition: 0.16s ease;
  }

  .mini:hover:not(:disabled) {
    color: var(--text);
    border-color: var(--accent-line);
    background: var(--accent-soft);
  }

  .mini:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .strip {
    display: flex;
    align-items: center;
    gap: 11px;
    padding: 10px 14px;
    border: 1px solid var(--line-soft);
    border-radius: 20px;
    background: var(--card-grad);
    box-shadow: var(--shadow);
  }

  .strip-open {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 11px;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }

  .strip .comp-icon {
    width: 38px;
    height: 38px;
    border-radius: 12px;
  }

  .strip-copy {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .strip .comp-sub {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .endpoint {
    padding: 5px 9px;
    border: 1px solid var(--accent-2-line);
    border-radius: 999px;
    background: var(--accent-2-soft);
    color: var(--ok-ink);
    font-size: 10.5px;
    font-weight: 650;
    white-space: nowrap;
  }

  .mini-icon,
  .chev {
    width: 30px;
    height: 30px;
    flex: none;
    display: grid;
    place-items: center;
    border: 1px solid var(--line-soft);
    border-radius: 50%;
    background: transparent;
    color: var(--muted);
    cursor: pointer;
    transition: 0.16s ease;
  }

  .mini-icon:hover,
  .chev:hover {
    color: var(--text);
    border-color: var(--accent-line);
    background: var(--hover);
  }

  .strip .switch {
    flex: none;
  }

  @keyframes float {
    0%,
    100% {
      transform: translateY(0);
    }
    50% {
      transform: translateY(-8px);
    }
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (max-width: 980px) {
    .hero {
      grid-template-columns: minmax(0, 1fr);
    }

    .hero-main {
      min-height: 0;
      padding: 20px;
      gap: 18px;
    }

    .orb {
      width: 82px;
      height: 82px;
    }

    .hero-copy h1 {
      font-size: 29px;
    }

    .hero-aside {
      flex-direction: row;
      align-items: center;
      justify-content: space-between;
      padding: 13px 16px;
    }

    .aside-top {
      min-width: 0;
    }

    .aside-metrics {
      border: 0;
      padding: 0;
      gap: 12px;
    }

    .score-row {
      align-items: center;
    }

    .score {
      font-size: 28px;
    }

    .component-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (max-height: 700px) and (max-width: 980px) {
    .simple-page {
      gap: 10px;
    }

    .hero-copy p {
      display: none;
    }

    .hero-main {
      padding: 12px 14px;
      gap: 13px;
    }

    .orb {
      width: 54px;
      height: 54px;
    }

    .hero-copy h1 {
      font-size: 22px;
      margin: 3px 0 2px;
    }

    .hero-actions {
      margin-top: 8px;
    }

    .hero-actions .btn {
      padding: 7px 12px;
      font-size: 10.5px;
    }

    .hero-aside {
      padding: 8px 12px;
    }

    .aside-top .muted {
      display: none;
    }

    .comp-card {
      padding: 12px 14px;
    }

    .comp-card .comp-sub,
    .comp-card .strategy-box,
    .comp-card .comp-actions {
      display: none;
    }

    .section-head p {
      display: none;
    }

    .section-head h2 {
      font-size: 16px;
    }

    .strip {
      padding: 8px 12px;
    }
  }
</style>
