<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import Markdown from "../lib/Markdown.svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { cleanMarkdown, copyText, fmtBytes, fmtTime } from "../lib/utils";
  import { plural, t } from "../lib/i18n.svelte";
  import type { ComponentStatus, StoreItem } from "../lib/types";

  let { embedded = false }: { embedded?: boolean } = $props();

  onMount(() => {
    void store.loadStore();
    if (Date.now() - store.componentsCheckedAt > 10 * 60_000) {
      void store.checkUpdates(true);
    }
  });

  const components = $derived(store.data?.components ?? []);

  let query = $state("");
  let kind = $state<"all" | "configlist" | "lsubscription">("all");
  let detail = $state<StoreItem | null>(null);
  let componentDetail = $state<ComponentStatus | null>(null);

  // Only the two kinds Manka can actually apply: strategy kits and domain
  // lists. IP/hosts subscriptions and foreign engine components are filtered
  // by the backend too, so the catalog cannot offer a dead Install button.
  const storeItems = $derived(
    store.storeItems.filter((i) => i.kind === "configlist" || i.kind === "lsubscription"),
  );

  const filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return storeItems
      .filter((i) => kind === "all" || i.kind === kind)
      .filter((i) => {
        if (!q) return true;
        return (
          i.name.toLowerCase().includes(q) ||
          i.short_name.toLowerCase().includes(q) ||
          i.developer.toLowerCase().includes(q) ||
          i.description.toLowerCase().includes(q)
        );
      })
      .sort((a, b) => {
        const ai = a.installed_version ? 0 : 1;
        const bi = b.installed_version ? 0 : 1;
        return ai - bi || (a.short_name || a.name).localeCompare(b.short_name || b.name, "ru");
      });
  });

  const counts = $derived.by(() => {
    let installed = 0;
    for (const i of storeItems) if (i.installed_version) installed++;
    return {
      all: storeItems.length,
      configlist: storeItems.filter((i) => i.kind === "configlist").length,
      lsubscription: storeItems.filter((i) => i.kind === "lsubscription").length,
      installed,
    };
  });

  const storeProgress = $derived(
    Object.values(store.progress).find((p) => p.id !== "zapret" && p.id !== "tgws") ?? null,
  );

  function version(v: string | null | undefined): string {
    if (!v) return "—";
    return `v${v.replace(/^v/i, "")}`;
  }

  function installedLabel(v: string | null | undefined): string {
    if (!v) return t("common.installed");
    return v.toLowerCase() === "installed" ? t("common.installed") : t("components.installedVersion", { version: v });
  }

  function checkLabel(c: ComponentStatus): string {
    if (!c.installed) return t("components.notInstalled");
    if (c.update_available) return t("components.updateAvailable", { version: c.latest ?? t("components.newer") });
    return store.componentsCheckedAt ? t("components.upToDate") : t("components.notChecked");
  }

  function note(c: ComponentStatus): string {
    if (c.id === "tgws") {
      return t("components.tgwsNote", { port: store.settings?.tgws_port ?? 1443 });
    }
    if (c.id === "byedpi") {
      return t("components.byedpiNote", { port: store.settings?.byedpi_port ?? 1080 });
    }
    return c.note ?? "";
  }

  function progressFor(id: string) {
    return store.progress[id] ?? null;
  }

  function preview(text: string): string {
    const clean = cleanMarkdown(text);
    return clean.length > 230 ? `${clean.slice(0, 230)}…` : clean;
  }

  async function installItem(item: StoreItem) {
    await store.installStoreItem(item.store_id);
    detail = null;
  }

  async function removeItem(item: StoreItem) {
    await store.removeStoreItem(item.store_id);
    detail = null;
  }

  async function updateComponent(id: string) {
    await store.updateComponent(id);
    componentDetail = null;
  }

  function installComponent(c: ComponentStatus) {
    if (c.id === "warp") {
      // WARP is an external Cloudflare program with its own driver and
      // service; Manka only detects and controls the official client.
      void api.openUrl("https://1.1.1.1/");
      return;
    }
    void store.installComponent(c.id);
  }
</script>

