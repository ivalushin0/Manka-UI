<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import { store } from "../lib/store.svelte";
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";

  const status = $derived(store.dns);
  let provider = $state("system");
  let customV4 = $state("");
  let customV6 = $state("");
  let customDoh = $state("");
  let localProvider = $state("cloudflare");
  let localDoh = $state("");
  let localUpstream = $state("");
  let localBlockAaaa = $state(false);
  let hostsText = $state("");
  let hostsBusy = $state(false);
  let loaded = $state(false);

  onMount(() => {
    void store.refreshDns();
    void loadHosts();
  });

  $effect(() => {
    if (loaded || !status) return;
    provider = status.provider === "system" ? "system" : status.provider;
    customV4 = status.custom_v4;
    customV6 = status.custom_v6;
    customDoh = status.custom_doh;
    localProvider = status.local_provider || "cloudflare";
    localDoh = status.local_doh_url;
    localUpstream = status.local_upstream;
    localBlockAaaa = status.local_block_aaaa;
    loaded = true;
  });

  async function loadHosts() {
    try {
      hostsText = await api.hostsLoad();
    } catch (e) {
      store.fail(e);
    }
  }

  async function saveHosts() {
    if (hostsBusy) return;
    hostsBusy = true;
    try {
      await api.hostsSave(hostsText);
      store.notify(t("dns.hostsSaved"));
    } catch (e) {
      store.fail(e);
    } finally {
      hostsBusy = false;
    }
  }

  function apply() {
    if (provider === "local") {
      void store.applyLocalDns(localProvider, localDoh, localUpstream, localBlockAaaa);
      return;
    }
    if (provider === "system") return;
    void store.applyDns(provider, customV4, customV6, customDoh);
  }
</script>

