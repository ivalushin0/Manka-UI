export type Engine = "zapret2" | "zapret" | "byedpi";
export type Source = "builtin" | "store" | "user" | "auto" | "catalog" | "external" | "zapretgui";

export interface StrategyOption {
  variable: string;
  title: string;
  default_value: string;
  values: string[];
}

export interface StrategyFlag {
  key: string;
  title: string;
  default: boolean;
}

export interface Strategy {
  id: string;
  engine: Engine;
  name: string;
  source: Source;
  template: string;
  description?: string | null;
  kit_id?: string | null;
  variables: Record<string, string>;
  options: StrategyOption[];
  flags: StrategyFlag[];
  tcp_ports?: string | null;
  udp_ports?: string | null;
  game_filter: boolean;
  tags: string[];
  score?: number | null;
  created_at: number;
}

export interface NetworkProfile {
  label: string;
  engine: string;
  strategy_id: string;
  strategy_name: string;
  percent: number;
  updated_at: number;
}

export interface AppRule {
  path: string;
  name: string;
  enabled: boolean;
}

/** A site the user added for targeted autoselection. */
export interface CustomService {
  id: string;
  name: string;
  url: string;
  targets: string[];
  domains: string[];
  created_at: number;
}

/** Composite profile assigned to one service tab. */
export interface ServiceProfile {
  strategy_id: string;
  strategy_name: string;
  percent: number;
  updated_at: number;
}

export interface Settings {
  enabled: boolean;
  engine: Engine;
  active: Record<string, string>;
  option_value: Record<string, number>;
  flag_value: Record<string, boolean>;
  fake_sni: string;
  block_quic: boolean;
  discord_voice: boolean;
  meta_pac_enabled: boolean;
  meta_pac_whatsapp: boolean;
  meta_pac_instagram: boolean;
  game_filter_mode: "off" | "tcp" | "udp" | "all";
  game_filter_tcp: string;
  game_filter_udp: string;
  ipset_enabled: boolean;
  app_rules_enabled: boolean;
  app_rules: AppRule[];
  autostart: boolean;
  start_minimized: boolean;
  /** "list" — по списку доменов; "all" — весь TLS/HTTP-трафик */
  bypass_scope: string;
  tgws_enabled: boolean;
  tgws_port: number;
  tgws_secret: string;
  tgws_pool_size: number;
  tgws_buf_kb: number;
  tgws_cloudflare: boolean;
  tgws_dc_ips: string;
  tgws_extra: string;
  warp_split_enabled: boolean;
  warp_split_services: string[];
  warp_split_custom_hosts: string[];
  warp_split_managed_hosts: string[];
  warp_split_managed_ips: string[];
  warp_split_voice_ips: string[];
  dns_provider: string;
  dns_custom_v4: string;
  dns_custom_v6: string;
  dns_custom_doh: string;
  dns_backup: DnsBackup | null;
  dns_local_enabled: boolean;
  dns_local_provider: string;
  dns_local_doh_url: string;
  dns_local_upstream: string;
  dns_local_block_aaaa: boolean;
  ipv6_mode: string;
  ipv6_backup: number | null;
  targets: string[];
  custom_targets: string;
  custom_services: CustomService[];
  autoselect_full: boolean;
  autoselect_include_store: boolean;
  autoselect_requests: number;
  autoselect_timeout: number;
  autoselect_stop_after_perfect: number;
  /** @deprecated targets now drives both autoselect and the watchdog */
  autoselect_targets: string[];
  /** Settings schema for one-time migrations. */
  settings_version?: number;
  last_check: number;
  last_check_rate: number;

  /** Key of the current network (adapter|gateway|mac). */
  network_key: string;
  /** Strategy verified on each network, so home/office do not share one. */
  network_profiles: Record<string, NetworkProfile>;
  /** Service tab id -> composite profile assigned to it. */
  service_profiles: Record<string, ServiceProfile>;

  watchdog_enabled: boolean;
  watchdog_interval_min: number;
  watchdog_auto_fix: boolean;
  last_watchdog_check: number;
  /** Сколько проверок подряд показали деградацию */
  watchdog_fail_streak: number;
  /** Когда последний раз запускалась авто-починка */
  last_watchdog_fix: number;
  /** Момент контрольной проверки после авто-починки (0 — нет) */
  watchdog_recheck_at: number;
  /** Стратегия для отката, если новая не пройдёт проверку */
  watchdog_prev_strategy: string;
  /** Стратегия, применённая авто-починкой */
  watchdog_applied_strategy: string;
  /** Последняя стратегия, подтверждённая проверкой сторожа */
  last_known_good: string;

