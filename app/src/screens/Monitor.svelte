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
    <svg class="chart" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
      <polyline points={downPoints} class="line down" />
      <polyline points={upPoints} class="line up" />
    </svg>
    <div class="legend small dim">
      <span><span class="dot-chart down"></span>{t("monitor.download")}</span>
      <span><span class="dot-chart up"></span>{t("monitor.upload")}</span>
    </div>
  </div>

  <div class="card">
    <div class="card-title"><Icon name="layers" size={17} /> {t("monitor.processes")}</div>
    {#if snap?.processes.length}
      <div class="proc-list">
        {#each snap.processes as p (p.pid)}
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
      <div class="empty">{t("monitor.empty")}</div>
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

  .chart {
    width: 100%;
    height: 150px;
    display: block;
    border-radius: 14px;
    background: var(--chart-bg);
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