<div class="page">
  <div class="page-head">
    <div>
      <div class="page-title">{t("dns.title")}</div>
      <div class="page-sub">{t("dns.subtitle")}</div>
    </div>
    {#if status}
      <span class="badge" class:ok={status.applied} class:muted={!status.applied}>
        {status.applied ? t("dns.appliedBadge") : t("dns.systemBadge")}
      </span>
    {/if}
  </div>

  {#if !status}
    <section class="card">
      <div class="small muted">{t("dns.loading")}</div>
    </section>
  {:else}
    <section class="card">
      <div class="dns-adapter">
        <span class="warp-icon"><Icon name="globe" size={22} /></span>
        <div>
          <div class="name">{status.adapter}</div>
          <div class="small muted">{t("dns.adapterHint")}</div>
        </div>
      </div>
      <div class="dns-grid">
        <div>
          <div class="dns-label">{t("dns.ipv4")}</div>
          <div class="dns-value">{status.servers_v4.join(", ") || "—"}</div>
          <span class="badge muted">{status.static_v4 ? t("dns.static") : t("dns.dhcp")}</span>
        </div>
        <div>
          <div class="dns-label">{t("dns.ipv6")}</div>
          <div class="dns-value">{status.servers_v6.join(", ") || "—"}</div>
          <span class="badge muted">{status.static_v6 ? t("dns.static") : t("dns.dhcp")}</span>
        </div>
      </div>
    </section>

    <section class="card" style="margin-top:14px">
      <div class="name">{t("dns.provider")}</div>
      <div class="dns-form">
        <label class="field">
          {t("dns.providerLabel")}
          <select bind:value={provider}>
            <option value="system">{t("dns.system")}</option>
            <option value="cloudflare">Cloudflare (1.1.1.1 / 1.0.0.1)</option>
            <option value="google">Google (8.8.8.8 / 8.8.4.4)</option>
            <option value="quad9">Quad9 (9.9.9.9 / 149.112.112.112)</option>
            <option value="local">{t("dns.local")}</option>
            <option value="custom">{t("dns.custom")}</option>
          </select>
        </label>
        {#if provider === "local"}
          <label class="field">
            {t("dns.localProvider")}
            <select bind:value={localProvider}>
              <option value="cloudflare">Cloudflare DoH</option>
              <option value="google">Google DoH</option>
              <option value="quad9">Quad9 DoH</option>
              <option value="custom">{t("dns.custom")}</option>
            </select>
          </label>
          <label class="field">
            {t("dns.localDoh")}
            <input bind:value={localDoh} placeholder="https://cloudflare-dns.com/dns-query" />
          </label>
          <label class="field">
            {t("dns.localUpstream")}
            <input bind:value={localUpstream} placeholder="1.1.1.1:53" />
          </label>
          <label class="dns-check">
            <input type="checkbox" bind:checked={localBlockAaaa} />
            <span>{t("dns.localBlockAaaa")}</span>
          </label>
          <div class="dns-note" style="grid-column:1/-1">
            <Icon name="info" size={16} />
            <span class="small">{t("dns.localHint")}</span>
          </div>
          {#if status.resolver}
            <div class="dns-note" style="grid-column:1/-1">
              <span class="dot" class:ok={status.resolver.running}></span>
              <span class="small">
                {status.resolver.running
                  ? t("dns.localRunning", { bound: status.resolver.bound.join(", ") })
                  : (status.resolver.error ?? t("dns.localStopped"))}
                {#if status.resolver.hosts_error} · {status.resolver.hosts_error}{/if}
              </span>
            </div>
          {/if}
        {/if}
        {#if provider === "custom"}
          <label class="field">
            {t("dns.customV4")}
            <input bind:value={customV4} placeholder="1.1.1.1, 1.0.0.1" />
          </label>
          <label class="field">
            {t("dns.customV6")}
            <input bind:value={customV6} placeholder="2606:4700:4700::1111" />
          </label>
          <label class="field">
            {t("dns.customDoh")}
            <input bind:value={customDoh} placeholder="https://dns.example/dns-query" />
          </label>
        {/if}
      </div>
      <div class="row dns-actions">
        <button class="btn primary" disabled={store.dnsBusy || provider === "system"} onclick={apply}>
          <Icon name="check" size={15} /> {t("dns.apply")}
        </button>
        {#if status.applied}
          <button class="btn ghost" disabled={store.dnsBusy} onclick={() => store.revertDns()}>
            <Icon name="stop" size={15} /> {t("dns.revert")}
          </button>
        {/if}
      </div>
      {#if status.applied && status.backup}
        <div class="small muted" style="margin-top:10px">
          {t("dns.backupNote", { adapter: status.backup.adapter })}
        </div>
      {/if}
      <div class="dns-note">
        <Icon name="info" size={16} />
        <span class="small">{t("dns.note")}</span>
      </div>
    </section>

    <section class="card" style="margin-top:14px">
      <div class="name">{t("dns.dohTitle")}</div>
      <div class="small muted" style="margin-top:4px;line-height:1.55">{t("dns.dohDesc")}</div>
      {#if status.doh_templates.length}
        <div class="dns-doh-list">
          {#each status.doh_templates as item (item.server + item.template)}
            <div class="dns-doh-row">
              <span>{item.server}</span>
              <span class="dim">{item.template}</span>
            </div>
          {/each}
        </div>
      {:else}
        <div class="small muted" style="margin-top:10px">{t("dns.dohNone")}</div>
      {/if}
    </section>

    <section class="card" style="margin-top:14px">
      <div class="name">{t("dns.ipv6Title")}</div>
      <div class="dns-form" style="margin-top:10px">
        <label class="field">
          {t("dns.ipv6Mode")}
          <select
            value={status.ipv6_mode}
            disabled={store.dnsBusy}
            onchange={(e) => store.setIpv6Mode((e.target as HTMLSelectElement).value)}
          >
            <option value="default">{t("dns.ipv6Default")}</option>
            <option value="prefer_ipv4">{t("dns.ipv6Prefer")}</option>
            <option value="disable_ipv6">{t("dns.ipv6Disable")}</option>
          </select>
        </label>
      </div>
      <div class="dns-note">
        <Icon name="info" size={16} />
        <span class="small">{t("dns.ipv6Hint")}</span>
      </div>
    </section>

    <section class="card" style="margin-top:14px">
      <div class="name">{t("dns.hostsTitle")}</div>
      <div class="small muted" style="margin-top:4px;line-height:1.55">{t("dns.hostsDesc")}</div>
      <textarea
        class="dns-hosts"
        rows="7"
        spellcheck="false"
        bind:value={hostsText}
        placeholder={"# IP домен\n1.2.3.4 example.com\n::1 ipv6.example"}
      ></textarea>
      <div class="row dns-actions">
        <button class="btn primary" disabled={hostsBusy} onclick={saveHosts}>
          <Icon name="check" size={15} /> {t("dns.hostsSave")}
        </button>
        <button class="btn ghost" disabled={hostsBusy} onclick={loadHosts}>
          {t("dns.hostsReload")}
        </button>
      </div>
    </section>
  {/if}
</div>

<style>
  .dns-adapter {
    display: flex;
    align-items: center;
    gap: 13px;
  }

  .warp-icon {
    width: 44px;
    height: 44px;
    border-radius: 13px;
    display: grid;
    place-items: center;
    flex: none;
    color: var(--accent-3);
    background: color-mix(in srgb, var(--accent-3) 10%, transparent);
    border: 1px solid color-mix(in srgb, var(--accent-3) 24%, transparent);
  }

  .dns-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: 14px;
    margin-top: 16px;
  }

  .dns-label {
    font-size: 12px;
    color: var(--muted);
    margin-bottom: 4px;
  }

  .dns-value {
    font-size: 14px;
    color: var(--text);
    word-break: break-word;
    margin-bottom: 7px;
  }

  .dns-form {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 12px;
    margin-top: 14px;
  }

  .dns-actions {
    margin-top: 14px;
    gap: 9px;
    flex-wrap: wrap;
  }

  .dns-note {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    margin-top: 14px;
    padding: 11px 13px;
    border: 1px solid var(--line-soft);
    border-radius: 13px;
    background: var(--inset-bg);
    color: var(--muted);
  }

  .dns-doh-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 12px;
    font-size: 13px;
  }

  .dns-doh-row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    justify-content: space-between;
    padding: 8px 11px;
    border: 1px solid var(--line-soft);
    border-radius: 11px;
    background: var(--inset-bg);
  }

  .dns-check {
    display: flex;
    align-items: center;
    gap: 9px;
    font-size: 14px;
    color: var(--text);
    cursor: pointer;
  }

  .dns-hosts {
    width: 100%;
    margin-top: 10px;
    padding: 10px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--inset-bg);
    color: var(--text);
    font-family: ui-monospace, "Cascadia Code", Consolas, monospace;
    font-size: 12.5px;
    line-height: 1.55;
    resize: vertical;
  }
</style>