  lists_auto_update: boolean;
  lists_update_interval_hours: number;
  /** Свои источники списков доменов, по одному URL на строку */
  lists_sources: string;
  last_lists_update: number;
  update_interval_hours: number;
  last_update_check: number;
  update_repo: string;
  auto_update_check: boolean;
  app_update_interval_hours: number;
  last_app_update_check: number;
  debug_logs: boolean;
  language: string;
  theme: string;
  close_to_tray: boolean;
  /** false — показывается мастер первоначальной настройки */
  setup_completed: boolean;
}

/** Находка сканера окружения (чужие обходы и их остатки) */
export interface ConflictItem {
  id: string;
  kind: string;
  title: string;
  detail: string;
  severity: string;
  pid: number | null;
}

export interface ScanResult {
  conflicts: ConflictItem[];
  /** Антивирус, которому нужны исключения до установки компонентов */
  antivirus: string | null;
}

export interface ProcessStatus {
  running: boolean;
  pid?: number | null;
  uptime_sec: number;
  engine?: string | null;
  detail?: string | null;
}

export interface ComponentStatus {
  id: string;
  name: string;
  kind: string;
  installed: boolean;
  version?: string | null;
  latest?: string | null;
  update_available: boolean;
  path?: string | null;
  note?: string | null;
}

export interface SiteResult {
  url: string;
  ok: number;
  total: number;
  avg_ms: number;
  status?: number | null;
  bytes: number;
  error?: string | null;
}

export interface CandidateResult {
  strategy_id: string;
  name: string;
  engine: Engine;
  source: Source;
  template: string;
  percent: number;
  ok: number;
  total: number;
  avg_ms: number;
  sites: SiteResult[];
  start_error?: string | null;
  /** YouTube main + API answered (playback actually works). */
  critical_ok?: boolean;
  /** Ordinary internet still works with this strategy. */
  control_ok?: boolean;
}

export interface ServiceChoice {
  id: string;
  name: string;
  strategy_id: string;
  strategy_name: string;
  template: string;
  percent: number;
  ok: number;
  total: number;
  dedicated: boolean;
  domains: string[];
}

export interface AutoState {
  phase: string;
  engines: Engine[];
  current: number;
  total: number;
  current_name: string;
  current_engine?: Engine | null;
  targets: string[];
  baseline: SiteResult[];
  results: CandidateResult[];
  error?: string | null;
  /** Set for a service-scoped run. */
  scope_id?: string | null;
  /** Global run: the strategy chosen for everything without a profile. */
  common?: ServiceChoice | null;
  /** Global run: one row per tested service, `dedicated` marks its own profile. */
  services: ServiceChoice[];
}

export interface SavedResult {
  name: string;
  template: string;
  strategy_id: string;
  engine: string;
  percent: number;
  ok: number;
  total: number;
  avg_ms: number;
  sites: SiteResult[];
  start_error?: string | null;
}

export interface HistoryRun {
  id: string;
  time: number;
  engine?: string | null;
  targets: string[];
  baseline_ok: number;
  baseline_total: number;
  baseline?: SiteResult[];
  tested: number;
  results: SavedResult[];
}

export interface TargetGroup {
  id: string;
  title: string;
  urls: string[];
  domains: string[];
}

export interface KitInfo {
  id: string;
  name: string;
  version: string;
}

/** Процесс обхода, не управляемый этой копией Manka (сирота после краша/выхода) */
export interface OrphanProcess {
  pid: number;
  name: string;
  path: string;
}

export interface AppData {
  version: string;
  data_dir: string;
  elevated: boolean;
  settings: Settings;
  strategies: Strategy[];
  engine: ProcessStatus;
  proxy: ProcessStatus;
  components: ComponentStatus[];
  target_groups: TargetGroup[];
  kits: KitInfo[];
  history: HistoryRun[];
  orphans: OrphanProcess[];
  /** Причина последней неудачной попытки запуска движка (null — всё ок) */
  engine_error: string | null;
  /** Telegram Desktop найден в системе */
  telegram_installed: boolean;
  /** Официальный Cloudflare WARP установлен */
  warp_installed: boolean;
  service_active: boolean;
}

export interface StoreItem {
  store_id: string;
  category: string;
  kind: string;
  name: string;
  short_name: string;
  developer: string;
  description: string;
  warning?: string | null;
  version_control: string;
  link: string;
  preferred_file?: string | null;
  installed_version?: string | null;
}

