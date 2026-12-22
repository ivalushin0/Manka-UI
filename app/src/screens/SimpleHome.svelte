<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { copyText, engineComponentId, engineTitle, fmtBytes, fmtTime, fmtUptime } from "../lib/utils";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import type { SiteResult, TrafficSnapshot } from "../lib/types";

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
  let pulseBusy = $state<Record<string, boolean>>({});
  let pulseCache = $state<Record<string, { ok: boolean; ms: number | null }>>({});

  const title = $derived(running ? t("simple.titleOn") : t("simple.titleOff"));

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

  const aiSummary = $derived.by(() => {
    const selected = settings?.ai_services ?? [];
    if (!aiOn || !selected.length) return null;
    const ok = selected.filter((id) => store.chosenFor(id) !== null).length;
    return `${ok}/${selected.length}`;
  });

  const lastCheck = $derived(
    settings?.last_check
      ? t("simple.checkedAt", { time: fmtTime(settings.last_check) })
      : t("simple.pulseIdle"),
  );

  function deriveGroupPulse(groupId: string): { ok: boolean; ms: number | null } | null {
    if (pulseCache[groupId]) return pulseCache[groupId];
    const group = store.data?.target_groups.find((g) => g.id === groupId);
    const results = store.serviceResults;
    if (!group || !results?.length) return null;
    const matched = results.filter((r) =>
      group.urls.some((u) => r.url === u) ||
      (groupId === "discord" && r.url.includes("discord")),
    );
    if (!matched.length) return null;
    const okList = matched.filter((r) => r.ok > 0);
    const msList = okList.filter((r) => r.avg_ms > 0);
    const avg = msList.length
      ? Math.round(msList.reduce((s, r) => s + r.avg_ms, 0) / msList.length)
      : null;
    return { ok: okList.length > 0, ms: avg };
  }

  /** Zero-background-load Service Pulse: shows cached results and only runs a
   *  targeted single-service probe when the user explicitly clicks a pill. */
  const pulseItems = $derived.by(() => {
    const items: {
      id: string;
      label: string;
      status: "ok" | "bad" | "idle";
      meta: string;
      action: () => void;
    }[] = [];

    for (const [id, label] of [
      ["youtube", "YouTube"],
      ["discord", "Discord"],
    ] as const) {
      const p = deriveGroupPulse(id);
      items.push({
        id,
        label,
        status: p ? (p.ok ? "ok" : "bad") : "idle",
        meta: pulseBusy[id]
          ? "…"
          : p
            ? p.ok
              ? p.ms != null
                ? `${p.ms} ${t("common.ms")}`
                : "OK"
              : "—"
            : "—",
        action: () => void probeOneService(id),
      });
    }

    if (store.telegramInstalled) {
      items.push({
        id: "telegram",
        label: "Telegram",
        status: proxyOn ? "ok" : "idle",
        meta: proxyOn ? `:${settings?.tgws_port ?? 1443}` : t("ai.offShort"),
        action: () => store.openAdvanced("telegram"),
      });
    }

    if (store.serviceActive || aiOn) {
      items.push({
        id: "ai",
        label: t("ai.title"),
        status: aiOn ? "ok" : "idle",
        meta: aiOn ? (aiSummary ?? t("ai.onShort")) : t("ai.offShort"),
        action: () => store.openAdvanced("ai"),
      });
    }
    return items;
  });

  async function probeOneService(groupId: string) {
    if (pulseBusy[groupId]) return;
    const group = store.data?.target_groups.find((g) => g.id === groupId);
    if (!group?.urls.length) return;
    pulseBusy = { ...pulseBusy, [groupId]: true };
    try {
      const urls = group.urls.slice(0, 2);
      const res: SiteResult[] = await api.probeTargets(urls, 1, 5);
      const okList = res.filter((r) => r.ok > 0);
      const msList = okList.filter((r) => r.avg_ms > 0);
      const ms = msList.length
        ? Math.round(msList.reduce((s, r) => s + r.avg_ms, 0) / msList.length)
        : null;
      pulseCache = { ...pulseCache, [groupId]: { ok: okList.length > 0, ms } };
    } catch (e) {
      store.fail(e);
    } finally {
      pulseBusy = { ...pulseBusy, [groupId]: false };
    }
  }

  async function toggleAiCard() {
    if (!store.serviceActive) {
      store.openAdvanced("ai");
      return;
    }
    await store.aiSetEnabled(!aiOn);
  }

  async function copyLink() {
    if (await copyText(tgLink)) store.notify(t("common.linkCopied"));
    else store.fail(t("home.copyLinkFailed"));
  }

  // Modular cards shown in the 2-column grid — only components relevant to
  // what the user actually has installed or enabled.
  const secondaryCount = $derived(
    1 + (store.telegramInstalled ? 1 : 0) + (warpInstalled ? 1 : 0),
  );

  onMount(() => {
    if (store.warpInstalled && !store.warp) void store.refreshWarp();
    if (store.serviceActive && !store.ai) void store.refreshAi();
    let alive = true;
    async function tick() {
      try {
        const next = await api.trafficSnapshot();
        if (alive) traffic = next;
      } catch {
        /* monitor is optional */
      }
    }
    void tick();
    const timer = window.setInterval(tick, 5000);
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
      <div class="orb" class:on={running}><Icon name="shield" size={34} /></div>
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
        <span class="side-label">{t("simple.pulse")}</span>
        <span class="health-inline" class:ok={score != null && score >= 60}>
          {score != null ? `${score}%` : "—"}
        </span>
      </div>
      <div class="health-bar"><span style="width:{Math.max(0, Math.min(100, score ?? 0))}%"></span></div>

      <div class="pulse-grid">
        {#each pulseItems as item (item.id)}
          <button
            class="pulse-chip"
            class:ok={item.status === "ok"}
            class:bad={item.status === "bad"}
            onclick={item.action}
            title={t("simple.pulseHint")}
          >
            <span class="pulse-name">
              <span
                class="dot"
                class:ok={item.status === "ok"}
                class:bad={item.status === "bad"}
              ></span>
              {item.label}
            </span>
            <span class="pulse-meta">{item.meta}</span>
          </button>
        {/each}
      </div>

      <div class="side-foot">
        <span>{lastCheck}</span>
        {#if traffic}
          <span class="mono">{fmtBytes(traffic.download_bps)}/s</span>
        {/if}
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

  <section class="mod-grid" class:odd-secondary={secondaryCount % 2 === 1}>
    <!-- Primary DPI Engine (always shown; spans full width when paired with even/odd modularity) -->
    <section class="card comp-card primary-mod" class:on={running}>
      <div class="comp-head">
        <span class="comp-icon"><Icon name="shield" size={19} /></span>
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
        <div class="comp-foot">
          <button class="mini" onclick={() => store.openAdvanced("strategies")}><Icon name="layers" size={13} /> {t("simple.configure")}</button>
          <button class="mini" onclick={() => store.runDiagnostics()} disabled={store.diagnosticsBusy}><Icon name="stethoscope" size={13} /> {store.diagnosticsBusy ? t("simple.checking") : t("simple.check")}</button>
          {#if running && store.data?.engine.uptime_sec}
            <span class="dim small">· {fmtUptime(store.data.engine.uptime_sec)}</span>
          {/if}
          <span class="grow"></span>
          {#if score != null}<span class="comp-score"><Icon name="check" size={13} /> {score}%</span>{/if}
        </div>
      {:else}
        <div class="comp-actions">
          <button class="btn primary small" onclick={() => store.installComponent(engineComponentId(settings?.engine))} disabled={store.busy}>
            <Icon name="download" size={14} /> {t("simple.install")}
          </button>
        </div>
      {/if}
    </section>

    <!-- AI Smart DNS (direct switch when service is active) -->
    <section class="card comp-card" class:on={aiOn}>
      <div class="comp-head">
        <span class="comp-icon ai"><Icon name="sparkles" size={19} /></span>
        <button class="comp-link" onclick={() => store.openAdvanced("ai")}>
          <span class="comp-title-row">
            <span class="comp-title">{t("ai.title")}</span>
            {#if aiOn && aiSummary}
              <span class="badge ok">{aiSummary}</span>
            {/if}
          </span>
          <span class="comp-sub">{t("ai.heroOffSub")}</span>
        </button>
        <button
          class="switch"
          class:on={aiOn}
          aria-pressed={aiOn}
          aria-label={t("ai.title")}
          disabled={store.aiBusy || store.busy || (!store.serviceActive && !aiOn)}
          onclick={toggleAiCard}
        ></button>
      </div>
      <div class="comp-foot">
        <button class="mini" onclick={() => store.openAdvanced("ai")}><Icon name="sliders" size={13} /> {t("simple.configure")}</button>
        <span class="grow"></span>
        <span class="small dim">{aiOn ? t("ai.onShort") : t("ai.offShort")}</span>
      </div>
    </section>

    <!-- Telegram Proxy (only shown when Telegram Desktop is installed) -->
    {#if store.telegramInstalled}
      <section class="card comp-card" class:on={proxyOn}>
        <div class="comp-head">
          <span class="comp-icon tg"><Icon name="send" size={19} /></span>
          <button class="comp-link" onclick={() => store.openAdvanced("telegram")}>
            <span class="comp-title-row">
              <span class="comp-title">Telegram</span>
              {#if tgwsInstalled}
                <span class="badge" class:ok={proxyOn} class:neutral={!proxyOn}>{proxyOn ? t("ai.onShort") : t("ai.offShort")}</span>
              {/if}
            </span>
            <span class="comp-sub">
              {proxyOn ? t("simple.proxyOn") : t("simple.proxyOff")}{#if tgwsInstalled} · <span class="mono">:{settings?.tgws_port ?? 1443}</span>{/if}
            </span>
          </button>
          {#if tgwsInstalled}
            <button
              class="switch"
              class:on={proxyOn}
              aria-pressed={proxyOn}
              aria-label={proxyOn ? t("simple.off") : t("simple.on")}
              disabled={store.busy}
              onclick={() => store.toggleProxy()}
            ></button>
          {/if}
        </div>
        <div class="comp-foot">
          {#if tgwsInstalled}
            <button class="mini" onclick={copyLink}><Icon name="copy" size={13} /> {t("simple.copyLink")}</button>
            <button class="mini" onclick={() => store.openAdvanced("telegram")}><Icon name="sliders" size={13} /> {t("simple.configure")}</button>
          {:else}
            <button class="btn small" onclick={() => store.installComponent("tgws")} disabled={store.busy}>
              <Icon name="download" size={13} /> {t("simple.install")}
            </button>
          {/if}
        </div>
      </section>
    {/if}

    <!-- Cloudflare WARP (only shown when WARP client is installed) -->
    {#if warpInstalled}
      <section class="card comp-card" class:on={store.warp?.connected ?? false}>
        <div class="comp-head">
          <span class="comp-icon warp"><Icon name="cloud" size={19} /></span>
          <button class="comp-link" onclick={() => store.openAdvanced("warp")}>
            <span class="comp-title-row">
              <span class="comp-title">Cloudflare WARP</span>
              <span class="badge" class:ok={store.warp?.connected} class:neutral={!store.warp?.connected}>{warpState}</span>
            </span>
            <span class="comp-sub">{t("warp.mode")}: {warpRoute}</span>
          </button>
          <button
            class="switch"
            class:on={store.warp?.connected ?? false}
            aria-pressed={store.warp?.connected ?? false}
            aria-label={store.warp?.connected ? t("warp.disconnect") : t("warp.connect")}
            disabled={store.warpBusy}
            onclick={() => store.toggleWarp()}
          ></button>
        </div>
        <div class="comp-foot">
          <button class="mini" onclick={() => store.openAdvanced("warp")}><Icon name="sliders" size={13} /> {t("simple.configure")}</button>
        </div>
      </section>
    {/if}
  </section>
</div>

<style>
  .simple-page { max-width: 1100px; margin: 0 auto; display: flex; flex-direction: column; gap: 13px; }

  .hero-card {
    display: grid;
    grid-template-columns: minmax(0, 1.15fr) 316px;
    align-items: stretch;
    overflow: hidden;
    border: 1px solid var(--line-soft);
    border-radius: var(--radius-xl);
    background:
      radial-gradient(520px 260px at 14% 15%, var(--accent-soft), transparent 65%),
      var(--surface-1, var(--card));
    box-shadow: inset 0 1px 0 var(--card-sheen), var(--shadow);
    transition: border-color 0.22s ease, background 0.22s ease;
  }
  .hero-card.on {
    border-color: color-mix(in srgb, var(--good) 38%, transparent);
    background:
      radial-gradient(520px 260px at 14% 15%, color-mix(in srgb, var(--good) 12%, transparent), transparent 65%),
      var(--surface-1, var(--card));
  }

  .hero-main { display: flex; align-items: center; gap: 20px; padding: 20px 24px; min-width: 0; }
  .orb {
    width: 82px; height: 82px; flex: none; display: grid; place-items: center; border-radius: 50%;
    color: var(--on-accent);
    background: radial-gradient(circle at 34% 28%, #fff, var(--accent) 44%, var(--accent-2) 100%);
    box-shadow: 0 0 38px var(--accent-soft-2), inset 0 0 16px rgba(255,255,255,.26);
    transition: box-shadow 0.25s ease;
  }
  .orb.on {
    color: var(--on-good);
    background: radial-gradient(circle at 34% 28%, #effff8, var(--good) 52%, #1d9a6c);
    box-shadow: 0 0 42px color-mix(in srgb, var(--good) 32%, transparent), inset 0 0 16px rgba(255,255,255,.24);
  }
  .hero-copy { min-width: 0; }
  .kicker { font-size: 10px; letter-spacing: .13em; text-transform: uppercase; font-weight: 750; color: var(--accent-2); }
  .hero-card.on .kicker { color: var(--good); }
  .hero-copy h1 { margin: 3px 0 3px; font-size: clamp(24px, 2.8vw, 32px); line-height: 1.08; letter-spacing: -.035em; font-weight: 790; }
  .strategy-line { color: var(--muted); font-size: 12.5px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 500px; }
  .hero-actions { display: flex; gap: 8px; flex-wrap: wrap; margin-top: 13px; }
  .hero-main-btn { height: 36px; padding: 0 16px; }

  /* Right panel: Zero-load Service Pulse */
  .hero-side {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 9px;
    padding: 16px 18px;
    border-left: 1px solid var(--line-soft);
    background: color-mix(in srgb, var(--surface-2, var(--card-2)) 45%, transparent);
    min-width: 0;
  }
  .side-head { display: flex; align-items: baseline; justify-content: space-between; gap: 8px; }
  .side-label { color: var(--muted); font-size: 10px; font-weight: 750; letter-spacing: .09em; text-transform: uppercase; }
  .health-inline { font-size: 20px; font-weight: 800; letter-spacing: -.03em; color: var(--text); }
  .health-inline.ok { color: var(--good); }
  .health-bar { height: 4px; border-radius: 999px; background: var(--line-soft); overflow: hidden; }
  .health-bar span { display: block; height: 100%; border-radius: inherit; background: linear-gradient(90deg, var(--good), var(--accent-2)); transition: width 0.3s ease; }

  .pulse-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 6px;
  }
  .pulse-chip {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 6px 8px;
    border-radius: 10px;
    border: 1px solid var(--line-soft);
    background: var(--inset-bg);
    color: var(--text);
    font-size: 11px;
    cursor: pointer;
    min-width: 0;
    transition: 0.14s ease;
  }
  .pulse-chip:hover { border-color: var(--accent-line); background: var(--hover); }
  .pulse-chip.ok { border-color: color-mix(in srgb, var(--good) 28%, transparent); }
  .pulse-chip.bad { border-color: color-mix(in srgb, var(--bad) 34%, transparent); }
  .pulse-name { display: inline-flex; align-items: center; gap: 5px; font-weight: 650; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pulse-name .dot { width: 6px; height: 6px; }
  .pulse-meta { font-size: 10px; color: var(--dim); font-variant-numeric: tabular-nums; flex: none; }

  .side-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 10.5px;
    color: var(--dim);
  }

  .section-head { display: flex; align-items: flex-end; justify-content: space-between; gap: 14px; padding: 2px 1px 0; }
  .section-head h2 { font-size: 16.5px; font-weight: 780; letter-spacing: -.02em; }
  .section-head p { margin-top: 2px; color: var(--muted); font-size: 11.5px; }
  .text-btn { border: 0; background: transparent; color: var(--accent-2); display: inline-flex; align-items: center; gap: 3px; font-size: 11.5px; font-weight: 700; cursor: pointer; white-space: nowrap; }

  /* Modular 2-column grid */
  .mod-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 11px;
  }
  /* Keep symmetry: if total cards is odd (1 primary + even secondaries), span primary across 2 columns */
  .mod-grid:not(.odd-secondary) .primary-mod {
    grid-column: 1 / -1;
  }

  .comp-card {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 10px;
    padding: 14px 16px;
    border-radius: var(--radius);
    text-align: left;
  }
  .comp-card.on {
    border-color: color-mix(in srgb, var(--good) 32%, transparent);
    background: linear-gradient(
      180deg,
      color-mix(in srgb, var(--surface-1, var(--card)) 94%, var(--good) 6%),
      var(--surface-1, var(--card))
    );
  }
  .comp-head { display: flex; align-items: center; gap: 11px; }
  .comp-link {
    flex: 1;
    min-width: 0;
    border: 0;
    padding: 0;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }
  .comp-icon {
    width: 36px; height: 36px; flex: none; display: grid; place-items: center; border-radius: 11px;
    color: var(--accent); background: var(--accent-soft); border: 1px solid var(--accent-line);
  }
  .comp-card.on .comp-icon { color: var(--good); border-color: color-mix(in srgb, var(--good) 35%, transparent); background: color-mix(in srgb, var(--good) 11%, transparent); }
  .comp-icon.tg { color: var(--accent-2); background: var(--accent-2-soft); border-color: var(--accent-2-line); }
  .comp-icon.ai { color: var(--accent); background: var(--accent-soft); border-color: var(--accent-line); }
  .comp-icon.warp { color: var(--accent-3); background: color-mix(in srgb, var(--accent-3) 10%, transparent); border-color: color-mix(in srgb, var(--accent-3) 24%, transparent); }
  .comp-title-row { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; }
  .comp-title { font-size: 13.5px; font-weight: 740; letter-spacing: -.01em; }
  .comp-sub { margin-top: 2px; color: var(--muted); font-size: 11px; line-height: 1.38; display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .comp-head .switch { margin-left: auto; flex: none; }
  .comp-foot { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; padding-top: 9px; border-top: 1px solid var(--line-soft); }
  .comp-score { color: var(--good); font-size: 11px; font-weight: 700; display: inline-flex; align-items: center; gap: 4px; }
  .mini {
    display: inline-flex; align-items: center; gap: 5px; padding: 5px 9px;
    border: 1px solid var(--line-soft); border-radius: 9px; background: var(--surface-2, var(--panel-bg));
    color: var(--text); font-size: 11px; font-weight: 600; cursor: pointer; transition: 0.14s ease;
  }
  .mini:hover:not(:disabled) { border-color: var(--accent-line); background: var(--accent-soft); }
  .comp-actions { display: flex; gap: 7px; }

  @media (max-width: 980px) {
    .hero-card { grid-template-columns: minmax(0, 1fr); }
    .hero-side { border-left: 0; border-top: 1px solid var(--line-soft); padding: 12px 16px; }
    .hero-main { padding: 16px 18px; }
  }

  @media (max-width: 720px) {
    .mod-grid { grid-template-columns: minmax(0, 1fr); }
    .mod-grid:not(.odd-secondary) .primary-mod { grid-column: auto; }
  }

  @media (max-height: 700px) and (max-width: 980px) {
    .simple-page { gap: 8px; }
    .hero-main { padding: 10px 14px; gap: 12px; }
    .orb { width: 52px; height: 52px; }
    .hero-copy h1 { font-size: 21px; margin: 1px 0; }
    .strategy-line { font-size: 10.5px; }
    .hero-actions { margin-top: 7px; gap: 6px; }
    .hero-actions .btn { height: 29px; padding: 0 10px; font-size: 10.5px; }
    .hero-side { padding: 8px 12px; gap: 6px; }
    .pulse-grid { grid-template-columns: repeat(4, minmax(0, 1fr)); }
    .pulse-chip { padding: 4px 6px; font-size: 10px; }
    .side-foot { display: none; }
    .section-head p { display: none; }
    .section-head h2 { font-size: 14px; }
    .comp-card { padding: 10px 12px; gap: 7px; }
    .comp-foot { padding-top: 7px; }
  }
</style>
