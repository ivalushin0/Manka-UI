<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import { onMount } from "svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import { fmtTime } from "../lib/utils";
  import type { InstalledApp, RunningApp, ServiceProfile, SiteResult } from "../lib/types";

  let { embedded = false }: { embedded?: boolean } = $props();

  const settings = $derived(store.settings);
  const apps = $derived(store.installedApps);
  const known = $derived(apps.filter((a) => a.kind !== "unknown"));
  const others = $derived(apps.filter((a) => a.kind === "unknown"));
  const profiles = $derived(settings?.service_profiles ?? {});
  const activeName = $derived(store.activeStrategy?.name ?? t("services.noGlobal"));

  let openTargets = $state<string | null>(null);
  let showOthers = $state(false);
  let runningApps = $state<RunningApp[]>([]);
  let appChoice = $state("");
  let appsBusy = $state(false);
  let appsLoaded = $state(false);

  type Tone = "ok" | "warn" | "bad" | "muted";

  const blockedCount = $derived(
    known.filter((a) => {
      const status = appStatus(a);
      return status.tone === "bad" && a.kind !== "telegram" && a.kind !== "ai";
    }).length,
  );

  onMount(() => {
    if (!store.appsScanned && !store.appsScanBusy) void store.scanApps();
    if (!appsLoaded && !appsBusy) void loadRunningApps();
  });

  async function loadRunningApps() {
    appsBusy = true;
    try {
      runningApps = await api.runningApps();
      appsLoaded = true;
      if (!runningApps.some((a) => a.path === appChoice)) appChoice = runningApps[0]?.path ?? "";
    } catch (e) {
      store.fail(e);
    } finally {
      appsBusy = false;
    }
  }

  function addAppRule() {
    if (!appChoice || !settings) return;
    const app = runningApps.find((a) => a.path === appChoice);
    if (!app) return;
    if (settings.app_rules.some((r) => r.path.toLowerCase() === app.path.toLowerCase())) {
      store.notify(t("settings.appAlreadyAdded"));
      return;
    }
    void store.saveSettings({
      app_rules: [...settings.app_rules, { name: app.name, path: app.path, enabled: true }],
    });
    store.notify(t("settings.appAdded", { name: app.name }));
  }

  function removeAppRule(path: string) {
    if (!settings) return;
    void store.saveSettings({ app_rules: settings.app_rules.filter((r) => r.path !== path) });
  }

  function profileFor(app: InstalledApp): ServiceProfile | null {
    return app.profile_key ? (profiles[app.profile_key] ?? null) : null;
  }

  function profileMissing(profile: ServiceProfile): boolean {
    return !store.strategies.some((s) => s.id === profile.strategy_id);
  }

  function resultsFor(app: InstalledApp): SiteResult[] {
    return store.appResults[app.id] ?? [];
  }

  function resultFor(app: InstalledApp, url: string): SiteResult | undefined {
    return resultsFor(app).find((s) => s.url === url);
  }

  function targetsFor(app: InstalledApp): string[] {
    const results = resultsFor(app);
    const extra = results.map((s) => s.url).filter((u) => !app.targets.includes(u));
    return [...app.targets, ...extra];
  }

  function appStatus(app: InstalledApp): { tone: Tone; label: string } {
    if (store.appChecking[app.id]) {
      return { tone: "muted", label: t("apps.statusChecking") };
    }
    if (app.kind === "browser") {
      return { tone: "muted", label: t("apps.statusBrowser") };
    }
    if (app.kind === "telegram") {
      return settings?.tgws_enabled
        ? { tone: "ok", label: t("apps.statusTelegramOn") }
        : { tone: "warn", label: t("apps.statusTelegramOff") };
    }
    if (app.kind === "ai") {
      return settings?.ai_enabled
        ? { tone: "ok", label: t("apps.statusAiOn") }
        : { tone: "warn", label: t("apps.statusAiOff") };
    }
    if (app.kind === "meta" && !settings?.meta_horizon_dns) {
      return { tone: "warn", label: t("apps.statusMetaOff") };
    }
    const results = resultsFor(app);
    if (results.length) {
      const ok = results.reduce((n, r) => n + r.ok, 0);
      const total = results.reduce((n, r) => n + r.total, 0);
      if (total > 0 && ok >= total) return { tone: "ok", label: t("apps.statusOk") };
      if (ok > 0) return { tone: "warn", label: t("apps.statusPartial") };
      return { tone: "bad", label: t("apps.statusBlocked") };
    }
    if (app.kind === "meta") {
      return { tone: "ok", label: t("apps.statusMetaOn") };
    }
    return { tone: "muted", label: t("apps.statusUnchecked") };
  }

  function hintFor(app: InstalledApp): string {
    if (app.kind === "browser") return t("apps.browserHint");
    if (app.kind === "meta") {
      return settings?.meta_horizon_dns ? t("apps.metaOnHint") : t("apps.metaOffHint");
    }
    if (app.kind === "telegram") {
      return settings?.tgws_enabled ? t("apps.telegramOnHint") : t("apps.telegramOffHint");
    }
    if (app.kind === "ai") {
      return settings?.ai_enabled ? t("apps.aiOnHint") : t("apps.aiOffHint");
    }
    return "";
  }

  function start(app: InstalledApp) {
    if (!app.profile_key || !app.targets.length) return;
    void store.startAuto({
      id: app.profile_key,
      label: app.name,
      targets: app.targets,
      domains: app.domains,
      returnTab: "apps",
    });
    store.setBypassTab("auto");
  }

  function toggleTargets(app: InstalledApp) {
    if (openTargets === app.id) {
      openTargets = null;
      return;
    }
    openTargets = app.id;
  }

  function initial(app: InstalledApp): string {
    return Array.from(app.name.trim())[0]?.toUpperCase() ?? "?";
  }