export interface Progress {
  id: string;
  stage: string;
  downloaded: number;
  total: number;
  percent: number;
}

export interface StatusDto {
  engine: ProcessStatus;
  proxy: ProcessStatus;
}

export interface PortOwner {
  pid: number;
  name: string;
}

export interface AutoRequest {
  engines: Engine[];
  targets: string[];
  full: boolean;
  include_store: boolean;
  requests: number;
  timeout_sec: number;
  stop_after_perfect: number;
  /** None = global run with a service split; set for a scoped service run. */
  service_id?: string | null;
}

export interface DiscoveredSite {
  url: string;
  title: string;
  hosts: string[];
  targets: string[];
  domains: string[];
  partial: boolean;
}

export interface AutoScope {
  /** Target group id or `custom:<id>`. */
  id: string;
  label: string;
  targets: string[];
  domains: string[];
}

export interface ListsStatus {
  hostlist: number;
  effective: number;
  exclude: number;
  scope: string;
  last_update: number;
  hostlist_path: string;
  exclude_path: string;
  effective_path: string;
}

export interface HostFailure {
  domain: string;
  error: string;
  /** dns | timeout | tls | connect | network */
  kind: string;
}

export interface HostlistCheckProgress {
  checked: number;
  total: number;
  failed: number;
  dns_failed: number;
  skipped_excluded: number;
  cancelled: boolean;
}

export interface HostlistCheckReport {
  started_at: number;
  finished_at: number;
  total: number;
  checked: number;
  failed: number;
  dns_failed: number;
  skipped_excluded: number;
  cancelled: boolean;
  failures: HostFailure[];
}

export interface TgwsCheck {
  ok: boolean;
  output: string;
}

export interface RunningApp {
  name: string;
  path: string;
}

export interface ProcessTraffic {
  pid: number;
  name: string;
  path: string;
  down_bps: number;
  up_bps: number;
  total_down: number;
  total_up: number;
}

export interface TrafficSnapshot {
  at: number;
  download_bps: number;
  upload_bps: number;
  total_down: number;
  total_up: number;
  processes: ProcessTraffic[];
}

export interface WarpStatus {
  installed: boolean;
  connected: boolean;
  mode: string;
  proxy_port?: number | null;
  version?: string | null;
  detail?: string | null;
  split_mode: string;
  split_hosts: string[];
  split_ips: string[];
  split_errors: string[];
}

export interface DohTemplate {
  server: string;
  template: string;
}

export interface DnsBackup {
  adapter: string;
  guid: string;
  v4_static: string[];
  v6_static: string[];
  saved_at: number;
}

export interface ResolverStatus {
  running: boolean;
  bound: string[];
  error: string | null;
  doh: boolean;
  hosts_error: string | null;
}

export interface DnsStatus {
  adapter: string;
  guid: string;
  servers_v4: string[];
  servers_v6: string[];
  static_v4: boolean;
  static_v6: boolean;
  provider: string;
  custom_v4: string;
  custom_v6: string;
  custom_doh: string;
  doh_templates: DohTemplate[];
  applied: boolean;
  backup: DnsBackup | null;
  ipv6_mode: string;
  ipv6_managed: boolean;
  disabled_components: number | null;
  local_provider: string;
  local_doh_url: string;
  local_upstream: string;
  local_block_aaaa: boolean;
  resolver: ResolverStatus | null;
}

export interface LogInfo {
  exists: boolean;
  size: number;
  modified: number;
}

export interface AppUpdateInfo {
  current_version: string;
  version: string;
  notes?: string | null;
  date?: string | null;
  download_url: string;
  releases_url: string;
}

export interface DoctorCheck {
  id: string;
  title: string;
  status: "ok" | "warn" | "fail";
  detail: string;
}

export interface DoctorReport {
  checks: DoctorCheck[];
  generated_at: number;
  ok: number;
  warn: number;
  fail: number;
}

export interface ListsReport {
  sources_ok: number;
  sources_failed: number;
  domains: number;
  errors: string[];
  updated_at: number;
}

export interface KitOutcome {
  store_id: string;
  name: string;
  ok: boolean;
  error?: string | null;
}

export interface SetupFetchReport {
  domains: number;
  lists_ok: boolean;
  lists_errors: string[];
  store_index_ok: boolean;
  store_error?: string | null;
  kits_ok: number;
  kits_failed: number;
  kits: KitOutcome[];
}

export interface WatchdogReport {
  checked: boolean;
  healthy: boolean;
  percent: number;
  detail: string;
  checked_at: number;
}
