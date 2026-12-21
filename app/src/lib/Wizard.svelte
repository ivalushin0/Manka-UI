<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import { copyText } from "../lib/utils";
  import type { ConflictItem, ScanResult, SetupFetchReport } from "../lib/types";

  const TOTAL = 5;
  let step = $state(0);

  // ---- step 1: environment scan
  let scan = $state<ScanResult | null>(null);
  let scanning = $state(false);
  let killing = $state<number | null>(null);

  async function runScan() {
    scanning = true;
    try {
      scan = await api.scanEnvironment();
    } catch (e) {
      store.fail(e);
    } finally {
      scanning = false;
    }
  }

  async function kill(item: ConflictItem) {
    if (!item.pid) return;
    killing = item.pid;
    try {
      await api.killConflicting(item.pid);
      store.notify(t("wizard.killed", { name: item.title }));
      await runScan();
    } catch (e) {
      store.fail(e);
    } finally {
      killing = null;
    }
  }

  // scan automatically when the step opens
  let scanRequested = false;
  $effect(() => {
    if (step === 1 && !scanRequested) {
      scanRequested = true;
      void runScan();
    }
  });

  // ---- step 2: components
  // Everything (program, data, components) lives in one install folder:
  // the trusted-zone path is data_dir without the trailing `\data`.
  const installDir = $derived((store.data?.data_dir ?? "").replace(/[\\/]data$/, ""));
  const zapret = $derived(store.data?.components.find((c) => c.id === "zapret"));
  const tgws = $derived(store.data?.components.find((c) => c.id === "tgws"));
  const zapretProgress = $derived(store.progress.zapret ?? null);
  const tgwsProgress = $derived(store.progress.tgws ?? null);

  // ---- step 3: lists + strategies (fetched automatically on entering)
  interface FetchState {
    running: boolean;
    done: boolean;
    report: SetupFetchReport | null;
  }
  const fetchState = $state<FetchState>({ running: false, done: false, report: null });

  async function fetchAll() {
    if (fetchState.running) return;
    fetchState.running = true;
    try {
      fetchState.report = await api.setupFetchAll();
      await store.refresh();
      fetchState.done = true;
    } catch (e) {
      store.fail(e);
    } finally {
      fetchState.running = false;
    }
  }

  let listsRequested = false;
  $effect(() => {
    if (step === 3 && !listsRequested) {
      listsRequested = true;
      void fetchAll();
    }
  });

  // ---- step 4: strategy autoselect
  const autoRunning = $derived(
    store.autoBusy || (!!store.auto && !["done", "cancelled", "error"].includes(store.auto.phase)),
  );
  // The wizard must not invent its own ranking: the Rust side already puts
  // strategies that keep YouTube playable and the normal internet alive first
  // (`common` is that winner, `services` the dedicated splits).
  const autoCommon = $derived(store.auto?.phase === "done" ? store.auto?.common ?? null : null);
  const dedicatedCount = $derived(
    (store.auto?.services ?? []).filter((s) => s.dedicated && s.percent > 0).length,
  );
  const bestAuto = $derived.by(() => {
    const a = store.auto;
    if (!a || a.phase !== "done") return null;
    if (autoCommon) {
      const match = a.results.find((r) => r.strategy_id === autoCommon.strategy_id && !r.start_error);
      if (match) return match;
    }
    const tier = (r: (typeof a.results)[number]) =>
      (r.control_ok ? 2 : 0) + (r.critical_ok ? 1 : 0);
    const ok = a.results.filter((r) => r.percent > 0 && !r.start_error);
    ok.sort((x, y) => tier(y) - tier(x) || y.percent - x.percent || (x.avg_ms || 9e9) - (y.avg_ms || 9e9));
    return ok[0] ?? null;
  });

  async function applyAndFinish() {
    if (autoCommon && dedicatedCount > 0) {
      // one-click service split, same as the Auto tab applies
      await store.applyAutoComposite(autoCommon, store.auto?.services ?? []);
      await store.finishSetup(false);
      return;
    }
    const best = bestAuto;
    if (!best) return;
    // auto_apply activates the strategy and starts the engine
    await store.applyAuto(best);
    await store.finishSetup(false);
  }

  const canFinishWithBypass = $derived(store.elevated && (zapret?.installed ?? false));
</script>

