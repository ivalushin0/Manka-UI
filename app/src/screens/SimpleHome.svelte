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

  <section class="hero-card" class:on={running}>
    <div class="hero-main">
      <div class="orb" class:on={running}><Icon name="shield" size={36} /></div>
      <div class="hero-copy">
        <div class="kicker">{t("simple.kicker")}</div>
        <h1>{title}</h1>
        <div class="strategy-line" title={active?.name ?? ""}>
          {active?.name || t("simple.noStrategy")}
        </div>
        <div class="hero-actions">
          <button
            class="btn primary hero-main-btn"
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

    <div class="hero-side">
      <div class="side-head">
        <div>
          <div class="side-label">{t("simple.health")}</div>
          <div class="health-value">{score ?? "—"}<small>%</small></div>
        </div>
        <div class="side-check">
          <div class="side-label" style="letter-spacing:.04em">{t("simple.lastCheckLabel")}</div>
          <div class="side-date">{lastCheck}</div>
        </div>
      </div>
      <div class="health-bar"><span style="width:{Math.max(0, Math.min(100, score ?? 0))}%"></span></div>
      <div class="side-metrics">
        <div><span>{t("simple.latency")}</span><b>{latency != null ? `${latency} ${t("common.ms")}` : "—"}</b></div>
        <div><span>{t("simple.network")}</span><b title={networkFull}>{network}</b></div>
        <div><span>{t("simple.monitor")}</span><b>{traffic ? `${fmtBytes(traffic.download_bps)}/s` : "—"}</b></div>
      </div>
    </div>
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

  <section class="component-stack">
    <section class="card comp-card" class:on={running}>
      <div class="comp-head">
        <span class="comp-icon"><Icon name="shield" size={20} /></span>
        <div class="grow" style="min-width:0">
          <div class="comp-title-row">
            <span class="comp-title">{engineName}</span>
            {#if zapretInstalled}
              <span class="badge" class:ok={running} class:neutral={!running && !settings?.enabled} class:warn={!running && settings?.enabled}>
                <span class="dot" class:ok={running}></span>{zapretState}
              </span>
            {/if}
          </div>
          <div class="comp-sub">{t("simple.zapretDesc")}</div>
        </div>
        {#if zapretInstalled}
          <button class="switch" class:on={running} aria-pressed={running} aria-label={running ? t("simple.off") : t("simple.on")} disabled={store.busy || (!store.canControl && !running)} onclick={() => store.togglePower()}></button>
        {/if}
      </div>
      {#if zapretInstalled}
        <div class="comp-foot">
          <span class="engine-tag">{engineName}</span>
          <button class="mini" onclick={() => store.openAdvanced("strategies")}><Icon name="layers" size={14} /> {t("simple.configure")}</button>
          <button class="mini" onclick={() => store.runDiagnostics()} disabled={store.diagnosticsBusy}><Icon name="stethoscope" size={14} /> {store.diagnosticsBusy ? t("simple.checking") : t("simple.check")}</button>
          {#if running && store.data?.engine.uptime_sec}<span class="dim small">· {fmtUptime(store.data.engine.uptime_sec)}</span>{/if}
          <span class="grow"></span>
          {#if score != null}<span class="comp-score"><Icon name="check" size={13} /> {score}%</span>{/if}
        </div>
      {:else}
        <div class="comp-actions">
          <button class="btn primary" onclick={() => store.installComponent(engineComponentId(settings?.engine))} disabled={store.busy}>
            <Icon name="download" size={15} /> {t("simple.install")}
          </button>
        </div>
      {/if}
    </section>

    {#if warpInstalled}
      <section class="card comp-card" class:on={store.warp?.connected ?? false}>
        <div class="comp-head">
          <span class="comp-icon warp"><Icon name="cloud" size={20} /></span>
          <div class="grow" style="min-width:0">
            <div class="comp-title-row">
              <span class="comp-title">Cloudflare WARP</span>
              <span class="badge" class:ok={store.warp?.connected}>
                <span class="dot" class:ok={store.warp?.connected}></span>{warpState}
              </span>
            </div>
            <div class="comp-sub">{t("simple.warpDesc")}</div>
          </div>
          <button class="switch" class:on={store.warp?.connected ?? false} aria-pressed={store.warp?.connected ?? false} aria-label={store.warp?.connected ? t("warp.disconnect") : t("warp.connect")} disabled={store.warpBusy} onclick={() => store.toggleWarp()}></button>
        </div>
        <div class="comp-foot">
          <span class="engine-tag">{t("warp.mode")}: {warpRoute}</span>
          <button class="mini" onclick={() => store.openAdvanced("warp")}><Icon name="sliders" size={14} /> {t("simple.configure")}</button>
        </div>
      </section>
    {/if}
  </section>

  <div class="strip-card">
    <button class="strip-open" onclick={() => store.openAdvanced("ai")}>
      <span class="comp-icon small"><Icon name="sparkles" size={18} /></span>
      <span class="strip-copy">
        <span class="comp-title">{t("ai.title")}</span>
        <span class="comp-sub">{t("ai.heroOffSub")}</span>
      </span>
    </button>
    <span class="badge" class:ok={aiOn} class:neutral={!aiOn}>{aiOn ? t("ai.onShort") : t("ai.offShort")}</span>
    <button class="chev" aria-label={t("ai.title")} onclick={() => store.openAdvanced("ai")}><Icon name="chevron" size={15} /></button>
  </div>

  {#if store.telegramInstalled}
    <div class="strip-card">
      <button class="strip-open" onclick={() => store.openAdvanced("telegram")}>
        <span class="comp-icon small tg"><Icon name="send" size={18} /></span>
        <span class="strip-copy">
          <span class="comp-title">Telegram</span>
          <span class="comp-sub">{proxyOn ? t("simple.proxyOn") : t("simple.proxyOff")}{#if tgwsInstalled} · <span class="mono">127.0.0.1:{settings?.tgws_port ?? 1443}</span>{/if}</span>
        </span>
      </button>
      {#if tgwsInstalled}
        <button class="mini-icon" onclick={copyLink} title={t("simple.copyLink")}><Icon name="copy" size={15} /></button>
        <button class="switch" class:on={proxyOn} aria-pressed={proxyOn} aria-label={proxyOn ? t("simple.off") : t("simple.on")} disabled={store.busy} onclick={() => store.toggleProxy()}></button>
      {:else}
        <button class="btn small" onclick={() => store.installComponent("tgws")} disabled={store.busy}><Icon name="download" size={14} /> {t("simple.install")}</button>
      {/if}
      <button class="chev" aria-label={t("simple.openTelegram")} onclick={() => store.openAdvanced("telegram")}><Icon name="chevron" size={15} /></button>
    </div>
  {/if}
</div>

<style>
  .simple-page { max-width: 1124px; margin: 0 auto; display: flex; flex-direction: column; gap: 12px; }

  /* One wide hero: status + action on the left, named health metric on the right. */
  .hero-card {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 286px;
    align-items: stretch;
    overflow: hidden;
    border: 1px solid var(--line-soft);
    border-radius: var(--radius-xl);
    background:
      radial-gradient(560px 260px at 14% 15%, var(--accent-soft), transparent 65%),
      var(--card-grad);
    box-shadow: var(--shadow);
  }
  .hero-card.on {
    border-color: color-mix(in srgb, var(--good) 40%, transparent);
    background:
      radial-gradient(560px 260px at 14% 15%, color-mix(in srgb, var(--good) 11%, transparent), transparent 65%),
      var(--card-grad);
  }
  .hero-main { display: flex; align-items: center; gap: 22px; padding: 20px 24px; min-width: 0; }
  .orb {
    width: 88px; height: 88px; flex: none; display: grid; place-items: center; border-radius: 50%;
    color: var(--on-accent);
    background: radial-gradient(circle at 34% 28%, #fff, var(--accent) 40%, var(--accent-2) 100%);
    box-shadow: 0 0 42px var(--accent-soft-2), inset 0 0 18px rgba(255,255,255,.26);
  }
  .orb.on {
    color: var(--on-good);
    background: radial-gradient(circle at 34% 28%, #effff8, var(--good) 52%, #2a9c72);
    box-shadow: 0 0 44px color-mix(in srgb, var(--good) 28%, transparent), inset 0 0 18px rgba(255,255,255,.24);
  }
  .hero-copy { min-width: 0; }
  .kicker { font-size: 10px; letter-spacing: .13em; text-transform: uppercase; font-weight: 750; color: var(--accent-2); }
  .hero-card.on .kicker { color: var(--good); }
  .hero-copy h1 { margin: 3px 0 3px; font-size: clamp(25px, 2.9vw, 34px); line-height: 1.08; letter-spacing: -.035em; font-weight: 790; }
  .strategy-line { color: var(--muted); font-size: 12.5px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 520px; }
  .hero-actions { display: flex; gap: 8px; flex-wrap: wrap; margin-top: 14px; }
  .hero-main-btn { height: 36px; padding: 0 16px; }
  .hero-side { display: flex; flex-direction: column; justify-content: center; gap: 10px; padding: 16px 20px; border-left: 1px solid var(--line-soft); min-width: 0; }
  .side-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 10px; }
  .side-label { color: var(--muted); font-size: 9.5px; font-weight: 750; letter-spacing: .09em; text-transform: uppercase; }
  .health-value { font-size: 31px; font-weight: 790; letter-spacing: -.04em; line-height: 1.05; margin-top: 2px; }
  .health-value small { font-size: 12px; color: var(--muted); font-weight: 650; letter-spacing: 0; }
  .side-check { text-align: right; padding-top: 2px; min-width: 0; }
  .side-date { color: var(--muted); font-size: 11px; line-height: 1.4; margin-top: 4px; }
  .health-bar { height: 5px; border-radius: 999px; background: var(--line-soft); overflow: hidden; }
  .health-bar span { display: block; height: 100%; border-radius: inherit; background: linear-gradient(90deg, var(--good), var(--accent-2)); }
  .side-metrics { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
  .side-metrics span { display: block; color: var(--muted); font-size: 9px; text-transform: uppercase; letter-spacing: .06em; font-weight: 650; }
  .side-metrics b { display: block; font-size: 11px; font-weight: 700; margin-top: 2px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .section-head { display: flex; align-items: flex-end; justify-content: space-between; gap: 14px; padding: 2px 1px 0; }
  .section-head h2 { font-size: 17px; font-weight: 780; letter-spacing: -.02em; }
  .section-head p { margin-top: 2px; color: var(--muted); font-size: 11.5px; }
  .text-btn { border: 0; background: transparent; color: var(--accent-2); display: inline-flex; align-items: center; gap: 3px; font-size: 11.5px; font-weight: 700; cursor: pointer; white-space: nowrap; }

  .component-stack { display: flex; flex-direction: column; gap: 9px; }
  .comp-card { display: flex; flex-direction: column; gap: 10px; padding: 14px 16px; border-radius: var(--radius); text-align: left; }
  .comp-card.on { border-color: color-mix(in srgb, var(--good) 34%, transparent); background: linear-gradient(180deg, color-mix(in srgb, var(--card) 95%, var(--good) 5%), var(--card-grad)); }
  .comp-head { display: flex; align-items: center; gap: 12px; }
  .comp-icon { width: 38px; height: 38px; flex: none; display: grid; place-items: center; border-radius: 11px; color: var(--accent); background: var(--accent-soft); border: 1px solid var(--accent-line); }
  .comp-card.on .comp-icon { color: var(--good); border-color: color-mix(in srgb, var(--good) 35%, transparent); background: color-mix(in srgb, var(--good) 10%, transparent); }
  .comp-icon.warp { color: var(--accent-3); background: color-mix(in srgb, var(--accent-3) 10%, transparent); border-color: color-mix(in srgb, var(--accent-3) 24%, transparent); }
  .comp-icon.small { width: 34px; height: 34px; border-radius: 10px; }
  .comp-icon.tg { color: var(--info); background: var(--accent-2-soft); border-color: var(--accent-2-line); }
  .comp-title-row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .comp-title { font-size: 13.5px; font-weight: 750; letter-spacing: -.01em; }
  .comp-sub { margin-top: 2px; color: var(--muted); font-size: 11px; line-height: 1.4; }
  .comp-head .switch { margin-left: auto; flex: none; }
  .comp-foot { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; padding-top: 9px; border-top: 1px solid var(--line-soft); }
  .engine-tag { color: var(--muted); font-size: 11px; margin-right: 3px; }
  .comp-score { color: var(--good); font-size: 11px; font-weight: 700; display: inline-flex; align-items: center; gap: 4px; }
  .mini { display: inline-flex; align-items: center; gap: 5px; padding: 5px 9px; border: 1px solid var(--line-soft); border-radius: 9px; background: var(--panel-bg); color: var(--text); font-size: 11px; font-weight: 600; cursor: pointer; }
  .mini:hover:not(:disabled) { border-color: var(--accent-line); background: var(--accent-soft); }
  .comp-actions { display: flex; gap: 7px; }

  .strip-card { display: flex; align-items: center; gap: 11px; padding: 10px 14px; border: 1px solid var(--line-soft); border-radius: var(--radius); background: var(--card-grad); box-shadow: var(--shadow); }
  .strip-open { flex: 1; min-width: 0; display: flex; align-items: center; gap: 11px; padding: 0; border: 0; background: transparent; color: inherit; text-align: left; cursor: pointer; }
  .strip-copy { display: flex; flex-direction: column; min-width: 0; }
  .strip-copy .comp-sub { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .mini-icon, .chev { width: 28px; height: 28px; flex: none; display: grid; place-items: center; border: 1px solid var(--line-soft); border-radius: 50%; background: transparent; color: var(--muted); cursor: pointer; }
  .mini-icon:hover, .chev:hover { color: var(--text); border-color: var(--accent-line); background: var(--hover); }

  @media (max-width: 980px) {
    .hero-card { grid-template-columns: minmax(0, 1fr); }
    .hero-side { border-left: 0; border-top: 1px solid var(--line-soft); padding: 12px 16px; }
    .hero-main { padding: 16px 18px; }
  }
  @media (max-height: 700px) and (max-width: 980px) {
    .simple-page { gap: 8px; }
    .hero-main { padding: 10px 12px; gap: 12px; }
    .orb { width: 52px; height: 52px; }
    .hero-copy h1 { font-size: 22px; margin: 1px 0; }
    .strategy-line { font-size: 10.5px; }
    .hero-actions { margin-top: 7px; gap: 6px; }
    .hero-actions .btn { height: 29px; padding: 0 10px; font-size: 10.5px; }
    .hero-side { padding: 8px 12px; flex-direction: row; align-items: center; flex-wrap: wrap; gap: 8px 12px; }
    .side-head { flex: 1; min-width: 180px; align-items: center; }
    .health-value { font-size: 22px; }
    .side-check .side-label { display: none; }
    .health-bar { width: 100%; order: 5; }
    .side-metrics { flex: 1; min-width: 200px; }
    .section-head p { display: none; }
    .section-head h2 { font-size: 15px; }
    .comp-card { padding: 9px 12px; gap: 7px; }
    .comp-card .comp-icon { width: 32px; height: 32px; border-radius: 9px; }
    .comp-card .comp-title { font-size: 12.5px; }
    .comp-card .comp-sub { font-size: 10px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .comp-foot { padding-top: 6px; gap: 5px; }
    .comp-foot .mini { padding: 3px 7px; font-size: 10px; }
    .engine-tag, .comp-score { font-size: 10px; }
    .strip-card { padding: 8px 11px; }
    .strip-copy .comp-sub { font-size: 10px; }
  }
</style>
