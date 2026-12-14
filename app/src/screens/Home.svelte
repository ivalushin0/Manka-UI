<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { copyText, engineTitle, fmtTime, fmtUptime, percent, sourceTitle } from "../lib/utils";
  import { api } from "../lib/api";
  import { locale, t } from "../lib/i18n.svelte";

  const settings = $derived(store.settings);
  const active = $derived(store.activeStrategy);
  const engine = $derived(store.data?.engine);
  const zapret = $derived(
    (store.data?.components ?? []).find((c) => c.id === (settings?.engine ?? "zapret2")),
  );
  const tgws = $derived(store.data?.components.find((c) => c.id === "tgws"));
  const proxyOn = $derived(store.data?.proxy.running ?? false);
  const dpiInstalled = $derived(
    (store.data?.components ?? []).some((c) => c.installed && c.kind !== "proxy"),
  );

  // One visible name for the engine everywhere: Zapret 2 / Zapret 1 / ByeDPI.
  // "legacy" and winws/winws2 stay in the technical details, not in the UI.
  const engineName = $derived(engineTitle(settings?.engine ?? "zapret2"));
  const engineHint = $derived(
    settings?.engine === "zapret"
      ? t("home.engineHint1")
      : settings?.engine === "byedpi"
        ? t("home.engineHintByedpi", { port: settings?.byedpi_port ?? 1080 })
        : t("home.engineHint2"),
  );
  const scopeHint = $derived(
    settings?.bypass_scope === "all" ? t("home.scopeAllHint") : t("home.scopeListHint"),
  );

  // `active.score` is the score from the last autoselect run, while
  // `last_check_rate` is the newest probe result. Showing both produced two
  // different percentages for the same strategy (76% and 90% on Home).
  const activeRate = $derived(
    settings?.last_check_rate != null && settings.last_check_rate >= 0
      ? settings.last_check_rate
      : active?.score ?? null,
  );

  const powerClass = $derived(
    store.engineRunning ? "on" : settings?.enabled ? "warn" : store.canControl ? "" : "bad",
  );

  const stateText = $derived(
    store.engineRunning
      ? t("home.stateOn")
      : store.busy
        ? t("home.stateApplying")
        : !store.canControl
          ? t("home.needAdmin")
          : settings?.enabled
            ? t("home.stateEngineStopped")
            : t("home.stateOff"),
  );

  const groups = $derived.by(() => {
    const results = store.serviceResults;
    if (!results) return [];
    const selected = new Set(settings?.targets ?? []);
    return (store.data?.target_groups ?? [])
      .filter((g) => selected.has(g.id))
      .map((g) => {
        const rs = results.filter((r) => g.urls.includes(r.url));
        const ok = rs.reduce((n, r) => n + r.ok, 0);
        const total = rs.reduce((n, r) => n + r.total, 0);
        return { ...g, ok, total, pc: percent(ok, total), failed: rs.filter((r) => r.ok < r.total) };
      })
      .filter((g) => g.total > 0);
  });

  const overall = $derived.by(() => {
    const results = store.serviceResults;
    if (!results) return null;
    const ok = results.reduce((n, r) => n + r.ok, 0);
    const total = results.reduce((n, r) => n + r.total, 0);
    return { ok, total, pc: percent(ok, total) };
  });

  const tgLink = $derived(
    settings ? `tg://proxy?server=127.0.0.1&port=${settings.tgws_port}&secret=dd${settings.tgws_secret}` : "",
  );

  /** Turn the stored technical name into something readable on Home. */
  function strategyLabel(): string {
    if (!active) return "";
    const modes = [
      ...new Set(
        [...active.template.matchAll(/--(?:lua|dpi)-desync=([a-z_]+)/g)].map((m) => m[1]),
      ),
    ];
    if (active.source === "auto" && modes.length) {
      const engine = engineTitle(active.engine);
      return `${engine} · ${modes.slice(0, 3).join(" + ")}`;
    }
    return active.name;
  }

  async function copyLink() {
    if (await copyText(tgLink)) store.notify(t("common.linkCopied"));
    else store.fail(t("home.copyLinkFailed"));
  }

  async function openLink() {
    try {
      await api.openUrl(tgLink);
    } catch (e) {
      store.fail(e);
    }
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <div class="page-title">Manka</div>
      <div class="page-sub">{t("home.subtitle")}</div>
    </div>
    <button class="btn small" onclick={() => store.refresh()} disabled={store.busy}>
      <Icon name="refresh" size={15} /> {t("common.refresh")}
    </button>
  </div>

  {#if store.appUpdate}
    <div class="card update-card">
      <span class="update-pulse"><Icon name="download" size={18} /></span>
      <div class="grow">
        <div class="name">{t("home.updateReady", { version: store.appUpdate.version })}</div>
        <div class="sub small muted">
          {t("home.updateHint")}
          {#if store.appUpdate.date}
            {t("app.updateFrom", { date: new Date(store.appUpdate.date).toLocaleDateString(locale()) })}.
          {/if}
        </div>
      </div>
      <button class="btn small ghost" onclick={() => store.openSettings()}>
        {t("app.whatsNew")}
      </button>
      <button class="btn small primary" onclick={() => store.installAppUpdate()} disabled={store.appUpdateInstalling}>
        {store.appUpdateInstalling ? t("app.updating") : t("app.update")}
      </button>
    </div>
  {/if}

  {#if store.data?.orphans?.length}
    <div class="banner bad">
      <Icon name="bolt" size={20} />
      <span class="grow">
        {t("home.orphansTitle")}
        <span class="dim">
          — {store.data.orphans.map((o) => `${o.name} (PID ${o.pid})`).join(", ")}
        </span>
        <div class="small" style="margin-top:4px;opacity:0.85">
          {store.elevated ? t("home.orphansBody") : t("home.orphansRelaunchHint")}
        </div>
      </span>
      {#if store.elevated}
        <button class="btn small danger" onclick={() => store.killOrphans()} disabled={store.busy}>
          {t("home.orphansKill")}
        </button>
      {/if}
    </div>
  {/if}

  {#if !zapret?.installed}
    <div class="banner">
      <Icon name="package" size={20} />
      <span class="grow">{t("home.zapretNotInstalled")}</span>
      <button class="btn small primary" onclick={() => store.installComponent(settings?.engine ?? "zapret")} disabled={store.busy}>
        <Icon name="download" size={14} /> {t("common.install")}
      </button>
    </div>
  {/if}

  <!-- ==================== состояние обхода ==================== -->
  <section class="card status-card">
    <div class="status-main">
      <button
        class="power sm {powerClass} {store.busy ? 'spin' : ''}"
        onclick={() => store.togglePower()}
        disabled={store.busy || (!store.canControl && !store.engineRunning)}
        title={store.canControl ? t("home.powerOn") : t("home.needAdmin")}
      >
        <Icon name="power" size={30} />
      </button>

      <div class="grow" style="min-width:0">
        <div class="row status-line">
          <span class="status-title">{stateText}</span>
          <span class="badge muted">{engineName}</span>
          {#if engine?.running}
            <span class="badge ok">{t("common.running")}</span>
          {:else if settings?.enabled}
            <span class="badge warn">{t("home.stateEngineStopped")}</span>
          {/if}
        </div>
        <div class="small dim status-hint">
          {#if !store.canControl}
            {t("home.needAdminDetail")}
          {:else if store.engineRunning}
            {t("home.statusRunningHint")}
          {:else}
            {t("home.powerHint")}
          {/if}
        </div>
        {#if settings?.enabled && !engine?.running && store.data?.engine_error}
          <div class="small status-error">{store.data.engine_error}</div>
        {/if}
        {#if engine?.running}
          <div class="row small muted status-meta">
            <span><Icon name="clock" size={13} /> {fmtUptime(engine.uptime_sec)}</span>
            <span>PID {engine.pid}</span>
          </div>
        {/if}
      </div>
    </div>

    <div class="strategy-panel">
      <div class="grow" style="min-width:0">
        <div class="small dim">{t("home.currentStrategy")}</div>
        {#if active}
          <div class="strategy-name" title={active.name}>{strategyLabel()}</div>
          <div class="row small dim strategy-meta">
            <span>{sourceTitle(active.source)}</span>
            {#if activeRate != null}
              <span>· {t("home.lastCheck", { rate: activeRate })}</span>
            {/if}
          </div>
        {:else}
          <div class="strategy-empty">{t("home.noStrategy")}</div>
        {/if}
      </div>
      <div class="row strategy-actions">
        <button class="btn small" onclick={() => store.openBypass("strategies")}>
          <Icon name="layers" size={14} /> {t("home.changeStrategy")}
        </button>
        <button
          class="btn small"
          class:primary={!active}
          onclick={() => store.openBypass("auto")}
          title={t("home.pickStrategyHint")}
        >
          <Icon name="wand" size={14} /> {t("home.pickStrategy")}
        </button>
      </div>
    </div>

    <div class="mode-grid">
      {#if dpiInstalled}
        <label class="field">
          <span>{t("home.engineLabel")}</span>
          <select
            value={settings?.engine ?? "zapret2"}
            onchange={(e) =>
              store.saveSettings({
                engine: (e.target as HTMLSelectElement).value as import("../lib/types").Engine,
              })}
          >
            <option value="zapret2">{t("home.engineZapret2")}</option>
            <option value="zapret">{t("home.engineZapret1")}</option>
            <option value="byedpi">{t("home.engineByedpi")}</option>
          </select>
          <span class="small dim">{engineHint}</span>
        </label>
      {/if}
      <label class="field">
        <span>{t("home.bypassScope")}</span>
        <select
          value={settings?.bypass_scope ?? "list"}
          onchange={(e) =>
            store.saveSettings({ bypass_scope: (e.target as HTMLSelectElement).value })}
        >
          <option value="list">{t("home.scopeListOption")}</option>
          <option value="all">{t("home.scopeAllOption")}</option>
        </select>
        <span class="small dim">{scopeHint}</span>
      </label>
    </div>

    <div class="action-bar">
      <button
        class="btn"
        onclick={() => store.runDiagnostics()}
        disabled={store.diagnosticsBusy}
        title={t("home.diagnosticsHint")}
      >
        <Icon name="bolt" size={16} />
        {store.diagnosticsBusy ? t("common.checking") : t("nav.doctor")}
      </button>
      {#if settings?.last_known_good && settings.last_known_good !== active?.id}
        <button class="btn ghost" onclick={() => store.restoreKnownGood()} disabled={store.busy}>
          {t("home.restoreKnownGood")}
        </button>
      {/if}
      <button
        class="btn small danger ghost emergency"
        onclick={() => store.emergencyStop()}
        disabled={store.busy}
        title={t("home.emergencyStopHint")}
      >
        <Icon name="stop" size={15} /> {t("home.emergencyStop")}
      </button>
    </div>
    <div class="small dim action-note">{t("home.actionsHint")}</div>
    {#if settings?.last_check}
      <div class="small dim" style="margin-top:8px">
        {t("home.lastDiagnostics", { time: fmtTime(settings.last_check) })}
      </div>
    {/if}
  </section>

  <!-- ==================== Telegram-прокси ==================== -->
  <section class="card flat proxy-card">
    <div class="proxy-head">
      <span class="plate-icon"><Icon name="send" size={17} /></span>
      <div class="grow" style="min-width:0">
        <div class="row" style="gap:8px;flex-wrap:wrap">
          <span class="name">{t("engines.tgProxy")}</span>
          <span class="badge" class:ok={proxyOn} class:muted={!proxyOn}>
            {proxyOn ? t("common.running") : t("home.proxyOff")}
          </span>
        </div>
        <div class="small dim proxy-desc">
          {#if tgws?.installed}
            {t("home.proxyDesc", { port: settings?.tgws_port ?? 1443 })}
          {:else}
            {t("home.proxyNotInstalled")}
          {/if}
        </div>
      </div>
    </div>
    <div class="row proxy-actions">
      {#if tgws?.installed}
        <button
          class="btn small"
          class:primary={!proxyOn}
          class:danger={proxyOn}
          onclick={() => store.toggleProxy()}
          disabled={store.busy}
        >
          <Icon name={proxyOn ? "stop" : "play"} size={14} />
          {proxyOn ? t("common.stop") : t("common.start")}
        </button>
        <button class="btn small ghost" onclick={copyLink} title={t("home.copyLink")}>
          <Icon name="copy" size={14} /> {t("home.copyLink")}
        </button>
        <button class="btn small ghost" onclick={openLink} title={t("home.openTelegram")}>
          <Icon name="external" size={14} /> {t("home.openTelegram")}
        </button>
      {:else}
        <button class="btn small" onclick={() => store.openSettings("components")}>
          <Icon name="download" size={14} /> {t("common.install")}
        </button>
      {/if}
    </div>
  </section>

  {#if store.progress.zapret && !store.progress.zapret.stage.includes("Готово")}
    <div class="card flat">
      <div class="row-between small">
        <span>{store.progress.zapret.stage}</span>
        <span class="dim">{store.progress.zapret.percent}%</span>
      </div>
      <div class="progress" style="margin-top:9px"><span style="width:{store.progress.zapret.percent}%"></span></div>
    </div>
  {/if}

  {#if store.serviceResults && overall}
    <div class="card">
      <div class="card-title">
        <Icon name="bolt" size={17} /> {t("home.checkResult")}
        <span class="badge" class:ok={overall.pc >= 90} class:warn={overall.pc < 90 && overall.pc > 0} class:bad={overall.pc === 0}>
          {overall.pc}% · {overall.ok}/{overall.total}
        </span>
      </div>
      <div class="grid-3">
        {#each groups as g (g.id)}
          <div class="list-item">
            <span class="dot" class:ok={g.pc === 100} class:warn={g.pc > 0 && g.pc < 100} class:bad={g.pc === 0}></span>
            <div class="grow">
              <div class="name">{g.title}</div>
              <div class="sub">{t("home.requestsOf", { ok: g.ok, total: g.total })}</div>
            </div>
            <span class="badge" class:ok={g.pc === 100} class:warn={g.pc > 0 && g.pc < 100} class:bad={g.pc === 0}>{g.pc}%</span>
          </div>
        {/each}
      </div>
      {#if groups.some((g) => g.pc < 100)}
        <details style="margin-top:12px">
          <summary class="small muted" style="cursor:pointer">{t("home.whatFailed")}</summary>
          <div class="list" style="margin-top:9px">
            {#each groups.filter((g) => g.pc < 100) as g (g.id)}
              {#each g.failed as r (r.url)}
                <div class="small">
                  <span class="badge bad">{r.status ?? "ERR"}</span>
                  <span class="mono wrap">{r.url}</span>
                  {#if r.error}<span class="dim"> — {r.error}</span>{/if}
                </div>
              {/each}
            {/each}
          </div>
        </details>
      {/if}
    </div>
  {/if}
</div>

<style>
  .update-card {
    display: flex;
    align-items: center;
    gap: 14px;
    border-color: color-mix(in srgb, var(--good) 45%, transparent);
    background:
      linear-gradient(180deg, color-mix(in srgb, var(--good) 13%, transparent), transparent),
      var(--card-grad);
    animation: update-glow 2.6s ease-in-out infinite;
  }

  .update-card .name {
    font-weight: 600;
  }

  .update-pulse {
    width: 38px;
    height: 38px;
    border-radius: 12px;
    display: grid;
    place-items: center;
    flex: none;
    color: var(--on-good);
    background: linear-gradient(135deg, var(--good), var(--accent-2));
    box-shadow: 0 0 0 0 color-mix(in srgb, var(--good) 55%, transparent);
    animation: update-ping 2.6s ease-in-out infinite;
  }

  @keyframes update-glow {
    0%,
    100% {
      box-shadow: 0 0 0 transparent;
    }
    50% {
      box-shadow: 0 0 26px color-mix(in srgb, var(--good) 24%, transparent);
    }
  }

  @keyframes update-ping {
    0%,
    100% {
      box-shadow: 0 0 0 0 color-mix(in srgb, var(--good) 45%, transparent);
    }
    50% {
      box-shadow: 0 0 0 9px transparent;
    }
  }

  .status-main {
    display: flex;
    align-items: flex-start;
    gap: 16px;
  }

  .status-line {
    gap: 8px;
    flex-wrap: wrap;
  }

  .status-title {
    font-weight: 650;
    font-size: 17px;
  }

  .status-hint {
    margin-top: 4px;
    line-height: 1.5;
  }

  .status-error {
    margin-top: 6px;
    color: var(--bad);
  }

  .status-meta {
    margin-top: 8px;
    gap: 12px;
    flex-wrap: wrap;
  }

  .strategy-panel {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 16px;
    padding: 12px 14px;
    border: 1px solid var(--line-soft);
    border-radius: 14px;
    background: var(--inset-bg);
  }

  .strategy-name {
    font-weight: 600;
    font-size: 14px;
    margin-top: 2px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .strategy-meta {
    margin-top: 4px;
    gap: 5px;
    flex-wrap: wrap;
  }

  .strategy-empty {
    margin-top: 3px;
    line-height: 1.5;
    color: var(--muted);
    font-size: 12.5px;
  }

  .strategy-actions {
    flex: none;
    margin-left: auto;
    justify-content: flex-end;
    flex-wrap: wrap;
  }

  .mode-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(250px, 1fr));
    gap: 14px;
    margin-top: 16px;
  }

  .mode-grid .field {
    gap: 6px;
  }

  .action-bar {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    margin-top: 16px;
    padding-top: 14px;
    border-top: 1px solid var(--line-soft);
  }

  .action-bar .emergency {
    margin-left: auto;
  }

  .action-note {
    margin-top: 8px;
    line-height: 1.55;
  }

  .proxy-card {
    padding: 14px 16px;
  }

  .proxy-head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  .proxy-desc {
    margin-top: 4px;
    line-height: 1.5;
  }

  .proxy-actions {
    margin-top: 12px;
    flex-wrap: wrap;
  }

  .plate-icon {
    width: 34px;
    height: 34px;
    border-radius: 11px;
    display: grid;
    place-items: center;
    flex: none;
    color: var(--accent-2);
    background: var(--accent-2-soft);
    border: 1px solid var(--accent-2-line);
  }

  @media (max-width: 700px) {
    .strategy-panel {
      align-items: flex-start;
      flex-direction: column;
    }

    .strategy-actions {
      width: 100%;
      margin-left: 0;
      justify-content: flex-start;
    }

    .action-bar .emergency {
      margin-left: 0;
    }
  }
</style>