<div class="wizard-overlay">
  <div class="wizard">
    <div class="wizard-head">
      <div class="brand-logo" style="width:42px;height:42px;font-size:22px;border-radius:13px">M</div>
      <div class="grow">
        <div style="font-weight:650;font-size:17px">{t("wizard.title")}</div>
        <div class="small dim">{t("wizard.stepOf", { n: step + 1, total: TOTAL })}</div>
      </div>
      <div class="wizard-dots">
        {#each Array.from({ length: TOTAL }, (_, i) => i) as i (i)}
          <span class="wdot" class:on={i === step} class:done={i < step}></span>
        {/each}
      </div>
    </div>

    <div class="wizard-body">
      {#if step === 0}
        <div class="wizard-title">{t("wizard.welcomeTitle")}</div>
        <p class="small muted" style="line-height:1.65">{t("wizard.welcomeText")}</p>
        {#if store.elevated}
          <div class="banner" style="border-color:color-mix(in srgb,var(--good) 35%,transparent);background:color-mix(in srgb,var(--good) 7%,transparent)">
            <Icon name="check" size={18} />
            <span class="grow small">{t("wizard.adminOk")}</span>
          </div>
        {:else}
          <div class="banner bad">
            <Icon name="shield" size={18} />
            <span class="grow small">{t("wizard.adminWarning")}</span>
          </div>
        {/if}

      {:else if step === 1}
        <div class="wizard-title">{t("wizard.scanTitle")}</div>
        <p class="small muted" style="line-height:1.65">{t("wizard.scanText")}</p>
        {#if scanning}
          <div class="small dim" style="padding:14px 0">{t("wizard.scanning")}</div>
        {:else if scan}
          {#if scan.antivirus}
            <div class="banner warn wizard-av" style="margin-bottom:10px">
              <Icon name="shield" size={18} />
              <div class="grow small">
                <b>{t("wizard.avTitle", { name: scan.antivirus })}</b>
                <details class="wizard-details">
                  <summary>{t("wizard.details")}</summary>
                  <div style="margin-top:5px;line-height:1.5">{t("wizard.avText")}</div>
                  <div class="mono tiny wrap" style="margin-top:7px;opacity:0.9">{t("wizard.avPaths", { path: installDir })}</div>
                  <button class="btn small ghost" style="margin-top:7px" onclick={async () => { if (await copyText(installDir)) store.notify(t("wizard.copyPathDone")); }}>
                    <Icon name="copy" size={13} /> {t("wizard.copyPath")}
                  </button>
                </details>
              </div>
              <button class="btn small" onclick={() => api.openAntivirus().catch((e) => store.fail(e))}>
                {t("wizard.avOpen")}
              </button>
            </div>
          {/if}
          {#if scan.conflicts.length === 0}
            <div class="banner" style="border-color:color-mix(in srgb,var(--good) 35%,transparent);background:color-mix(in srgb,var(--good) 7%,transparent)">
              <Icon name="check" size={18} />
              <span class="grow small">{t("wizard.scanClean")}</span>
            </div>
          {:else}
            <div class="list" style="max-height:260px;overflow:auto">
              {#each scan.conflicts as item (item.id)}
                <div class="list-item">
                  <span class="dot" class:bad={item.severity === "fail"} class:warn={item.severity !== "fail"}></span>
                  <div class="grow" style="min-width:0">
                    <div class="name small">
                      {item.title}
                      <span class="badge muted" style="margin-left:6px">{t(`wizard.kind.${item.kind}`)}</span>
                    </div>
                    <div class="sub small">{item.detail}</div>
                  </div>
                  {#if item.pid}
                    <button
                      class="btn small danger"
                      onclick={() => kill(item)}
                      disabled={killing === item.pid || !store.elevated}
                      title={store.elevated ? "" : t("wizard.killNeedsAdmin")}
                    >
                      {killing === item.pid ? "…" : t("wizard.kill")}
                    </button>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
          <button class="btn small ghost" style="margin-top:10px" onclick={runScan} disabled={scanning}>
            <Icon name="refresh" size={14} /> {t("wizard.rescan")}
          </button>
        {/if}

      {:else if step === 2}
        <div class="wizard-title">{t("wizard.componentsTitle")}</div>
        <p class="small muted" style="line-height:1.65">{t("wizard.componentsText")}</p>

        <div class="list">
          <div class="list-item">
            <span class="plate-icon"><Icon name="shield" size={17} /></span>
            <div class="grow" style="min-width:0">
              <div class="name small">Zapret 2 <span class="badge warn" style="margin-left:6px">{t("wizard.required")}</span></div>
              <div class="sub small">{t("wizard.zapretDesc")}</div>
              {#if zapretProgress}
                <div class="progress" style="margin-top:8px"><span style="width:{zapretProgress.percent}%"></span></div>
              {/if}
            </div>
            {#if zapret?.installed}
              <span class="badge ok"><Icon name="check" size={13} /> {t("common.installed")}</span>
            {:else}
              <button class="btn small primary" onclick={() => store.installComponent("zapret")} disabled={store.busy || !!zapretProgress}>
                <Icon name="download" size={14} /> {t("common.install")}
              </button>
            {/if}
          </div>

          <div class="list-item">
            <span class="plate-icon"><Icon name="send" size={17} /></span>
            <div class="grow" style="min-width:0">
              <div class="name small">TG WS Proxy <span class="badge muted" style="margin-left:6px">{t("wizard.optional")}</span></div>
              <div class="sub small">{t("wizard.tgwsDesc")}</div>
              {#if tgwsProgress}
                <div class="progress" style="margin-top:8px"><span style="width:{tgwsProgress.percent}%"></span></div>
              {/if}
            </div>
            {#if tgws?.installed}
              <span class="badge ok"><Icon name="check" size={13} /> {t("common.installed")}</span>
            {:else}
              <button class="btn small" onclick={() => store.installComponent("tgws")} disabled={store.busy || !!tgwsProgress}>
                <Icon name="download" size={14} /> {t("common.install")}
              </button>
            {/if}
          </div>
        </div>

      {:else if step === 3}
        <div class="wizard-title">{t("wizard.listsTitle")}</div>
        <p class="small muted" style="line-height:1.65">{t("wizard.listsText")}</p>

        {#if fetchState.running}
          <div class="row" style="margin-top:8px">
            <span class="spinner"></span>
            <span class="small dim">{t("wizard.fetching")}</span>
          </div>
        {:else if fetchState.report}
          {@const r = fetchState.report}
          <div class="row" style="gap:8px;flex-wrap:wrap;margin-top:6px">
            <span class="badge {r.lists_ok ? 'ok' : 'warn'}">
              <Icon name="check" size={13} /> {t("wizard.fetchDomains", { count: r.domains })}
            </span>
            <span class="badge {r.kits_failed === 0 && r.store_index_ok ? 'ok' : 'warn'}">
              {t("wizard.fetchKits", { ok: r.kits_ok, failed: r.kits_failed })}
            </span>
          </div>
          {#if r.kits.filter((k) => !k.ok).length > 0 || r.store_error}
            <div class="list" style="margin-top:10px">
              {#if r.store_error}
                <div class="list-item">
                  <span class="dot bad"></span>
                  <div class="grow">
                    <div class="name small">{t("wizard.storeIndex")}</div>
                    <div class="sub small">{r.store_error}</div>
                  </div>
                </div>
              {/if}
              {#each r.kits.filter((k) => !k.ok) as kit (kit.store_id)}
                <div class="list-item">
                  <span class="dot bad"></span>
                  <div class="grow">
                    <div class="name small">{kit.name}</div>
                    <div class="sub small">{kit.error}</div>
                  </div>
                </div>
              {/each}
            </div>
          {/if}
        {:else}
          <p class="small dim">{t("wizard.fetchNothing")}</p>
        {/if}

        <div class="row" style="margin-top:10px">
          <button class="btn small ghost" onclick={fetchAll} disabled={fetchState.running}>
            <Icon name="refresh" size={14} />
            {fetchState.running ? t("common.checking") : t("wizard.fetchRetry")}
          </button>
        </div>

      {:else}
        <div class="wizard-title">{t("wizard.autoTitle")}</div>
        <p class="small muted" style="line-height:1.65">{t("wizard.autoText")}</p>

        {#if autoRunning && store.auto}
          <div class="row-between small" style="margin:12px 0 6px">
            <span class="wrap">{store.auto.current_name || t("common.loading")}</span>
            <span class="dim">{store.auto.current}/{store.auto.total}</span>
          </div>
          <div class="progress">
            <span style="width:{store.auto.total ? Math.round((store.auto.current / store.auto.total) * 100) : 0}%"></span>
          </div>
        {:else if store.auto?.phase === "error"}
          <div class="banner bad" style="margin-top:10px">
            <Icon name="info" size={18} />
            <span class="grow small">{t("wizard.autoError", { error: store.auto.error ?? "?" })}</span>
          </div>
        {:else if bestAuto}
          <div class="banner" style="margin-top:10px;border-color:color-mix(in srgb,var(--good) 35%,transparent);background:color-mix(in srgb,var(--good) 7%,transparent)">
            <Icon name="check" size={18} />
            <span class="grow small">{t("wizard.autoBest", { name: bestAuto.name, percent: bestAuto.percent })}</span>
          </div>
          <button class="btn primary" style="margin-top:12px" onclick={applyAndFinish} disabled={store.busy}>
            <Icon name="power" size={15} /> {t("wizard.autoApply")}
          </button>
        {:else if store.auto?.phase === "done"}
          <div class="banner" style="margin-top:10px">
            <Icon name="info" size={18} />
            <span class="grow small">{t("wizard.autoNone")}</span>
          </div>
          <button class="btn" style="margin-top:12px" onclick={() => store.startAuto()} disabled={store.autoBusy}>
            <Icon name="refresh" size={15} /> {t("wizard.autoRetry")}
          </button>
        {:else}
          <button class="btn primary" style="margin-top:6px" onclick={() => store.startAuto()} disabled={store.autoBusy || !store.elevated}>
            <Icon name="wand" size={15} /> {t("wizard.autoStart")}
          </button>
          {#if !store.elevated}
            <div class="small dim" style="margin-top:8px">{t("wizard.killNeedsAdmin")}</div>
          {/if}
        {/if}
      {/if}
    </div>

    <div class="wizard-foot">
      {#if step > 0}
        <button class="btn ghost" onclick={() => (step -= 1)} disabled={store.busy || autoRunning}>{t("wizard.back")}</button>
      {/if}
      <span class="grow"></span>
      {#if step === 0}
        {#if !store.elevated}
          <button class="btn" onclick={() => api.relaunchElevated()}>{t("app.relaunchAdmin")}</button>
        {/if}
        <button class="btn primary" onclick={() => (step = 1)}>{t("wizard.start")}</button>
      {:else if step < TOTAL - 1}
        {#if step === 1}
          <button class="btn ghost" onclick={() => (step = 2)}>{t("wizard.skip")}</button>
        {/if}
        {#if step === 2 && !zapret?.installed}
          <button class="btn ghost" onclick={() => store.finishSetup(false)} disabled={store.busy}>
            {t("wizard.skip")}
          </button>
        {/if}
        <button class="btn primary" onclick={() => (step += 1)} disabled={step === 2 && !zapret?.installed}>
          {t("wizard.next")}
        </button>
      {:else if !bestAuto}
        {#if canFinishWithBypass}
          <button class="btn ghost" onclick={() => store.finishSetup(true)} disabled={autoRunning}>
            {t("wizard.autoSkip")}
          </button>
        {:else}
          <button class="btn ghost" onclick={() => store.finishSetup(false)} disabled={autoRunning}>
            {t("wizard.autoSkip")}
          </button>
        {/if}
      {/if}
    </div>
  </div>
</div>

<style>
  .wizard-overlay {
    position: fixed;
    inset: 0;
    z-index: 200;
    display: grid;
    place-items: center;
    background: var(--overlay);
    backdrop-filter: blur(8px);
  }

  .wizard {
    width: min(620px, calc(100vw - 48px));
    min-height: 420px;
    max-height: calc(100vh - 60px);
    display: flex;
    flex-direction: column;
    background: var(--card-grad);
    border: 1px solid var(--window-border);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow), 0 30px 80px rgba(0, 0, 0, 0.28);
    overflow: hidden;
  }

  .wizard-head {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 18px 20px;
    border-bottom: 1px solid var(--line-soft);
  }

  .wizard-dots {
    display: flex;
    gap: 6px;
  }

  .wdot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--line);
  }

  .wdot.done {
    background: var(--ok);
  }

  .wdot.on {
    background: var(--accent);
    box-shadow: 0 0 8px var(--accent);
  }

  .wizard-body {
    padding: 20px;
    overflow: auto;
    flex: 1;
  }

  .wizard-details summary {
    list-style: none;
    cursor: pointer;
    color: var(--warn);
    font-weight: 600;
    margin-top: 3px;
  }

  .wizard-details summary::-webkit-details-marker { display: none; }
  .wizard-details summary::after { content: " ?"; }
  .wizard-details[open] summary::after { content: " ?"; }
  .wizard-av .wrap { word-break: break-all; }

  .wizard-title {
    font-weight: 650;
    font-size: 16px;
    margin-bottom: 8px;
  }

  .wizard-foot {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 16px 20px;
    border-top: 1px solid var(--line-soft);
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

  .spinner {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid var(--line);
    border-top-color: var(--accent);
    animation: wizard-spin 0.8s linear infinite;
    display: inline-block;
    flex: none;
  }

  @keyframes wizard-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
