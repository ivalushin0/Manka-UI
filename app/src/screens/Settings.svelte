<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Markdown from "../lib/Markdown.svelte";
  import Modal from "../lib/Modal.svelte";
  import Components from "./Components.svelte";
  import Logs from "./Logs.svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { locale, t } from "../lib/i18n.svelte";
  import { fmtTime } from "../lib/utils";
  import type { RunningApp } from "../lib/types";

  type Tab = "general" | "bypass" | "apps" | "network" | "components" | "updates" | "logs" | "system";
  const tab = $derived((store.settingsTab as Tab) || "general");
  let confirmUninstall = $state(false);
  let ipsetText = $state("");
  let ipsetBusy = $state(false);
  let ipsetLoaded = $state(false);
  let runningApps = $state<RunningApp[]>([]);
  let appChoice = $state("");
  let appsBusy = $state(false);
  let appsLoaded = $state(false);

  let checkModal = $state(false);
  let includeExcluded = $state(false);
  let failureQuery = $state("");
  let showAllFailures = $state(false);
  let hideDns = $state(true);

  const checkPc = $derived(
    store.listCheck && store.listCheck.total
      ? Math.round((store.listCheck.checked / store.listCheck.total) * 100)
      : 0,
  );
  const listFailures = $derived.by(() => {
    let list = store.listCheckReport?.failures ?? [];
    if (hideDns) list = list.filter((f) => f.kind !== "dns");
    const q = failureQuery.trim().toLowerCase();
    if (!q) return list;
    return list.filter(
      (f) => f.domain.includes(q) || f.error.toLowerCase().includes(q),
    );
  });
  const shownFailures = $derived(
    showAllFailures ? listFailures : listFailures.slice(0, 100),
  );

  const tabs = $derived<{ id: Tab; label: string; icon: string }[]>([
    { id: "general", label: t("settings.tabGeneral"), icon: "sliders" },
    { id: "bypass", label: t("settings.tabBypass"), icon: "shield" },
    { id: "apps", label: t("settings.tabApps"), icon: "gamepad" },
    { id: "network", label: t("settings.tabNetwork"), icon: "globe" },
    { id: "components", label: t("nav.components"), icon: "package" },
    { id: "updates", label: t("settings.tabUpdates"), icon: "download" },
    { id: "logs", label: t("nav.logs"), icon: "terminal" },
    { id: "system", label: t("settings.tabSystem"), icon: "info" },
  ]);

  const settings = $derived(store.settings);
  const repo = $derived(settings?.update_repo?.trim() ?? "");
  const updatePc = $derived.by(() => {
    const p = store.appUpdateProgress;
    if (!p || !p.total) return null;
    return Math.min(100, Math.round((p.downloaded / p.total) * 100));
  });

  function toggleGroup(id: string) {
    if (!settings) return;
    const next = settings.targets.includes(id)
      ? settings.targets.filter((x) => x !== id)
      : [...settings.targets, id];
    store.saveSettings({ targets: next });
  }

  async function autostart(enabled: boolean) {
    try {
      await api.setAutostart(enabled);
      await store.saveSettings({ autostart: enabled });
      store.notify(enabled ? t("settings.autostartOn") : t("settings.autostartOff"));
    } catch (e) {
      store.fail(e);
    }
  }

  async function loadIpset() {
    try {
      ipsetText = await api.ipsetGet();
      ipsetLoaded = true;
    } catch (e) {
      store.fail(e);
    }
  }

  async function saveIpset() {
    ipsetBusy = true;
    try {
      const count = await api.ipsetSave(ipsetText);
      ipsetLoaded = true;
      store.notify(t("settings.ipsetSaved", { count }));
    } catch (e) {
      store.fail(e);
    } finally {
      ipsetBusy = false;
    }
  }

  async function buildIpset(kind: string) {
    ipsetBusy = true;
    try {
      ipsetText = await api.ipsetBuild(kind);
      ipsetLoaded = true;
      store.notify(t("settings.ipsetBuilt"));
    } catch (e) {
      store.fail(e);
    } finally {
      ipsetBusy = false;
    }
  }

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

  $effect(() => {
    if (tab === "bypass") {
      if (!ipsetLoaded) void loadIpset();
      if (!store.listsStatus) void store.loadListsStatus();
      if (!store.listCheckReport && !store.listCheckBusy) {
        void store.loadListCheckReport();
      }
    }
    if (tab === "apps" && !appsLoaded && !appsBusy) void loadRunningApps();
  });
