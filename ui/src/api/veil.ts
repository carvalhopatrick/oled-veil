import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export interface RectI {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface AutoDimProfile {
  dim_percent: number;
  desktop_sec: number;
  normal_game_sec: number;
  comp_game_sec: number;
  movie_paused_sec: number;
}

export interface AutoDimConfig {
  enabled: boolean;
  wake_all_together: boolean;
  click_only_wake: boolean;
  gentle_pre_dim_enabled: boolean;
  gentle_pre_dim_ratio: number;
  gentle_pre_dim_lead_sec: number;
  fade_in_ms: number;
  wake_fade_ms: number;
  separate_hdr_settings: boolean;
  ignore_keep_awake: boolean;
  sdr: AutoDimProfile;
  hdr: AutoDimProfile;
}

export interface BrowserOverride {
  height_px: number;
  feather_px: number;
  left_px: number;
  right_px: number;
}

export interface BrowserConfig {
  enabled: boolean;
  delay_sec: number;
  dim_percent: number;
  fade_in_ms: number;
  only_when_maximized: boolean;
  dim_sidebars: boolean;
  auto_detect_sidebars: boolean;
  fallback_height_px: number;
  force_fallback_height: boolean;
  default_feather_px: number;
  overrides: Record<string, BrowserOverride>;
}

export interface TaskbarConfig {
  dim_enabled: boolean;
  style: 'darken' | 'transparent';
  dim_percent: number;
  undim_on_hover: boolean;
  auto_hide: boolean;
}

export interface ExpandPx {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export interface ZoneItem {
  id: string;
  name: string;
  enabled: boolean;
  shape: 'rect' | 'circle';
  x: number;
  y: number;
  w: number;
  h: number;
  pinned: boolean;
  pin_left: number;
  pin_top: number;
  pin_right: number;
  pin_bottom: number;
  expand_px: ExpandPx;
  invert: boolean;
  undim_on_hover: boolean;
  hover_return_delay_sec: number;
}

export interface ZoneAppConfig {
  exe: string;
  enabled: boolean;
  dim_percent: number;
  fade_ms: number;
  items: ZoneItem[];
}

export interface ZonesConfig {
  enabled: boolean;
  default_dim_percent: number;
  default_fade_ms: number;
  apps: ZoneAppConfig[];
}

export type LongIdleMethod = 'ddc_ci' | 'windows_sleep' | 'blackout';

export interface OledCareConfig {
  hide_desktop_icons: boolean;
  hide_cursor: boolean;
  desktop_cursor_idle_sec: number;
  long_idle_off_enabled: boolean;
  long_idle_off_min: number;
  long_idle_off_method: LongIdleMethod;
  pixel_refresh_enabled: boolean;
  pixel_refresh_days: number;
  pixel_refresh_hours: number;
  pixel_refresh_minutes: number;
}

export interface RulesConfig {
  never_dim_exes: string[];
  comp_game_exes: string[];
  normal_game_exes: string[];
  extra_browser_exes: string[];
}

export interface AppPreset {
  id: string;
  name: string;
  enabled: boolean;
  exes: string[];
  foreground_only: boolean;
  never_dim: boolean;
  auto_hide_taskbar: boolean;
  idle_timeout_sec: number;
  dim_percent: number;
  desktop_icon_delay_sec: number;
  hdr_mode: 'unchanged' | 'on' | 'off';
  image_monitor_id: string | null;
  sdr_image_profile_id: string | null;
  hdr_image_profile_id: string | null;
}

export interface HotkeysConfig {
  open_settings: string;
  toggle_manual_dim: string;
  toggle_manual_blackout: string;
  toggle_pause: string;
  peek_undim: string;
  toggle_hdr: string;
  toggle_browser_dim: string;
  toggle_taskbar_dim: string;
  emergency_restore_cursor: string;
  toggle_monitor_hdr: string;
  toggle_monitor_hdr_id: string | null;
}

export interface SystemConfig {
  start_with_windows: boolean;
  hide_tray_icon: boolean;
  debug_logging: boolean;
  notify_updates: boolean;
}

export type ImageProfileMode = 'sdr' | 'hdr';
export type MidtoneBoost = 'off' | 'low' | 'high';

export interface ImageAdjustmentProfile {
  id: string;
  name: string;
  mode: ImageProfileMode;
  hdr_s_curve: boolean;
  midtone_boost: MidtoneBoost;
  shadow_lift: number;
  min_nits_override: number | null;
  max_nits_override: number | null;
}

export interface MonitorImageSettings {
  show_in_tray: boolean;
  applied_sdr_profile_id: string | null;
  applied_hdr_profile_id: string | null;
  applied_sdr_active: boolean;
  applied_hdr_active: boolean;
}

export interface ImageAdjustmentsConfig {
  profiles: ImageAdjustmentProfile[];
  per_monitor: Record<string, MonitorImageSettings>;
}

export interface MonitorColorInfo {
  monitor_id: string;
  current_sdr_profile: string | null;
  current_hdr_profile: string | null;
  detected_min_nits: number;
  detected_max_nits: number;
  oled_veil_sdr_active: boolean;
  oled_veil_hdr_active: boolean;
  has_sdr_backup: boolean;
  has_hdr_backup: boolean;
  previous_sdr_profile: string | null;
  previous_hdr_profile: string | null;
}

export interface AppConfig {
  schema_version: number;
  monitors: {
    protected_ids: string[];
    known_names: Record<string, string>;
  };
  auto_dim: AutoDimConfig;
  browser: BrowserConfig;
  taskbar: TaskbarConfig;
  zones: ZonesConfig;
  oled_care: OledCareConfig;
  rules: RulesConfig;
  presets: AppPreset[];
  image_adjustments: ImageAdjustmentsConfig;
  hotkeys: HotkeysConfig;
  system: SystemConfig;
}

export interface MonitorLiveStatus {
  id: string;
  friendly_name: string;
  gdi_name: string;
  rect: RectI;
  dpi_scale: number;
  refresh_hz: number;
  is_primary: boolean;
  hdr_supported: boolean;
  hdr_enabled: boolean;
  protected: boolean;
  connected: boolean;
  context: 'comp_game' | 'normal_game' | 'movie_playing' | 'movie_paused' | 'desktop';
  phase: 'active' | 'pre_dim' | 'dimmed' | 'manual_dim' | 'manual_blackout';
  idle_sec: number;
  timeout_sec: number;
  current_dim_percent: number;
}

export type UpdateCheckState = 'idle' | 'checking' | 'up_to_date' | 'update_available' | 'error';

export interface UpdateStatus {
  state: UpdateCheckState;
  current_version: string;
  build_date: string;
  latest_version: string | null;
  latest_tag: string | null;
  latest_published_at: string | null;
  latest_url: string | null;
  is_prerelease: boolean;
  error: string | null;
}

export interface LiveSnapshot {
  monitors: MonitorLiveStatus[];
  paused: boolean;
  manual_dim: boolean;
  manual_blackout: boolean;
  peek_active: boolean;
  active_preset_id: string | null;
  active_preset_name: string | null;
  pinned_preset_id: string;
  pixel_refresh_status: 'normal' | 'warning' | 'overdue';
  pixel_refresh_percent: number;
  pixel_refresh_elapsed: string;
  pixel_refresh_target: string;
  any_hdr_supported: boolean;
  update_status: UpdateStatus;
}

export interface RunningAppInfo {
  exe: string;
  title: string;
  pid: number;
}

export const api = {
  getConfig: () => invoke<AppConfig>('get_config'),
  updateConfig: (patch: AppConfig) => invoke<void>('update_config', { patch }),
  getLiveSnapshot: () => invoke<LiveSnapshot>('get_live_snapshot'),
  listRunningApps: () => invoke<RunningAppInfo[]>('list_running_apps_cmd'),
  togglePause: () => invoke<void>('action_toggle_pause'),
  manualDim: (enable: boolean) => invoke<void>('action_manual_dim', { enable }),
  manualBlackout: (enable: boolean) => invoke<void>('action_manual_blackout', { enable }),
  toggleHdr: () => invoke<void>('action_toggle_hdr'),
  toggleMonitorHdr: (monitorId: string) =>
    invoke<void>('action_toggle_monitor_hdr', { monitorId }),
  pinPreset: (presetId: string | null) => invoke<void>('action_pin_preset', { presetId }),
  markPixelRefreshed: () => invoke<void>('action_mark_pixel_refreshed'),
  testAutoDim: () => invoke<void>('action_test_auto_dim'),
  testBrowserDim: () => invoke<void>('action_test_browser_dim'),
  testLongIdle: () => invoke<void>('action_test_long_idle'),
  testPixelRefresh: () => invoke<void>('action_test_pixel_refresh'),
  launchZoneEditor: () => invoke<void>('action_launch_zone_editor'),
  identifyMonitors: () => invoke<void>('action_identify_monitors'),
  restoreEmergency: () => invoke<void>('action_restore_emergency'),
  resetSection: (sectionName: string) => invoke<void>('reset_section', { sectionName }),
  importConfig: () => invoke<boolean>('import_config'),
  exportConfig: () => invoke<boolean>('export_config'),
  openLogFolder: () => invoke<void>('open_log_folder'),
  pickExeFile: () => invoke<string | null>('pick_exe_file'),
  checkForUpdates: () => invoke<void>('action_check_for_updates'),
  openExternalUrl: (url: string) => invoke<void>('open_external_url', { url }),
  getMonitorColorInfo: (monitorId: string) =>
    invoke<MonitorColorInfo>('get_monitor_color_info', { monitorId }),
  applyImageProfile: (
    monitorId: string,
    profile: ImageAdjustmentProfile,
    savedProfileId: string | null,
  ) => invoke<MonitorColorInfo>('apply_image_profile', { monitorId, profile, savedProfileId }),
  restoreImageProfile: (monitorId: string, mode: ImageProfileMode) =>
    invoke<MonitorColorInfo>('restore_image_profile', { monitorId, mode }),
  exportImageProfile: (monitorId: string, profile: ImageAdjustmentProfile) =>
    invoke<string | null>('export_image_profile', { monitorId, profile }),
  preparePresetIccProfiles: () => invoke<number>('prepare_preset_icc_profiles'),
  onStatusTick: (cb: (snap: LiveSnapshot) => void): Promise<UnlistenFn> =>
    listen<LiveSnapshot>('veil://status-tick', (e) => cb(e.payload)),
  onConfigChanged: (cb: () => void): Promise<UnlistenFn> =>
    listen<void>('veil://config-changed', () => cb()),
};
