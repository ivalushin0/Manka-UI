<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { desyncModes, engineTitle, fmtTime, percent } from "../lib/utils";
  import { t } from "../lib/i18n.svelte";
  import type { Engine } from "../lib/types";

  let { embedded = false }: { embedded?: boolean } = $props();

  const settings = $derived(store.settings);
  const auto = $derived(store.auto);

  // One target list for the whole app. Settings → Targets and this page edit
  // the same groups; the watchdog probes exactly what autoselect probed.
  const selected = $derived(settings?.targets ?? []);

  let expandedResults = $state<Set<string>>(new Set());
  let expandedHistory = $state<Set<string>>(new Set());
  let expandedBaseline = $state<Set<string>>(new Set());
  let expandedSites = $state<Set<string>>(new Set());
  let showAllHistory = $state(false);
  let historyQuery = $state("");
  let preset = $state<"fast" | "balanced" | "full">("fast");

  function applyPreset(next: "fast" | "balanced" | "full") {
    preset = next;
    const patch =
      next === "fast"
        ? { autoselect_full: false, autoselect_include_store: false, autoselect_requests: 1, autoselect_timeout: 5, autoselect_stop_after_perfect: 2 }
        : next === "balanced"
          ? { autoselect_full: false, autoselect_include_store: true, autoselect_requests: 2, autoselect_timeout: 8, autoselect_stop_after_perfect: 2 }
          : { autoselect_full: true, autoselect_include_store: true, autoselect_requests: 2, autoselect_timeout: 10, autoselect_stop_after_perfect: 1 };
    void store.saveSettings(patch);
  }

  const groups = $derived(store.data?.target_groups ?? []);
  const selectedTitles = $derived(
    groups
      .filter((g) => selected.includes(g.id))
      .map((g) => g.title)
      .join(", ") || t("auto.noneSelected"),
  );

  function resultKey(r: { strategy_id: string; engine: string }): string {
    return `${r.engine}::${r.strategy_id}`;
  }

  const sorted = $derived.by(() => {
    if (!auto) return [];
    return [...auto.results].sort((a, b) => b.percent - a.percent || (a.avg_ms || 1e9) - (b.avg_ms || 1e9));
  });

  const running = $derived(auto?.phase === "baseline" || auto?.phase === "testing");
  const splitCommon = $derived(auto?.common ?? null);
  const dedicatedServices = $derived((auto?.services ?? []).filter((s) => s.dedicated));
  const splitVisible = $derived(!!splitCommon && !store.autoScope && auto?.phase === "done");
  const ipBlocked = $derived(!!auto?.ip_block);
  const progressPc = $derived(auto && auto.total ? Math.round((auto.current / auto.total) * 100) : 0);
  const baselinePc = $derived.by(() => {
    if (!auto) return 0;
    const ok = auto.baseline.reduce((n, r) => n + r.ok, 0);
    const total = auto.baseline.reduce((n, r) => n + r.total, 0);
    return percent(ok, total);
  });

  const history = $derived.by(() => {
    const runs = store.data?.history ?? [];
    const q = historyQuery.trim().toLowerCase();
    if (!q) return runs;
    return runs.filter(
      (run) =>
        run.results.some((r) => r.name.toLowerCase().includes(q)) ||
        run.targets.some((t) => t.toLowerCase().includes(q)),
    );
  });

  const shownHistory = $derived(showAllHistory ? history : history.slice(0, 4));

  function allResultKeys(): string[] {
    return sorted.map(resultKey);
  }

  function expandAllResults() {
    expandedResults = new Set(allResultKeys());
  }

  function collapseAllResults() {
    expandedResults = new Set();
  }

  function toggleResult(key: string) {
    const next = new Set(expandedResults);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    expandedResults = next;
  }

  function toggleHistory(id: string) {
    const next = new Set(expandedHistory);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    expandedHistory = next;
  }

  function toggleBaseline(id: string) {
    const next = new Set(expandedBaseline);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    expandedBaseline = next;
  }

  function siteKey(runId: string, strategyId: string): string {
    return `${runId}::${strategyId}`;
  }

  // Autoselect now probes both halves of Discord voice. A raw scheme in the
  // results table ("voice://104.29...") means nothing to the user, so label
  // the synthetic probes while keeping the real host visible.
  function siteLabel(url: string): string {
    if (url.startsWith("voice-rtc://")) return `Discord RTC ${url.slice("voice-rtc://".length)}`;
    if (url.startsWith("voice://")) return `Discord voice ${url.slice("voice://".length)}`;
    return url;
  }

  function toggleSites(key: string) {
    const next = new Set(expandedSites);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    expandedSites = next;
  }

  function applyCandidate(r: { engine: string; name: string; template: string; percent: number }) {
    void store.applyAuto({
      engine: r.engine as Engine,
      name: r.name,
      template: r.template,
      percent: r.percent,
    });
  }

  function toggleTarget(id: string) {
    const next = selected.includes(id) ? selected.filter((x) => x !== id) : [...selected, id];
    void store.saveSettings({ targets: next });
  }

  function percentClass(p: number): string {
    return p === 100 ? "ok" : p > 0 ? "warn" : "bad";
  }

  /** Old history entries sometimes stored the raw zapret arguments as the name. */
  function prettyName(r: { name: string; template: string }): string {
    const n = (r.name ?? "").trim();
    if (n && !n.startsWith("-") && n.length <= 96) return n;
    const modes = desyncModes(r.template);
    if (modes.length) {
      const engine = r.template.includes("lua-desync") ? "Zapret 2" : "Zapret 1";
      return `${engine} · ${modes.slice(0, 3).join(" + ")}`;
    }
    const raw = (n || r.template).replace(/\s+/g, " ");
    return raw.length > 88 ? `${raw.slice(0, 88)}…` : raw;
  }