{#snippet componentRow(c: ComponentStatus)}
  {@const p = progressFor(c.id)}
  <div class="list-item comp-row">
    <span class="comp-icon" class:on={c.installed}>
      <Icon
        name={c.id === "tgws" ? "send" : c.id === "warp" ? "cloud" : "shield"}
        size={19}
      />
    </span>
    <div class="grow" style="min-width:0">
      <div class="row" style="gap:8px;flex-wrap:wrap">
        <span class="name">{c.name}</span>
        <span class="badge" class:ok={c.installed} class:muted={!c.installed}>
          {c.installed ? version(c.version) : t("components.notInstalled")}
        </span>
        {#if c.installed}
          <span class="badge" class:ok={store.componentsCheckedAt > 0 && !c.update_available} class:warn={store.componentsCheckedAt > 0 && c.update_available} class:muted={!store.componentsCheckedAt}>{checkLabel(c)}</span>
        {/if}
      </div>
      <div class="small dim" style="margin-top:3px;line-height:1.45">{note(c)}</div>

      {#if p}
        <div class="row-between small" style="margin:8px 0 5px">
          <span>{p.stage}</span>
          <span class="dim">{p.total ? `${p.percent}%` : fmtBytes(p.downloaded)}</span>
        </div>
        <div class="progress" style="margin-bottom:8px"><span style="width:{p.percent}%"></span></div>
      {/if}

      {#if c.update_available}
        <div class="banner" style="padding:7px 10px;margin-top:8px">
          <Icon name="download" size={15} />
          <span class="grow small">{t("components.updateBanner", { version: c.latest ?? "" })}</span>
        </div>
      {/if}
    </div>

    <div class="row comp-actions">
      {#if !c.installed}
        <button class="btn primary" onclick={() => installComponent(c)} disabled={store.busy || !!p}>
          <Icon name="download" size={15} /> {t("common.install")}
        </button>
      {:else if c.id === "warp"}
        <button class="btn small ghost" onclick={() => api.openUrl("https://1.1.1.1/")}>
          <Icon name="external" size={14} /> {t("warp.site")}
        </button>
      {:else if c.update_available}
        <button class="btn primary" onclick={() => store.updateComponent(c.id)} disabled={store.busy || !!p}>
          <Icon name="refresh" size={15} /> {t("components.updateTo", { version: c.latest ?? "" })}
        </button>
      {:else}
        <button class="btn small ghost" onclick={() => store.updateComponent(c.id)} disabled={store.busy || !!p}>
          <Icon name="refresh" size={14} /> {t("common.reinstall")}
        </button>
      {/if}
      <button class="btn small ghost" onclick={() => (componentDetail = c)}>{t("components.details")}</button>
      {#if (c.id === "zapret" || c.id === "tgws" || c.id === "byedpi") && c.installed}
        <button class="btn small ghost" onclick={() => store.rollbackComponent(c.id)} disabled={store.busy}>{t("common.rollback")}</button>
      {/if}
    </div>
  </div>
{/snippet}

<div class={embedded ? "embedded" : "page"}>
  <div class="page-head" style={embedded ? "justify-content:flex-end" : ""}>
    {#if !embedded}
      <div>
        <div class="page-title">{t("nav.components")}</div>
        <div class="page-sub">{t("components.subtitle")}</div>
      </div>
    {/if}
    <div class="row">
      {#if store.componentsChecking}
        <span class="small dim">{t("components.checkingUpdates")}</span>
      {:else if store.componentsCheckedAt}
        <span class="small dim">{t("components.checkedAt", { time: fmtTime(store.componentsCheckedAt) })}</span>
      {/if}
      <button class="btn small" onclick={() => store.checkUpdates()} disabled={store.componentsChecking}>
        <Icon name="refresh" size={14} /> {store.componentsChecking ? t("common.checking") : t("components.checkUpdates")}
      </button>
    </div>
  </div>

  <div class="section-label">{t("components.status")}</div>
  <div class="card comp-list">
    {#if components.length}
      <div class="list">
        {#each components as c (c.id)}
          {@render componentRow(c)}
        {/each}
      </div>
    {:else}
      <div class="empty">{t("components.noEngineEmpty")}</div>
    {/if}
  </div>

  <div class="card">
    <div class="card-title">
      <Icon name="package" size={18} /> {t("components.store")}
      <span class="badge muted">
        {plural(counts.all, "components.sets")} · {t("components.installedCount", { count: counts.installed })}
      </span>
      <button class="btn small ghost" style="margin-left:auto" onclick={() => store.refreshStore()} disabled={store.storeLoading}>
        {store.storeLoading ? t("components.refreshing") : t("components.refreshCatalog")}
      </button>
    </div>

    <div class="store-toolbar">
      <div class="tabs">
        <button class:on={kind === "all"} onclick={() => (kind = "all")}>{t("common.all")} <span class="dim">{counts.all}</span></button>
        <button class:on={kind === "configlist"} onclick={() => (kind = "configlist")}>
          {t("components.setsTab")} <span class="dim">{counts.configlist}</span>
        </button>
        <button class:on={kind === "lsubscription"} onclick={() => (kind = "lsubscription")}>
          {t("components.lists")} <span class="dim">{counts.lsubscription}</span>
        </button>
      </div>
      <div class="search grow">
        <Icon name="search" size={15} />
        <input type="text" placeholder={t("components.searchPh")} bind:value={query} />
      </div>
      <span class="badge muted">{filtered.length}</span>
    </div>

    {#if storeProgress}
      <div class="row-between small" style="margin-bottom:6px">
        <span>{storeProgress.stage}</span>
        <span class="dim">{storeProgress.total ? `${storeProgress.percent}%` : fmtBytes(storeProgress.downloaded)}</span>
      </div>
      <div class="progress" style="margin-bottom:12px"><span style="width:{storeProgress.percent}%"></span></div>
    {/if}

    {#if store.storeLoading && !storeItems.length}
      <div class="empty">{t("components.loadingStore")}</div>
    {:else if !storeItems.length}
      <div class="empty">
        {t("components.emptyStore")}
      </div>
    {:else if !filtered.length}
      <div class="empty">{t("common.nothingFound", { query })}</div>
    {:else}
      <div class="list">
        {#each filtered as item (item.store_id)}
          {@const short = item.short_name || item.name}
          <div class="list-item store-item">
            <div class="grow" style="min-width:0">
              <div class="row">
                <span class="name">{short}</span>
                {#if item.kind === "lsubscription"}
                  <span class="badge muted">{t("components.listBadge")}</span>
                {/if}
                <span class="badge muted">{item.developer || "CDPI"}</span>
                {#if item.installed_version}
                  <span class="badge ok">{installedLabel(item.installed_version)}</span>
                {/if}
              </div>
              {#if item.description}
                <div class="sub desc-preview">{preview(item.description)}</div>
              {/if}
              {#if item.warning}
                <div class="small" style="color:var(--warn-ink);margin-top:6px">{item.warning}</div>
              {/if}
            </div>
            <div class="row store-actions" style="flex:none">
              <button class="btn small ghost" onclick={() => (detail = item)}>
                {t("components.details")}
              </button>
              <button class="btn small primary" onclick={() => store.installStoreItem(item.store_id)} disabled={store.busy}>
                {item.installed_version ? t("common.reinstall") : t("common.install")}
              </button>
              {#if item.installed_version}
                <button class="btn small danger" onclick={() => store.removeStoreItem(item.store_id)} disabled={store.busy} title={t("common.delete")}>
                  <Icon name="trash" size={14} />
                </button>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </div>

  {#if store.data?.kits?.length}
    <div class="card">
      <div class="card-title"><Icon name="layers" size={17} /> {t("components.installedKits")}</div>
      <div class="list">
        {#each store.data!.kits as kit (kit.id)}
          <div class="list-item">
            <div class="grow">
              <div class="name">{kit.name}</div>
              <div class="sub mono">{kit.id}</div>
            </div>
            <span class="badge">{kit.version}</span>
          </div>
        {/each}
      </div>
    </div>
  {/if}
</div>

{#if componentDetail}
  {@const comp = componentDetail}
  <Modal
    title={comp.name}
    subtitle={comp.installed ? t("components.installedSubtitle", { version: version(comp.version) }) : t("components.notInstalledSubtitle")}
    onclose={() => (componentDetail = null)}
  >
    <div class="kv" style="margin-bottom:16px">
      <span class="k">{t("components.state")}</span>
      <span>
        {#if comp.installed}
          <span class="badge ok">{t("common.installed")}</span>
        {:else}
          <span class="badge muted">{t("components.notInstalled")}</span>
        {/if}
        {#if comp.update_available}
          <span class="badge warn" style="margin-left:6px">{t("components.availableBadge", { version: comp.latest ?? "" })}</span>
        {/if}
      </span>
      {#if note(comp)}
        <span class="k">{t("components.description")}</span><span class="small muted">{note(comp)}</span>
      {/if}
      {#if comp.path}
        <span class="k">{t("components.path")}</span>
        <span class="row" style="gap:8px;min-width:0">
          <span class="mono wrap small grow">{comp.path}</span>
          <button class="btn small ghost" onclick={async () => { if (comp.path && await copyText(comp.path)) store.notify(t("wizard.copyPathDone")); }} title={t("wizard.copyPath")}>
            <Icon name="copy" size={13} />
          </button>
        </span>
      {/if}
    </div>
    <div class="row" style="justify-content:flex-end">
      {#if comp.id === "warp"}
        <button class="btn" onclick={() => api.openUrl("https://1.1.1.1/")}>
          <Icon name="external" size={15} /> {t("warp.site")}
        </button>
      {:else if !comp.installed}
        <button class="btn primary" onclick={() => updateComponent(comp.id)} disabled={store.busy}>
          <Icon name="download" size={15} /> {t("common.install")}
        </button>
      {:else}
        <button class="btn" onclick={() => updateComponent(comp.id)} disabled={store.busy}>
          <Icon name="refresh" size={15} /> {comp.update_available ? t("common.update") : t("common.reinstall")}
        </button>
      {/if}
      {#if (comp.id === "zapret" || comp.id === "tgws" || comp.id === "byedpi") && comp.installed}
        <button class="btn ghost" onclick={() => store.rollbackComponent(comp.id)} disabled={store.busy}>{t("common.rollback")}</button>
      {/if}
    </div>
  </Modal>
{/if}

{#if detail}
  <Modal
    title={detail.short_name || detail.name}
    subtitle={`${detail.developer || "CDPI"} · ${detail.kind === "lsubscription" ? t("components.kindList") : t("components.kindSet")}`}
    wide
    onclose={() => (detail = null)}
  >
    <div class="row" style="margin-bottom:12px">
      {#if detail.kind === "component"}
        <span class="badge muted">{t("components.unsupportedByManka")}</span>
      {:else if detail.installed_version}
        <span class="badge ok">{installedLabel(detail.installed_version)}</span>
      {:else}
        <span class="badge muted">{t("components.notInstalled")}</span>
      {/if}
      {#if detail.version_control}
        <span class="badge muted">{detail.version_control}</span>
      {/if}
      {#if detail.link}
        <button class="btn small ghost" onclick={() => detail && api.openUrl(detail.link)}>
          <Icon name="external" size={14} /> {t("components.source")}
        </button>
      {/if}
    </div>

    {#if detail.warning}
      <div class="banner" style="margin-bottom:12px">
        <Icon name="info" size={18} />
        <span class="grow small">{detail.warning}</span>
      </div>
    {/if}

    <div class="detail-scroll">
      {#if detail.description}
        <Markdown text={detail.description} />
      {:else}
        <div class="empty">{t("components.noDescription")}</div>
      {/if}
    </div>

    <div class="row" style="justify-content:flex-end;margin-top:16px">
      {#if detail.kind === "component"}
        <button class="btn" onclick={() => (detail = null)}>{t("common.close")}</button>
      {:else}
        {#if detail.installed_version}
          <button class="btn danger" onclick={() => removeItem(detail!)} disabled={store.busy}>
            <Icon name="trash" size={14} /> {t("common.delete")}
          </button>
        {/if}
        <button class="btn primary" onclick={() => installItem(detail!)} disabled={store.busy}>
          <Icon name="download" size={15} /> {detail.installed_version ? t("common.reinstall") : t("common.install")}
        </button>
      {/if}
    </div>
  </Modal>
{/if}

<style>
  .embedded {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .comp-list {
    padding: 6px;
  }

  .comp-row {
    align-items: flex-start;
    flex-wrap: wrap;
    gap: 10px;
  }

  .comp-actions {
    margin-left: auto;
    flex: none;
    flex-wrap: wrap;
    justify-content: flex-end;
  }

  @media (max-width: 980px) {
    .comp-actions {
      width: 100%;
      margin-left: 46px;
      justify-content: flex-start;
    }
  }

  .comp-icon {
    width: 36px;
    height: 36px;
    border-radius: 11px;
    display: grid;
    place-items: center;
    background: var(--inset-bg);
    color: var(--dim);
    border: 1px solid var(--line-soft);
    flex: none;
  }

  .comp-icon.on {
    color: var(--accent-2);
    border-color: var(--accent-2-line);
    background: var(--accent-2-soft);
  }

  .section-label {
    font-size: 11.5px;
    font-weight: 600;
    letter-spacing: 0.45px;
    text-transform: uppercase;
    color: var(--dim);
    margin: 2px 2px -4px;
  }

  .store-toolbar {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 14px;
  }

  .store-item {
    align-items: flex-start;
  }

  .desc-preview {
    line-height: 1.5;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .store-actions {
    margin-left: auto;
  }

  .detail-scroll {
    max-height: min(52vh, 520px);
    overflow: auto;
    padding-right: 4px;
  }
</style>
