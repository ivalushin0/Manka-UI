import { api } from "./api";
import { setLanguage, t } from "./i18n.svelte";
import type {
  AiStatusDto,
  AppData,
  AppUpdateInfo,
  AutoScope,
  AutoState,
  CandidateResult,
  DnsStatus,
  DoctorReport,
  HostFailure,
  HostlistCheckProgress,
  HostlistCheckReport,
  InstalledApp,
  ListsStatus,
  ServiceChoice,
  Engine,
  ListsReport,
  PortOwner,
  Progress,
  Settings,
  SiteResult,
  StoreItem,
  Strategy,
  TgwsCheck,
  WarpStatus,
  WatchdogReport,
} from "./types";

export type Screen =
  | "home"
  | "bypass"
  | "strategies"
  | "auto"
  | "components"
  | "telegram"
  | "warp"
  | "dns"
  | "ai"
  | "monitor"
  | "doctor"
  | "settings"
  | "logs";

export type UiMode = "simple" | "advanced";
export type BypassTab = "auto" | "strategies" | "services" | "apps";

function savedMode(): UiMode {
  try {
    return localStorage.getItem("manka.uiMode") === "advanced" ? "advanced" : "simple";
  } catch {
    return "simple";
  }
}

function savedBypassTab(): BypassTab {
  try {
    const value = localStorage.getItem("manka.bypassTab");
    if (value === "strategies" || value === "services" || value === "apps") return value;
    return "auto";
  } catch {
    return "auto";
  }
}