</script>

<div class={embedded ? "embedded" : "page"}>
  <div class="page-head" style={embedded ? "justify-content:flex-end" : ""}>
    {#if !embedded}
      <div>
        <div class="page-title">{t("auto.title")}</div>
        <div class="page-sub">{t("auto.subtitle")}</div>
      </div>
    {/if}
    {#if running}
      <button class="btn danger" onclick={() => store.cancelAuto()}>
        <Icon name="stop" size={15} /> {t("common.stop")}
      </button>
    {/if}
  </div>

  <div class="banner auto-info">
    <Icon name="info" size={18} />
    <span class="grow">{t("auto.banner")}</span>
  </div>

  <section class="card auto-card">
    <div class="row" style="gap:10px">
      <div class="grow">
        <div class="auto-card-title">{t("auto.targets")}</div>
        <div class="small muted" style="margin-top:2px">{t("auto.globalTargets", { groups: selectedTitles })}</div>
      </div>
      <button class="btn small ghost" onclick={() => store.setBypassTab("services")}>
        <Icon name="globe" size={14} /> {t("bypass.tabServices")}
      </button>
    </div>
    <div class="row auto-chips" style="flex-wrap:wrap;gap:7px;margin-top:11px">
      {#each groups as g (g.id)}
        <button class="chip" class:on={selected.includes(g.id)} onclick={() => toggleTarget(g.id)} aria-pressed={selected.includes(g.id)}>
          {#if selected.includes(g.id)}<Icon name="check" size={12} />{/if} {g.title}
        </button>
      {/each}
      <button class="btn small ghost" onclick={() => store.openSettings("bypass")}>
        <Icon name="sliders" size={13} /> {t("auto.editTargets")}
      </button>
    </div>
    <details class="auto-advanced" style="margin-top:11px">
      <summary><Icon name="sliders" size={14} /> {t("auto.customTargets")}</summary>
      <div style="padding:0 12px 12px">
        <textarea
          placeholder="example.com / https://site.ru/page"
          value={settings?.custom_targets ?? ""}
          onchange={(e) => store.saveSettings({ custom_targets: (e.target as HTMLTextAreaElement).value })}
        ></textarea>
      </div>
    </details>
  </section>

  <section class="card auto-card">
    <div class="auto-card-title">{t("auto.params")}</div>
    <div class="auto-presets" role="group" aria-label={t("auto.params")}>
      <button class="auto-preset" class:on={preset === "fast"} onclick={() => applyPreset("fast")} aria-pressed={preset === "fast"}>
        <span class="preset-head"><b>{t("auto.presetFast")}</b>{#if preset === "fast"}<span class="badge accent"><Icon name="check" size={12} /> {t("auto.presetChosen")}</span>{/if}</span>
        <span class="small muted">{t("auto.presetFastDesc")}</span>
      </button>
      <button class="auto-preset" class:on={preset === "balanced"} onclick={() => applyPreset("balanced")} aria-pressed={preset === "balanced"}>
        <span class="preset-head"><b>{t("auto.presetBalanced")}</b>{#if preset === "balanced"}<span class="badge accent"><Icon name="check" size={12} /> {t("auto.presetChosen")}</span>{/if}</span>
        <span class="small muted">{t("auto.presetBalancedDesc")}</span>
      </button>
      <button class="auto-preset" class:on={preset === "full"} onclick={() => applyPreset("full")} aria-pressed={preset === "full"}>
        <span class="preset-head"><b>{t("auto.presetFull")}</b>{#if preset === "full"}<span class="badge accent"><Icon name="check" size={12} /> {t("auto.presetChosen")}</span>{/if}</span>
        <span class="small muted">{t("auto.presetFullDesc")}</span>
      </button>
    </div>
    <details class="auto-advanced">
      <summary><Icon name="sliders" size={15} /> {t("auto.advanced")} <span class="small dim">? {t("auto.advancedHint")}</span></summary>
      <div class="grid-2" style="margin-top:12px;padding:0 12px 12px">
        <div class="list">
          <label class="check"><input type="checkbox" checked={settings?.autoselect_full ?? false} onchange={(e) => store.saveSettings({ autoselect_full: (e.target as HTMLInputElement).checked })} />{t("auto.fullScan")}</label>
          <label class="check"><input type="checkbox" checked={settings?.autoselect_include_store ?? true} onchange={(e) => store.saveSettings({ autoselect_include_store: (e.target as HTMLInputElement).checked })} />{t("auto.includeStore")}</label>
          <div class="small dim" style="line-height:1.5">{t("auto.modeNote")}</div>
        </div>
        <div class="list">
          <label class="field">{t("auto.requests")}<input type="number" min="1" max="5" value={settings?.autoselect_requests ?? 2} onchange={(e) => store.saveSettings({ autoselect_requests: Number((e.target as HTMLInputElement).value) })} /></label>
          <label class="field">{t("auto.timeout")}<input type="number" min="3" max="30" value={settings?.autoselect_timeout ?? 8} onchange={(e) => store.saveSettings({ autoselect_timeout: Number((e.target as HTMLInputElement).value) })} /></label>
          <label class="field">{t("auto.stopAfter")}<input type="number" min="0" max="20" value={settings?.autoselect_stop_after_perfect ?? 2} onchange={(e) => store.saveSettings({ autoselect_stop_after_perfect: Number((e.target as HTMLInputElement).value) })} /></label>
        </div>
      </div>
    </details>
  </section>

  <div class="card auto-runbar">
    <span class="auto-run-icon"><Icon name="power" size={17} /></span>
    <div class="grow" style="min-width:0">
      <div class="small" style="font-weight:700">{t("auto.targets")}</div>
      <div class="tiny muted truncate" title={selectedTitles}>{t("auto.globalTargets", { groups: selectedTitles })}</div>
    </div>
    {#if running}
      <button class="btn danger" onclick={() => store.cancelAuto()}><Icon name="stop" size={15} /> {t("auto.stop")}</button>
    {:else}
      <button class="btn primary" style="height:38px;padding:0 18px" onclick={() => store.startAuto()} disabled={store.busy || !store.elevated}>
        <Icon name="play" size={15} /> {t("auto.startAll")}
      </button>
    {/if}
  </div>
  {#if !store.elevated}<div class="small dim" style="padding:0 2px">{t("auto.needAdmin")}</div>{/if}

  {#if auto}
    <div class="card">
      <div class="card-title">
        <Icon name="wand" size={17} /> {t("auto.run")}
        <span class="badge" class:ok={auto.phase === "done"} class:warn={running} class:bad={auto.phase === "error" || auto.phase === "cancelled"}>
          {auto.phase === "done" ? t("auto.phaseDone") : auto.phase === "testing" ? t("auto.phaseTesting") : auto.phase === "baseline" ? t("auto.phaseBaseline") : auto.phase}
        </span>
        {#if auto.total}<span class="badge muted">{auto.current}/{auto.total}</span>{/if}
      </div>

      {#if running}
        <div class="small muted" style="margin-bottom:9px">
          {auto.phase === "baseline" ? t("auto.baselineProgress") : t("auto.testing", { name: auto.current_name || "…" })}
        </div>
        <div class="progress"><span style="width:{auto.phase === "baseline" ? 3 : progressPc}%"></span></div>
      {/if}

      {#if auto.baseline.length}
        <div class="row small muted" style="margin-top:10px">
          <span>{t("auto.baseline")} <b>{baselinePc}%</b></span>
          <span>{t("auto.targetsCount", { count: auto.baseline.length })}</span>
        </div>
      {/if}

      {#if store.autoScope}
        <div class="banner" style="margin-top:12px">
          <Icon name="globe" size={18} />
          <span class="grow">
            {t("auto.scopeBanner", { name: store.autoScope.label, count: store.autoScope.targets.length })}
          </span>
        </div>
      {/if}

      {#if auto.ip_block}
        <div class="banner bad" style="margin-top:12px">
          <Icon name="info" size={18} />
          <span>{t("auto.ipBlocked", { host: auto.ip_block.host, ips: auto.ip_block.ips.join(", ") })}</span>
        </div>
      {:else if auto.error}
        <div class="banner bad" style="margin-top:12px">{auto.error}</div>
      {/if}
    </div>

    {#if splitVisible && splitCommon}
      <div class="card split-card">
        <div class="card-title">
          <Icon name="layers" size={17} /> {t("auto.splitTitle")}
          <span class="badge ok">{splitCommon.percent}%</span>
          <span class="badge muted">{t("auto.splitCount", { count: dedicatedServices.length })}</span>
        </div>
        <div class="small muted" style="line-height:1.55">{t("auto.splitNote")}</div>
        <div class="split-common">
          <span class="badge muted">{t("auto.splitCommon")}</span>
          <span class="name grow">{splitCommon.strategy_name}</span>
          <span class="badge ok">{splitCommon.percent}%</span>
        </div>
        {#if dedicatedServices.length}
          <div class="split-list">
            {#each dedicatedServices as s (s.id)}
              <div class="split-row">
                <span class="badge warn">{s.name}</span>
                <span class="grow small">{s.strategy_name}</span>
                <span class="badge ok">{s.percent}%</span>
              </div>
            {/each}
          </div>
        {:else}
          <div class="empty" style="margin-top:10px">{t("auto.splitNone")}</div>
        {/if}
        <div class="row" style="margin-top:12px">
          <button
            class="btn primary"
            onclick={() => splitCommon && store.applyAutoComposite(splitCommon, auto?.services ?? [])}
            disabled={store.busy || running}
          >
            <Icon name="check" size={15} /> {t("auto.splitApply")}
          </button>
        </div>
      </div>
    {/if}

    {#if sorted.length}
      <div class="card">
        <div class="card-title">
          <Icon name="check" size={17} /> {t("auto.results")}
          <span class="badge muted">{sorted.length}</span>
          <div class="row" style="margin-left:auto">
            {#if expandedResults.size < sorted.length}
              <button class="btn small ghost" onclick={expandAllResults}>{t("auto.expandAll")}</button>
            {/if}
            {#if expandedResults.size > 0}
              <button class="btn small ghost" onclick={collapseAllResults}>{t("auto.collapseAll")}</button>
            {/if}
          </div>
        </div>
        <div class="list">
          {#each sorted as r (resultKey(r))}
            {@const key = resultKey(r)}
            {@const open = expandedResults.has(key)}
            <div class="list-item result" class:open>
              <button class="result-head" aria-expanded={open} onclick={() => toggleResult(key)}>
                <span class="chev" class:rot={open}><Icon name="chevron" size={14} /></span>
                <span class="badge {percentClass(r.percent)}">{r.percent}%</span>
                <span class="grow" style="min-width:0">
                  <span class="name">{prettyName(r)}</span>
                  <span class="sub" style="display:block">
                    {engineTitle(r.engine)} · {t("auto.requestsLabel", { ok: r.ok, total: r.total })}
                    {#if r.avg_ms} · {r.avg_ms} {t("common.ms")}{/if}
                    {#if r.start_error} · <span style="color:var(--bad-ink)">{t("auto.startError")}</span>{/if}
                  </span>
                </span>
                {#if store.autoScope && sorted[0] === r}
                  <span class="badge ok">{t("auto.bestForService")}</span>
                {/if}
              </button>
              {#if store.autoScope}
                <button
                  class="btn small"
                  disabled={r.percent === 0 || running || ipBlocked}
                  title={t("auto.composeHint")}
                  onclick={() => store.composeAuto(r)}
                >
                  <Icon name="layers" size={14} /> {t("auto.compose")}
                </button>
              {/if}
              <button
                class="btn small primary"
                disabled={r.percent === 0 || running || ipBlocked}
                title={store.autoScope ? t("auto.applyGlobalHint") : t("common.apply")}
                onclick={() => applyCandidate(r)}
              >
                {store.autoScope ? t("auto.applyGlobal") : t("common.apply")}
              </button>
            </div>
            {#if open}
              <div class="result-body">
                {#if r.start_error}
                  <div class="small" style="color:var(--bad-ink);margin-bottom:8px">{r.start_error}</div>
                {/if}
                {#if r.sites.length}
                  <div class="sites">
                    {#each r.sites as site (site.url)}
                      <div class="site">
                        <span class="mono wrap grow">{siteLabel(site.url)}</span>
                        <span class="badge {site.ok === site.total ? 'ok' : site.ok ? 'warn' : 'bad'}">{site.ok}/{site.total}</span>
                        {#if site.avg_ms}<span class="small dim">{site.avg_ms} {t("common.ms")}</span>{/if}
                      </div>
                    {/each}
                  </div>
                {/if}
                <div class="argline mono wrap">{r.template}</div>
              </div>
            {/if}
          {/each}
        </div>
      </div>
    {/if}
  {/if}

  {#if store.data?.history?.length}
    <div class="card">
      <div class="card-title">
        <Icon name="clock" size={17} /> {t("auto.history")}
        <span class="badge muted">{history.length}</span>
        <div class="search" style="margin-left:auto;max-width:260px">
          <Icon name="search" size={14} />
          <input type="text" placeholder={t("auto.historySearchPh")} bind:value={historyQuery} />
        </div>
      </div>

      {#if !history.length}
        <div class="empty">{t("common.nothingFound", { query: historyQuery })}</div>
      {:else}
        <div class="list">
          {#each shownHistory as run (run.id)}
            {@const open = expandedHistory.has(run.id)}
            <div class="history-run" class:open>
              <button class="history-head" aria-expanded={open} onclick={() => toggleHistory(run.id)}>
                <span class="chev" class:rot={open}><Icon name="chevron" size={14} /></span>
                <span class="grow" style="min-width:0">
                  <span class="name">{fmtTime(run.time)}</span>
                  <span class="sub" style="display:block">
                    {t("auto.historyMeta", {
                      tested: run.tested,
                      ok: run.baseline_ok,
                      total: run.baseline_total,
                      percent: run.baseline_total ? percent(run.baseline_ok, run.baseline_total) : 0,
                      best: run.results[0]?.percent ?? 0,
                    })}
                  </span>
                </span>
                <span class="badge muted">{run.engine ?? "—"}</span>
                {#if run.results[0]}
                  <span class="badge {percentClass(run.results[0].percent)}">{run.results[0].percent}%</span>
                {/if}
              </button>

              {#if open}
                <div class="history-body">
                  <div class="row small dim" style="margin-bottom:10px">
                    <span>{t("auto.targetsLabel", { count: run.targets.length })}</span>
                    <span>{t("auto.testedLabel", { count: run.tested })}</span>
                    <span>{t("auto.savedLabel", { count: run.results.length })}</span>
                  </div>

                  {#if run.baseline && run.baseline.length}
                    {@const bopen = expandedBaseline.has(run.id)}
                    <div class="baseline">
                      <div class="row-between">
                        <span class="small muted">
                          {t("auto.baseline")} <b>{run.baseline_ok}/{run.baseline_total}</b>
                          ({run.baseline_total ? percent(run.baseline_ok, run.baseline_total) : 0}%)
                        </span>
                        <button class="btn small ghost" onclick={() => toggleBaseline(run.id)}>
                          {bopen ? t("auto.hideSites") : t("auto.showFailedSites")}
                        </button>
                      </div>
                      {#if bopen}
                        <div class="site-table">
                          {#each run.baseline as site (site.url)}
                            <div class="site">
                              <span class="badge {site.ok === site.total ? 'ok' : site.ok ? 'warn' : 'bad'}">{site.ok}/{site.total}</span>
                              <span class="mono wrap grow">{siteLabel(site.url)}</span>
                              {#if site.status}<span class="small dim">HTTP {site.status}</span>{/if}
                              {#if site.error}<span class="small" style="color:var(--bad-ink)">{site.error}</span>{/if}
                            </div>
                          {/each}
                        </div>
                      {/if}
                    </div>
                  {:else}
                    <div class="small dim" style="margin-bottom:10px">
                      {t("auto.noBaselineDetails")}
                    </div>
                  {/if}

                  {#if run.targets.length}
                    <div class="row small" style="margin-bottom:10px">
                      {#each run.targets.slice(0, 8) as t (t)}
                        <span class="badge muted mono">{t.replace(/^https?:\/\//, "").slice(0, 40)}</span>
                      {/each}
                      {#if run.targets.length > 8}<span class="small dim">+{run.targets.length - 8}</span>{/if}
                    </div>
                  {/if}
                  <div class="hist-table">
                    {#each run.results as r (resultKey(r))}
                      {@const skey = siteKey(run.id, r.strategy_id)}
                      {@const sopen = expandedSites.has(skey)}
                      <div class="hist-result">
                        <div class="hist-row">
                          <span class="badge {percentClass(r.percent)}">{r.percent}%</span>
                          <div class="grow" style="min-width:0">
                            <div class="name" title={r.name}>{prettyName(r)}</div>
                            <div class="sub">
                              {engineTitle(r.engine)} · {r.ok}/{r.total}
                              {#if r.avg_ms} · {r.avg_ms} {t("common.ms")}{/if}
                              {#if r.start_error} · <span style="color:var(--bad-ink)">{t("auto.startError")}</span>{/if}
                            </div>
                          </div>
                          {#if r.sites.length}
                            <button class="btn small ghost" onclick={() => toggleSites(skey)}>
                              {sopen ? t("auto.collapseSites") : t("auto.sites")}
                            </button>
                          {/if}
                          <button
                            class="btn small"
                            disabled={r.percent === 0 || running}
                            onclick={() => applyCandidate(r)}
                          >
                            {t("common.apply")}
                          </button>
                        </div>
                        {#if sopen}
                          <div class="site-table hist-sites">
                            {#each r.sites as site (site.url)}
                              <div class="site">
                                <span class="badge {site.ok === site.total ? 'ok' : site.ok ? 'warn' : 'bad'}">{site.ok}/{site.total}</span>
                                <span class="mono wrap grow">{siteLabel(site.url)}</span>
                                {#if site.avg_ms}<span class="small dim">{site.avg_ms} {t("common.ms")}</span>{/if}
                                {#if site.error}<span class="small" style="color:var(--bad-ink)">{site.error}</span>{/if}
                              </div>
                            {/each}
                          </div>
                        {/if}
                      </div>
                    {/each}
                  </div>
                </div>
              {/if}
            </div>
          {/each}
        </div>

        {#if history.length > 4}
          <div class="row" style="margin-top:10px;justify-content:center">
            <button class="btn small ghost" onclick={() => (showAllHistory = !showAllHistory)}>
              {showAllHistory ? t("auto.collapseHistory") : t("auto.showAll", { count: history.length })}
            </button>
          </div>
        {/if}
      {/if}
    </div>
  {/if}
</div>

<style>
  .embedded {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .split-common {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 12px;
    margin-top: 10px;
    border: 1px solid var(--accent-line);
    border-radius: 12px;
    background: var(--accent-soft);
  }

  .split-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 8px;
  }

  .split-row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid var(--line-soft);
    border-radius: 10px;
    background: var(--inset-bg);
  }

  .scope-summary {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    margin-top: 14px;
    padding: 9px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--inset-bg);
  }

  .result {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 8px 4px 4px;
  }

  .result.open {
    border-color: var(--accent-line);
    background: var(--accent-soft);
  }

  .result-head,
  .history-head {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 1;
    min-width: 0;
    padding: 8px;
    border: 0;
    background: transparent;
    color: inherit;
    text-align: left;
    cursor: pointer;
  }

  .chev {
    color: var(--dim);
    display: grid;
    place-items: center;
    transition: transform 0.16s ease;
    flex: none;
  }

  .chev.rot {
    transform: rotate(90deg);
    color: var(--accent-2);
  }

  .result-body {
    margin: -2px 8px 8px 44px;
    padding: 10px 12px;
    border-left: 2px solid var(--accent-line);
    background: var(--inset-bg);
    border-radius: 0 10px 10px 0;
    animation: reveal 0.14s ease;
  }

  .sites {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 6px 14px;
    margin-bottom: 10px;
  }

  .site {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .argline {
    background: var(--code-bg);
    border: 1px solid var(--line-soft);
    border-radius: 10px;
    padding: 9px 11px;
    color: var(--code-text);
    max-height: 130px;
    overflow: auto;
    font-size: 11px;
  }

  .history-run {
    border: 1px solid var(--line-soft);
    border-radius: 14px;
    background: var(--panel-bg);
    overflow: hidden;
  }

  .history-run.open {
    border-color: var(--accent-line);
    background: var(--hover);
  }

  .history-body {
    border-top: 1px solid var(--line-soft);
    padding: 12px;
    animation: reveal 0.16s ease;
  }

  .hist-table {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .hist-row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    border: 1px solid var(--line-soft);
    border-radius: 10px;
    background: var(--inset-bg);
  }

  .baseline {
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    padding: 10px 12px;
    margin-bottom: 10px;
    background: var(--inset-bg);
  }

  .site-table {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin-top: 8px;
  }

  .hist-result {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .hist-sites {
    margin-left: 10px;
    padding: 8px 10px;
    border-left: 2px solid var(--accent-line);
    background: var(--inset-bg);
    border-radius: 0 8px 8px 0;
    max-height: 220px;
    overflow: auto;
  }

  @keyframes reveal {
    from {
      opacity: 0;
      transform: translateY(-3px);
    }
  }

  .auto-presets {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 9px;
  }

  .auto-preset {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 11px 12px;
    text-align: left;
    border: 1px solid var(--line-soft);
    border-radius: var(--r-md);
    background: var(--panel-bg);
    color: var(--text);
    cursor: pointer;
    transition: 0.15s ease;
  }

  .auto-preset:hover {
    border-color: var(--accent-line);
  }

  .auto-preset.on {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 8%, var(--panel-bg));
  }

  .preset-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 13px;
  }

  .auto-advanced {
    margin-top: 11px;
    border: 1px solid var(--line-soft);
    border-radius: var(--r-md);
    background: var(--panel-bg);
  }

  .auto-advanced summary {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 10px 12px;
    cursor: pointer;
    list-style: none;
    font-size: 12px;
    font-weight: 600;
    color: var(--muted);
  }

  .auto-advanced summary::-webkit-details-marker { display: none; }

  .auto-advanced[open] summary {
    border-bottom: 1px solid var(--line-soft);
    color: var(--text);
  }

  .auto-advanced .grid-2 {
    padding: 0 12px 12px;
  }

  @media (max-width: 760px) {
    .auto-presets {
      grid-template-columns: 1fr;
    }
  }

  .auto-info { padding: 10px 13px; align-items: flex-start; }
  .auto-card { padding: 15px 16px; }
  .auto-card-title { font-size: 14px; font-weight: 750; letter-spacing: -.01em; }
  .auto-chips .chip { padding: 5px 10px; font-size: 11px; background: var(--panel-bg); }
  .auto-runbar { display: flex; align-items: center; gap: 12px; padding: 12px 14px; border-color: var(--warn-line, color-mix(in srgb, var(--warn) 32%, transparent)); background: linear-gradient(90deg, color-mix(in srgb, var(--warn) 8%, transparent), var(--card) 42%); }
  .auto-run-icon { width: 34px; height: 34px; border-radius: 10px; display: grid; place-items: center; flex: none; color: var(--warn); background: color-mix(in srgb, var(--warn) 12%, transparent); border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent); }
  .truncate { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
