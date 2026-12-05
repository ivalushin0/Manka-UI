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

      <div class="warp-note">
        <Icon name="info" size={16} />
        <span class="small">{t("warp.note")}</span>
      </div>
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
</style>