function message(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

class Store {
  data = $state<AppData | null>(null);
  screen = $state<Screen>("home");
  /** The combined autoselect/strategies screen keeps its tab when the user
   *  crosses to Home and back, the same way Settings does. */
  bypassTab = $state<BypassTab>(savedBypassTab());
  /** Settings is opened from more than one place (components, logs, update
   *  banner), so the requested tab has to survive outside the component. */
  settingsTab = $state("general");
  /** Label/domains of a service-scoped autoselection run; null for a global
   *  run. Used by the result actions to build a composite profile. */
  autoScope = $state<AutoScope | null>(null);
  /** Simple is the default: a non-technical user sees component cards and
   *  on/off switches, not strategy arguments. Advanced reveals the sidebar. */
  mode = $state<UiMode>(savedMode());
  loading = $state(true);
  busy = $state(false);
  error = $state<string | null>(null);
  notice = $state<string | null>(null);

  progress = $state<Record<string, Progress>>({});
  auto = $state<AutoState | null>(null);
  autoBusy = $state(false);

  /** Installed-program inventory; kept in the store so switching sub-tabs does
   *  not rescan or lose probe results. */
  installedApps = $state<InstalledApp[]>([]);
  appsScanned = $state(false);
  appsScanBusy = $state(false);
  appChecking = $state<Record<string, boolean>>({});
  appResults = $state<Record<string, SiteResult[]>>({});

  storeItems = $state<StoreItem[]>([]);
  storeLoading = $state(false);
  zapretguiImporting = $state(false);
  componentsCheckedAt = $state(0);
  componentsChecking = $state(false);

  serviceResults = $state<SiteResult[] | null>(null);
  diagnosticsBusy = $state(false);

  tgwsCheck = $state<TgwsCheck | null>(null);
  tgwsChecking = $state(false);
  warp = $state<WarpStatus | null>(null);
  warpBusy = $state(false);
  dns = $state<DnsStatus | null>(null);
  dnsBusy = $state(false);
  ai = $state<AiStatusDto | null>(null);
  aiBusy = $state(false);
  aiChecking = $state(false);
  aiProgress = $state<{ done: number; total: number }>({ done: 0, total: 0 });
  portOwner = $state<PortOwner | null>(null);

  catalogOpen = $state(false);
  catalogEngine = $state<Engine>("zapret2");
  catalogFull = $state(false);
  catalogList = $state<Strategy[]>([]);

  appUpdate = $state<AppUpdateInfo | null>(null);
  appUpdateChecking = $state(false);
  appUpdateInstalling = $state(false);
  appUpdateProgress = $state<{ downloaded: number; total: number | null } | null>(null);

  doctorReport = $state<DoctorReport | null>(null);
  doctorBusy = $state(false);
  doctorExporting = $state(false);
  listsBusy = $state(false);
  listsStatus = $state<ListsStatus | null>(null);
  listCheck = $state<HostlistCheckProgress | null>(null);
  listCheckReport = $state<HostlistCheckReport | null>(null);
  listCheckBusy = $state(false);
  watchdogBusy = $state(false);

  private noticeTimer: number | undefined;
  private notifiedUpdateVersion = "";

  get settings(): Settings | null {
    return this.data?.settings ?? null;
  }

  get engineRunning(): boolean {
    return this.data?.engine.running ?? false;
  }

  get activeStrategy(): Strategy | null {
    const s = this.data?.settings;
    if (!s) return null;
    const id = s.active[s.engine];
    if (!id) return null;
    return this.data?.strategies.find((x) => x.id === id) ?? null;
  }

  get strategies(): Strategy[] {
    return this.data?.strategies ?? [];
  }

  get elevated(): boolean {
    return this.data?.elevated ?? false;
  }

  get serviceActive(): boolean {
    return this.data?.service_active ?? false;
  }

  /// Bypass start/stop only needs administrator rights when the LocalSystem
  /// service is absent; with the service the GUI can stay unprivileged.
  get canControl(): boolean {
    return this.elevated || this.serviceActive;
  }

  get telegramInstalled(): boolean {
    return this.data?.telegram_installed ?? false;
  }

  get warpInstalled(): boolean {
    return this.data?.warp_installed ?? false;
  }

  setMode(mode: UiMode) {
    this.mode = mode;
    try {
      localStorage.setItem("manka.uiMode", mode);
    } catch {
      /* storage may be disabled; the current session still switches */
    }
    if (mode === "simple") this.screen = "home";
  }

  /** Open a component's details from the simple home. */
  openAdvanced(screen: Screen) {
    this.setMode("advanced");
    if (screen === "components" || screen === "logs") {
      this.settingsTab = screen;
      this.screen = "settings";
      return;
    }
    if (screen === "auto" || screen === "strategies") {
      this.openBypass(screen);
      return;
    }
    this.screen = screen;
  }

  openBypass(tab: BypassTab = this.bypassTab) {
    this.bypassTab = tab;
    try {
      localStorage.setItem("manka.bypassTab", tab);
    } catch {
      /* storage may be disabled */
    }
    this.screen = "bypass";
  }

  openSettings(tab = "general") {
    this.settingsTab = tab;
    this.screen = "settings";
  }

  setBypassTab(tab: BypassTab) {
    this.bypassTab = tab;
    try {
      localStorage.setItem("manka.bypassTab", tab);
    } catch {
      /* storage may be disabled */
    }
  }

  async init() {
    await this.refresh();
  }

  async refresh() {
    try {
      this.data = await api.getState();
      setLanguage(this.data.settings.language || "ru");
    } catch (e) {
      this.fail(e);
    } finally {
      this.loading = false;
    }
  }

  notify(text: string, ms = 4200) {
    this.notice = text;
    window.clearTimeout(this.noticeTimer);
    this.noticeTimer = window.setTimeout(() => (this.notice = null), ms);
  }

  fail(e: unknown) {
    this.error = message(e);
    window.setTimeout(() => {
      if (this.error === message(e)) this.error = null;
    }, 9000);
  }

  async guard<T>(fn: () => Promise<T>): Promise<T | undefined> {
    this.busy = true;
    try {
      return await fn();
    } catch (e) {
      this.fail(e);
      return undefined;
    } finally {
      this.busy = false;
    }
  }

  async killOrphans() {
    await this.guard(async () => {
      const n = await api.killOrphans();
      await this.refresh();
      this.notify(t("store.orphansKilled", { count: n }));
    });
  }

  async emergencyStop() {
    await this.guard(async () => {
      const msg = await api.emergencyStop();
      await this.refresh();
      this.notify(msg);
    });
  }

  /** Full uninstall: the backend reverts everything and exits the app. */
  async fullUninstall() {
    try {
      await api.fullUninstall();
    } catch {
      /* the app exits mid-call — that is the success path */
    }
  }

  async restoreKnownGood() {
    await this.guard(async () => {
      const saved = await api.restoreKnownGood();
      if (this.data) this.data.settings = saved;
      await this.refresh();
      this.notify(t("store.knownGoodRestored"));
    });
  }

  /** First-run wizard: mark setup done and optionally start the bypass. */
  async finishSetup(startBypass: boolean) {
    await this.saveSettings({ setup_completed: true });
    if (startBypass && this.elevated && !this.engineRunning) {
      await this.togglePower();
    }
  }

  async togglePower() {
    const s = this.settings;
    if (!s) return;
    await this.guard(async () => {
      if (this.data?.engine.running) {
        await api.engineStop();
        this.notify(t("store.bypassStopped"));
      } else {
        await api.engineStart();
        this.notify(t("store.bypassStarted"));
      }
      await this.refresh();
    });
  }

  async refreshWarp() {
    if (!this.warpInstalled) {
      this.warp = null;
      return;
    }
    try {
      this.warp = await api.warpStatus();
    } catch (e) {
      this.fail(e);
    }
  }

  async toggleWarp() {
    if (this.warpBusy) return;
    this.warpBusy = true;
    try {
      this.warp = this.warp?.connected ? await api.warpDisconnect() : await api.warpConnect();
      this.notify(this.warp?.connected ? t("warp.connected") : t("warp.disconnected"));
    } catch (e) {
      this.fail(e);
      await this.refreshWarp();
    } finally {
      this.warpBusy = false;
    }
  }

  async setWarpMode(mode: string) {
    if (this.warpBusy) return;
    this.warpBusy = true;
    try {
      this.warp = await api.warpSetMode(mode);
      this.notify(t("warp.modeSaved"));
    } catch (e) {
      this.fail(e);
    } finally {
      this.warpBusy = false;
    }
  }

  async applyWarpSplit(services: string[], customHosts: string[]) {
    if (this.warpBusy) return;
    this.warpBusy = true;
    try {
      this.warp = await api.warpSplitApply(services, customHosts);
      this.notify(t("warp.splitApplied"));
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshWarp();
    } finally {
      this.warpBusy = false;
    }
  }

  async disableWarpSplit() {
    if (this.warpBusy) return;
    this.warpBusy = true;
    try {
      this.warp = await api.warpSplitDisable();
      this.notify(t("warp.splitDisabled"));
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshWarp();
    } finally {
      this.warpBusy = false;
    }
  }

  async openWarpApp() {
    try {
      await api.warpOpenApp();
    } catch (e) {
      this.fail(e);
    }
  }

  async refreshDns() {
    try {
      this.dns = await api.dnsStatus();
    } catch (e) {
      this.fail(e);
    }
  }

  async refreshAi() {
    try {
      this.ai = await api.aiStatus();
    } catch (e) {
      this.fail(e);
    }
  }

  onAiProgress(payload: { done: number; total: number }) {
    this.aiProgress = payload;
  }

  async aiCheck() {
    if (this.aiChecking) return;
    if (!this.ai?.bypass_enabled) {
      this.fail(t("ai.needBypass"));
      return;
    }
    this.aiChecking = true;
    this.aiProgress = { done: 0, total: 0 };
    try {
      this.ai = await api.aiCheck();
      const s = this.ai.state;
      const working = s.services.filter((svc) => this.chosenFor(svc.serviceId) !== null).length;
      this.notify(
        working === 0 && s.services.length > 0
          ? t("ai.checkedNone")
          : t("ai.checkedDone", { working, total: s.services.length }),
      );
      await this.refresh();
    } catch (e) {
      this.fail(e);
    } finally {
      this.aiChecking = false;
      this.aiProgress = { done: 0, total: 0 };
    }
  }

  chosenFor(serviceId: string): string | null {
    const s = this.ai;
    if (!s) return null;
    const pin = this.settings?.ai_overrides?.[serviceId];
    const svc = s.state.services.find((x) => x.serviceId === serviceId);
    if (pin) {
      const r = svc?.results.find((x) => x.providerId === pin);
      return r?.ok ? pin : null;
    }
    const chosen = svc?.chosen ?? null;
    if (!chosen) return null;
    const r = svc?.results.find((x) => x.providerId === chosen);
    return r?.ok ? chosen : null;
  }

  async aiSetEnabled(enabled: boolean) {
    if (this.aiBusy) return;
    this.aiBusy = true;
    try {
      this.ai = await api.aiSetEnabled(enabled);
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshAi();
    } finally {
      this.aiBusy = false;
    }
  }

  async aiSetServices(services: string[]) {
    if (this.aiBusy || this.aiChecking) return;
    this.aiBusy = true;
    try {
      this.ai = await api.aiSetServices(services);
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshAi();
    } finally {
      this.aiBusy = false;
    }
  }

  async aiSetOverride(serviceId: string, providerId: string | null) {
    if (this.aiBusy || this.aiChecking) return;
    this.aiBusy = true;
    try {
      this.ai = await api.aiSetOverride(serviceId, providerId);
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshAi();
    } finally {
      this.aiBusy = false;
    }
  }

  async aiSetAutoCheck(enabled: boolean) {
    if (this.aiBusy) return;
    this.aiBusy = true;
    try {
      this.ai = await api.aiSetAutoCheck(enabled);
    } catch (e) {
      this.fail(e);
    } finally {
      this.aiBusy = false;
    }
  }

  async aiSetCustom(name: string, doh: string) {
    if (this.aiBusy) return;
    this.aiBusy = true;
    try {
      this.ai = await api.aiSetCustom(name, doh);
      await this.refresh();
    } catch (e) {
      this.fail(e);
      throw e;
    } finally {
      this.aiBusy = false;
    }
  }

  async aiClearCustom() {
    if (this.aiBusy) return;
    this.aiBusy = true;
    try {
      this.ai = await api.aiClearCustom();
      await this.refresh();
    } catch (e) {
      this.fail(e);
    } finally {
      this.aiBusy = false;
    }
  }

  async applyDns(provider: string, customV4: string, customV6: string, customDoh: string) {
    if (this.dnsBusy) return;
    this.dnsBusy = true;
    try {
      this.dns = await api.dnsApply(provider, customV4, customV6, customDoh);
      this.notify(t("dns.applied"));
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshDns();
    } finally {
      this.dnsBusy = false;
    }
  }

  async revertDns() {
    if (this.dnsBusy) return;
    this.dnsBusy = true;
    try {
      this.dns = await api.dnsRevert();
      this.notify(t("dns.reverted"));
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshDns();
    } finally {
      this.dnsBusy = false;
    }
  }

  async setIpv6Mode(mode: string) {
    if (this.dnsBusy) return;
    this.dnsBusy = true;
    try {
      this.dns = await api.dnsSetIpv6Mode(mode);
      this.notify(t("dns.ipv6ModeSaved"));
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshDns();
    } finally {
      this.dnsBusy = false;
    }
  }

  async applyLocalDns(localProvider: string, localDoh: string, localUpstream: string, blockAaaa: boolean) {
    if (this.dnsBusy) return;
    this.dnsBusy = true;
    try {
      this.dns = await api.dnsApplyLocal(localProvider, localDoh, localUpstream, blockAaaa);
      this.notify(t("dns.applied"));
      await this.refresh();
    } catch (e) {
      this.fail(e);
      await this.refreshDns();
    } finally {
      this.dnsBusy = false;
    }
  }

  async saveSettings(patch: Partial<Settings>) {
    const s = this.settings;
    if (!s) return;
    const next = { ...s, ...patch };
    // optimistic update; on failure we resync from the backend (see catch)
    if (this.data) this.data.settings = next;
    if (patch.language !== undefined) setLanguage(patch.language);
    try {
      const saved = await api.saveSettings(next);
      if (this.data) this.data.settings = saved;
      setLanguage(saved.language || "ru");
    } catch (e) {
      // The backend may have persisted the settings before failing on the
      // engine restart — resync from it instead of rolling back to a state
      // that no longer exists.
      await this.refresh();
      if (this.data) setLanguage(this.data.settings.language || "ru");
      this.fail(e);
    }
  }

  async applyStrategy(id: string) {
    const s = this.settings;
    if (!s) return;
    await this.guard(async () => {
      const saved = await api.setActiveStrategy(s.engine, id);
      if (this.data) this.data.settings = saved;
      await this.refresh();
      this.notify(t("store.strategyApplied"));
    });
  }

  async setOption(strategyId: string, variable: string, index: number) {
    await this.guard(async () => {
      const saved = await api.setStrategyOption(strategyId, variable, index);
      if (this.data) this.data.settings = saved;
    });
  }

  async setFlag(strategyId: string, key: string, value: boolean) {
    await this.guard(async () => {
      const saved = await api.setStrategyFlag(strategyId, key, value);
      if (this.data) this.data.settings = saved;
      await this.refreshStatus();
    });
  }

  async installComponent(id: string, force = false) {
    await this.guard(async () => {
      await api.installComponent(id, force);
      await this.refresh();
      this.notify(t("store.componentInstalled"));
    });
  }

  async updateComponent(id: string) {
    await this.installComponent(id, true);
  }

  async checkUpdates(silent = false) {
    if (this.componentsChecking) return;
    this.componentsChecking = true;
    try {
      await api.checkUpdates();
      await this.refresh();
      this.componentsCheckedAt = Date.now();
      const updates = this.data?.components.filter((c) => c.update_available) ?? [];
      if (!silent) {
        this.notify(
          updates.length
            ? t("store.updatesAvailable", { list: updates.map((u) => u.name).join(", ") })
            : t("store.allUpToDate"),
        );
      }
    } catch (e) {
      if (!silent) this.fail(e);
    } finally {
      this.componentsChecking = false;
    }
  }

  async checkAppUpdate(silent = false) {
    const repo = this.settings?.update_repo?.trim();
    if (!repo) {
      if (!silent) this.fail(t("store.needRepo"));
      return;
    }
    this.appUpdateChecking = true;
    try {
      const found = await api.appUpdateCheck();
      this.appUpdate = found;
      if (this.data) this.data.settings.last_app_update_check = Date.now();
      if (found) {
        // Background checks run periodically: only pop a toast when the
        // version is new, otherwise an available update would spam every hour.
        if (!silent || found.version !== this.notifiedUpdateVersion) {
          this.notifiedUpdateVersion = found.version;
          this.notify(t("store.appUpdateFound", { version: found.version }), 9000);
        }
      } else if (!silent) {
        this.notifiedUpdateVersion = "";
        this.notify(t("store.appUpToDate"));
      }
    } catch (e) {
      if (!silent) this.fail(e);
    } finally {
      this.appUpdateChecking = false;
    }
  }

  async installAppUpdate() {
    this.appUpdateInstalling = true;
    this.appUpdateProgress = { downloaded: 0, total: null };
    try {
      await api.appUpdateInstall();
    } catch (e) {
      this.fail(e);
      this.appUpdateInstalling = false;
    }
  }

  onAppUpdateProgress(payload: { downloaded: number; total: number | null }) {
    this.appUpdateProgress = payload;
  }

  async rollbackComponent(id: string) {
    await this.guard(async () => {
      await api.rollbackComponent(id);
      await this.refresh();
      this.notify(
        id === "zapret"
          ? t("store.rollbackZapret")
          : id === "byedpi"
            ? t("store.rollbackByedpi")
            : t("store.rollbackTgws"),
      );
    });
  }

  async toggleProxy() {
    const s = this.settings;
    if (!s) return;
    if (this.data?.proxy.running) {
      await this.stopProxy();
    } else {
      await this.startProxy();
    }
  }

  async startProxy() {
    const s = this.settings;
    if (!s) return;
    try {
      const owner = await api.portOwner(s.tgws_port);
      if (owner) {
        this.portOwner = owner;
        this.screen = "telegram";
        this.notify(t("store.portBusy", { port: s.tgws_port, name: owner.name, pid: owner.pid }));
        return;
      }
    } catch {
      /* port check is best effort */
    }
    await this.guard(async () => {
      await api.tgwsStart();
      await this.refresh();
      this.portOwner = null;
      this.notify(t("store.proxyStarted"));
    });
  }

  async stopProxy() {
    await this.guard(async () => {
      await api.tgwsStop();
      await this.refresh();
      this.notify(t("store.proxyStopped"));
    });
  }

  async refreshStatus() {
    if (!this.data) return;
    const wasEngine = this.data.engine.running;
    const wasProxy = this.data.proxy.running;
    const autoselecting =
      this.autoBusy || this.auto?.phase === "baseline" || this.auto?.phase === "testing";
    try {
      const st = await api.getStatus();
      this.data.engine = st.engine;
      this.data.proxy = st.proxy;
      // Autoselection stops the engine on purpose before each candidate.
      if (wasEngine && !st.engine.running && this.settings?.enabled && !autoselecting) {
        this.notify(t("store.engineStopped"));
      }
      if (wasProxy && !st.proxy.running && this.settings?.tgws_enabled) {
        this.notify(t("store.proxyStoppedUnexpected"));
      }
    } catch {
      /* window is closing */
    }
  }

  async checkPort() {
    const port = this.settings?.tgws_port;
    if (!port) return;
    try {
      this.portOwner = await api.portOwner(port);
    } catch {
      this.portOwner = null;
    }
  }

  isKnownProxy(name: string): boolean {
    const n = name.toLowerCase();
    return n.includes("tgws") || n.includes("tg-ws-proxy") || n.includes("tgwsproxy");
  }

  async takePortAndStart() {
    const port = this.settings?.tgws_port;
    if (!port) return;
    await this.guard(async () => {
      await api.stopPortOwner(port);
      this.portOwner = null;
      await api.tgwsStart();
      await this.refresh();
      this.notify(t("store.portTaken"));
    });
  }

  async checkProxy() {
    this.tgwsChecking = true;
    this.tgwsCheck = null;
    try {
      this.tgwsCheck = await api.tgwsCheck();
    } catch (e) {
      this.fail(e);
    } finally {
      this.tgwsChecking = false;
    }
  }

  async regenerateSecret() {
    await this.guard(async () => {
      const saved = await api.tgwsRegenerateSecret();
      if (this.data) this.data.settings = saved;
      this.notify(t("store.secretUpdated"));
    });
  }

  async refreshStore() {
    this.storeLoading = true;
    try {
      await api.storeRefresh();
      this.storeItems = await api.storeItems();
      this.notify(t("store.storeRefreshed"));
    } catch (e) {
      this.fail(e);
    } finally {
      this.storeLoading = false;
    }
  }

  async loadStore(force = false) {
    if (this.storeLoading) return;
    if (this.storeItems.length && !force) return;
    this.storeLoading = true;
    try {
      this.storeItems = await api.storeItems();
      if (!this.storeItems.length) {
        await api.storeRefresh();
        this.storeItems = await api.storeItems();
      }
    } catch (e) {
      this.fail(e);
    } finally {
      this.storeLoading = false;
    }
  }

  async importZapretgui() {
    if (this.zapretguiImporting) return;
    this.zapretguiImporting = true;
    try {
      const report = await api.zapretguiImport();
      await this.refresh();
      this.notify(
        t("strategies.zapretguiImported", {
          imported: report.imported,
          skipped: report.skipped,
        }),
        8000,
      );
    } catch (e) {
      this.fail(e);
    } finally {
      this.zapretguiImporting = false;
    }
  }

  async installStoreItem(storeId: string) {
    await this.guard(async () => {
      await api.storeInstall(storeId);
      this.storeItems = await api.storeItems();
      await this.refresh();
      this.notify(t("store.kitInstalled"));
    });
  }

  async removeStoreItem(storeId: string) {
    await this.guard(async () => {
      await api.storeRemove(storeId);
      this.storeItems = await api.storeItems();
      await this.refresh();
      this.notify(t("store.kitRemoved"));
    });
  }

  selectedTargets(): string[] {
    const s = this.settings;
    if (!s) return [];
    return this.targetsFor(s.targets);
  }

  async runDiagnostics() {
    this.diagnosticsBusy = true;
    this.serviceResults = null;
    try {
      this.serviceResults = await api.probeTargets(this.selectedTargets(), 1, 8);
      const ok = this.serviceResults.reduce((n, r) => n + r.ok, 0);
      const total = this.serviceResults.reduce((n, r) => n + r.total, 0);
      if (this.data) {
        this.data.settings.last_check = Date.now();
        this.data.settings.last_check_rate = total ? Math.round((ok / total) * 100) : 0;
      }
      this.notify(t("store.checkDone", { percent: total ? Math.round((ok / total) * 100) : 0 }));
    } catch (e) {
      this.fail(e);
    } finally {
      this.diagnosticsBusy = false;
    }
  }

  /**
   * Scan installed desktop programs, then probe only the apps whose network
   * fingerprints are known. Probing is read-only (it does not launch apps or
   * replace the active strategy) and runs with at most three app checks at a
   * time so the user's connection is not saturated.
   */
  async scanApps() {
    if (this.appsScanBusy) return;
    this.appsScanBusy = true;
    this.appResults = {};
    this.appChecking = {};
    try {
      this.installedApps = await api.scanInstalledApps();
      this.appsScanned = true;
      const s = this.settings;
      const queue = this.installedApps.filter((a) => a.targets.length > 0);
      let cursor = 0;
      const worker = async () => {
        while (cursor < queue.length) {
          const app = queue[cursor++];
          this.appChecking = { ...this.appChecking, [app.id]: true };
          try {
            const results = await api.probeTargets(
              app.targets,
              s?.autoselect_requests ?? 2,
              s?.autoselect_timeout ?? 8,
            );
            this.appResults = { ...this.appResults, [app.id]: results };
          } catch {
            // One unavailable app check must not discard the inventory or the
            // results of other apps. The row stays "Not checked" and can be
            // retried individually.
          } finally {
            const next = { ...this.appChecking };
            delete next[app.id];
            this.appChecking = next;
          }
        }
      };
      await Promise.all(
        Array.from({ length: Math.min(3, queue.length) }, () => worker()),
      );
    } catch (e) {
      this.fail(e);
    } finally {
      this.appsScanBusy = false;
    }
  }

  /** Re-probe one installed app against the current bypass state. */
  async checkApp(app: InstalledApp) {
    if (!app.targets.length || this.appChecking[app.id]) return;
    const s = this.settings;
    this.appChecking = { ...this.appChecking, [app.id]: true };
    try {
      const results = await api.probeTargets(
        app.targets,
        s?.autoselect_requests ?? 2,
        s?.autoselect_timeout ?? 8,
      );
      this.appResults = { ...this.appResults, [app.id]: results };
    } catch (e) {
      this.fail(e);
    } finally {
      const next = { ...this.appChecking };
      delete next[app.id];
      this.appChecking = next;
    }
  }

  async startAuto(scope?: AutoScope) {
    const s = this.settings;
    if (!s) return;
    this.autoBusy = true;
    this.auto = null;
    // A service tab measures only its own URLs. An empty list keeps the
    // global behaviour: the backend resolves the selected groups itself.
    this.autoScope = scope && scope.targets.length ? scope : null;
    try {
      const targets = this.autoScope?.targets ?? [];
      this.auto = await api.autoStart({
        engines: [s.engine],
        targets,
        full: s.autoselect_full,
        include_store: s.autoselect_include_store,
        requests: s.autoselect_requests,
        timeout_sec: s.autoselect_timeout,
        stop_after_perfect: s.autoselect_stop_after_perfect,
        service_id: scope?.id ?? null,
      });
    } catch (e) {
      this.fail(e);
    } finally {
      this.autoBusy = false;
      await this.refresh();
    }
  }

  targetsFor(ids: string[]): string[] {
    const groups = this.data?.target_groups ?? [];
    const grouped = groups.filter((g) => ids.includes(g.id)).flatMap((g) => g.urls);
    return [...new Set([...grouped, ...this.customTargets()])];
  }

  customTargets(): string[] {
    const out: string[] = [];
    for (const raw of (this.settings?.custom_targets ?? "").split(/\r?\n/)) {
      const line = raw.trim();
      if (!line || line.startsWith("#")) continue;
      out.push(line.startsWith("http://") || line.startsWith("https://") ? line : `https://${line}/`);
    }
    return out;
  }

  async cancelAuto() {
    try {
      await api.autoCancel();
      this.notify(t("store.autoStopping"));
    } catch (e) {
      this.fail(e);
    }
  }

  async applyAuto(candidate: Pick<CandidateResult, "engine" | "name" | "template" | "percent">) {
    await this.guard(async () => {
      await api.autoApply(candidate);
      await this.refresh();
      this.notify(t("store.bestApplied"));
      this.screen = "home";
    });
  }

  /**
   * One-click apply of a global autoselect run: the common winner plus a
   * narrow profile for every service that needs a different strategy.
   */
  async applyAutoComposite(common: ServiceChoice, services: ServiceChoice[]) {
    const dedicated = services.filter((s) => s.dedicated && s.percent > 0);
    if (!dedicated.length) {
      const s = this.settings;
      if (!s) return;
      await this.applyAuto({
        engine: s.engine,
        name: common.strategy_name,
        template: common.template,
        percent: common.percent,
      });
      return;
    }
    await this.guard(async () => {
      const saved = await api.autoApplyComposite({
        base_template: common.template,
        base_percent: common.percent,
        services: dedicated.map((s) => ({
          id: s.id,
          name: s.name,
          template: s.template,
          percent: s.percent,
          domains: s.domains,
        })),
      });
      await this.refresh();
      this.notify(t("store.splitApplied", { name: saved.name }));
      this.autoScope = null;
      this.bypassTab = "services";
      this.screen = "bypass";
    });
  }

  /** Keep the working global strategy and add the winner for one service. */
  async composeAuto(candidate: Pick<CandidateResult, "engine" | "name" | "template" | "percent">) {
    const scope = this.autoScope;
    const s = this.settings;
    if (!scope || !s) {
      await this.applyAuto(candidate);
      return;
    }
    const baseId = s.active[s.engine] || s.active.zapret2 || "";
    if (!baseId) {
      this.notify(t("store.noBaseStrategy"));
      await this.applyAuto(candidate);
      return;
    }
    await this.guard(async () => {
      const saved = await api.composeService({
        base_id: baseId,
        service_id: scope.id,
        service_name: scope.label,
        service_template: candidate.template,
        domains: scope.domains,
        percent: candidate.percent,
      });
      await this.refresh();
      this.notify(t("store.compositeApplied", { name: saved.name }));
      this.bypassTab = scope.returnTab ?? "services";
      this.screen = "bypass";
    });
  }

  async loadCatalog() {
    try {
      this.catalogList = await api.catalog(this.catalogEngine, this.catalogFull);
    } catch (e) {
      this.fail(e);
    }
  }

  onProgress(p: Progress) {
    this.progress = { ...this.progress, [p.id]: p };
    if (p.percent >= 100) {
      window.setTimeout(() => {
        const next = { ...this.progress };
        delete next[p.id];
        this.progress = next;
      }, 2500);
    }
  }

  onAuto(state: AutoState) {
    this.auto = state;
  }

  async loadLogs(name: string, lines = 400): Promise<string[]> {
    try {
      return await api.readLog(name, lines);
    } catch (e) {
      this.fail(e);
      return [];
    }
  }

  // ---- Doctor / lists / watchdog

  async runDoctor() {
    this.doctorBusy = true;
    try {
      this.doctorReport = await api.doctorRun();
    } catch (e) {
      this.fail(e);
    } finally {
      this.doctorBusy = false;
    }
  }

  async exportDoctor() {
    this.doctorExporting = true;
    try {
      const path = await api.doctorExport();
      this.notify(t("store.doctorSaved", { path }));
      return path;
    } catch (e) {
      this.fail(e);
      return null;
    } finally {
      this.doctorExporting = false;
    }
  }

  async updateLists() {
    this.listsBusy = true;
    try {
      const report = await api.listsUpdateNow();
      this.notify(t("store.listsUpdated", { count: report.domains }));
      await this.refresh();
    } catch (e) {
      this.fail(e);
    } finally {
      this.listsBusy = false;
    }
  }

  async loadListsStatus() {
    try {
      this.listsStatus = await api.listsStatus();
    } catch {
      /* older backend or transient failure */
    }
  }

  async loadListCheckReport() {
    try {
      this.listCheckReport = await api.hostlistCheckLoad();
    } catch {
      this.listCheckReport = null;
    }
  }

  async startListCheck(limit: number | null, includeExcluded = true) {
    if (this.listCheckBusy) return;
    this.listCheckBusy = true;
    this.listCheckReport = null;
    this.listCheck = {
      checked: 0,
      total: 0,
      failed: 0,
      dns_failed: 0,
      skipped_excluded: 0,
      cancelled: false,
    };
    try {
      const report = await api.hostlistCheckStart({
        limit,
        timeout_sec: 5,
        include_excluded: includeExcluded,
      });
      this.listCheckReport = report;
      this.notify(
        report.cancelled
          ? t("store.listCheckCancelled")
          : t("store.listCheckDone", { failed: report.failed }),
      );
    } catch (e) {
      this.fail(e);
    } finally {
      this.listCheckBusy = false;
      this.listCheck = null;
      await this.loadListsStatus();
    }
  }

  async cancelListCheck() {
    try {
      await api.hostlistCheckCancel();
      this.notify(t("store.listCheckStopping"));
    } catch (e) {
      this.fail(e);
    }
  }

  async addFailureService(failure: HostFailure) {
    const s = this.settings;
    if (!s) return;
    const domain = failure.domain.trim().toLowerCase();
    if (!domain) return;
    if (s.custom_services.some((c) => c.domains.includes(domain))) {
      this.notify(t("store.failureServiceExists", { name: domain }));
      return;
    }
    await this.saveSettings({
      custom_services: [
        ...s.custom_services,
        {
          id: `site-${Date.now().toString(36)}`,
          name: domain,
          url: `https://${domain}/`,
          targets: [`https://${domain}/`],
          domains: [domain],
          created_at: Date.now(),
        },
      ],
    });
    this.notify(t("store.failureServiceAdded", { name: domain }));
  }

  async watchdogCheckNow() {
    this.watchdogBusy = true;
    try {
      const report = await api.watchdogCheckNow();
      this.notify(
        report.checked
          ? report.healthy
            ? t("store.watchdogOk", { percent: report.percent })
            : t("store.watchdogProblem", { detail: report.detail })
          : t("store.watchdogSkipped"),
      );
      await this.refresh();
    } catch (e) {
      this.fail(e);
    } finally {
      this.watchdogBusy = false;
    }
  }

  onWatchdog(report: WatchdogReport) {
    if (report.checked && !report.healthy) {
      this.notify(t("store.watchdogDegraded", { percent: report.percent }));
    }
    void this.refresh();
  }

  onWatchdogFixed(payload: { name: string; percent: number }) {
    this.notify(t("store.watchdogFixed", { name: payload.name, percent: payload.percent }));
    void this.refresh();
  }

  onWatchdogFailed() {
    this.notify(t("store.watchdogFailed"));
    void this.refresh();
  }

  onWatchdogRolledBack(payload: { name: string }) {
    this.notify(t("store.watchdogRolledBack", { name: payload.name }));
    void this.refresh();
  }

  onListsUpdated(report: ListsReport) {
    this.notify(t("store.listsUpdated", { count: report.domains }));
    void this.refresh();
    void this.loadListsStatus();
  }

  onListCheckProgress(progress: HostlistCheckProgress) {
    this.listCheck = progress;
  }

  onListCheckDone(report: HostlistCheckReport) {
    this.listCheckReport = report;
    this.listCheckBusy = false;
    this.listCheck = null;
  }
}

export const store = new Store();
