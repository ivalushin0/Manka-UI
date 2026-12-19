import { invoke } from "@tauri-apps/api/core";
import type {
  AiStatusDto,
  AppData,
  AppUpdateInfo,
  AutoRequest,
  AutoState,
  CandidateResult,
  ComponentStatus,
  DiscoveredSite,
  DnsStatus,
  DoctorReport,
  Engine,
  HostlistCheckReport,
  ListsReport,
  ListsStatus,
  LogInfo,
  Progress,
  Settings,
  SetupFetchReport,
  SiteResult,
  StatusDto,
  StoreItem,
  Strategy,
  TgwsCheck,
  PortOwner,
  WarpStatus,
  WatchdogReport,
  ZapretguiReport,
} from "./types";

export const api = {
  getState: () => invoke<AppData>("get_state"),
  getStatus: () => invoke<StatusDto>("get_status"),
  portOwner: (port: number) => invoke<PortOwner | null>("port_owner", { port }),
  stopPortOwner: (port: number) => invoke<string>("stop_port_owner", { port }),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  setEnabled: (enabled: boolean) => invoke("set_enabled", { enabled }),
  engineStart: () => invoke("engine_start"),
  engineStop: () => invoke("engine_stop"),
  setActiveStrategy: (engine: Engine, id: string) =>
    invoke<Settings>("set_active_strategy", { engine, id }),
  setStrategyOption: (strategyId: string, variable: string, index: number) =>
    invoke<Settings>("set_strategy_option", { strategyId, variable, index }),
  setStrategyFlag: (strategyId: string, key: string, value: boolean) =>
    invoke<Settings>("set_strategy_flag", { strategyId, key, value }),
  catalog: (engine: Engine, full: boolean) => invoke<Strategy[]>("catalog", { engine, full }),
  installComponent: (id: string, force = false) =>
    invoke<ComponentStatus>("install_component", { id, force }),
  checkUpdates: () => invoke<ComponentStatus[]>("check_updates"),
  rollbackComponent: (id: string) => invoke<ComponentStatus>("rollback_component", { id }),
  tgwsStart: () => invoke("tgws_start"),
  tgwsStop: () => invoke("tgws_stop"),
  tgwsCheck: () => invoke<TgwsCheck>("tgws_check"),
  tgwsRegenerateSecret: () => invoke<Settings>("tgws_regenerate_secret"),
  warpStatus: () => invoke<WarpStatus>("warp_status"),
  warpConnect: () => invoke<WarpStatus>("warp_connect"),
  warpDisconnect: () => invoke<WarpStatus>("warp_disconnect"),
  warpSetMode: (mode: string) => invoke<WarpStatus>("warp_set_mode", { mode }),
  warpOpenApp: () => invoke("warp_open_app"),
  warpSplitApply: (services: string[], customHosts: string[]) =>
    invoke<WarpStatus>("warp_split_apply", { services, customHosts }),
  warpSplitDisable: () => invoke<WarpStatus>("warp_split_disable"),
  dnsStatus: () => invoke<DnsStatus>("dns_status"),
  dnsApply: (provider: string, customV4: string, customV6: string, customDoh: string) =>
    invoke<DnsStatus>("dns_apply", { provider, customV4, customV6, customDoh }),
  dnsRevert: () => invoke<DnsStatus>("dns_revert"),
  dnsSetIpv6Mode: (mode: string) =>
    invoke<DnsStatus>("dns_set_ipv6_mode", { mode }),
  dnsApplyLocal: (localProvider: string, localDoh: string, localUpstream: string, blockAaaa: boolean) =>
    invoke<DnsStatus>("dns_apply_local", { localProvider, localDoh, localUpstream, blockAaaa }),
  hostsLoad: () => invoke<string>("hosts_load"),
  hostsSave: (text: string) => invoke("hosts_save", { text }),
  aiStatus: () => invoke<AiStatusDto>("ai_status"),
  aiCheck: () => invoke<AiStatusDto>("ai_check"),
  aiSetEnabled: (enabled: boolean) => invoke<AiStatusDto>("ai_set_enabled", { enabled }),
  aiSetServices: (services: string[]) => invoke<AiStatusDto>("ai_set_services", { services }),
  aiSetOverride: (serviceId: string, providerId: string | null) =>
    invoke<AiStatusDto>("ai_set_override", { serviceId, providerId }),
  aiSetAutoCheck: (enabled: boolean) => invoke<AiStatusDto>("ai_set_auto_check", { enabled }),
  aiSetCustom: (name: string, doh: string) => invoke<AiStatusDto>("ai_set_custom", { name, doh }),
  aiClearCustom: () => invoke<AiStatusDto>("ai_clear_custom"),
  ipsetGet: () => invoke<string>("ipset_get"),
  ipsetSave: (text: string) => invoke<number>("ipset_save", { text }),
  ipsetBuild: (kind: string) => invoke<string>("ipset_build", { kind }),
  trafficSnapshot: () => invoke<import("./types").TrafficSnapshot>("traffic_snapshot"),
  runningApps: () => invoke<import("./types").RunningApp[]>("running_apps"),
  scanInstalledApps: () => invoke<import("./types").InstalledApp[]>("scan_installed_apps"),
  storeRefresh: () => invoke<number>("store_refresh"),
  storeItems: () => invoke<StoreItem[]>("store_items"),
  storeInstall: (storeId: string) => invoke<string>("store_install", { storeId }),
  storeRemove: (storeId: string) => invoke("store_remove", { storeId }),
  zapretguiImport: () => invoke<ZapretguiReport>("zapretgui_import"),
  probeTargets: (targets: string[], requests: number, timeoutSec: number) =>
    invoke<SiteResult[]>("probe_targets", { targets, requests, timeoutSec }),
  discoverSite: (url: string, timeoutSec = 10) =>
    invoke<DiscoveredSite>("discover_site", { url, timeoutSec }),
  autoStart: (request: AutoRequest) => invoke<AutoState>("auto_start", { request }),
  autoCancel: () => invoke("auto_cancel"),
  autoApply: (candidate: Pick<CandidateResult, "engine" | "name" | "template" | "percent">) =>
    invoke<Strategy>("auto_apply", { candidate }),
  autoApplyComposite: (selection: {
    base_template: string;
    base_percent: number;
    services: {
      id: string;
      name: string;
      template: string;
      percent: number;
      domains: string[];
    }[];
  }) => invoke<Strategy>("auto_apply_composite", { selection }),
  composeService: (request: {
    base_id: string;
    service_id: string;
    service_name: string;
    service_template: string;
    domains: string[];
    percent: number;
  }) => invoke<Strategy>("compose_service_strategy", { request }),
  getHistory: () => invoke("get_history"),
  readLog: (name: string, lines: number) => invoke<string[]>("read_log", { name, lines }),
  logInfo: (name: string) => invoke<LogInfo>("log_info", { name }),
  clearLog: (name: string) => invoke("clear_log", { name }),
  isElevated: () => invoke<boolean>("is_elevated"),
  relaunchElevated: () => invoke("relaunch_elevated"),
  killOrphans: () => invoke<number>("kill_orphans"),
  emergencyStop: () => invoke<string>("emergency_stop"),
  fullUninstall: () => invoke("full_uninstall"),
  scanEnvironment: () => invoke<import("./types").ScanResult>("scan_environment"),
  killConflicting: (pid: number) => invoke("kill_conflicting", { pid }),
  openAntivirus: () => invoke("open_antivirus"),
  openUrl: (url: string) => invoke("open_url", { url }),
  showMain: (screen?: string) => invoke("show_main", { screen: screen ?? null }),
  quitApp: () => invoke("quit_app"),
  appUpdateCheck: () => invoke<AppUpdateInfo | null>("app_update_check"),
  appUpdateInstall: () => invoke("app_update_install"),
  openDataDir: () => invoke("open_data_dir"),
  openLogsDir: () => invoke("open_logs_dir"),
  setAutostart: (enabled: boolean) => invoke("set_autostart", { enabled }),
  deleteStrategy: (id: string) => invoke("delete_strategy", { id }),
  restoreKnownGood: () => invoke<Settings>("restore_known_good"),
  listsUpdateNow: () => invoke<ListsReport>("lists_update_now"),
  setupFetchAll: () => invoke<SetupFetchReport>("setup_fetch_all"),
  listsStatus: () => invoke<ListsStatus>("lists_status"),
  hostlistCheckStart: (request: {
    limit: number | null;
    timeout_sec: number;
    include_excluded: boolean;
  }) => invoke<HostlistCheckReport>("hostlist_check_start", { request }),
  hostlistCheckCancel: () => invoke("hostlist_check_cancel"),
  hostlistCheckLoad: () => invoke<HostlistCheckReport>("hostlist_check_load"),
  openListsDir: () => invoke("open_lists_dir"),
  doctorRun: () => invoke<DoctorReport>("doctor_run"),
  doctorExport: () => invoke<string>("doctor_export"),
  watchdogCheckNow: () => invoke<WatchdogReport>("watchdog_check_now"),
};

export type ProgressEvent = Progress;
