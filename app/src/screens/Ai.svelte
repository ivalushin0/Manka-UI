<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import Modal from "../lib/Modal.svelte";
  import { store } from "../lib/store.svelte";
  import { locale, t } from "../lib/i18n.svelte";
  import { copyText, fmtTime } from "../lib/utils";
  import type { AiProvider, AiService, AiProviderResult } from "../lib/types";

  let showReport = $state(false);
  let pickerService = $state<string | null>(null);
  let customOpen = $state(false);
  let customName = $state("");
  let customDoh = $state("");
  let customError = $state("");
  let copied = $state(false);

  const ai = $derived(store.ai);
  const catalog = $derived(ai?.catalog ?? null);
  const aiState = $derived(ai?.state ?? null);
  const runtime = $derived(ai?.runtime ?? null);
  const settings = $derived(store.settings);
  const aiOn = $derived(!!settings?.ai_enabled);
  const bypass = $derived(!!store.engineRunning && !!settings?.enabled);
  const effectiveOn = $derived(aiOn && bypass);
  const selected = $derived(settings?.ai_services ?? []);
  const autoCheck = $derived(!!settings?.ai_auto_check);
  const customDohSaved = $derived(settings?.ai_custom_doh?.trim() || "");
  const customNameSaved = $derived(settings?.ai_custom_name?.trim() || "Custom DoH");

  const allProviders = $derived.by(() => {
    const list: AiProvider[] = [...(catalog?.providers ?? [])];
    if (customDohSaved) {
      list.push({
        id: "custom",
        name: customNameSaved,
        doh: customDohSaved,
        note: "",
        udp: "",
        skipServices: [],
      });
    }
    return list;
  });

  const workingCount = $derived(selected.filter((id) => store.chosenFor(id) !== null).length);
  const totalSelected = $derived(selected.length);
  const checkedTime = $derived(aiState?.checkedAt ? fmtTime(aiState.checkedAt) : t("ai.heroNever"));
  const progressPercent = $derived(
    store.aiProgress.total > 0
      ? Math.min(100, Math.round((store.aiProgress.done / store.aiProgress.total) * 100))
      : 8,
  );
  const warnings = $derived.by(() => {
    const out: string[] = [];
    for (const w of [...(runtime?.warnings ?? []), ...(runtime?.conflicts ?? [])]) {
      if (!out.includes(w)) out.push(w);
    }
    return out;
  });
  const errorBanner = $derived.by(() => {
    if (ai?.service_error) return ai.service_error;
    if (runtime?.error && (aiOn || runtime.nrptRules > 0)) return runtime.error;
    return "";
  });
  const noWorking = $derived(
    effectiveOn && !!aiState?.checkedAt && selected.length > 0 && workingCount === 0,
  );

  onMount(() => {
    void store.refreshAi();
    const timer = window.setInterval(() => {
      if (!store.aiChecking && !store.aiBusy) void store.refreshAi();
    }, 15000);
    return () => window.clearInterval(timer);
  });

  function providerName(id: string | null | undefined): string {
    if (!id) return t("ai.autoChip");
    return allProviders.find((p) => p.id === id)?.name ?? id;
  }

  function providerSkipped(p: AiProvider, serviceId: string): boolean {
    return p.skipServices.some((s) => s.toLowerCase() === serviceId);
  }

  function serviceResult(id: string): AiProviderResult | undefined {
    const pin = settings?.ai_overrides?.[id];
    if (pin) return aiState?.services.find((s) => s.serviceId === id)?.results.find((r) => r.providerId === pin);
    const chosen = store.chosenFor(id);
    if (chosen) return aiState?.services.find((s) => s.serviceId === id)?.results.find((r) => r.providerId === chosen);
    return undefined;
  }

  function statusText(svc: AiService): string {
    if (!selected.includes(svc.id)) return t("ai.statusOff");
    if (store.aiChecking) return t("ai.statusChecking");
    const chosen = store.chosenFor(svc.id);
    const pin = settings?.ai_overrides?.[svc.id];
    const res = serviceResult(svc.id);
    if (chosen && res?.ok) return t("ai.statusWorking", { provider: providerName(chosen), ms: res.latencyMs });
    if (pin) {
      const p = allProviders.find((x) => x.id === pin);
      return p && providerSkipped(p, svc.id) ? t("ai.statusPinSkipped") : t("ai.statusPinFail");
    }
    const svcState = aiState?.services.find((s) => s.serviceId === svc.id);
    if (!svcState || svcState.results.length === 0) return t("ai.statusNeedCheck");
    if (svcState.results.some((r) => !r.ok && r.coverage > 0)) return t("ai.statusPartial");
    return t("ai.statusNoDns");
  }

  function statusClass(svc: AiService): string {
    if (!selected.includes(svc.id)) return "muted";
    if (store.aiChecking) return "warn";
    if (store.chosenFor(svc.id) !== null) return "ok";
    return "bad";
  }

  function chipLabel(svc: AiService): string {
    const pin = settings?.ai_overrides?.[svc.id];
    if (pin) return providerName(pin);
    const chosen = store.chosenFor(svc.id);
    return chosen ? providerName(chosen) : t("ai.autoChip");
  }

  async function toggleMain() {
    if (store.aiBusy || store.aiChecking) return;
    const next = !aiOn;
    if (next && !bypass) {
      store.fail(t("ai.needBypass"));
      return;
    }
    await store.aiSetEnabled(next);
    if (next && workingCount === 0 && selected.length > 0 && !store.aiChecking) void store.aiCheck();
  }

  async function changeSelection(next: string[], maybeRun = true) {
    await store.aiSetServices(next);
    if (
      maybeRun &&
      aiOn &&
      bypass &&
      next.some((id) => !aiState?.services.find((s) => s.serviceId === id)?.results.length)
    ) {
      void store.aiCheck();
    }
  }

  async function toggleService(svc: AiService) {
    if (store.aiBusy || store.aiChecking) return;
    const on = selected.includes(svc.id);
    const next = on ? selected.filter((x) => x !== svc.id) : [...selected, svc.id];
    await changeSelection(next, !on);
  }

  function selectAll() {
    if (!catalog || store.aiBusy || store.aiChecking) return;
    void changeSelection(catalog.services.map((s) => s.id));
  }

  function selectRecommended() {
    if (!catalog || store.aiBusy || store.aiChecking) return;
    const ids = catalog.services.filter((s) => s.default).map((s) => s.id);
    void changeSelection(ids.length ? ids : catalog.services.slice(0, 3).map((s) => s.id));
  }

  function clearSelection() {
    if (store.aiBusy || store.aiChecking) return;
    void changeSelection([], false);
  }

  async function setPin(serviceId: string, providerId: string | null) {
    pickerService = null;
    await store.aiSetOverride(serviceId, providerId);
  }

  function openCustom() {
    customName = settings?.ai_custom_name ?? "";
    customDoh = settings?.ai_custom_doh ?? "";
    customError = "";
    customOpen = true;
  }

  async function saveCustom() {
    const url = customDoh.trim();
    if (!/^https:\/\/[^\s@?#]+$/i.test(url)) {
      customError = t("ai.customBad");
      return;
    }
    try {
      await store.aiSetCustom(customName, url);
      customOpen = false;
      if (aiOn && bypass) void store.aiCheck();
    } catch {
      customError = t("ai.customBad");
    }
  }

  async function removeCustom() {
    await store.aiClearCustom();
    customOpen = false;
    if (aiOn && bypass) void store.aiCheck();
  }

  function reportText(): string {
    const lines: string[] = [];
    lines.push(`Manka AI Smart DNS — ${t("ai.reportTitle")}`);
    if (!aiState?.checkedAt) {
      lines.push(t("ai.reportEmpty"));
      return lines.join("\n");
    }
    lines.push(t("ai.reportTime", { time: new Date(aiState.checkedAt).toLocaleString(locale()) }));
    for (const svc of catalog?.services ?? []) {
      if (!selected.includes(svc.id)) continue;
      const pin = settings?.ai_overrides?.[svc.id];
      const chosen = store.chosenFor(svc.id);
      lines.push("");
      lines.push(
        chosen
          ? t("ai.reportSelected", { service: svc.name, provider: providerName(chosen) })
          : t("ai.reportNoProvider", { service: svc.name }),
      );
      if (pin) lines.push(`  ${t("ai.reportPinned")}: ${providerName(pin)}`);
      const svcState = aiState.services.find((s) => s.serviceId === svc.id);
      if (!svcState || svcState.results.length === 0) {
        lines.push(`  ${t("ai.statusNeedCheck")}`);
        continue;
      }
      for (const p of allProviders) {
        const r = svcState.results.find((x) => x.providerId === p.id);
        if (!r) {
          lines.push(`  ${t("ai.reportProviderNotChecked", { provider: p.name })}${providerSkipped(p, svc.id) ? ` · ${t("ai.statusPinSkipped")}` : ""}`);
        } else if (r.ok) {
          lines.push(
            "  " +
              t("ai.reportProviderOk", {
                ms: r.latencyMs,
                coverage: r.coverage,
                total: r.total,
                country: r.exitCountry || "—",
                provider: p.name,
              }),
          );
        } else {
          lines.push(
            "  " +
              t("ai.reportProviderFail", {
                coverage: r.coverage,
                total: r.total,
                reason: r.error || "FAIL",
                provider: p.name,
              }),
          );
        }
      }
    }
    return lines.join("\n");
  }

  async function copyReport() {
    if (await copyText(reportText())) {
      copied = true;
      store.notify(t("ai.reportCopied"));
      window.setTimeout(() => (copied = false), 2200);
    }
  }

  function resultLine(r: AiProviderResult | undefined, skipped: boolean): string {
    if (skipped) return `✗ ${t("ai.statusPinSkipped")}`;
    if (!r) return t("ai.pickerNotChecked");
    if (r.ok) {
      return `✓ ${r.latencyMs} мс · ${r.coverage}/${r.total}${r.exitCountry ? ` · ${r.exitCountry}` : ""}`;
    }
    return `✗ ${r.coverage}/${r.total} · ${r.error || "FAIL"}`;
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <div class="page-title">{t("ai.title")}</div>
      <div class="page-sub">{t("ai.subtitle")}</div>
    </div>
    <span class="badge" class:ok={effectiveOn && workingCount > 0} class:bad={noWorking} class:muted={!effectiveOn}>
      {effectiveOn ? t("ai.servicesCount", { working: workingCount, total: totalSelected }) : t("ai.runtimeOff")}
    </span>
  </div>

  {#if !ai}
    <section class="card"><div class="small muted">{t("app.loading")}</div></section>
  {:else}
    <section class="card ai-hero" class:on={effectiveOn} class:bad={noWorking}>
      <div class="hero-top">
        <div class="hero-icon"><Icon name="sparkles" size={26} /></div>
        <div class="grow">
          {#if effectiveOn}
            <div class="hero-title">{t("ai.heroOnTitle")}</div>
            <div class="hero-sub">{t("ai.heroOnSub", { working: workingCount, total: totalSelected, time: checkedTime })}</div>
          {:else}
            <div class="hero-title">{t("ai.heroOffTitle")}</div>
            <div class="hero-sub">{t("ai.heroOffSub")}</div>
          {/if}
          <div class="hero-note">{t("ai.heroNoKey")}</div>
        </div>
        <button
          class="switch"
          class:on={aiOn}
          role="switch"
          aria-checked={aiOn}
          aria-label={t("ai.heroOnTitle")}
          disabled={store.aiBusy || store.aiChecking || (!aiOn && (!bypass || !ai?.service_available))}
          onclick={toggleMain}
        ></button>
      </div>
      {#if store.aiChecking}
        <div class="hero-progress">
          <div class="row-between small">
            <span>{t("ai.progress", { done: store.aiProgress.done, total: store.aiProgress.total || "…" })}</span>
            <span>{progressPercent}%</span>
          </div>
          <div class="progress"><span style={`width:${progressPercent}%`}></span></div>
        </div>
      {/if}
      {#if effectiveOn && !store.aiChecking && !runtime?.running && !runtime?.error}
        <div class="hero-note">{t("ai.runtimeStopped")}</div>
      {/if}
      <div class="row hero-actions">
        <button class="btn primary" disabled={store.aiBusy || store.aiChecking || !bypass || !ai.service_available || !settings?.enabled || selected.length === 0} onclick={() => store.aiCheck()}>
          {#if store.aiChecking}
            <span class="spinner"></span> {t("ai.checking")}
          {:else}
            <Icon name="activity" size={15} /> {aiState?.checkedAt ? t("ai.checkAgain") : t("ai.check")}
          {/if}
        </button>
        <button class="btn ghost" disabled={!aiState?.checkedAt} onclick={() => (showReport = true)}>
          <Icon name="file" size={15} /> {t("ai.report")}
        </button>
        {#if ai.runtime?.configVersion}
          <span class="small muted mono" title={t("ai.runtimeTitle")}>cfg {ai.runtime.configVersion}</span>
        {/if}
      </div>
      {#if !bypass || !ai.service_available || errorBanner}
        <div class="banner warn" style="margin-top:12px;display:block">
          <div class="row" style="gap:8px"><Icon name="info" size={18} /><b>{t("ai.prereqTitle")}</b></div>
          <div class="col" style="margin-top:9px;padding-left:26px;gap:7px">
            {#if !bypass}
              <div class="row" style="gap:8px;flex-wrap:wrap">
                <span class="badge warn">1</span>
                <span>{t("ai.stepBypass")}</span>
                <button class="btn small" style="padding:4px 10px;font-size:11px" onclick={() => store.openAdvanced("home")}>{t("ai.goHome")}</button>
              </div>
            {/if}
            {#if !ai.service_available}
              <div class="row" style="gap:8px"><span class="badge warn">2</span><span>{t("ai.stepService")}</span></div>
            {/if}
            {#if errorBanner && ai.service_available}
              <div class="small">{errorBanner}</div>
            {/if}
          </div>
        </div>
      {:else if noWorking}
        <div class="banner bad" style="margin-top:12px"><Icon name="info" size={18} /><span>{t("ai.noWorking")}</span></div>
      {/if}
      {#if ai.warp_connected && !ai.warp_split_enabled}
        <div class="banner" style="margin-top:12px"><Icon name="cloud" size={18} /><span>{t("ai.warpWarn")}</span></div>
      {/if}
    </section>

    <section class="card" style="margin-top:14px">
      <div class="card-title">{t("ai.waysTitle")}</div>
      <div class="way">
        <div class="way-icon"><Icon name="sparkles" size={18} /></div>
        <div class="grow">
          <div class="way-name">Smart DNS</div>
          <div class="small muted">{t("ai.waySmartSub")}</div>
        </div>
        <span class="badge" class:ok={effectiveOn} class:muted={!effectiveOn}>{effectiveOn ? t("ai.onShort") : t("ai.offShort")}</span>
      </div>
      <div class="way">
        <div class="way-icon"><Icon name="key" size={18} /></div>
        <div class="grow">
          <div class="way-name">{t("ai.wayProxyTitle")}</div>
          <div class="small muted">{t("ai.wayProxySub")}</div>
        </div>
        <span class="badge muted">{t("ai.wayProxyNone")}</span>
      </div>
      <div class="ai-hint"><Icon name="info" size={15} /><span>{t("ai.wayHint")}</span></div>
    </section>

    <section class="card" style="margin-top:14px">
      <div class="row-between card-title-row">
        <div class="row">
          <div class="card-title">{t("ai.servicesTitle")}</div>
          {#if effectiveOn}
            <span class="badge" class:ok={workingCount > 0 && workingCount === totalSelected} class:bad={workingCount === 0} class:muted={workingCount === 0}>
              {t("ai.servicesCount", { working: workingCount, total: totalSelected })}
            </span>
          {/if}
        </div>
        <div class="row compact-actions">
          <button class="btn link small" disabled={store.aiBusy || store.aiChecking} onclick={selectAll}>{t("ai.all")}</button>
          <button class="btn link small" disabled={store.aiBusy || store.aiChecking} onclick={selectRecommended}>{t("ai.recommended")}</button>
          <button class="btn link small" disabled={store.aiBusy || store.aiChecking} onclick={clearSelection}>{t("ai.clear")}</button>
        </div>
      </div>
      <div class="service-list">
        {#each catalog?.services ?? [] as svc (svc.id)}
          <div class="service-row" class:off={!selected.includes(svc.id)}>
            <button
              class="switch small-switch"
              class:on={selected.includes(svc.id)}
              role="switch"
              aria-checked={selected.includes(svc.id)}
              aria-label={svc.name}
              disabled={store.aiBusy || store.aiChecking}
              onclick={() => toggleService(svc)}
            ></button>
            <div class="grow min0">
              <div class="service-name">{svc.name}</div>
              <div class="small muted">{svc.vendor}</div>
            </div>
            <div class="service-status">
              <div class="status-line {statusClass(svc)}">
                <span class="dot"></span>
                <span>{statusText(svc)}</span>
              </div>
              {#if selected.includes(svc.id)}
                <button class="provider-chip" disabled={store.aiBusy || store.aiChecking} onclick={() => (pickerService = svc.id)}>
                  {#if store.aiChecking}<span class="spinner tiny"></span>{/if}
                  <span>{chipLabel(svc)}</span>
                  <Icon name="chevron" size={13} />
                </button>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    </section>

    <section class="card" style="margin-top:14px">
      <div class="card-title">{t("ai.selectionTitle")}</div>
      <div class="switch-row">
        <div class="grow">
          <div class="way-name">{t("ai.autoCheck")}</div>
        </div>
        <button
          class="switch"
          class:on={autoCheck}
          role="switch"
          aria-checked={autoCheck}
          aria-label={t("ai.autoCheck")}
          disabled={store.aiBusy}
          onclick={() => store.aiSetAutoCheck(!autoCheck)}
        ></button>
      </div>
      <div class="small muted" style="margin-top:8px;line-height:1.55">{t("ai.autoCheckSub")}</div>
      {#if !autoCheck}
        <div class="ai-hint"><Icon name="info" size={15} /><span>{t("ai.autoCheckOffHint")}</span></div>
      {/if}
      <div class="small muted" style="margin-top:8px">{t("ai.lastCheck", { time: aiState?.checkedAt ? fmtTime(aiState.checkedAt) : t("ai.neverChecked") })}</div>
      <div class="ai-hint"><Icon name="sparkles" size={15} /><span>{t("ai.pickHint")}</span></div>
      <div class="row custom-row">
        <button class="btn ghost small" disabled={store.aiBusy || store.aiChecking} onclick={openCustom}>
          <Icon name="globe" size={14} />
          {customDohSaved ? t("ai.customEdit", { name: customNameSaved }) : t("ai.customAdd")}
        </button>
      </div>
      {#if runtime && (runtime.warnings.length > 0 || runtime.conflicts.length > 0)}
        <div class="warnings">
          <div class="small" style="font-weight:600;margin-bottom:4px">{t("ai.warnings")}</div>
          {#each warnings as w (w)}
            <div class="small warn-line"><Icon name="info" size={13} /> {w}</div>
          {/each}
        </div>
      {/if}
    </section>

    <section class="card" style="margin-top:14px">
      <div class="row-between">
        <div>
          <div class="card-title">{t("ai.runtimeTitle")}</div>
          <div class="runtime-line">
            <span class="dot" class:ok={!!runtime?.running && !!runtime?.listening} class:bad={!!runtime?.enabled && !runtime?.running} class:warn={!!runtime?.error}></span>
            <span class="small">
              {#if !aiOn || !bypass}
                {t("ai.runtimeOff")}
              {:else if runtime?.running && runtime.listening}
                {t("ai.runtimeRunning", { bind: runtime.bind })}
              {:else if runtime?.enabled}
                {t("ai.runtimeNoListen", { bind: runtime.bind })}
              {:else}
                {t("ai.runtimeStopped")}
              {/if}
            </span>
          </div>
          {#if runtime?.running}
            <div class="small muted" style="margin-top:4px">
              {t("ai.runtimeRules", { rules: runtime.rules, domains: runtime.domains, nrpt: runtime.nrptRules })}
            </div>
          {/if}
        </div>
        {#if runtime?.pid}<span class="badge muted mono">pid {runtime.pid}</span>{/if}
      </div>
    </section>

    <div class="ai-privacy"><Icon name="shield" size={15} /><span>{t("ai.privacy")}</span></div>
  {/if}
</div>

{#if showReport}
  <Modal title={t("ai.reportTitle")} wide onclose={() => (showReport = false)}>
    {#if !aiState?.checkedAt}
      <div class="small muted">{t("ai.reportEmpty")}</div>
    {:else}
      <pre class="report-pre">{reportText()}</pre>
    {/if}
    <div class="row" style="justify-content:flex-end;margin-top:16px">
      <button class="btn ghost" onclick={() => (showReport = false)}>{t("common.close")}</button>
      <button class="btn primary" disabled={!aiState?.checkedAt} onclick={copyReport}>
        <Icon name={copied ? "check" : "copy"} size={14} /> {copied ? t("ai.reportCopied") : t("ai.reportCopy")}
      </button>
    </div>
  </Modal>
{/if}

{#if pickerService}
  {@const picked = catalog?.services.find((s) => s.id === pickerService)}
  {#if picked}
    {@const svcState = aiState?.services.find((s) => s.serviceId === picked.id)}
    {@const pin = settings?.ai_overrides?.[picked.id]}
    <Modal
      title={t("ai.pickerTitle", { service: picked.name })}
      subtitle={t("ai.pickerAutoSub")}
      wide
      onclose={() => (pickerService = null)}
    >
      <div class="picker-list">
        <button class="picker-row" class:on={!pin} disabled={store.aiBusy} onclick={() => setPin(picked.id, null)}>
          <div class="grow">
            <div class="way-name">{t("ai.pickerAuto")}</div>
            <div class="small muted">{svcState?.chosen ? providerName(svcState.chosen) : t("ai.pickerAutoSub")}</div>
          </div>
          {#if !pin}<Icon name="check" size={17} />{/if}
        </button>
        {#each allProviders as p (p.id)}
          {@const skipped = providerSkipped(p, picked.id)}
          {@const r = svcState?.results.find((x) => x.providerId === p.id)}
          <button
            class="picker-row"
            class:on={pin === p.id}
            class:blocked={skipped}
            disabled={store.aiBusy || skipped}
            onclick={() => setPin(picked.id, p.id)}
          >
            <div class="grow min0">
              <div class="way-name">{p.name} {#if p.id === "custom"}<span class="badge muted">{t("ai.customAdd")}</span>{/if}</div>
              <div class="small {r?.ok ? 'ok-text' : skipped || r ? 'bad-text' : 'muted'}">{resultLine(r, skipped)}</div>
              {#if p.note}<div class="small muted" style="margin-top:2px">{p.note}</div>{/if}
            </div>
            {#if pin === p.id}<Icon name="check" size={17} />{/if}
          </button>
        {/each}
      </div>
      {#if pin}<div class="ai-hint" style="margin-top:12px"><Icon name="info" size={15} /><span>{t("ai.pickerManual")}</span></div>{/if}
    </Modal>
  {/if}
{/if}

{#if customOpen}
  <Modal title={t("ai.customTitle")} onclose={() => (customOpen = false)}>
    <div class="custom-form">
      <label class="field">
        {t("ai.customName")}
        <input type="text" bind:value={customName} placeholder="My DoH" maxlength="60" />
      </label>
      <label class="field">
        {t("ai.customUrl")}
        <input type="text" bind:value={customDoh} placeholder="https://example.com/dns-query" maxlength="300" spellcheck="false" />
      </label>
      {#if customError}<div class="small bad-text">{customError}</div>{/if}
      <div class="ai-hint"><Icon name="info" size={15} /><span>{t("ai.customHint")}</span></div>
      <div class="row" style="justify-content:flex-end;margin-top:10px;flex-wrap:wrap">
        {#if customDohSaved}
          <button class="btn danger ghost" disabled={store.aiBusy} onclick={removeCustom}><Icon name="trash" size={14} /> {t("ai.delete")}</button>
        {/if}
        <button class="btn ghost" onclick={() => (customOpen = false)}>{t("ai.cancel")}</button>
        <button class="btn primary" disabled={store.aiBusy} onclick={saveCustom}><Icon name="check" size={14} /> {t("ai.save")}</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .ai-hero {
    position: relative;
    overflow: hidden;
    transition: border-color 0.2s ease, box-shadow 0.2s ease;
  }
  .ai-hero.on {
    border-color: color-mix(in srgb, var(--accent) 55%, transparent);
    background:
      radial-gradient(420px 180px at 8% 0%, color-mix(in srgb, var(--accent) 20%, transparent), transparent 70%),
      var(--card-grad);
    box-shadow: 0 12px 34px color-mix(in srgb, var(--accent) 16%, transparent);
  }
  .ai-hero.bad {
    border-color: color-mix(in srgb, var(--bad) 55%, transparent);
    background:
      radial-gradient(420px 180px at 8% 0%, color-mix(in srgb, var(--bad) 14%, transparent), transparent 70%),
      var(--card-grad);
  }
  .hero-top {
    display: flex;
    align-items: flex-start;
    gap: 14px;
  }
  .hero-icon {
    width: 50px;
    height: 50px;
    border-radius: 16px;
    display: grid;
    place-items: center;
    flex: none;
    color: var(--accent-ink, #fff);
    background: linear-gradient(135deg, var(--accent), var(--accent-2));
    box-shadow: 0 8px 24px color-mix(in srgb, var(--accent) 30%, transparent);
  }
  .hero-title {
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.02em;
  }
  .hero-sub {
    margin-top: 4px;
    font-size: 13.5px;
    font-weight: 500;
  }
  .hero-note {
    margin-top: 5px;
    font-size: 12px;
    color: var(--muted);
    line-height: 1.5;
  }
  .hero-progress {
    margin-top: 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .hero-actions {
    margin-top: 16px;
    flex-wrap: wrap;
  }
  .spinner {
    display: inline-block;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid currentColor;
    border-right-color: transparent;
    animation: turn 0.8s linear infinite;
  }
  .spinner.tiny {
    width: 11px;
    height: 11px;
    border-width: 1.6px;
  }
  .mono {
    font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  }
  .way {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 0;
    border-top: 1px solid var(--line-soft);
  }
  .way:first-of-type {
    margin-top: 10px;
  }
  .way-icon {
    width: 34px;
    height: 34px;
    border-radius: 11px;
    display: grid;
    place-items: center;
    background: var(--inset-bg);
    color: var(--accent);
    flex: none;
  }
  .way-name {
    font-size: 13.5px;
    font-weight: 600;
  }
  .ai-hint {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    padding: 10px 12px;
    margin-top: 10px;
    border-radius: 12px;
    background: var(--inset-bg);
    color: var(--muted);
    font-size: 12px;
    line-height: 1.5;
  }
  .ai-hint :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .card-title-row {
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 8px;
  }
  .card-title-row .card-title {
    margin-bottom: 0;
  }
  .compact-actions {
    gap: 2px;
    flex-wrap: wrap;
  }
  .compact-actions .btn.link {
    padding: 4px 6px;
  }
  .service-list {
    display: flex;
    flex-direction: column;
  }
  .service-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 0;
    border-top: 1px solid var(--line-soft);
  }
  .service-row.off {
    opacity: 0.72;
  }
  .small-switch {
    transform: scale(0.9);
  }
  .min0 {
    min-width: 0;
  }
  .service-name {
    font-weight: 600;
    font-size: 13.5px;
  }
  .service-status {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 4px;
    min-width: 0;
    max-width: 55%;
  }
  .status-line {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    text-align: right;
    line-height: 1.35;
  }
  .status-line .dot,
  .runtime-line .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--muted);
    flex: none;
  }
  .status-line.ok {
    color: var(--good);
  }
  .status-line.ok .dot,
  .runtime-line .dot.ok {
    background: var(--good);
  }
  .status-line.bad {
    color: var(--bad);
  }
  .status-line.bad .dot,
  .runtime-line .dot.bad {
    background: var(--bad);
  }
  .status-line.warn {
    color: var(--warn);
  }
  .status-line.warn .dot,
  .runtime-line .dot.warn {
    background: var(--warn);
  }
  .status-line.muted {
    color: var(--muted);
  }
  .provider-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 8px;
    border-radius: 999px;
    border: 1px solid var(--line-soft);
    background: var(--inset-bg);
    color: var(--text);
    font-size: 11.5px;
    cursor: pointer;
    max-width: 100%;
  }
  .provider-chip span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .provider-chip:hover:not(:disabled) {
    border-color: var(--accent-line);
    background: var(--hover);
  }
  .switch-row {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 10px;
  }
  .custom-row {
    margin-top: 12px;
    flex-wrap: wrap;
  }
  .warnings {
    margin-top: 12px;
    padding: 10px 12px;
    border-radius: 12px;
    background: color-mix(in srgb, var(--warn) 9%, transparent);
    color: var(--warn-ink, var(--warn));
  }
  .warn-line {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    line-height: 1.45;
    margin-top: 3px;
  }
  .warn-line :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .runtime-line {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-top: 8px;
  }
  .ai-privacy {
    display: flex;
    gap: 9px;
    align-items: flex-start;
    padding: 14px 4px 6px;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.55;
  }
  .ai-privacy :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .report-pre {
    margin: 0;
    padding: 12px;
    max-height: 52vh;
    overflow: auto;
    border-radius: 12px;
    background: var(--inset-bg);
    border: 1px solid var(--line-soft);
    font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
    font-size: 12px;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
    color: var(--text);
  }
  .picker-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .picker-row {
    display: flex;
    align-items: center;
    gap: 12px;
    text-align: left;
    width: 100%;
    padding: 10px 12px;
    border-radius: 12px;
    border: 1px solid var(--line-soft);
    background: var(--inset-bg);
    color: var(--text);
    cursor: pointer;
  }
  .picker-row:hover:not(:disabled) {
    border-color: var(--accent-line);
    background: var(--hover);
  }
  .picker-row.on {
    border-color: color-mix(in srgb, var(--accent) 55%, transparent);
    background: color-mix(in srgb, var(--accent) 10%, transparent);
  }
  .picker-row.blocked,
  .picker-row:disabled {
    opacity: 0.62;
    cursor: not-allowed;
  }
  .ok-text {
    color: var(--good);
  }
  .bad-text {
    color: var(--bad);
  }
  .custom-form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  @keyframes turn {
    to {
      transform: rotate(360deg);
    }
  }
  @media (max-width: 640px) {
    .hero-top {
      gap: 10px;
    }
    .hero-title {
      font-size: 18px;
    }
    .service-status {
      max-width: 52%;
    }
    .hero-icon {
      width: 42px;
      height: 42px;
      border-radius: 13px;
    }
  }
</style>
