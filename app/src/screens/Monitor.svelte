<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../lib/Icon.svelte";
  import { api } from "../lib/api";
  import { store } from "../lib/store.svelte";
  import { fmtBytes } from "../lib/utils";
  import { t } from "../lib/i18n.svelte";
  import type { TrafficSnapshot } from "../lib/types";

  let snap = $state<TrafficSnapshot | null>(null);
  let running = $state(true);
  let busy = $state(false);
  let history = $state<{ d: number; u: number }[]>([]);
  let procQuery = $state("");

  async function tick() {
    if (busy) return;
    busy = true;
    try {
      const next = await api.trafficSnapshot();
      snap = next;
      history = [...history.slice(-59), { d: next.download_bps, u: next.upload_bps }];
    } catch (e) {
      store.fail(e);
    } finally {
      busy = false;
    }
  }

  const maxRate = $derived(
    Math.max(1, ...history.map((p) => Math.max(p.d, p.u))),
  );
  const visibleProcs = $derived(
    (snap?.processes ?? []).filter((p) => {
      const q = procQuery.trim().toLowerCase();
      return !q || p.name.toLowerCase().includes(q) || p.path.toLowerCase().includes(q);
    }),
  );

  const downPoints = $derived(
    history
      .map((p, i) => `${(i / Math.max(1, history.length - 1)) * 100},${100 - (p.d / maxRate) * 96}`)
      .join(" "),
  );
  const upPoints = $derived(
    history
      .map((p, i) => `${(i / Math.max(1, history.length - 1)) * 100},${100 - (p.u / maxRate) * 96}`)
      .join(" "),
  );

  onMount(() => {
    void tick();
    const timer = window.setInterval(() => {
      if (running) void tick();
    }, 1000);
    return () => window.clearInterval(timer);
  });
</script>

<div class="page">
  <div class="page-head">
    <div>
      <div class="page-title">{t("monitor.title")}</div>
      <div class="page-sub">{t("monitor.subtitle")}</div>
    </div>
    <button class="btn small" onclick={() => (running = !running)}>
      <Icon name={running ? "stop" : "play"} size={14} />
      {running ? t("monitor.pause") : t("monitor.resume")}
    </button>
  </div>

  <div class="grid-3">
    <div class="card stat">
      <span class="small dim">{t("monitor.download")}</span>
      <span class="value down">{fmtBytes(snap?.download_bps ?? 0)}/s</span>
    </div>
    <div class="card stat">
      <span class="small dim">{t("monitor.upload")}</span>
      <span class="value up">{fmtBytes(snap?.upload_bps ?? 0)}/s</span>
    </div>
    <div class="card stat">
      <span class="small dim">{t("monitor.total")}</span>
      <span class="value">{fmtBytes(snap?.total_down ?? 0)} / {fmtBytes(snap?.total_up ?? 0)}</span>
    </div>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="activity" size={17} /> {t("monitor.subtitle")}</div>
    {#if history.length < 2}
      <div class="chart-empty small dim">{t("app.loading")}</div>
    {:else}
      <div class="chart-shell">
        <div class="y-axis tiny dim"><span>{fmtBytes(maxRate)}/?</span><span>0</span></div>
        <div class="chart-body">
          <svg class="chart" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
            <line x1="0" y1="25" x2="100" y2="25" class="gridline" />
            <line x1="0" y1="50" x2="100" y2="50" class="gridline" />
            <line x1="0" y1="75" x2="100" y2="75" class="gridline" />
            <polyline points={downPoints} class="line down" />
            <polyline points={upPoints} class="line up" />
          </svg>
          <div class="x-axis tiny dim"><span>?60 ?</span><span>?30 ?</span><span>??????</span></div>
        </div>
      </div>
    {/if}
    <div class="legend small dim">
      <span><span class="dot-chart down"></span>{t("monitor.download")}</span>
      <span><span class="dot-chart up"></span>{t("monitor.upload")}</span>
    </div>
  </div>

  <div class="card">
    <div class="row-between" style="gap:12px;margin-bottom:10px">
      <div class="card-title" style="margin:0"><Icon name="layers" size={17} /> {t("monitor.processes")}</div>
      {#if (snap?.processes.length ?? 0) > 3}
        <input type="text" bind:value={procQuery} placeholder={t("components.searchPh")} style="max-width:240px;padding:7px 11px" aria-label={t("components.searchPh")} />
      {/if}
    </div>
    {#if visibleProcs.length}
      <div class="proc-list">
        {#each visibleProcs as p (p.pid)}
          <div class="proc">
            <div class="grow" style="min-width:0">
              <div class="name">{p.name}</div>
              <div class="small dim mono ellipsis" title={p.path}>PID {p.pid} · {p.path}</div>
            </div>
            <div class="rates">
              <span class="down">↓ {fmtBytes(p.down_bps)}/s</span>
              <span class="up">↑ {fmtBytes(p.up_bps)}/s</span>
            </div>
          </div>
        {/each}
      </div>
    {:else}
      <div class="empty">{snap?.processes.length ? t("logs.noMatch") : t("monitor.empty")}</div>
    {/if}
    <div class="small dim note">{t("monitor.note")}</div>
  </div>
</div>

<style>
  .stat {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 15px 16px;
  }

  .stat .value {
    font-size: 20px;
    font-weight: 680;
    letter-spacing: -0.2px;
  }

  .stat .value.down {
    color: var(--chart-down);
  }

  .stat .value.up {
    color: var(--chart-up);
  }

  .chart-shell {
    display: flex;
    gap: 8px;
    align-items: stretch;
  }

  .y-axis {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: 2px 0 20px;
    min-width: 48px;
    text-align: right;
    white-space: nowrap;
  }

  .chart-body {
    flex: 1;
    min-width: 0;
  }

  .chart {
    width: 100%;
    height: 150px;
    display: block;
    border-radius: 10px;
    background: var(--chart-bg);
  }

  .chart-empty {
    height: 150px;
    display: grid;
    place-items: center;
    border-radius: 10px;
    background: var(--chart-bg);
  }

  .x-axis {
    display: flex;
    justify-content: space-between;
    margin-top: 5px;
  }

  .gridline {
    stroke: var(--line-soft);
    stroke-width: 1;
    vector-effect: non-scaling-stroke;
    opacity: 0.8;
  }

  .line {
    fill: none;
    stroke-width: 1.4;
    vector-effect: non-scaling-stroke;
  }

  .line.down {
    stroke: var(--chart-down);
  }

  .line.up {
    stroke: var(--chart-up);
  }

  .legend {
    display: flex;
    gap: 16px;
    margin-top: 9px;
  }

  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .dot-chart {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    display: inline-block;
  }

  .dot-chart.down {
    background: var(--chart-down);
  }

  .dot-chart.up {
    background: var(--chart-up);
  }

  .proc-list {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .proc {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 12px;
    border: 1px solid var(--line-soft);
    border-radius: 12px;
    background: var(--inset-bg);
  }

  .proc .name {
    font-weight: 600;
    font-size: 13px;
  }

  .ellipsis {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rates {
    display: flex;
    gap: 12px;
    font-size: 12px;
    flex: none;
  }

  .rates .down {
    color: var(--chart-down);
  }

  .rates .up {
    color: var(--chart-up);
  }

  .note {
    margin-top: 12px;
    line-height: 1.55;
  }
</style>
