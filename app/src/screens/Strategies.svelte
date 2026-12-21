<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { sourceTitle } from "../lib/utils";
  import { t } from "../lib/i18n.svelte";
  import type { Engine, Strategy } from "../lib/types";

  let { embedded = false }: { embedded?: boolean } = $props();

  let engine = $state<Engine>(store.settings?.engine ?? "zapret2");
  let query = $state("");
  let source = $state("all");
  let expanded = $state<string | null>(null);
  let showCatalog = $state(false);
  let shown = $state<Strategy[]>([]);
  let catalogLoading = $state(false);
  let pendingDelete = $state<Strategy | null>(null);
  let menuFor = $state<string | null>(null);

  /** Catalog/store strategies sometimes arrive with a raw winws flag line as their
   *  name. Show a readable alias in the list and keep the raw command in Parameters. */
  function displayName(s: Strategy): string {
    const raw = s.name.trim();
    if (!raw.startsWith("--")) return raw;
    const eng = s.engine === "zapret2" ? "Zapret 2" : s.engine === "zapret" ? "Zapret 1" : "ByeDPI";
    const known: [RegExp, string][] = [
      [/badsum/i, "Fake TLS + badsum"],
      [/hostfakesplit/i, "Fake TLS + hostfakesplit"],
      [/padencap/i, "Fake TLS + padencap"],
      [/autottl/i, "Fake TLS + autottl"],
      [/tcp_ack/i, "Fake TLS + seqovl"],
      [/multisplit/i, "Multisplit"],
      [/multidisorder/i, "Multidisorder"],
    ];
    for (const [re, label] of known) if (re.test(raw)) return `${eng} ? ${label}`;
    return `${eng} ? ${t("strategies.catalogFallback")}`;
  }

  function canDelete(s: Strategy): boolean {
    return s.source === "auto" || s.source === "user";
  }

  const activeId = $derived(store.settings?.active[engine]);
  const currentEngine = $derived(store.settings?.engine);

  function isSelected(s: Strategy): boolean {
    return s.id === activeId;
  }

  function isRunning(s: Strategy): boolean {
    return isSelected(s) && currentEngine === s.engine && store.engineRunning;
  }

  const base = $derived.by(() => {
    const list = [...store.strategies, ...(showCatalog ? shown : [])];
    return list.filter((s) => s.engine === engine);
  });

  const filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    return base
      .filter((s) => {
        if (source !== "all" && s.source !== source) return false;
        if (!q) return true;
        return (
          s.name.toLowerCase().includes(q) ||
          (s.description ?? "").toLowerCase().includes(q) ||
          s.tags.some((t) => t.toLowerCase().includes(q))
        );
      })
      .sort((a, b) => {
        const ac = isSelected(a) ? 1 : 0;
        const bc = isSelected(b) ? 1 : 0;
        return bc - ac || (b.score ?? -1) - (a.score ?? -1) || a.name.localeCompare(b.name, "ru");
      });
  });

  const counts = $derived.by(() => {
    const map: Record<string, number> = { all: base.length };
    for (const s of base) map[s.source] = (map[s.source] ?? 0) + 1;
    return map;
  });

  async function toggleCatalog() {
    showCatalog = !showCatalog;
    if (showCatalog) {
      catalogLoading = true;
      shown = await api.catalog(engine, false).catch((e) => {
        store.fail(e);
        return [];
      });
      catalogLoading = false;
    }
  }

  async function confirmDelete() {
    const s = pendingDelete;
    pendingDelete = null;
    if (!s) return;
    await store.guard(async () => {
      await api.deleteStrategy(s.id);
      await store.refresh();
      store.notify(t("strategies.deleted", { name: s.name }));
    });
  }

  async function apply(s: Strategy) {
    if (!store.settings) return;
    await store.guard(async () => {
      const saved = await api.setActiveStrategy(s.engine, s.id);
      if (store.data) store.data.settings = saved;
      await store.refresh();
      store.notify(t("strategies.applied", { name: s.name }));
    });
  }

  function optionValue(s: Strategy, variable: string): number {
    return store.settings?.option_value[`${s.id}::${variable}`] ?? -1;
  }

  function flagValue(s: Strategy, key: string, def: boolean): boolean {
    return store.settings?.flag_value[`${s.id}::${key}`] ?? def;
  }

  function badgeClass(s: Strategy): string {
    if (s.source === "store") return "store";
    if (s.source === "auto") return "auto";
    if (s.source === "zapretgui") return "ok";
    if (s.source === "catalog") return "muted";
    return "";
  }
