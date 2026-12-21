<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";

  const warp = $derived(store.data?.components.find((c) => c.id === "warp"));
  const installed = $derived(warp?.installed ?? false);
  const status = $derived(store.warp);
  const connected = $derived(status?.connected ?? false);
  const settings = $derived(store.settings);
  const includeMode = $derived(status?.split_mode === "include");
  const splitEnabled = $derived(settings?.warp_split_enabled ?? false);
  let services = $state<string[]>([]);
  let customHosts = $state("");
  let splitLoaded = $state(false);
  const stateText = $derived(
    store.warpBusy
      ? connected
        ? t("warp.disconnecting")
        : t("warp.connecting")
      : connected
        ? t("warp.connected")
        : status?.detail === "Connecting"
          ? t("warp.connecting")
          : status?.detail === "Disconnected"
            ? t("warp.disconnected")
            : (status?.detail ?? t("warp.disconnected")),
  );

  onMount(() => {
    if (installed && !store.warp) void store.refreshWarp();
  });

  $effect(() => {
    if (splitLoaded || !settings) return;
    services = [...(settings.warp_split_services ?? [])];
    customHosts = (settings.warp_split_custom_hosts ?? []).join(", ");
    splitLoaded = true;
  });

  function toggleService(id: string) {
    services = services.includes(id) ? services.filter((s) => s !== id) : [...services, id];
  }

  function applySplit() {
    const hosts = customHosts
      .split(/[\s,;]+/)
      .map((h) => h.trim())
      .filter(Boolean);
    void store.applyWarpSplit(services, hosts);
  }

  async function openSite() {
    try {
      await api.openUrl("https://1.1.1.1/");
    } catch (e) {
      store.fail(e);
    }
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <div class="page-title">{t("warp.title")}</div>
      <div class="page-sub">{t("warp.subtitle")}</div>
    </div>
    <span class="badge" class:ok={connected} class:muted={!connected}>
      {connected ? t("warp.connected") : t("warp.disconnected")}
    </span>
  </div>

  <section class="card">
    <div class="warp-head">
      <span class="warp-icon" class:on={connected}><Icon name="cloud" size={24} /></span>
      <div class="grow">
        <div class="row" style="gap:8px">
          <span class="name">Cloudflare WARP</span>
          {#if status?.version}
            <span class="badge muted">{t("warp.version", { version: status.version })}</span>
          {/if}
        </div>
        <div class="small muted" style="margin-top:4px;line-height:1.55">{t("warp.desc")}</div>
      </div>
    </div>

    {#if installed}
      <div class="warp-state">
        <span class="dot" class:ok={connected}></span>
        <span>{stateText}</span>
        {#if connected && status?.mode === "proxy" && status.proxy_port}
          <span class="dim">· {t("warp.proxyPort", { port: status.proxy_port })}</span>
        {/if}
      </div>

      <div class="warp-actions">
        <button
          class="btn"
          class:primary={!connected}
          class:danger={connected}
          disabled={store.warpBusy}
          onclick={() => store.toggleWarp()}
        >
          <Icon name={connected ? "stop" : "play"} size={15} />
          {store.warpBusy
            ? connected
              ? t("warp.disconnecting")
              : t("warp.connecting")
            : connected
              ? t("warp.disconnect")
              : t("warp.connect")}
        </button>
        <button class="btn small ghost" onclick={openSite}>
          <Icon name="external" size={14} /> {t("warp.site")}
        </button>
      </div>

      <div class="warp-mode">
        <label class="field">
          {t("warp.mode")}
          <select
            value={status?.mode ?? "warp"}
            disabled={store.warpBusy}
            onchange={(e) => store.setWarpMode((e.target as HTMLSelectElement).value)}
          >
            <option value="warp">{t("warp.modeWarp")}</option>
            <option value="proxy">{t("warp.modeProxy")}</option>
            <option value="doh">{t("warp.modeDoh")}</option>
            <option value="dot">{t("warp.modeDot")}</option>
          </select>
        </label>
      </div>

      <details class="warp-note">
        <summary><Icon name="info" size={16} /><span class="small">{t("wizard.details")}</span></summary>
        <div class="small" style="margin-top:6px">{t("warp.note")}</div>
      </details>
    {:else}
      <div class="warp-note">
        <Icon name="info" size={16} />
        <span class="small">{t("warp.external")}</span>
      </div>
      <div class="row" style="margin-top:14px">
        <button class="btn primary" onclick={openSite}>
          <Icon name="download" size={15} /> {t("warp.download")}
        </button>
      </div>
    {/if}
  </section>

  {#if installed}
    <section class="card split-card">
      <div class="warp-head">
        <span class="warp-icon" class:on={splitEnabled}><Icon name="globe" size={24} /></span>
        <div class="grow">
          <div class="row" style="gap:8px">
            <span class="name">{t("warp.splitTitle")}</span>
            <span class="badge" class:ok={includeMode} class:muted={!includeMode}>
              {includeMode ? t("warp.splitInclude") : t("warp.splitExclude")}
            </span>
          </div>
          <div class="small muted" style="margin-top:4px;line-height:1.55">{t("warp.splitDesc")}</div>
        </div>
      </div>

      {#if !includeMode}
        <div class="warp-note warn">
          <Icon name="info" size={16} />
          <div class="small grow">
            <div>{t("warp.splitNoMode")}</div>
            <details style="margin-top:4px"><summary style="cursor:pointer">{t("wizard.details")}</summary><div style="margin-top:4px;line-height:1.5">{t("warp.splitModeHint")}</div></details>
          </div>
        </div>
        <div class="row" style="margin-top:12px">
          <button class="btn" onclick={() => store.openWarpApp()}>
            <Icon name="external" size={14} /> {t("warp.splitOpen")}
          </button>
        </div>
      {:else}
        <div class="split-options">
          <label class="split-check">
            <input
              type="checkbox"
              checked={services.includes("x")}
              onchange={() => toggleService("x")}
            />
            <span>{t("warp.splitX")}</span>
          </label>
          <label class="split-check">
            <input
              type="checkbox"
              checked={services.includes("discord_voice")}
              onchange={() => toggleService("discord_voice")}
            />
            <span>{t("warp.splitDiscord")}</span>
          </label>
        </div>

        <label class="field split-custom">
          {t("warp.splitCustom")}
          <input bind:value={customHosts} placeholder="example.com, site.org" />
        </label>

        <div class="warp-actions">
          <button class="btn primary" disabled={store.warpBusy} onclick={applySplit}>
            <Icon name="check" size={15} /> {t("warp.splitApply")}
          </button>
          {#if splitEnabled}
            <button
              class="btn ghost"
              disabled={store.warpBusy}
              onclick={() => store.disableWarpSplit()}
            >
              <Icon name="stop" size={15} /> {t("warp.splitDisable")}
            </button>
          {/if}
        </div>

        {#if splitEnabled}
          <div class="warp-state" style="margin-top:12px">
            <span class="dot ok"></span>
            <span>
              {t("warp.splitActive", {
                hosts: status?.split_hosts.length ?? 0,
                ips: status?.split_ips.length ?? 0,
              })}
            </span>
          </div>
        {/if}

        {#if status?.split_errors?.length}
          <div class="warp-note warn">
            <Icon name="info" size={16} />
            <span class="small">
              {t("warp.splitErrors", { errors: status.split_errors.join("; ") })}
            </span>
          </div>
        {/if}

        <div class="warp-note">
          <Icon name="info" size={16} />
          <span class="small">{t("warp.splitConnectHint")}</span>
        </div>
      {/if}
    </section>
  {/if}
</div>

<style>
  .warp-head {
    display: flex;
    align-items: flex-start;
    gap: 13px;
  }

  .warp-icon {
    width: 48px;
    height: 48px;
    border-radius: 14px;
    display: grid;
    place-items: center;
    flex: none;
    color: var(--accent-3);
    background: color-mix(in srgb, var(--accent-3) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent-3) 24%, transparent);
  }

  .warp-icon.on {
    color: var(--good-ink);
    background: color-mix(in srgb, var(--good) 14%, transparent);
    border-color: color-mix(in srgb, var(--good) 34%, transparent);
  }

  .warp-state {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 16px;
    padding: 10px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 13px;
    background: var(--inset-bg);
    color: var(--muted);
    font-size: 13px;
  }

  .warp-actions {
    display: flex;
    align-items: center;
    gap: 9px;
    flex-wrap: wrap;
    margin-top: 14px;
  }

  .warp-mode {
    margin-top: 16px;
    max-width: 360px;
  }

  .warp-note {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    margin-top: 16px;
    padding: 11px 13px;
    border: 1px solid var(--line-soft);
    border-radius: 13px;
    background: var(--inset-bg);
    color: var(--muted);
  }

  .warp-note.warn {
    color: var(--warn-ink);
  }

  .split-card {
    margin-top: 14px;
  }

  .split-options {
    display: flex;
    flex-direction: column;
    gap: 9px;
    margin-top: 16px;
  }

  .split-check {
    display: flex;
    align-items: center;
    gap: 9px;
    font-size: 14px;
    color: var(--text);
    cursor: pointer;
  }

  .split-custom {
    margin-top: 16px;
    max-width: 460px;
  }
</style>
