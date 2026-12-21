<script lang="ts">
  import Icon from "../lib/Icon.svelte";
  import Auto from "./Auto.svelte";
  import Strategies from "./Strategies.svelte";
  import Services from "./Services.svelte";
  import Apps from "./Apps.svelte";
  import { store } from "../lib/store.svelte";
  import { t } from "../lib/i18n.svelte";

  const tab = $derived(store.bypassTab);
</script>

<div class="page">
  <div class="page-head">
    <div>
      <div class="page-title">{t("bypass.title")}</div>
      <div class="page-sub">{t("bypass.subtitle")}</div>
    </div>
  </div>

  <div class="settings-tabs">
    <button class:on={tab === "auto"} onclick={() => store.setBypassTab("auto")}>
      <Icon name="wand" size={15} /> {t("bypass.tabAuto")}
    </button>
    <button class:on={tab === "strategies"} onclick={() => store.setBypassTab("strategies")}>
      <Icon name="layers" size={15} /> {t("bypass.tabStrategies")}
    </button>
    <button class:on={tab === "services"} onclick={() => store.setBypassTab("services")}>
      <Icon name="globe" size={15} /> {t("bypass.tabServices")}
    </button>
    <button class:on={tab === "apps"} onclick={() => store.setBypassTab("apps")}>
      <Icon name="gamepad" size={15} /> {t("bypass.tabApps")}
    </button>
  </div>

  {#if tab === "auto"}
    <Auto embedded />
  {:else if tab === "services"}
    <Services embedded />
  {:else if tab === "apps"}
    <Apps embedded />
  {:else}
    <Strategies embedded />
  {/if}
</div>

<style>
  .settings-tabs {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: nowrap;
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scrollbar-width: none;
    padding: 4px;
    border: 1px solid var(--line-soft);
    border-radius: 999px;
    background: var(--panel-bg-2);
    width: fit-content;
    max-width: 100%;
  }

  .settings-tabs::-webkit-scrollbar { display: none; }

  .settings-tabs button { flex: none; }

  .settings-tabs button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    border: 0;
    background: transparent;
    color: var(--muted);
    padding: 7px 12px;
    border-radius: 999px;
    cursor: pointer;
    font-size: 12.5px;
    font-weight: 600;
    transition: 0.15s ease;
  }

  .settings-tabs button:hover {
    color: var(--text);
    background: var(--hover);
  }

  .settings-tabs button.on {
    color: var(--on-accent);
    background: var(--accent);
    box-shadow: 0 4px 14px var(--accent-glow);
  }
</style>