</script>

<div class={embedded ? "embedded" : "page"}>
  <div class="page-head" style={embedded ? "justify-content:flex-end" : ""}>
    {#if !embedded}
      <div>
        <div class="page-title">{t("nav.strategies")}</div>
        <div class="page-sub">{t("strategies.subtitle")}</div>
      </div>
    {/if}
    <div class="row" style="flex-wrap:wrap;justify-content:flex-end">
      <div class="tabs">
        <button class:on={engine === "zapret2"} onclick={() => (engine = "zapret2")}>Zapret 2</button>
        <button class:on={engine === "zapret"} onclick={() => (engine = "zapret")}>Zapret 1</button>
        <button class:on={engine === "byedpi"} onclick={() => (engine = "byedpi")}>ByeDPI</button>
      </div>
      <button
        class="btn small"
        onclick={() => store.importZapretgui()}
        disabled={store.zapretguiImporting || store.busy}
        title={t("strategies.zapretguiHint")}
      >
        <Icon name="download" size={14} />
        {store.zapretguiImporting ? t("common.loading") : t("strategies.zapretguiImport")}
      </button>
    </div>
  </div>

  <div class="card flat">
    <div class="row">
      <div class="search">
        <Icon name="search" size={15} />
        <input type="text" placeholder={t("strategies.searchPh")} bind:value={query} />
      </div>
      <button class="btn" class:primary={showCatalog} onclick={toggleCatalog} disabled={catalogLoading}>
        <Icon name="layers" size={15} />
        {catalogLoading ? t("common.loading") : showCatalog ? t("strategies.hideCatalog") : t("strategies.showCatalog")}
      </button>
    </div>
    <div class="row" style="margin-top:12px">
      {#each [["all", t("common.all")], ["builtin", t("strategies.filterBuiltin")], ["store", t("strategies.filterStore")], ["zapretgui", t("strategies.filterZapretgui")], ["auto", t("strategies.filterAuto")], ["user", t("strategies.filterUser")]] as [id, title] (id)}
        <button class="chip" class:on={source === id} onclick={() => (source = id)}>
          {title}
          <span class="dim">{counts[id] ?? 0}</span>
        </button>
      {/each}
    </div>
  </div>

  <div class="small dim" style="margin-top:-6px">
    {t("strategies.note")}
  </div>

  {#if filtered.length === 0}
    <div class="empty">
      {t("strategies.empty")}
    </div>
  {/if}

  <div class="list strategy-list">
    {#each filtered as s (s.id)}
      <div class="list-item strategy-row" class:active={isSelected(s)}>
        <span class="dot" class:ok={isSelected(s)} title={isSelected(s) ? t("strategies.activeForEngine") : ""}></span>
        <div class="grow" style="min-width:0">
          <div class="row" style="gap:7px;flex-wrap:wrap">
            <span class="name" title={s.name}>{displayName(s)}</span>
            <span class="badge {badgeClass(s)}">{sourceTitle(s.source)}</span>
            {#if s.game_filter}<span class="badge warn">game</span>{/if}
            {#if s.score != null}<span class="badge info">{t("strategies.scoreMatch")} ? {s.score}%</span>{/if}
            {#if isRunning(s)}
              <span class="badge ok">{t("common.running")}</span>
            {:else if isSelected(s)}
              <span class="badge muted">{t("strategies.activeForEngine")}</span>
            {/if}
          </div>
          {#if s.tags.length}
            <div class="strategy-tags small dim">
              {#each s.tags as tag (tag)}<span>#{tag}</span>{/each}
            </div>
          {/if}

          {#if expanded === s.id}
            <div class="strategy-more list">
              {#if s.description}
                <div class="sub">{s.description}</div>
              {/if}
              {#if s.options.length}
                {#each s.options as o (o.variable)}
                  <label class="field">
                    {o.title}
                    <select
                      value={optionValue(s, o.variable)}
                      onchange={(e) => store.setOption(s.id, o.variable, Number((e.target as HTMLSelectElement).value))}
                    >
                      <option value={-1}>{t("strategies.defaultOption", { value: o.default_value })}</option>
                      {#each o.values as v, i (i)}
                        <option value={i}>{v.length > 110 ? v.slice(0, 110) + "?" : v}</option>
                      {/each}
                    </select>
                  </label>
                {/each}
              {/if}
              {#if s.flags.length}
                {#each s.flags as f (f.key)}
                  <label class="check">
                    <input
                      type="checkbox"
                      checked={flagValue(s, f.key, f.default)}
                      onchange={(e) => store.setFlag(s.id, f.key, (e.target as HTMLInputElement).checked)}
                    />
                    {f.title}
                  </label>
                {/each}
              {/if}
              <div>
                <div class="small dim" style="margin-bottom:5px">{t("strategies.args")}</div>
                <div class="mono wrap" style="max-height:140px;overflow:auto;color:var(--code-text)">{s.template}</div>
              </div>
            </div>
          {/if}
        </div>

        <div class="strategy-actions">
          <button class="btn small ghost" onclick={() => { expanded = expanded === s.id ? null : s.id; menuFor = null; }}>
            <Icon name="sliders" size={13} />
            {expanded === s.id ? t("strategies.collapse") : t("strategies.params")}
          </button>
          <button
            class="btn small tonal"
            onclick={() => apply(s)}
            disabled={store.busy || (isSelected(s) && currentEngine === s.engine)}
          >
            {isRunning(s)
              ? t("strategies.running")
              : isSelected(s)
                ? currentEngine === s.engine
                  ? t("strategies.selected")
                  : t("strategies.switchEngine")
                : t("common.apply")}
          </button>
          {#if canDelete(s)}
            <div class="more-wrap">
              <button
                class="btn small ghost more-btn"
                aria-label={t("strategies.actionsMore")}
                aria-expanded={menuFor === s.id}
                title={t("strategies.actionsMore")}
                onclick={() => (menuFor === s.id ? (menuFor = null) : (menuFor = s.id))}
              >?</button>
              {#if menuFor === s.id}
                <div class="more-menu">
                  <button class="btn small danger" onclick={() => { pendingDelete = s; menuFor = null; }}>
                    <Icon name="trash" size={14} /> {t("common.delete")}
                  </button>
                </div>
              {/if}
            </div>
          {/if}
        </div>
      </div>
    {/each}
  </div>
</div>

<style>
  .embedded {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .strategy-list {
    gap: 7px;
  }

  /* Variant A: compact rows. Active/selected is green, actions are secondary;
     destructive delete lives behind the "?" menu and still asks for confirmation. */
  .strategy-row {
    align-items: center;
    gap: 11px;
    padding: 11px 14px;
    border-radius: var(--r-md);
  }

  .strategy-row.active {
    border-color: color-mix(in srgb, var(--good) 44%, transparent);
    background: color-mix(in srgb, var(--good) 7%, var(--panel-bg));
  }

  .strategy-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 4px;
    font-size: 11px;
  }

  .strategy-more {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--line-soft);
  }

  .strategy-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
  }

  .more-wrap {
    position: relative;
  }

  .more-btn {
    width: 30px;
    padding: 0;
    font-size: 18px;
    line-height: 1;
  }

  .more-menu {
    position: absolute;
    right: 0;
    top: calc(100% + 5px);
    z-index: 30;
    padding: 6px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--card);
    box-shadow: var(--shadow);
    white-space: nowrap;
  }

  @media (max-width: 900px) {
    .strategy-row {
      flex-wrap: wrap;
      align-items: flex-start;
    }

    .strategy-actions {
      width: 100%;
      justify-content: flex-end;
    }
  }
</style>

{#if pendingDelete}
  <Modal
    title={t("strategies.deleteTitle")}
    subtitle={pendingDelete.name}
    onclose={() => (pendingDelete = null)}
  >
    <div class="small muted" style="line-height:1.55">
      {t("strategies.deleteText")}
    </div>
    <div class="row" style="justify-content:flex-end;margin-top:16px">
      <button class="btn" onclick={() => (pendingDelete = null)}>{t("common.cancel")}</button>
      <button class="btn danger" onclick={confirmDelete}>
        <Icon name="trash" size={14} /> {t("common.delete")}
      </button>
    </div>
  </Modal>
{/if}