</script>

<div class={embedded ? "embedded" : "page"}>
  <section class="card apps-intro">
    <div class="intro-row">
      <div class="grow" style="min-width:0">
        <div class="card-title">
          <Icon name="gamepad" size={18} />
          {t("apps.title")}
          {#if store.appsScanned}<span class="badge muted">{apps.length}</span>{/if}
        </div>
        <div class="small muted intro-sub">{t("apps.subtitle")}</div>
      </div>
      <button class="btn primary" onclick={() => store.scanApps()} disabled={store.appsScanBusy}>
        <Icon name="refresh" size={15} />
        {store.appsScanBusy
          ? t("apps.scanning")
          : store.appsScanned
            ? t("apps.rescan")
            : t("apps.scan")}
      </button>
    </div>
    {#if store.appsScanned}
      <div class="app-stats">
        <span class="stat-pill">{t("apps.found", { count: apps.length })}</span>
        <span class="stat-pill mapped">{t("apps.mapped", { count: known.length })}</span>
        <span class="stat-pill" class:bad={blockedCount > 0}>
          {t("apps.blocked", { count: blockedCount })}
        </span>
      </div>
    {/if}
    <div class="small dim intro-note">
      <Icon name="shield" size={14} />
      <span>{t("apps.scanNote")}</span>
    </div>
  </section>

  <section class="card automation-card">
    <div class="card-title"><Icon name="bolt" size={18} /> {t("settings.apps")}</div>
    <div class="small muted" style="margin-bottom:12px;line-height:1.55">
      {t("settings.appsDesc")}
    </div>
    <label class="check">
      <input
        type="checkbox"
        checked={settings?.app_rules_enabled ?? false}
        onchange={(e) => store.saveSettings({ app_rules_enabled: (e.target as HTMLInputElement).checked })}
      />
      {t("settings.appsEnable")}
    </label>

    {#if settings?.app_rules.length}
      <div class="list" style="margin-top:14px">
        {#each settings.app_rules as rule (rule.path)}
          <div class="list-item">
            <span class="badge muted">{rule.name || "app"}</span>
            <span class="grow small mono ellipsis" title={rule.path}>{rule.path}</span>
            <button class="btn small ghost" onclick={() => removeAppRule(rule.path)}>
              <Icon name="trash" size={14} />
            </button>
          </div>
        {/each}
      </div>
    {:else}
      <div class="empty" style="margin-top:14px">{t("settings.appsEmpty")}</div>
    {/if}

    <div class="row" style="margin-top:14px;align-items:flex-end">
      <label class="field grow">
        {t("settings.appsAdd")}
        <select bind:value={appChoice} disabled={appsBusy || runningApps.length === 0}>
          {#each runningApps as app (app.path)}
            <option value={app.path}>{app.name} — {app.path}</option>
          {/each}
        </select>
      </label>
      <button class="btn" onclick={addAppRule} disabled={appsBusy || !appChoice}>
        <Icon name="check" size={14} /> {t("settings.appsAddButton")}
      </button>
      <button class="btn small ghost" onclick={loadRunningApps} disabled={appsBusy}>
        <Icon name="refresh" size={14} />
      </button>
    </div>
    <div class="small dim" style="margin-top:10px;line-height:1.55">
      {t("settings.appsNote")}
    </div>
  </section>

  {#if store.appsScanBusy && !store.appsScanned}
    <section class="card scanning">
      <span class="scan-orb"><Icon name="refresh" size={20} /></span>
      <div>
        <div class="name">{t("apps.scanning")}</div>
        <div class="small muted">{t("apps.scanningHint")}</div>
      </div>
    </section>
  {:else if store.appsScanned}
    <div class="apps-grid">
      <section class="card">
        <div class="card-title">
          <Icon name="layers" size={17} />
          {t("apps.knownTitle")}
          <span class="badge muted">{known.length}</span>
        </div>
        <div class="small muted section-sub">{t("apps.knownSubtitle")}</div>
        {#if known.length}
          <div class="list">
            {#each known as app (app.id)}
              {@const status = appStatus(app)}
              {@const profile = profileFor(app)}
              <div class="list-item app-row">
                <div class="app-head">
                  <span class="app-mark" aria-hidden="true">{initial(app)}</span>
                  <div class="grow" style="min-width:0">
                    <div class="row" style="gap:8px;flex-wrap:wrap">
                      <span class="name">{app.name}</span>
                      <span class="badge {status.tone}">{status.label}</span>
                      {#if profile}
                        <span class="badge ok">{profile.percent}%</span>
                        {#if profileMissing(profile)}
                          <span class="badge bad">{t("services.missing")}</span>
                        {/if}
                      {/if}
                    </div>
                    {#if app.publisher || app.version}
                      <div class="sub ellipsis">
                        {app.publisher}{#if app.publisher && app.version} · {/if}{app.version}
                      </div>
                    {/if}
                    {#if profile}
                      <div class="small dim">
                        {t("services.assigned", { name: profile.strategy_name })}
                        {#if profile.updated_at} · {fmtTime(profile.updated_at)}{/if}
                      </div>
                    {:else if app.kind === "dpi"}
                      <div class="small dim">{t("apps.canPick", { name: activeName })}</div>
                    {:else if app.kind === "meta" || app.kind === "telegram" || app.kind === "ai"}
                      <div class="small dim">{hintFor(app)}</div>
                    {/if}
                    {#if app.kind === "browser"}
                      <div class="small dim">{hintFor(app)}</div>
                    {/if}
                  </div>
                </div>
                <div class="row app-actions">
                  {#if app.targets.length && app.kind !== "telegram" && app.kind !== "ai"}
                    <button class="btn small ghost" onclick={() => toggleTargets(app)}>
                      <Icon name="search" size={14} /> {t("apps.targets")}
                    </button>
                  {/if}
                  {#if app.kind === "browser"}
                    <button class="btn small" onclick={() => store.setBypassTab("services")}>
                      <Icon name="globe" size={14} /> {t("apps.goServices")}
                    </button>
                  {:else if app.kind === "dpi"}
                    <button
                      class="btn small"
                      onclick={() => store.checkApp(app)}
                      disabled={store.appChecking[app.id] || !app.targets.length}
                    >
                      <Icon name="activity" size={14} />
                      {store.appChecking[app.id] ? t("common.checking") : t("apps.check")}
                    </button>
                    <button
                      class="btn small primary"
                      onclick={() => start(app)}
                      disabled={!app.targets.length || !app.profile_key}
                    >
                      <Icon name="wand" size={14} /> {t("apps.pick")}
                    </button>
                  {:else if app.kind === "meta"}
                    <button
                      class="btn small"
                      onclick={() => store.checkApp(app)}
                      disabled={store.appChecking[app.id] || !settings?.meta_horizon_dns}
                    >
                      <Icon name="activity" size={14} />
                      {store.appChecking[app.id] ? t("common.checking") : t("apps.check")}
                    </button>
                  {/if}
                </div>
                {#if openTargets === app.id}
                  <div class="target-panel">
                    <div class="small dim" style="margin-bottom:6px">{t("apps.targetsTitle")}</div>
                    <div class="target-list">
                      {#each targetsFor(app) as url (url)}
                        {@const site = resultFor(app, url)}
                        <div class="target-row">
                          <span class="mono wrap grow">{url}</span>
                          {#if site}
                            <span class="badge {site.ok === site.total ? 'ok' : site.ok ? 'warn' : 'bad'}">
                              {site.ok}/{site.total}
                            </span>
                            {#if site.status}<span class="small dim">HTTP {site.status}</span>{/if}
                            {#if site.avg_ms}<span class="small dim">{site.avg_ms} {t("common.ms")}</span>{/if}
                          {:else}
                            <span class="small dim">-</span>
                          {/if}
                        </div>
                        {#if site?.error}
                          <div class="small" style="color:var(--bad-ink)">{site.error}</div>
                        {/if}
                      {/each}
                    </div>
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        {:else}
          <div class="empty">{t("apps.emptyKnown")}</div>
        {/if}
      </section>

      <section class="card">
        <div class="card-title">
          <Icon name="search" size={17} />
          {t("apps.otherTitle")}
          <span class="badge muted">{others.length}</span>
        </div>
        <div class="small muted section-sub">{t("apps.otherSubtitle")}</div>
        {#if others.length}
          <button
            class="btn small ghost others-toggle"
            class:open={showOthers}
            onclick={() => (showOthers = !showOthers)}
          >
            <Icon name="chevron" size={14} />
            {showOthers
              ? t("apps.hideOthers", { count: others.length })
              : t("apps.showOthers", { count: others.length })}
          </button>
          {#if showOthers}
            <div class="other-list">
              {#each others as app (app.id)}
                <div class="other-row" title={app.executable || app.location}>
                  <span class="other-mark" aria-hidden="true">{initial(app)}</span>
                  <div class="grow" style="min-width:0">
                    <div class="small ellipsis">{app.name}</div>
                    <div class="tiny dim ellipsis">
                      {app.publisher || t("apps.publisherUnknown")}{#if app.version} · {app.version}{/if}
                    </div>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        {:else}
          <div class="empty">{t("apps.emptyOthers")}</div>
        {/if}
      </section>
    </div>
  {/if}
</div>

<style>
  .embedded {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .intro-row {
    display: flex;
    align-items: flex-start;
    gap: 16px;
    flex-wrap: wrap;
  }

  .intro-sub {
    line-height: 1.55;
    max-width: 760px;
    margin-top: 2px;
  }

  .intro-note {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    line-height: 1.5;
    margin-top: 12px;
  }

  .intro-note :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--accent-2);
  }

  .app-stats {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 14px;
  }

  .stat-pill {
    display: inline-flex;
    align-items: center;
    padding: 5px 11px;
    border-radius: 999px;
    border: 1px solid var(--line-soft);
    background: var(--inset-bg);
    font-size: 12px;
    font-weight: 600;
    color: var(--muted);
  }

  .stat-pill.mapped {
    color: var(--accent-ink);
    border-color: var(--accent-line);
    background: var(--accent-soft);
  }

  .stat-pill.bad {
    color: var(--bad-ink);
    border-color: color-mix(in srgb, var(--bad) 42%, transparent);
    background: color-mix(in srgb, var(--bad) 9%, transparent);
  }

  .scanning {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 22px 24px;
  }

  .scan-orb {
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    border-radius: 14px;
    color: var(--accent);
    background: var(--accent-soft);
    animation: app-pulse 1.4s ease-in-out infinite;
  }

  @keyframes app-pulse {
    50% {
      opacity: 0.55;
      transform: scale(0.94);
    }
  }

  .automation-card {
    display: flex;
    flex-direction: column;
  }

  .automation-card .card-title {
    margin-bottom: 4px;
  }

  .apps-grid {
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 0.75fr);
    gap: 16px;
    align-items: start;
  }

  @media (max-width: 980px) {
    .apps-grid {
      grid-template-columns: 1fr;
    }
  }

  .section-sub {
    line-height: 1.55;
    margin-bottom: 12px;
  }

  .app-row {
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
  }

  .app-head {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    min-width: 0;
  }

  .app-mark,
  .other-mark {
    display: grid;
    place-items: center;
    flex: none;
    width: 30px;
    height: 30px;
    border-radius: 10px;
    color: var(--accent-2);
    background: var(--accent-2-soft);
    border: 1px solid var(--accent-2-line);
    font-weight: 700;
    font-size: 13px;
  }

  .app-mark {
    margin-top: 1px;
  }

  .app-actions {
    flex-wrap: wrap;
    justify-content: flex-start;
    gap: 6px;
  }

  .target-panel {
    padding: 10px 12px;
    border-left: 2px solid var(--accent-line);
    background: var(--inset-bg);
    border-radius: 0 10px 10px 0;
    min-width: 0;
  }

  .target-list {
    max-height: 220px;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 11.5px;
    color: var(--muted);
  }

  .target-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .others-toggle {
    margin-bottom: 8px;
  }

  .others-toggle :global(svg) {
    transition: transform 0.15s ease;
  }

  .others-toggle.open :global(svg) {
    transform: rotate(90deg);
  }

  .other-list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 460px;
    overflow: auto;
    padding-right: 4px;
  }

  .other-row {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 7px 4px;
    border-radius: 9px;
    min-width: 0;
  }

  .other-row:hover {
    background: var(--hover);
  }

  .other-mark {
    width: 26px;
    height: 26px;
    border-radius: 8px;
    font-size: 11px;
    color: var(--muted);
    background: var(--inset-bg);
    border-color: var(--line-soft);
  }

  .tiny {
    font-size: 11px;
    line-height: 1.4;
  }

  .wrap {
    overflow-wrap: anywhere;
    word-break: break-word;
  }
</style>
