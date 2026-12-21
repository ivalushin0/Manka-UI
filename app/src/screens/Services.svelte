<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { fmtTime } from "../lib/utils";
  import { t } from "../lib/i18n.svelte";
  import type { CustomService, DiscoveredSite, ServiceProfile, SiteResult } from "../lib/types";

  let { embedded = false }: { embedded?: boolean } = $props();

  let showAdd = $state(false);
  let siteUrl = $state("");
  let siteName = $state("");
  let discovering = $state(false);
  let discovered = $state<DiscoveredSite | null>(null);
  let discoverError = $state<string | null>(null);
  let discoveredTargets = $state("");
  let openTargets = $state<string | null>(null);
  let probeBusy = $state<string | null>(null);
  let probeResults = $state<Record<string, SiteResult[]>>({});
  let pendingRemove = $state<CustomService | null>(null);
  // One full-width list with sub-tabs avoids the old unbalanced two-column layout:
  // an almost empty "separate profiles" column used to squeeze the common list.
  let view = $state<"common" | "own">("common");

  type Row = {
    id: string;
    title: string;
    url?: string;
    targets: string[];
    domains: string[];
    custom: boolean;
    service?: CustomService;
  };

  const settings = $derived(store.settings);
  // Telegram Web is restored by its own proxy, not by a DPI profile.
  const groups = $derived((store.data?.target_groups ?? []).filter((g) => g.id !== "telegram"));
  const customs = $derived(settings?.custom_services ?? []);
  const profiles = $derived(settings?.service_profiles ?? {});
  const activeName = $derived(store.activeStrategy?.name ?? t("services.noGlobal"));
  const globalRate = $derived((settings?.last_check_rate ?? 0) > 0 ? settings!.last_check_rate : null);

  const rows = $derived<Row[]>([
    ...groups.map((g) => ({
      id: g.id,
      title: g.title,
      targets: g.urls,
      domains: g.domains,
      custom: false,
    })),
    ...customs.map((c) => ({
      id: `custom:${c.id}`,
      title: c.name,
      url: c.url,
      targets: c.targets,
      domains: c.domains,
      custom: true,
      service: c,
    })),
  ]);

  // Left: known services that use the global strategy. Right: the user's own
  // sites and every service that already has a dedicated composite profile.
  const commonRows = $derived(rows.filter((r) => !profiles[r.id] && !r.custom));
  const myRows = $derived(rows.filter((r) => profiles[r.id] || r.custom));

  function profileFor(row: Row): ServiceProfile | null {
    return profiles[row.id] ?? null;
  }

  function profileMissing(profile: ServiceProfile): boolean {
    return !store.strategies.some((s) => s.id === profile.strategy_id);
  }

  function start(row: Row) {
    if (!row.targets.length) {
      store.notify(t("auto.serviceNoTargets"));
      return;
    }
    void store.startAuto({
      id: row.id,
      label: row.title,
      targets: row.targets,
      domains: row.domains.length
        ? row.domains
        : row.targets.map((u) => u.replace(/^https?:\/\//, "").split(/[/?#]/)[0]),
    });
    store.setBypassTab("auto");
  }

  async function probe(row: Row) {
    if (!row.targets.length || probeBusy) return;
    probeBusy = row.id;
    try {
      const results = await api.probeTargets(
        row.targets,
        settings?.autoselect_requests ?? 2,
        settings?.autoselect_timeout ?? 8,
      );
      probeResults = { ...probeResults, [row.id]: results };
      openTargets = row.id;
    } catch (e) {
      store.fail(e);
    } finally {
      probeBusy = null;
    }
  }

  function toggleTargets(row: Row) {
    if (openTargets === row.id) {
      openTargets = null;
      return;
    }
    openTargets = row.id;
    if (!probeResults[row.id]) void probe(row);
  }

  function resultFor(row: Row, url: string): SiteResult | undefined {
    return (probeResults[row.id] ?? []).find((s) => s.url === url);
  }

  /** Probe targets plus extra edges discovered by the backend (WSS, video). */
  function allTargets(row: Row): string[] {
    const results = probeResults[row.id] ?? [];
    const extra = results
      .map((s) => s.url)
      .filter((u) => !row.targets.includes(u));
    return [...row.targets, ...extra];
  }

  function normalizeTarget(raw: string): string {
    const line = raw.trim();
    if (!line) return "";
    return line.startsWith("http://") || line.startsWith("https://") ? line : `https://${line}`;
  }

  async function discoverSite() {
    if (!siteUrl.trim() || discovering) return;
    discovering = true;
    discoverError = null;
    discovered = null;
    try {
      const result = await api.discoverSite(siteUrl.trim(), settings?.autoselect_timeout ?? 10);
      discovered = result;
      discoveredTargets = result.targets.join("\n");
      if (!siteName.trim()) siteName = result.title || result.hosts[0] || siteUrl.trim();
    } catch (e) {
      discoverError = typeof e === "string" ? e : String(e);
    } finally {
      discovering = false;
    }
  }

  async function saveService() {
    if (!discovered) return;
    const targets = discoveredTargets
      .split(/\r?\n/)
      .map(normalizeTarget)
      .filter(Boolean);
    if (!targets.length) {
      discoverError = t("auto.siteNoTargets");
      return;
    }
    const name = (siteName.trim() || discovered.title || discovered.hosts[0] || "Сайт").slice(0, 60);
    const id = `site-${Date.now().toString(36)}`;
    const editedHosts = targets
      .map((u) => u.replace(/^https?:\/\//, "").split(/[/?#]/)[0].split(":")[0].toLowerCase())
      .filter(Boolean);
    const baseDomains = discovered.domains;
    const extraHosts = editedHosts.filter(
      (h) => !baseDomains.some((d) => h === d || h.endsWith(`.${d}`)),
    );
    const domains = [...new Set([...baseDomains, ...extraHosts])];
    await store.saveSettings({
      custom_services: [
        ...(settings?.custom_services ?? []),
        {
          id,
          name,
          url: discovered.url,
          targets,
          domains,
          created_at: Date.now(),
        },
      ],
    });
    showAdd = false;
    discovered = null;
    siteUrl = "";
    siteName = "";
    discoveredTargets = "";
    store.notify(t("auto.serviceSaved", { name }));
  }

  function clearAdd() {
    showAdd = false;
    discovered = null;
    discoverError = null;
    discoveredTargets = "";
  }

  async function removeService() {
    const service = pendingRemove;
    pendingRemove = null;
    if (!service) return;
    const key = `custom:${service.id}`;
    const nextProfiles = { ...(settings?.service_profiles ?? {}) };
    delete nextProfiles[key];
    await store.saveSettings({
      custom_services: (settings?.custom_services ?? []).filter((c) => c.id !== service.id),
      service_profiles: nextProfiles,
    });
    if (openTargets === key) openTargets = null;
    store.notify(t("services.removed", { name: service.name }));
  }
</script>

{#snippet serviceRow(row: Row, own: boolean)}
  {@const profile = profileFor(row)}
  <div class="list-item service-row">
    <div class="service-head">
      <span class="service-mark"><Icon name={row.custom ? "globe" : "layers"} size={16} /></span>
      <div class="grow" style="min-width:0">
        <div class="row" style="gap:8px;flex-wrap:wrap">
          <span class="name">{row.title}</span>
          {#if row.custom}<span class="badge muted">{t("services.custom")}</span>{/if}
          {#if profile}
            <span class="badge ok">{profile.percent}%</span>
            {#if profileMissing(profile)}
              <span class="badge bad">{t("services.missing")}</span>
            {/if}
          {:else if own}
            <span class="badge warn">{t("services.noProfile")}</span>
          {:else}
            <span class="badge muted">{t("services.commonBadge")}</span>
          {/if}
        </div>
        <div class="sub">
          {t("services.meta", { targets: row.targets.length, domains: row.domains.length })}
          {#if row.url} · <span class="mono">{row.url}</span>{/if}
        </div>
        <div class="small dim">
          {#if profile}
            {t("services.assigned", { name: profile.strategy_name })}
            {#if profile.updated_at} · {fmtTime(profile.updated_at)}{/if}
          {:else if own}
            {t("services.usesGlobal", { name: activeName })}
          {:else}
            {t("services.commonLine", { name: activeName, percent: globalRate ?? "—" })}
          {/if}
        </div>
      </div>
    </div>
    <div class="row service-actions">
      <button class="btn small ghost" onclick={() => toggleTargets(row)}>
        <Icon name="search" size={14} /> {t("services.targets")}
      </button>
      <button class="btn small ghost" onclick={() => probe(row)} disabled={probeBusy === row.id || !row.targets.length}>
        <Icon name="activity" size={14} />
        {probeBusy === row.id ? t("common.checking") : t("services.check")}
      </button>
      <button class="btn small tonal" onclick={() => start(row)} disabled={!row.targets.length}>
        <Icon name="wand" size={14} /> {t("services.pick")}
      </button>
      {#if row.custom}
        <button
          class="btn small danger"
          title={t("common.delete")}
          onclick={() => (pendingRemove = row.service ?? null)}
        >
          <Icon name="trash" size={14} />
        </button>
      {/if}
    </div>
  </div>

  {#if openTargets === row.id}
    <div class="target-panel">
      <div class="small dim" style="margin-bottom:6px">
        {t("services.targetsTitle")}
        {#if probeBusy === row.id}<span> · {t("common.checking")}</span>{/if}
      </div>
      <div class="target-list">
        {#each allTargets(row) as url (url)}
          {@const site = resultFor(row, url)}
          <div class="target-row">
            <span class="mono wrap grow">{url}</span>
            {#if site}
              <span class="badge {site.ok === site.total ? 'ok' : site.ok ? 'warn' : 'bad'}">{site.ok}/{site.total}</span>
              {#if site.status}<span class="small dim">HTTP {site.status}</span>{/if}
              {#if site.avg_ms}<span class="small dim">{site.avg_ms} {t("common.ms")}</span>{/if}
            {:else}
              <span class="small dim">—</span>
            {/if}
          </div>
          {#if site?.error}
            <div class="small" style="color:var(--bad-ink)">{site.error}</div>
          {/if}
        {/each}
      </div>
    </div>
  {/if}
{/snippet}

<div class={embedded ? "embedded" : "page"}>
  <section class="card services-board">
    <div class="row services-toolbar" style="flex-wrap:wrap;gap:10px">
      <div class="services-seg" role="tablist">
        <button class:on={view === "common"} onclick={() => (view = "common")} role="tab" aria-selected={view === "common"}>
          <Icon name="shield" size={15} /> {t("services.commonTitle")}
          <span class="badge muted" style="padding:1px 7px">{commonRows.length}</span>
        </button>
        <button class:on={view === "own"} onclick={() => (view = "own")} role="tab" aria-selected={view === "own"}>
          <Icon name="globe" size={15} /> {t("services.myTitle")}
          <span class="badge muted" style="padding:1px 7px">{myRows.length}</span>
        </button>
      </div>
      <div class="grow"></div>
      {#if view === "common"}
        <button class="btn small ghost" onclick={() => store.openSettings("bypass")}>
          <Icon name="activity" size={14} /> {t("lists.checkAll")}
        </button>
      {/if}
      <button class="btn small primary" onclick={() => { showAdd = !showAdd; if (showAdd) view = "own"; }}>
        <Icon name="plus" size={14} /> {t("services.add")}
      </button>
    </div>
    <div class="small muted services-lead">
      {view === "common" ? t("services.commonSubtitle") : t("services.mySubtitle")}
    </div>
    {#if view === "common"}
      {#if commonRows.length}
        <div class="list services-list">
          {#each commonRows as row (row.id)}
            {@render serviceRow(row, false)}
          {/each}
        </div>
      {:else}
        <div class="empty">{t("services.emptyCommon")}</div>
      {/if}
    {:else}
      {#if myRows.length}
        <div class="list services-list">
          {#each myRows as row (row.id)}
            {@render serviceRow(row, true)}
          {/each}
        </div>
      {:else}
        <div class="empty">{t("services.emptyMine")}</div>
      {/if}
    {/if}
  </section>

  {#if showAdd}
    <div class="card discover-box">
      <div class="card-title"><Icon name="plus" size={17} /> {t("services.addTitle")}</div>
      <div class="small muted" style="line-height:1.55;margin-bottom:12px">
        {t("services.addHint")}
      </div>
      <div class="grid-2">
        <label class="field">
          {t("auto.siteUrl")}
          <input
            type="text"
            placeholder="https://example.com"
            bind:value={siteUrl}
            onkeydown={(e) => e.key === "Enter" && discoverSite()}
          />
        </label>
        <label class="field">
          {t("auto.serviceName")}
          <input type="text" placeholder={t("auto.serviceNamePh")} bind:value={siteName} />
        </label>
      </div>
      <div class="row" style="margin-top:10px">
        <button class="btn primary" onclick={discoverSite} disabled={discovering || !siteUrl.trim()}>
          <Icon name="search" size={15} />
          {discovering ? t("auto.discovering") : t("auto.discover")}
        </button>
        <button class="btn ghost" onclick={clearAdd}>{t("common.cancel")}</button>
      </div>
      {#if discoverError}
        <div class="banner bad" style="margin-top:10px">{discoverError}</div>
      {/if}
      {#if discovered}
        {#if discovered.partial}
          <div class="banner" style="margin-top:10px">
            <Icon name="info" size={16} />
            <span>{t("auto.discoverPassive")}</span>
          </div>
        {:else if discovered.sources.includes("archive")}
          <div class="discover-info" role="status">
            <Icon name="info" size={16} />
            <span>{t("auto.discoverArchive")}</span>
          </div>
        {/if}
        <div class="small dim" style="margin-top:12px">
          {t("auto.discovered", {
            targets: discovered.targets.length,
            hosts: discovered.hosts.length,
            domains: discovered.domains.length,
          })}
          {#if discovered.login_urls.length}
            · {t("auto.loginPages", { count: discovered.login_urls.length })}
          {/if}
        </div>
        <div class="found-domains">
          <div class="small dim" style="margin-bottom:6px">
            {t("auto.foundDomainsTitle", { count: discovered.domains.length })}
          </div>
          <div class="domain-chips" aria-label={t("auto.foundDomainsTitle", { count: discovered.domains.length })}>
            {#each discovered.domains as domain (domain)}
              <span class="mono domain-chip">{domain}</span>
            {/each}
          </div>
          <div class="small dim" style="margin-top:6px">{t("auto.foundDomainsHint")}</div>
        </div>
        <label class="field" style="margin-top:8px">
          {t("auto.discoveredTargets")}
          <textarea
            style="min-height:150px;font-family:'Cascadia Mono',Consolas,monospace;font-size:12px"
            bind:value={discoveredTargets}
          ></textarea>
        </label>
        <div class="row" style="margin-top:10px">
          <button class="btn primary" onclick={saveService}>
            <Icon name="check" size={15} /> {t("auto.saveService")}
          </button>
          <span class="small dim">{t("auto.saveServiceHint")}</span>
        </div>
      {/if}
    </div>
  {/if}
</div>

{#if pendingRemove}
  <Modal
    title={t("services.deleteTitle")}
    subtitle={pendingRemove.name}
    onclose={() => (pendingRemove = null)}
  >
    <div class="small muted" style="line-height:1.55">{t("services.deleteText")}</div>
    <div class="row" style="justify-content:flex-end;margin-top:16px">
      <button class="btn" onclick={() => (pendingRemove = null)}>{t("common.cancel")}</button>
      <button class="btn danger" onclick={removeService}>
        <Icon name="trash" size={14} /> {t("common.delete")}
      </button>
    </div>
  </Modal>
{/if}

<style>
  .embedded {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .services-board {
    padding: 16px 18px;
  }

  .services-toolbar {
    margin-bottom: 8px;
  }

  .services-seg {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 4px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--panel-bg-2);
    max-width: 100%;
    overflow-x: auto;
  }

  .services-seg button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 13px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--muted);
    font-size: 12px;
    font-weight: 650;
    white-space: nowrap;
    cursor: pointer;
  }

  .services-seg button.on {
    background: var(--accent);
    color: var(--on-accent);
  }

  .services-seg button.on .badge {
    background: color-mix(in srgb, var(--on-accent) 14%, transparent);
    border-color: transparent;
    color: inherit;
  }

  .services-lead {
    line-height: 1.55;
    margin-bottom: 12px;
  }

  .services-list {
    gap: 8px;
  }

  .service-row {
    flex-direction: row;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
  }

  .service-head {
    flex: 1;
    align-items: center;
  }

  .service-actions {
    flex: none;
    flex-wrap: nowrap;
    margin-left: auto;
  }

  @media (max-width: 860px) {
    .service-row {
      flex-direction: column;
      align-items: stretch;
    }

    .service-actions {
      margin-left: 0;
      flex-wrap: wrap;
    }
  }

  .service-head {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    min-width: 0;
  }

  .service-mark {
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    border-radius: 10px;
    color: var(--accent-2);
    background: var(--accent-2-soft);
    border: 1px solid var(--accent-2-line);
    flex: none;
    margin-top: 2px;
  }

  .service-actions {
    flex-wrap: wrap;
    justify-content: flex-start;
  }

  .target-panel {
    margin: 0 0 8px 40px;
    padding: 10px 12px;
    border-left: 2px solid var(--accent-line);
    background: var(--inset-bg);
    border-radius: 0 10px 10px 0;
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

  .discover-box {
    border-color: var(--accent-line);
    background: var(--accent-soft);
  }

  .discover-info {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    margin-top: 10px;
    padding: 10px 12px;
    border-radius: 12px;
    border: 1px solid color-mix(in srgb, var(--accent) 32%, transparent);
    background: color-mix(in srgb, var(--accent) 8%, transparent);
    color: var(--text);
    font-size: 12.5px;
    line-height: 1.5;
  }

  .discover-info :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--accent);
  }

  .found-domains {
    margin-top: 12px;
    padding: 10px 12px;
    border-radius: 12px;
    border: 1px solid var(--line-soft);
    background: var(--inset-bg);
  }

  .domain-chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    max-height: 132px;
    overflow: auto;
  }

  .domain-chip {
    display: inline-flex;
    align-items: center;
    padding: 3px 8px;
    border-radius: 999px;
    border: 1px solid var(--line-soft);
    background: var(--card);
    color: var(--text);
    font-size: 11.5px;
    line-height: 1.35;
    word-break: break-all;
  }
</style>