</script>

<div class="page">
  <div class="page-head">
    <div>
      <div class="page-title">{t("nav.settings")}</div>
      <div class="page-sub">{t("settings.subtitle")}</div>
    </div>
  </div>

  <div class="settings-tabs">
    {#each tabs as item (item.id)}
      <button class:on={tab === item.id} onclick={() => (store.settingsTab = item.id)}>
        <Icon name={item.icon} size={15} /> {item.label}
      </button>
    {/each}
  </div>

  {#if tab === "general"}
  <div class="card">
    <div class="card-title"><Icon name="sliders" size={18} /> {t("settings.startup")}</div>
    <div class="list">
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.autostart ?? false}
          onchange={(e) => autostart((e.target as HTMLInputElement).checked)}
        />
        {t("settings.autostart")}
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.close_to_tray ?? true}
          onchange={(e) => store.saveSettings({ close_to_tray: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.closeToTray")}
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.start_minimized ?? true}
          onchange={(e) => store.saveSettings({ start_minimized: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.startMinimized")}
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.debug_logs ?? false}
          onchange={(e) => store.saveSettings({ debug_logs: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.debugLogs")}
      </label>
    </div>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="sliders" size={18} /> {t("settings.language")}</div>
    <label class="field">
      {t("settings.languageLabel")}
      <select
        value={settings?.language ?? "ru"}
        onchange={(e) => store.saveSettings({ language: (e.target as HTMLSelectElement).value })}
      >
        <option value="ru">Русский</option>
        <option value="en">English</option>
        <option value="uk">Українська</option>
      </select>
    </label>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="sun" size={18} /> {t("settings.appearance")}</div>
    <div class="theme-grid">
      <button
        class="theme-choice"
        class:on={(settings?.theme ?? "dark") !== "light"}
        onclick={() => store.saveSettings({ theme: "dark" })}
      >
        <span class="theme-preview dark"><span></span><span></span><span></span></span>
        <span class="theme-copy">
          <b>{t("settings.themeDark")}</b>
          <small>{t("settings.themeDarkDesc")}</small>
        </span>
        {#if (settings?.theme ?? "dark") !== "light"}<Icon name="check" size={16} />{/if}
      </button>
      <button
        class="theme-choice"
        class:on={settings?.theme === "light"}
        onclick={() => store.saveSettings({ theme: "light" })}
      >
        <span class="theme-preview light"><span></span><span></span><span></span></span>
        <span class="theme-copy">
          <b>{t("settings.themeLight")}</b>
          <small>{t("settings.themeLightDesc")}</small>
        </span>
        {#if settings?.theme === "light"}<Icon name="check" size={16} />{/if}
      </button>
    </div>
    <div class="small muted" style="margin-top:10px">{t("settings.themeDesc")}</div>
  </div>
  {/if}

  {#if tab === "bypass"}
  <div class="card">
    <div class="card-title"><Icon name="shield" size={18} /> {t("settings.bypass")}</div>
    <div class="grid-2">
      <label class="field">
        {t("settings.engine")}
        <select
          value={settings?.engine}
          onchange={(e) => store.saveSettings({ engine: (e.target as HTMLSelectElement).value as import("../lib/types").Engine })}
        >
          <option value="zapret2">Zapret 2 (winws2)</option>
          <option value="zapret">Zapret 1 (winws)</option>
          <option value="byedpi">ByeDPI (ciadpi, SOCKS5)</option>
        </select>
      </label>
      <label class="field">
        {t("settings.fakeSni")}
        <input
          type="text"
          value={settings?.fake_sni}
          onchange={(e) => store.saveSettings({ fake_sni: (e.target as HTMLInputElement).value })}
        />
      </label>
    </div>

    {#if settings?.engine === "byedpi"}
      <div class="grid-2" style="margin-top:12px">
        <label class="field">
          {t("settings.byedpiPort")}
          <input
            type="number"
            min="1024"
            max="65535"
            value={settings?.byedpi_port ?? 1080}
            onchange={(e) =>
              store.saveSettings({ byedpi_port: Number((e.target as HTMLInputElement).value) })}
          />
        </label>
        <div class="small dim" style="align-self:end;line-height:1.5">
          {t("settings.byedpiPortDesc", { port: settings?.byedpi_port ?? 1080 })}
        </div>
      </div>
    {/if}

    <div class="list" style="margin-top:14px">
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.block_quic ?? true}
          onchange={(e) => store.saveSettings({ block_quic: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.blockQuic")}
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.discord_voice ?? true}
          onchange={(e) => store.saveSettings({ discord_voice: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.discordVoice")}
      </label>
      <div class="small dim" style="line-height:1.5;margin:-2px 0 2px 26px">
        {t("settings.discordVoiceDesc")}
      </div>
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.meta_pac_enabled ?? true}
          onchange={(e) => store.saveSettings({ meta_pac_enabled: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.metaPac")}
      </label>
      <div class="small dim" style="line-height:1.5;margin:-2px 0 2px 26px">
        {t("settings.metaPacDesc")}
      </div>
      {#if settings?.meta_pac_enabled}
        <div class="row" style="gap:16px;margin:4px 0 2px 26px;flex-wrap:wrap">
          <label class="check">
            <input
              type="checkbox"
              checked={settings?.meta_pac_whatsapp ?? true}
              onchange={(e) =>
                store.saveSettings({ meta_pac_whatsapp: (e.target as HTMLInputElement).checked })}
            />
            WhatsApp
          </label>
          <label class="check">
            <input
              type="checkbox"
              checked={settings?.meta_pac_instagram ?? true}
              onchange={(e) =>
                store.saveSettings({ meta_pac_instagram: (e.target as HTMLInputElement).checked })}
            />
            Instagram
          </label>
        </div>
      {/if}
      <label class="check" style="margin-top:6px">
        <input
          type="checkbox"
          checked={settings?.meta_horizon_dns ?? true}
          onchange={(e) =>
            store.saveSettings({ meta_horizon_dns: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.metaHorizonDns")}
      </label>
      <div class="small dim" style="line-height:1.5;margin:-2px 0 2px 26px">
        {t("settings.metaHorizonDnsDesc")}
      </div>
    </div>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="layers" size={18} /> {t("lists.title")}</div>
    <div class="small muted" style="line-height:1.55">{t("lists.subtitle")}</div>

    {#if store.listsStatus}
      <div class="kv" style="margin-top:12px">
        <span class="k">{t("lists.bypass")}</span>
        <span>
          <b>{store.listsStatus.effective}</b> {t("lists.domains")} ·
          {store.listsStatus.scope === "all" ? t("lists.scopeAll") : t("lists.scopeList")}
        </span>
        <span class="k">{t("lists.exclude")}</span>
        <span>
          <b>{store.listsStatus.exclude}</b> {t("lists.domains")} ·
          {t("lists.excludeHint")}
        </span>
      </div>
      <div class="small dim mono wrap" style="margin-top:8px;font-size:11px">
        {store.listsStatus.effective_path}
      </div>
    {:else}
      <div class="small dim" style="margin-top:10px">{t("common.loading")}</div>
    {/if}

    <div class="row" style="margin-top:12px;flex-wrap:wrap">
      <button class="btn primary" onclick={() => (checkModal = true)} disabled={store.listCheckBusy}>
        <Icon name="activity" size={15} /> {t("lists.checkAll")}
      </button>
      <button class="btn" onclick={() => store.updateLists()} disabled={store.listsBusy}>
        <Icon name="refresh" size={15} />
        {store.listsBusy ? t("components.refreshing") : t("settings.updateNow")}
      </button>
      <button class="btn ghost" onclick={() => api.openListsDir()}>
        <Icon name="external" size={14} /> {t("lists.openFolder")}
      </button>
    </div>

    {#if store.listCheckBusy && store.listCheck}
      <div style="margin-top:14px">
        <div class="row-between small">
          <span>
            {t("lists.checkRunning", {
              checked: store.listCheck.checked,
              total: store.listCheck.total,
            })}
          </span>
          <span class="dim">{checkPc}%</span>
        </div>
        <div class="progress" style="margin-top:6px">
          <span style="width:{checkPc}%"></span>
        </div>
        <div class="row" style="margin-top:8px">
          <span class="small dim">
            {t("lists.failedCount", { count: store.listCheck.failed })}
          </span>
          <button class="btn small danger" style="margin-left:auto" onclick={() => store.cancelListCheck()}>
            <Icon name="stop" size={14} /> {t("common.stop")}
          </button>
        </div>
      </div>
    {/if}

    {#if store.listCheckReport}
      <div class="banner" class:bad={store.listCheckReport.failed > 0} style="margin-top:14px">
        <Icon name={store.listCheckReport.failed ? "info" : "check"} size={18} />
        <span class="grow">
          {store.listCheckReport.cancelled
            ? t("lists.checkCancelled")
            : t("lists.checkResult", {
                checked: store.listCheckReport.checked,
                total: store.listCheckReport.total,
                failed: store.listCheckReport.failed,
              })}
          {#if store.listCheckReport.dns_failed}
            · {t("lists.dnsCount", { count: store.listCheckReport.dns_failed })}
          {/if}
          {#if store.listCheckReport.skipped_excluded}
            · {t("lists.skipped", { count: store.listCheckReport.skipped_excluded })}
          {/if}
          {#if store.listCheckReport.finished_at}
            · {fmtTime(store.listCheckReport.finished_at)}
          {/if}
        </span>
      </div>

      {#if store.listCheckReport.failures.length}
        <div class="row" style="margin-top:10px;flex-wrap:wrap">
          <div class="search" style="max-width:360px">
            <Icon name="search" size={14} />
            <input type="text" placeholder={t("lists.searchPh")} bind:value={failureQuery} />
          </div>
          <label class="check small">
            <input type="checkbox" bind:checked={hideDns} />
            {t("lists.hideDns")}
          </label>
          <span class="badge bad">{listFailures.length}</span>
        </div>
        <div class="list" style="margin-top:8px;max-height:320px;overflow:auto">
          {#each shownFailures as f (f.domain)}
            <div class="list-item">
              <span class="mono grow ellipsis" title={f.domain}>{f.domain}</span>
              {#if f.kind === "dns"}<span class="badge muted">DNS</span>{/if}
              <span class="small ellipsis" style="color:var(--bad-ink);max-width:40%" title={f.error}>
                {f.error}
              </span>
              {#if f.kind !== "dns"}
                <button class="btn small" onclick={() => store.addFailureService(f)}>
                  {t("lists.addService")}
                </button>
              {/if}
            </div>
          {/each}
        </div>
        {#if listFailures.length > 100}
          <div class="row" style="margin-top:8px;justify-content:center">
            <button class="btn small ghost" onclick={() => (showAllFailures = !showAllFailures)}>
              {showAllFailures
                ? t("lists.showLess")
                : t("lists.showAll", { count: listFailures.length })}
            </button>
          </div>
        {/if}
      {:else}
        <div class="empty" style="margin-top:10px">
          {store.listCheckReport.failures.length && hideDns
            ? t("lists.onlyDns")
            : t("lists.noFailures")}
        </div>
      {/if}
    {/if}
  </div>

  <div class="card">
    <div class="card-title"><Icon name="gamepad" size={18} /> {t("settings.gameFilter")}</div>
    <div class="small muted" style="margin-bottom:12px;line-height:1.55">
      {t("settings.gameFilterDesc")}
    </div>
    <div class="grid-2">
      <label class="field">
        {t("settings.gameFilterMode")}
        <select
          value={settings?.game_filter_mode ?? "off"}
          onchange={(e) =>
            store.saveSettings({
              game_filter_mode: (e.target as HTMLSelectElement).value as "off" | "tcp" | "udp" | "all",
            })}
        >
          <option value="off">{t("settings.gameFilterOff")}</option>
          <option value="tcp">{t("settings.gameFilterTcp")}</option>
          <option value="udp">{t("settings.gameFilterUdp")}</option>
          <option value="all">{t("settings.gameFilterAll")}</option>
        </select>
      </label>
      <div></div>
      <label class="field">
        {t("settings.gameFilterTcpRange")}
        <input
          type="text"
          value={settings?.game_filter_tcp ?? "1024-65535"}
          onchange={(e) => store.saveSettings({ game_filter_tcp: (e.target as HTMLInputElement).value })}
        />
      </label>
      <label class="field">
        {t("settings.gameFilterUdpRange")}
        <input
          type="text"
          value={settings?.game_filter_udp ?? "1024-65535"}
          onchange={(e) => store.saveSettings({ game_filter_udp: (e.target as HTMLInputElement).value })}
        />
      </label>
    </div>
    <div class="small dim" style="margin-top:10px;line-height:1.55">
      {t("settings.gameFilterNote")}
    </div>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="globe" size={18} /> {t("settings.ipset")}</div>
    <div class="small muted" style="margin-bottom:12px;line-height:1.55">
      {t("settings.ipsetDesc")}
    </div>
    <label class="check" style="margin-bottom:12px">
      <input
        type="checkbox"
        checked={settings?.ipset_enabled ?? false}
        onchange={(e) => store.saveSettings({ ipset_enabled: (e.target as HTMLInputElement).checked })}
      />
      {t("settings.ipsetEnable")}
    </label>
    <textarea
      style="min-height:150px;font-family:'Cascadia Mono',Consolas,monospace;font-size:12px"
      placeholder={t("settings.ipsetPlaceholder")}
      bind:value={ipsetText}
    ></textarea>
    <div class="row" style="margin-top:10px;flex-wrap:wrap">
      <button class="btn small" onclick={saveIpset} disabled={ipsetBusy}>
        <Icon name="check" size={14} /> {t("settings.ipsetSave")}
      </button>
      <button class="btn small ghost" onclick={() => buildIpset("discord")} disabled={ipsetBusy}>
        <Icon name="download" size={14} /> {t("settings.ipsetBuildDiscord")}
      </button>
      <button class="btn small ghost" onclick={() => buildIpset("youtube")} disabled={ipsetBusy}>
        <Icon name="download" size={14} /> {t("settings.ipsetBuildYoutube")}
      </button>
      <span class="small dim" style="margin-left:auto">
        {ipsetText.trim() ? t("settings.ipsetLines", { count: ipsetText.split("\n").filter((l) => l.trim() && !l.trim().startsWith("#")).length }) : t("settings.ipsetEmpty")}
      </span>
    </div>
    <div class="small dim" style="margin-top:8px;line-height:1.55">
      {t("settings.ipsetNote")}
    </div>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="bolt" size={18} /> {t("settings.diagTargets")}</div>
    <div class="row">
      {#each store.data?.target_groups ?? [] as g (g.id)}
        <button class="chip" class:on={settings?.targets.includes(g.id)} onclick={() => toggleGroup(g.id)}>
          {g.title}
        </button>
      {/each}
    </div>
    <label class="field" style="margin-top:14px">
      {t("settings.customTargets")}
      <textarea
        placeholder="example.com"
        value={settings?.custom_targets}
        onchange={(e) => store.saveSettings({ custom_targets: (e.target as HTMLTextAreaElement).value })}
      ></textarea>
    </label>
  </div>
  {/if}

  {#if tab === "apps"}
  <div class="card">
    <div class="card-title"><Icon name="gamepad" size={18} /> {t("settings.apps")}</div>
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
  </div>
  {/if}

  {#if tab === "network"}
  <div class="card">
    <div class="card-title"><Icon name="stethoscope" size={18} /> {t("doctor.watchdog")}</div>
    <div class="small muted" style="margin-bottom:12px">
      {t("settings.watchdogDesc")}
    </div>
    <div class="list">
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.watchdog_enabled ?? true}
          onchange={(e) => store.saveSettings({ watchdog_enabled: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.watchdogEnabled")}
      </label>
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.watchdog_auto_fix ?? true}
          onchange={(e) => store.saveSettings({ watchdog_auto_fix: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.watchdogAutoFix")}
      </label>
    </div>
    <div class="grid-2" style="margin-top:12px">
      <label class="field">
        {t("settings.watchdogInterval")}
        <input
          type="number"
          min="5"
          max="240"
          value={settings?.watchdog_interval_min ?? 15}
          onchange={(e) => store.saveSettings({ watchdog_interval_min: Number((e.target as HTMLInputElement).value) })}
        />
      </label>
      <div class="row" style="align-items:flex-end">
        <button class="btn" onclick={() => store.watchdogCheckNow()} disabled={store.watchdogBusy}>
          <Icon name="search" size={15} /> {store.watchdogBusy ? t("common.checking") : t("common.checkNow")}
        </button>
      </div>
    </div>
    {#if settings?.last_watchdog_check}
      <div class="small dim" style="margin-top:10px">
        {t("doctor.lastCheck", { date: new Date(settings.last_watchdog_check).toLocaleString(locale()) })}
      </div>
    {/if}
  </div>

  <div class="card">
    <div class="card-title"><Icon name="layers" size={18} /> {t("settings.lists")}</div>
    <div class="small muted" style="margin-bottom:12px">
      {t("settings.listsDesc")}
    </div>
    <div class="list">
      <label class="check">
        <input
          type="checkbox"
          checked={settings?.lists_auto_update ?? false}
          onchange={(e) => store.saveSettings({ lists_auto_update: (e.target as HTMLInputElement).checked })}
        />
        {t("settings.listsAuto")}
      </label>
    </div>
    <div class="grid-2" style="margin-top:12px">
      <label class="field">
        {t("settings.listsInterval")}
        <input
          type="number"
          min="1"
          max="720"
          value={settings?.lists_update_interval_hours ?? 24}
          onchange={(e) => store.saveSettings({ lists_update_interval_hours: Number((e.target as HTMLInputElement).value) })}
        />
      </label>
      <div class="row" style="align-items:flex-end">
        <button class="btn" onclick={() => store.updateLists()} disabled={store.listsBusy}>
          <Icon name="refresh" size={15} /> {store.listsBusy ? t("components.refreshing") : t("settings.updateNow")}
        </button>
      </div>
    </div>
    <label class="field" style="margin-top:12px">
      {t("settings.listsSources")}
      <textarea
        placeholder="https://example.com/my-list.txt"
        value={settings?.lists_sources}
        onchange={(e) => store.saveSettings({ lists_sources: (e.target as HTMLTextAreaElement).value })}
      ></textarea>
    </label>
    {#if settings?.last_lists_update}
      <div class="small dim" style="margin-top:10px">
        {t("settings.lastListsUpdate", { date: new Date(settings.last_lists_update).toLocaleString(locale()) })}
      </div>
    {/if}
  </div>
  {/if}

  {#if tab === "updates"}
  <div class="card">
    <div class="card-title"><Icon name="refresh" size={18} /> {t("settings.compUpdates")}</div>
    <div class="grid-2">
      <label class="field">
        {t("settings.compInterval")}
        <input
          type="number"
          min="1"
          max="168"
          value={settings?.update_interval_hours}
          onchange={(e) => store.saveSettings({ update_interval_hours: Number((e.target as HTMLInputElement).value) })}
        />
      </label>
      <div class="row" style="align-items:flex-end">
        <button class="btn" onclick={() => store.checkUpdates()} disabled={store.busy}>
          <Icon name="refresh" size={15} /> {t("common.checkNow")}
        </button>
      </div>
    </div>
  </div>

  <div class="card">
    <div class="card-title">
      <Icon name="download" size={18} /> {t("settings.appUpdates")}
      <span class="badge muted">v{store.data?.version}</span>
      {#if store.appUpdate}
        <span class="badge ok" style="margin-left:auto">{t("settings.updateAvailable", { version: store.appUpdate.version })}</span>
      {/if}
    </div>

    {#if store.appUpdate}
      <div class="update-box">
        <div class="row" style="margin-bottom:8px">
          <span class="badge ok">{t("settings.newVersion", { version: store.appUpdate.version })}</span>
          {#if store.appUpdate.date}
            <span class="small dim">{new Date(store.appUpdate.date).toLocaleDateString(locale())}</span>
          {/if}
        </div>
        {#if store.appUpdate.notes}
          <div class="notes"><Markdown text={store.appUpdate.notes} /></div>
        {/if}
        <div class="row" style="margin-top:12px">
          <button class="btn primary" onclick={() => store.installAppUpdate()} disabled={store.appUpdateInstalling}>
            <Icon name="download" size={15} />
            {store.appUpdateInstalling ? t("settings.downloading") : t("settings.installRestart")}
          </button>
          <button class="btn ghost small" onclick={() => api.openUrl(store.appUpdate!.releases_url)}>
            <Icon name="external" size={14} /> {t("settings.releasePage")}
          </button>
        </div>
        {#if store.appUpdateInstalling}
          <div style="margin-top:12px">
            <div class="row-between small" style="margin-bottom:6px">
              <span>{t("settings.downloadingUpdate")}</span>
              <span class="dim">{updatePc != null ? `${updatePc}%` : ""}</span>
            </div>
            <div class="progress"><span style="width:{updatePc ?? 12}%"></span></div>
          </div>
        {/if}
      </div>
    {/if}

    <div class="grid-2">
      <label class="field">
        {t("settings.repo")}
        <input
          type="text"
          placeholder={t("settings.repoPh")}
          value={repo}
          onchange={(e) => store.saveSettings({ update_repo: (e.target as HTMLInputElement).value.trim() })}
        />
      </label>
      <label class="field">
        {t("settings.appInterval")}
        <input
          type="number"
          min="1"
          max="720"
          value={settings?.app_update_interval_hours ?? 24}
          onchange={(e) => store.saveSettings({ app_update_interval_hours: Number((e.target as HTMLInputElement).value) })}
        />
      </label>
    </div>

    <label class="check" style="margin-top:14px">
      <input
        type="checkbox"
        checked={settings?.auto_update_check ?? true}
        onchange={(e) => store.saveSettings({ auto_update_check: (e.target as HTMLInputElement).checked })}
      />
      {t("settings.autoCheck")}
    </label>

    <div class="row" style="margin-top:14px">
      <button class="btn" onclick={() => store.checkAppUpdate()} disabled={store.appUpdateChecking || !repo}>
        <Icon name="refresh" size={15} />
        {store.appUpdateChecking ? t("common.checking") : t("settings.checkApp")}
      </button>
      <button
        class="btn ghost small"
        onclick={() => api.openUrl(repo ? `https://github.com/${repo}/releases` : "https://github.com")}
      >
        <Icon name="external" size={14} /> {t("settings.releases")}
      </button>
    </div>

    <div class="small dim" style="margin-top:12px;line-height:1.55">
      {t("settings.updateNote")}
    </div>
  </div>
  {/if}

  {#if tab === "components"}
    <Components embedded />
  {/if}

  {#if tab === "logs"}
    <Logs embedded />
  {/if}

  {#if tab === "system"}
  <div class="card">
    <div class="card-title"><Icon name="file" size={18} /> {t("settings.data")}</div>
    <div class="kv">
      <span class="k">{t("settings.dataDir")}</span>
      <span class="row">
        <span class="mono wrap grow">{store.data?.data_dir}</span>
        <button class="btn small ghost" onclick={() => api.openDataDir()}><Icon name="external" size={14} /> {t("common.open")}</button>
      </span>
      <span class="k">{t("settings.rights")}</span>
      <span>
        {#if store.elevated}
          <span class="badge ok">{t("app.admin")}</span>
        {:else if store.serviceActive}
          <span class="badge ok">{t("app.service")}</span>
          <span class="small dim" style="margin-left:8px">{t("settings.serviceEngine")}</span>
          <button class="btn small" style="margin-left:8px" onclick={() => api.relaunchElevated()}>
            {t("app.relaunchAdmin")}
          </button>
        {:else}
          <span class="badge warn">{t("settings.regularUser")}</span>
          <button class="btn small" style="margin-left:8px" onclick={() => api.relaunchElevated()}>
            {t("app.relaunchAdmin")}
          </button>
        {/if}
      </span>
      <span class="k">{t("settings.version")}</span><span class="mono">{store.data?.version}</span>
    </div>
    <div class="small dim" style="margin-top:12px;line-height:1.55">
      {t("settings.dataNote")}
    </div>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="info" size={18} /> {t("settings.about")}</div>
    <div class="small muted" style="line-height:1.6">
      {t("settings.aboutText")}
    </div>
  </div>

  <div class="card danger-zone">
    <div class="card-title"><Icon name="trash" size={18} /> {t("settings.dangerZone")}</div>
    <div class="small muted" style="line-height:1.6;margin-bottom:12px">
      {t("settings.fullUninstallHint")}
    </div>
    <button class="btn danger" onclick={() => (confirmUninstall = true)} disabled={store.busy}>
      <Icon name="trash" size={15} /> {t("settings.fullUninstall")}
    </button>
  </div>
  {/if}
</div>

{#if checkModal}
  <Modal
    title={t("lists.checkTitle")}
    subtitle={t("lists.bypass")}
    onclose={() => (checkModal = false)}
  >
    <div class="small muted" style="line-height:1.6">
      {t("lists.checkText", { count: store.listsStatus?.effective ?? 0 })}
    </div>
    <label class="check" style="margin-top:12px">
      <input type="checkbox" bind:checked={includeExcluded} />
      {t("lists.includeExcluded")}
    </label>
    <div class="row" style="margin-top:16px;flex-wrap:wrap">
      <button
        class="btn primary"
        onclick={() => {
          checkModal = false;
          void store.startListCheck(500, includeExcluded);
        }}
      >
        <Icon name="bolt" size={15} /> {t("lists.checkQuick")}
      </button>
      <button
        class="btn"
        onclick={() => {
          checkModal = false;
          void store.startListCheck(null, includeExcluded);
        }}
      >
        <Icon name="activity" size={15} /> {t("lists.checkFull")}
      </button>
      <button class="btn ghost" onclick={() => (checkModal = false)}>
        {t("common.cancel")}
      </button>
    </div>
    <div class="small dim" style="margin-top:10px;line-height:1.5">
      {t("lists.checkFullHint")}
    </div>
  </Modal>
{/if}

{#if confirmUninstall}
  <Modal
    title={t("settings.fullUninstallTitle")}
    subtitle={t("settings.fullUninstallSubtitle")}
    onclose={() => (confirmUninstall = false)}
  >
    <div class="small muted" style="line-height:1.6">
      {t("settings.fullUninstallText")}
    </div>
    <ul class="small muted" style="line-height:1.7;margin:10px 0 0;padding-left:18px">
      <li>{t("settings.uninstallItem1")}</li>
      <li>{t("settings.uninstallItem2")}</li>
      <li>{t("settings.uninstallItem3")}</li>
      <li>{t("settings.uninstallItem4")}</li>
      <li>{t("settings.uninstallItem5")}</li>
    </ul>
    <div class="row" style="justify-content:flex-end;margin-top:16px">
      <button class="btn" onclick={() => (confirmUninstall = false)}>{t("common.cancel")}</button>
      <button class="btn danger" onclick={() => store.fullUninstall()} disabled={store.busy}>
        <Icon name="trash" size={15} /> {t("settings.fullUninstallConfirm")}
      </button>
    </div>
  </Modal>
{/if}

<style>
  .settings-tabs {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
    padding: 4px;
    border: 1px solid var(--line-soft);
    border-radius: 999px;
    background: var(--panel-bg-2);
    width: fit-content;
    max-width: 100%;
  }

  .settings-tabs button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: 0;
    background: transparent;
    color: var(--muted);
    padding: 7px 12px;
    border-radius: 999px;
    cursor: pointer;
    font-size: 12.5px;
    font-weight: 600;
    transition: 0.15s ease;
  }

  .settings-tabs button:hover {
    color: var(--text);
    background: var(--accent-soft);
  }

  .settings-tabs button.on {
    color: var(--text);
    background: var(--accent-soft-2);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .theme-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }

  .theme-choice {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
    padding: 12px;
    border: 1px solid var(--line-soft);
    border-radius: 16px;
    background: var(--panel-bg);
    color: var(--text);
    text-align: left;
    cursor: pointer;
    transition: 0.16s ease;
  }

  .theme-choice:hover {
    border-color: var(--accent-line);
    background: var(--hover);
  }

  .theme-choice.on {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent-line);
  }

  .theme-choice > :global(svg) {
    margin-left: auto;
    flex: none;
    color: var(--accent);
  }

  .theme-preview {
    width: 58px;
    height: 42px;
    flex: none;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 4px;
    padding: 7px;
    border-radius: 10px;
    border: 1px solid var(--line-soft);
  }

  .theme-preview span {
    display: block;
    height: 4px;
    border-radius: 999px;
  }

  .theme-preview.dark {
    background: linear-gradient(135deg, #141925, #0d1017);
  }

  .theme-preview.dark span:nth-child(1) {
    width: 70%;
    background: #d0bcff;
  }

  .theme-preview.dark span:nth-child(2) {
    width: 45%;
    background: #8bd8ff;
  }

  .theme-preview.dark span:nth-child(3) {
    width: 58%;
    background: #4b536a;
  }

  .theme-preview.light {
    background: linear-gradient(135deg, #fffdf9, #f1ece3);
  }

  .theme-preview.light span:nth-child(1) {
    width: 70%;
    background: #00696b;
  }

  .theme-preview.light span:nth-child(2) {
    width: 45%;
    background: #0e7490;
  }

  .theme-preview.light span:nth-child(3) {
    width: 58%;
    background: #cfc5b6;
  }

  .theme-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .theme-copy b {
    font-size: 12.5px;
  }

  .theme-copy small {
    color: var(--muted);
    font-size: 10.5px;
    line-height: 1.35;
  }

  .ellipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .danger-zone {
    border-color: color-mix(in srgb, var(--bad) 35%, transparent);
  }

  .update-box {
    border: 1px solid color-mix(in srgb, var(--good) 34%, transparent);
    background: color-mix(in srgb, var(--good) 6%, transparent);
    border-radius: 14px;
    padding: 14px;
    margin-bottom: 16px;
  }

  .notes {
    max-height: 190px;
    overflow: auto;
    padding: 10px 12px;
    border-radius: 12px;
    background: var(--inset-bg);
    border: 1px solid var(--line-soft);
  }
</style>
