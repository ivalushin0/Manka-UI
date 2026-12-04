<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { copyText, fmtUptime } from "../lib/utils";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";

  const settings = $derived(store.settings);
  const zapret = $derived(store.data?.components.find((c) => c.id === "zapret"));
  const tgws = $derived(store.data?.components.find((c) => c.id === "tgws"));
  const warp = $derived(store.data?.components.find((c) => c.id === "warp"));
  const active = $derived(store.activeStrategy);
  const proxyOn = $derived(store.data?.proxy.running ?? false);
  const running = $derived(store.engineRunning);
  const zapretInstalled = $derived(zapret?.installed ?? false);
  const engineName = $derived(settings?.engine === "zapret" ? "Zapret 1" : "Zapret 2");
  const score = $derived(
    settings?.last_check_rate != null && settings.last_check_rate >= 0
      ? settings.last_check_rate
      : (active?.score ?? null),
  );

  const title = $derived(running ? t("simple.titleOn") : t("simple.titleOff"));
  const subtitle = $derived(running ? t("simple.subtitleOn") : t("simple.subtitleOff"));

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

  onMount(() => {
    if (store.warpInstalled && !store.warp) void store.refreshWarp();
  });
</script>

<div class="simple-page">
  <section class="simple-hero" class:on={running}>
    <span class="hero-orb"><Icon name="shield" size={26} /></span>
    <div class="grow">
      <h1>{title}</h1>
      <p>{subtitle}</p>
    </div>
    <button
      class="btn small ghost"
      onclick={() => store.runDiagnostics()}
      disabled={store.diagnosticsBusy}
    >
      <Icon name="stethoscope" size={15} />
      {store.diagnosticsBusy ? t("simple.checking") : t("simple.check")}
    </button>
  </section>

  {#if settings?.enabled && !running && store.data?.engine_error}
    <div class="banner bad">
      <Icon name="bolt" size={18} />
      <span class="grow small">{store.data.engine_error}</span>
    </div>
  {/if}

  {#if !store.elevated}
    <div class="banner">
      <Icon name="shield" size={18} />
      <span class="grow small">{t("simple.needAdmin")}</span>
    </div>
  {/if}

  <div class="component-grid">
    <section class="comp-card" class:active={running}>
      <div class="comp-head">
        <span class="comp-icon zapret"><Icon name="shield" size={20} /></span>
        <div class="grow">
          <div class="comp-title">{engineName}</div>
          <div class="comp-sub">{t("simple.zapretDesc")}</div>
        </div>
        {#if zapretInstalled}
          <button
            class="switch"
            class:on={running}
            aria-pressed={running}
            aria-label={running ? t("simple.off") : t("simple.on")}
            disabled={store.busy || (!store.elevated && !running)}
            onclick={() => store.togglePower()}
          ></button>
        {/if}
      </div>

      {#if zapretInstalled}
        <div class="comp-state">
          <span class="dot" class:ok={running} class:warn={!running && settings?.enabled}></span>
          <span>{zapretState}</span>
          {#if running && store.data?.engine.uptime_sec}
            <span class="dim">· {fmtUptime(store.data.engine.uptime_sec)}</span>
          {/if}
          {#if score != null}
            <span class="badge" class:ok={score >= 90} class:warn={score < 90} style="margin-left:auto">
              {score}%
            </span>
          {/if}
        </div>

        <div class="comp-strategy">
          <span class="k">{t("simple.strategy")}</span>
          <span class="v" title={active?.name ?? ""}>
            {active?.name || t("simple.noStrategy")}
          </span>
        </div>

        <div class="comp-actions">
          <button class="btn small" onclick={() => store.openAdvanced("strategies")}>
            <Icon name="layers" size={14} /> {t("simple.configure")}
          </button>
          <button class="btn small ghost" onclick={() => store.openAdvanced("auto")}>
            <Icon name="wand" size={14} /> {t("simple.pick")}
          </button>
        </div>
      {:else}
        <div class="comp-actions">
          <button
            class="btn primary"
            onclick={() => store.installComponent("zapret")}
            disabled={store.busy}
          >
            <Icon name="download" size={15} /> {t("simple.install")}
          </button>
        </div>
      {/if}
    </section>

    {#if store.telegramInstalled}
      <section class="comp-card" class:active={proxyOn}>
        <div class="comp-head">
          <span class="comp-icon telegram"><Icon name="send" size={20} /></span>
          <div class="grow">
            <div class="comp-title">Telegram</div>
            <div class="comp-sub">{t("simple.telegramDesc")}</div>
          </div>
          {#if tgws?.installed}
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

        {#if tgws?.installed}
          <div class="comp-state">
            <span class="dot" class:ok={proxyOn}></span>
            <span>{proxyOn ? t("simple.proxyOn") : t("simple.proxyOff")}</span>
            {#if proxyOn}
              <span class="dim">· {t("app.proxyPort", { port: settings?.tgws_port ?? 1443 })}</span>
            {/if}
          </div>
          <div class="comp-actions">
            <button class="btn small ghost" onclick={copyLink}>
              <Icon name="copy" size={14} /> {t("simple.copyLink")}
            </button>
            <button class="btn small ghost" onclick={openLink}>
              <Icon name="external" size={14} /> {t("simple.openTelegram")}
            </button>
          </div>
        {:else}
          <div class="comp-actions">
            <button
              class="btn small"
              onclick={() => store.installComponent("tgws")}
              disabled={store.busy}
            >
              <Icon name="download" size={14} /> {t("simple.install")}
            </button>
          </div>
        {/if}
      </section>
    {/if}

    {#if warp?.installed}
      <section class="comp-card" class:active={store.warp?.connected}>
        <div class="comp-head">
          <span class="comp-icon warp"><Icon name="cloud" size={20} /></span>
          <div class="grow">
            <div class="comp-title">WARP</div>
            <div class="comp-sub">{t("simple.warpDesc")}</div>
          </div>
          <button
            class="switch"
            class:on={store.warp?.connected ?? false}
            aria-pressed={store.warp?.connected ?? false}
            aria-label={store.warp?.connected ? t("warp.disconnect") : t("warp.connect")}
            disabled={store.warpBusy}
            onclick={() => store.toggleWarp()}
          ></button>
        </div>
        <div class="comp-state">
          <span class="dot" class:ok={store.warp?.connected}></span>
          <span>{warpState}</span>
          {#if store.warp?.mode === "proxy" && store.warp.proxy_port}
            <span class="dim">· {t("warp.proxyPort", { port: store.warp.proxy_port })}</span>
          {/if}
        </div>
        <div class="comp-actions">
          <button class="btn small" onclick={() => store.openAdvanced("warp")}>
            <Icon name="sliders" size={14} /> {t("simple.configure")}
          </button>
        </div>
      </section>
    {/if}

    <button class="comp-card more-card" onclick={() => store.openAdvanced("components")}>
      <span class="comp-icon more"><Icon name="package" size={20} /></span>
      <span class="grow">
        <span class="comp-title">{t("simple.more")}</span>
        <span class="comp-sub">{t("simple.moreDesc")}</span>
      </span>
      <Icon name="chevron" size={17} />
    </button>
  </div>

  <div class="simple-foot">
    <span>v{store.data?.version}</span>
    <span>·</span>
    <span>{store.elevated ? t("app.admin") : t("app.user")}</span>
    <button class="link-btn" onclick={() => store.setMode("advanced")}>
      {t("mode.advanced")}
    </button>
  </div>
</div>

<style>
  .simple-page {
    max-width: 980px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .simple-hero {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 20px 22px;
    border: 1px solid var(--line-soft);
    border-radius: 18px;
    background:
      radial-gradient(700px 220px at 12% 0%, rgba(124, 92, 255, 0.16), transparent 65%),
      linear-gradient(180deg, rgba(23, 33, 52, 0.92), rgba(19, 27, 43, 0.92));
    box-shadow: var(--shadow);
  }

  .simple-hero.on {
    border-color: rgba(34, 197, 94, 0.28);
    background:
      radial-gradient(700px 220px at 12% 0%, rgba(34, 197, 94, 0.14), transparent 65%),
      linear-gradient(180deg, rgba(23, 33, 52, 0.92), rgba(19, 27, 43, 0.92));
  }

  .hero-orb {
    width: 52px;
    height: 52px;
    border-radius: 16px;
    display: grid;
    place-items: center;
    flex: none;
    color: #b9b0ff;
    background: rgba(124, 92, 255, 0.14);
    border: 1px solid rgba(124, 92, 255, 0.3);
  }

  .simple-hero.on .hero-orb {
    color: #8ff0b5;
    background: rgba(34, 197, 94, 0.14);
    border-color: rgba(34, 197, 94, 0.34);
  }

  .simple-hero h1 {
    font-size: 20px;
    font-weight: 680;
    letter-spacing: -0.2px;
  }

  .simple-hero p {
    margin-top: 4px;
    color: var(--muted);
    font-size: 13px;
  }

  .component-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 14px;
  }

  .comp-card {
    display: flex;
    flex-direction: column;
    gap: 13px;
    padding: 17px 18px;
    border: 1px solid var(--line-soft);
    border-radius: 16px;
    background: linear-gradient(180deg, rgba(23, 33, 52, 0.9), rgba(19, 27, 43, 0.9));
    box-shadow: var(--shadow);
    text-align: left;
    color: var(--text);
  }

  .comp-card.active {
    border-color: rgba(34, 197, 94, 0.32);
  }

  .comp-head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  .comp-icon {
    width: 42px;
    height: 42px;
    border-radius: 13px;
    display: grid;
    place-items: center;
    flex: none;
    background: rgba(148, 163, 184, 0.1);
    border: 1px solid var(--line-soft);
  }

  .comp-icon.zapret {
    color: #c3b8ff;
    background: rgba(124, 92, 255, 0.13);
    border-color: rgba(124, 92, 255, 0.28);
  }

  .comp-icon.telegram {
    color: #8fd8ff;
    background: rgba(34, 211, 238, 0.1);
    border-color: rgba(34, 211, 238, 0.24);
  }

  .comp-icon.warp {
    color: #ffc47a;
    background: rgba(245, 158, 11, 0.1);
    border-color: rgba(245, 158, 11, 0.24);
  }

  .comp-icon.more {
    color: var(--muted);
  }

  .comp-title {
    font-weight: 640;
    font-size: 15px;
  }

  .comp-sub {
    margin-top: 3px;
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.45;
  }

  .comp-state {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
    color: var(--muted);
    padding-top: 2px;
  }

  .comp-strategy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 10px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 11px;
    background: rgba(9, 14, 24, 0.35);
    min-width: 0;
  }

  .comp-strategy .k {
    color: var(--dim);
    font-size: 11px;
  }

  .comp-strategy .v {
    font-size: 13px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .comp-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: auto;
  }

  .more-card {
    grid-column: 1 / -1;
    flex-direction: row;
    align-items: center;
    gap: 12px;
    cursor: pointer;
    transition: border-color 0.15s ease, background 0.15s ease;
  }

  .more-card:hover {
    border-color: #33456a;
    background: rgba(23, 33, 52, 0.98);
  }

  .more-card .comp-title,
  .more-card .comp-sub {
    display: block;
  }

  .simple-foot {
    display: flex;
    align-items: center;
    gap: 7px;
    justify-content: center;
    color: var(--dim);
    font-size: 11.5px;
    padding: 4px 0 8px;
  }

  .link-btn {
    border: 0;
    background: transparent;
    color: var(--accent-2);
    cursor: pointer;
    padding: 0;
    font-size: inherit;
  }

  @media (max-width: 760px) {
    .component-grid {
      grid-template-columns: minmax(0, 1fr);
    }

    .simple-hero {
      flex-wrap: wrap;
    }

    .simple-hero .btn {
      width: 100%;
    }
  }
</style>
