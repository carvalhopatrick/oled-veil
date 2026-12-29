use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tracing_subscriber::fmt::MakeWriter;

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024; // 5 MB

/// Returns the portable application directory (the directory containing oled-veil.exe).
pub fn portable_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

pub fn config_path_in(dir: &Path) -> PathBuf {
    dir.join("config.toml")
}

pub fn state_path_in(dir: &Path) -> PathBuf {
    dir.join("state.toml")
}

pub fn log_path_in(dir: &Path) -> PathBuf {
    dir.join("oled-veil.log")
}

/// Atomically writes `contents` to `target` via `<target>.tmp`, `sync_all`, and rename/replace.
pub fn atomic_write_string(target: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).ok();
    }
    let tmp_name = format!(
        "{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("oled-veil")
    );
    let tmp_path = target.with_file_name(tmp_name);
    {
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)
            .with_context(|| format!("Failed to open temp file {}", tmp_path.display()))?;
        f.write_all(contents.as_bytes())?;
        f.sync_all()?;
    }
    // On Windows std::fs::rename replaces existing target on modern NTFS; fallback remove+rename if needed.
    if let Err(_e) = fs::rename(&tmp_path, target) {
        if target.exists() {
            let _ = fs::remove_file(target);
        }
        fs::rename(&tmp_path, target)
            .with_context(|| format!("Failed to rename {} -> {}", tmp_path.display(), target.display()))?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppConfig {
    pub schema_version: u32,
    pub monitors: MonitorsConfig,
    pub auto_dim: AutoDimConfig,
    pub browser: BrowserConfig,
    pub taskbar: TaskbarConfig,
    pub zones: ZonesConfig,
    pub oled_care: OledCareConfig,
    pub rules: RulesConfig,
    pub presets: Vec<AppPreset>,
    pub image_adjustments: ImageAdjustmentsConfig,
    pub hotkeys: HotkeysConfig,
    pub system: SystemConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            monitors: MonitorsConfig::default(),
            auto_dim: AutoDimConfig::default(),
            browser: BrowserConfig::default(),
            taskbar: TaskbarConfig::default(),
            zones: ZonesConfig::default(),
            oled_care: OledCareConfig::default(),
            rules: RulesConfig::default(),
            presets: Vec::new(),
            image_adjustments: ImageAdjustmentsConfig::default(),
            hotkeys: HotkeysConfig::default(),
            system: SystemConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MonitorsConfig {
    pub protected_ids: Vec<String>,
    pub known_names: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AutoDimProfile {
    pub dim_percent: u8,
    pub desktop_sec: u32,
    pub normal_game_sec: u32,
    pub comp_game_sec: u32,
    pub movie_paused_sec: u32,
}

impl Default for AutoDimProfile {
    fn default() -> Self {
        Self::sdr_default()
    }
}

impl AutoDimProfile {
    pub fn sdr_default() -> Self {
        Self {
            dim_percent: 65,
            desktop_sec: 180,
            normal_game_sec: 300,
            comp_game_sec: 0,
            movie_paused_sec: 120,
        }
    }

    pub fn hdr_default() -> Self {
        Self {
            dim_percent: 75,
            desktop_sec: 120,
            normal_game_sec: 240,
            comp_game_sec: 0,
            movie_paused_sec: 90,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AutoDimConfig {
    pub enabled: bool,
    pub wake_all_together: bool,
    pub click_only_wake: bool,
    pub gentle_pre_dim_enabled: bool,
    pub gentle_pre_dim_ratio: f32,
    pub gentle_pre_dim_lead_sec: u32,
    pub fade_in_ms: u32,
    pub wake_fade_ms: u32,
    pub separate_hdr_settings: bool,
    pub ignore_keep_awake: bool,
    pub sdr: AutoDimProfile,
    pub hdr: AutoDimProfile,
}

impl Default for AutoDimConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            wake_all_together: false,
            click_only_wake: false,
            gentle_pre_dim_enabled: true,
            gentle_pre_dim_ratio: 0.45,
            gentle_pre_dim_lead_sec: 5,
            fade_in_ms: 800,
            wake_fade_ms: 120,
            separate_hdr_settings: true,
            ignore_keep_awake: false,
            sdr: AutoDimProfile::sdr_default(),
            hdr: AutoDimProfile::hdr_default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BrowserOverride {
    pub height_px: i32,  // -1 = auto, 0 = disabled, >0 = explicit px at 100% DPI
    pub feather_px: i32, // -1 = use default_feather_px, >=0 = explicit
    pub left_px: i32,    // -1 = auto, 0 = disabled, >0 = explicit px at 100% DPI
    pub right_px: i32,   // -1 = auto, 0 = disabled, >0 = explicit px at 100% DPI
}

impl Default for BrowserOverride {
    fn default() -> Self {
        Self {
            height_px: -1,
            feather_px: -1,
            left_px: -1,
            right_px: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BrowserConfig {
    pub enabled: bool,
    pub delay_sec: u32,
    pub dim_percent: u8,
    pub fade_in_ms: u32,
    pub only_when_maximized: bool,
    pub dim_sidebars: bool,
    pub auto_detect_sidebars: bool,
    pub fallback_height_px: u32,
    pub force_fallback_height: bool,
    pub default_feather_px: u32,
    pub overrides: BTreeMap<String, BrowserOverride>,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            delay_sec: 5,
            dim_percent: 60,
            fade_in_ms: 600,
            only_when_maximized: false,
            dim_sidebars: false,
            auto_detect_sidebars: true,
            fallback_height_px: 90,
            force_fallback_height: false,
            default_feather_px: 0,
            overrides: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarStyle {
    Darken,
    Transparent,
}

impl Default for TaskbarStyle {
    fn default() -> Self {
        Self::Darken
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TaskbarConfig {
    pub dim_enabled: bool,
    pub style: TaskbarStyle,
    pub dim_percent: u8,
    pub undim_on_hover: bool,
    pub auto_hide: bool,
}

impl Default for TaskbarConfig {
    fn default() -> Self {
        Self {
            dim_enabled: false,
            style: TaskbarStyle::Darken,
            dim_percent: 60,
            undim_on_hover: true,
            auto_hide: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ZoneShape {
    Rect,
    Circle,
}

impl Default for ZoneShape {
    fn default() -> Self {
        Self::Rect
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ExpandPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ZoneItem {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub shape: ZoneShape,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pinned: bool,
    pub pin_left: i32,
    pub pin_top: i32,
    pub pin_right: i32,
    pub pin_bottom: i32,
    pub expand_px: ExpandPx,
    pub invert: bool,
    pub undim_on_hover: bool,
    pub hover_return_delay_sec: f32,
}

impl Default for ZoneItem {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Zone".to_string(),
            enabled: true,
            shape: ZoneShape::Rect,
            x: 0.0,
            y: 0.0,
            w: 0.2,
            h: 0.2,
            pinned: false,
            pin_left: 0,
            pin_top: 0,
            pin_right: 0,
            pin_bottom: 0,
            expand_px: ExpandPx::default(),
            invert: false,
            undim_on_hover: true,
            hover_return_delay_sec: 2.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ZoneAppConfig {
    pub exe: String,
    pub enabled: bool,
    pub dim_percent: u8,
    pub fade_ms: u32,
    pub items: Vec<ZoneItem>,
}

impl Default for ZoneAppConfig {
    fn default() -> Self {
        Self {
            exe: String::new(),
            enabled: true,
            dim_percent: 100,
            fade_ms: 300,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ZonesConfig {
    pub enabled: bool,
    pub default_dim_percent: u8,
    pub default_fade_ms: u32,
    pub apps: Vec<ZoneAppConfig>,
}

impl Default for ZonesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            default_dim_percent: 100,
            default_fade_ms: 300,
            apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LongIdleMethod {
    DdcCi,
    WindowsSleep,
    Blackout,
}

impl Default for LongIdleMethod {
    fn default() -> Self {
        Self::DdcCi
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OledCareConfig {
    pub hide_desktop_icons: bool,
    pub hide_cursor: bool,
    pub desktop_cursor_idle_sec: u32,
    pub long_idle_off_enabled: bool,
    pub long_idle_off_min: u32,
    pub long_idle_off_method: LongIdleMethod,
    pub pixel_refresh_enabled: bool,
    pub pixel_refresh_days: u32,
    pub pixel_refresh_hours: u32,
    pub pixel_refresh_minutes: u32,
}

impl Default for OledCareConfig {
    fn default() -> Self {
        Self {
            hide_desktop_icons: false,
            hide_cursor: false,
            desktop_cursor_idle_sec: 10,
            long_idle_off_enabled: false,
            long_idle_off_min: 10,
            long_idle_off_method: LongIdleMethod::DdcCi,
            pixel_refresh_enabled: false,
            pixel_refresh_days: 0,
            pixel_refresh_hours: 4,
            pixel_refresh_minutes: 0,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RulesConfig {
    pub never_dim_exes: Vec<String>,
    pub comp_game_exes: Vec<String>,
    pub normal_game_exes: Vec<String>,
    pub extra_browser_exes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PresetHdrMode {
    Unchanged,
    On,
    Off,
}

impl Default for PresetHdrMode {
    fn default() -> Self {
        Self::Unchanged
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppPreset {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub exes: Vec<String>,
    pub foreground_only: bool,
    pub never_dim: bool,
    pub auto_hide_taskbar: bool,
    pub idle_timeout_sec: u32,
    pub dim_percent: u8,
    pub desktop_icon_delay_sec: u32,
    pub hdr_mode: PresetHdrMode,
    pub image_monitor_id: Option<String>,
    pub sdr_image_profile_id: Option<String>,
    pub hdr_image_profile_id: Option<String>,
}

impl Default for AppPreset {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New Preset".to_string(),
            enabled: true,
            exes: Vec::new(),
            foreground_only: false,
            never_dim: false,
            auto_hide_taskbar: false,
            idle_timeout_sec: 0,
            dim_percent: 0,
            desktop_icon_delay_sec: 0,
            hdr_mode: PresetHdrMode::Unchanged,
            image_monitor_id: None,
            sdr_image_profile_id: None,
            hdr_image_profile_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HotkeysConfig {
    pub open_settings: String,
    pub toggle_manual_dim: String,
    pub toggle_manual_blackout: String,
    pub toggle_pause: String,
    pub peek_undim: String,
    pub toggle_hdr: String,
    pub toggle_browser_dim: String,
    pub toggle_taskbar_dim: String,
    pub emergency_restore_cursor: String,
    pub toggle_monitor_hdr: String,
    pub toggle_monitor_hdr_id: Option<String>,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            open_settings: "Ctrl+Alt+S".to_string(),
            toggle_manual_dim: String::new(),
            toggle_manual_blackout: String::new(),
            toggle_pause: String::new(),
            peek_undim: String::new(),
            toggle_hdr: String::new(),
            toggle_browser_dim: String::new(),
            toggle_taskbar_dim: String::new(),
            emergency_restore_cursor: "Ctrl+Alt+C".to_string(),
            toggle_monitor_hdr: String::new(),
            toggle_monitor_hdr_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SystemConfig {
    pub start_with_windows: bool,
    pub hide_tray_icon: bool,
    pub debug_logging: bool,
    pub notify_updates: bool,
}

impl Default for SystemConfig {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            hide_tray_icon: false,
            debug_logging: false,
            notify_updates: true,
        }
    }
}

impl AppConfig {
    /// Clamps numeric fields, normalizes exe names to lowercase, and enforces safety invariants.
    pub fn validate_and_normalize(&mut self) {
        self.schema_version = CURRENT_SCHEMA_VERSION;

        self.auto_dim.gentle_pre_dim_ratio = self.auto_dim.gentle_pre_dim_ratio.clamp(0.05, 0.95);
        self.auto_dim.gentle_pre_dim_lead_sec = self.auto_dim.gentle_pre_dim_lead_sec.clamp(1, 60);
        self.auto_dim.fade_in_ms = self.auto_dim.fade_in_ms.min(5000);
        self.auto_dim.wake_fade_ms = self.auto_dim.wake_fade_ms.min(1000);

        self.auto_dim.sdr.dim_percent = self.auto_dim.sdr.dim_percent.min(100);
        self.auto_dim.hdr.dim_percent = self.auto_dim.hdr.dim_percent.min(100);

        self.browser.dim_percent = self.browser.dim_percent.min(100);
        self.browser.fade_in_ms = self.browser.fade_in_ms.min(5000);
        self.browser.fallback_height_px = self.browser.fallback_height_px.clamp(20, 400);
        self.browser.default_feather_px = self.browser.default_feather_px.min(40);
        let mut normalized_overrides = BTreeMap::new();
        for (k, mut v) in std::mem::take(&mut self.browser.overrides) {
            let key = k.trim().to_ascii_lowercase();
            if !key.is_empty() {
                v.feather_px = v.feather_px.clamp(-1, 40);
                normalized_overrides.insert(key, v);
            }
        }
        self.browser.overrides = normalized_overrides;

        self.taskbar.dim_percent = self.taskbar.dim_percent.min(100);

        self.zones.default_dim_percent = self.zones.default_dim_percent.min(100);
        self.zones.default_fade_ms = self.zones.default_fade_ms.min(5000);
        for app in &mut self.zones.apps {
            app.exe = app.exe.trim().to_ascii_lowercase();
            app.dim_percent = app.dim_percent.min(100);
            app.fade_ms = app.fade_ms.min(5000);
            for item in &mut app.items {
                if item.id.trim().is_empty() {
                    item.id = uuid::Uuid::new_v4().to_string();
                }
                item.x = item.x.clamp(0.0, 1.0);
                item.y = item.y.clamp(0.0, 1.0);
                item.w = item.w.clamp(0.01, 1.0);
                item.h = item.h.clamp(0.01, 1.0);
                item.hover_return_delay_sec = item.hover_return_delay_sec.clamp(0.0, 60.0);
            }
        }

        self.oled_care.long_idle_off_min = self.oled_care.long_idle_off_min.clamp(1, 720);
        self.oled_care.pixel_refresh_days = self.oled_care.pixel_refresh_days.min(30);
        self.oled_care.pixel_refresh_hours = self.oled_care.pixel_refresh_hours.min(23);
        self.oled_care.pixel_refresh_minutes = self.oled_care.pixel_refresh_minutes.min(59);

        normalize_exe_list(&mut self.rules.never_dim_exes);
        normalize_exe_list(&mut self.rules.comp_game_exes);
        normalize_exe_list(&mut self.rules.normal_game_exes);
        normalize_exe_list(&mut self.rules.extra_browser_exes);

        for preset in &mut self.presets {
            if preset.id.trim().is_empty() {
                preset.id = uuid::Uuid::new_v4().to_string();
            }
            preset.dim_percent = preset.dim_percent.min(100);
            normalize_exe_list(&mut preset.exes);
        }

        for profile in &mut self.image_adjustments.profiles {
            if profile.id.trim().is_empty() {
                profile.id = uuid::Uuid::new_v4().to_string();
            }
            let trimmed = profile.name.trim().to_string();
            profile.name = if trimmed.is_empty() {
                "Untitled Profile".to_string()
            } else {
                trimmed
            };
            profile.shadow_lift = profile.shadow_lift.clamp(-5, 5);
            if profile.mode == ImageProfileMode::Sdr {
                profile.hdr_s_curve = false;
                profile.min_nits_override = None;
                profile.max_nits_override = None;
            } else {
                profile.min_nits_override = profile
                    .min_nits_override
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0.0, 10.0));
                profile.max_nits_override = profile
                    .max_nits_override
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(50.0, 10000.0));
                if let (Some(min_n), Some(max_n)) =
                    (profile.min_nits_override, profile.max_nits_override)
                {
                    if max_n < min_n + 1.0 {
                        profile.max_nits_override = Some((min_n + 1.0).clamp(50.0, 10000.0));
                    }
                }
            }
        }

        // Prune/normalize preset image profile references after normalizing image_adjustments.profiles
        for preset in &mut self.presets {
            preset.image_monitor_id = preset
                .image_monitor_id
                .take()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            preset.sdr_image_profile_id = preset.sdr_image_profile_id.take().filter(|id| {
                self.image_adjustments
                    .profiles
                    .iter()
                    .any(|p| &p.id == id && p.mode == ImageProfileMode::Sdr)
            });
            preset.hdr_image_profile_id = preset.hdr_image_profile_id.take().filter(|id| {
                self.image_adjustments
                    .profiles
                    .iter()
                    .any(|p| &p.id == id && p.mode == ImageProfileMode::Hdr)
            });
        }

        // Safety guard: hide_tray_icon is only allowed when open_settings hotkey is non-empty.
        if self.hotkeys.open_settings.trim().is_empty() {
            self.system.hide_tray_icon = false;
        }
        self.hotkeys.toggle_monitor_hdr_id = self
            .hotkeys
            .toggle_monitor_hdr_id
            .take()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }

    /// Resets a named UI section back to defaults while preserving other sections.
    pub fn reset_section(&mut self, section: &str) {
        let def = AppConfig::default();
        match section {
            "monitors" => self.monitors = def.monitors,
            "auto_dim" => {
                self.auto_dim = def.auto_dim;
                self.oled_care.long_idle_off_enabled = def.oled_care.long_idle_off_enabled;
                self.oled_care.long_idle_off_min = def.oled_care.long_idle_off_min;
                self.oled_care.long_idle_off_method = def.oled_care.long_idle_off_method;
            }
            "browser_taskbar" => {
                self.browser = def.browser;
                self.taskbar = def.taskbar;
            }
            "browser" => self.browser = def.browser,
            "taskbar" => self.taskbar = def.taskbar,
            "taskbar_desktop" => {
                self.taskbar = def.taskbar;
                self.oled_care.hide_desktop_icons = def.oled_care.hide_desktop_icons;
                self.oled_care.hide_cursor = def.oled_care.hide_cursor;
                self.oled_care.desktop_cursor_idle_sec = def.oled_care.desktop_cursor_idle_sec;
            }
            "zones" => self.zones = def.zones,
            "oled_care" => {
                self.oled_care.pixel_refresh_enabled = def.oled_care.pixel_refresh_enabled;
                self.oled_care.pixel_refresh_days = def.oled_care.pixel_refresh_days;
                self.oled_care.pixel_refresh_hours = def.oled_care.pixel_refresh_hours;
                self.oled_care.pixel_refresh_minutes = def.oled_care.pixel_refresh_minutes;
            }
            "presets_rules" => {
                self.presets = def.presets;
                self.rules = def.rules;
            }
            "image_adjustments" => {
                self.image_adjustments = def.image_adjustments;
            }
            "hotkeys_system" => {
                let keep_notify_updates = self.system.notify_updates;
                self.hotkeys = def.hotkeys;
                self.system = def.system;
                self.system.notify_updates = keep_notify_updates;
            }
            "about_updates" => {
                self.system.notify_updates = def.system.notify_updates;
            }
            "all" => *self = def,
            _ => {}
        }
        self.validate_and_normalize();
    }
}

fn normalize_exe_list(list: &mut Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    list.retain(|s| {
        let trimmed = s.trim().to_ascii_lowercase();
        if trimmed.is_empty() {
            false
        } else {
            seen.insert(trimmed)
        }
    });
    for s in list.iter_mut() {
        *s = s.trim().to_ascii_lowercase();
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ImageProfileMode {
    Sdr,
    Hdr,
}

impl Default for ImageProfileMode {
    fn default() -> Self {
        Self::Sdr
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MidtoneBoost {
    Off,
    Low,
    High,
}

impl Default for MidtoneBoost {
    fn default() -> Self {
        Self::Off
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ImageAdjustmentProfile {
    pub id: String,
    pub name: String,
    pub mode: ImageProfileMode,
    pub hdr_s_curve: bool,
    pub midtone_boost: MidtoneBoost,
    pub shadow_lift: i8,
    pub min_nits_override: Option<f32>,
    pub max_nits_override: Option<f32>,
}

impl Default for ImageAdjustmentProfile {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New Profile".to_string(),
            mode: ImageProfileMode::Sdr,
            hdr_s_curve: false,
            midtone_boost: MidtoneBoost::Off,
            shadow_lift: 0,
            min_nits_override: None,
            max_nits_override: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MonitorImageSettings {
    pub show_in_tray: bool,
    pub applied_sdr_profile_id: Option<String>,
    pub applied_hdr_profile_id: Option<String>,
    pub applied_sdr_active: bool,
    pub applied_hdr_active: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ImageAdjustmentsConfig {
    pub profiles: Vec<ImageAdjustmentProfile>,
    pub per_monitor: BTreeMap<String, MonitorImageSettings>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MonitorIccBackup {
    pub previous_sdr_profile: Option<String>,
    pub previous_hdr_profile: Option<String>,
    pub installed_sdr_filename: Option<String>,
    pub installed_hdr_filename: Option<String>,
    pub generation_counter: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DirtyHdrEntry {
    pub monitor_id: String,
    pub original_hdr_enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DirtyPresetIccEntry {
    pub monitor_id: String,
    pub mode: ImageProfileMode,
    pub preset_installed_filename: String,
    pub restore_windows_profile: Option<String>,
    pub restore_oled_veil_profile_id: Option<String>,
    pub restore_oled_veil_active: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RuntimeState {
    pub active_ms_since_pixel_refresh: u64,
    pub last_pixel_refresh_utc: String,
    pub pinned_preset_id: String,
    pub dirty_cursors_hidden: bool,
    pub dirty_desktop_icons_hidden: bool,
    pub dirty_taskbar_hwnds: Vec<isize>,
    pub dirty_hdr_restore: Vec<DirtyHdrEntry>,
    pub dirty_icc_restore: Vec<DirtyPresetIccEntry>,
    pub icc_backups: BTreeMap<String, MonitorIccBackup>,
    pub settings_window_width: Option<u32>,
    pub settings_window_height: Option<u32>,
    pub last_notified_update_tag: String,
}

impl RuntimeState {
    pub fn has_dirty_flags(&self) -> bool {
        self.dirty_cursors_hidden
            || self.dirty_desktop_icons_hidden
            || !self.dirty_taskbar_hwnds.is_empty()
            || !self.dirty_hdr_restore.is_empty()
            || !self.dirty_icc_restore.is_empty()
    }

    pub fn clear_dirty_flags(&mut self) {
        self.dirty_cursors_hidden = false;
        self.dirty_desktop_icons_hidden = false;
        self.dirty_taskbar_hwnds.clear();
        self.dirty_hdr_restore.clear();
        self.dirty_icc_restore.clear();
    }
}

pub fn load_config_from(dir: &Path) -> Result<(AppConfig, bool)> {
    let path = config_path_in(dir);
    if !path.exists() {
        return Ok((AppConfig::default(), false));
    }
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let mut cfg: AppConfig = toml::from_str(&raw)
        .with_context(|| format!("Failed to parse {}", path.display()))?;
    cfg.validate_and_normalize();
    Ok((cfg, true))
}

pub fn save_config_to(dir: &Path, cfg: &AppConfig) -> Result<()> {
    let path = config_path_in(dir);
    let mut normalized = cfg.clone();
    normalized.validate_and_normalize();
    let header = "# OLED Veil Configuration (Portable)\n# Edited automatically by OLED Veil.\n\n";
    let body = toml::to_string_pretty(&normalized)?;
    atomic_write_string(&path, &format!("{header}{body}"))
}

pub fn load_state_from(dir: &Path) -> Result<RuntimeState> {
    let path = state_path_in(dir);
    if !path.exists() {
        return Ok(RuntimeState::default());
    }
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let state: RuntimeState = toml::from_str(&raw)
        .with_context(|| format!("Failed to parse {}", path.display()))?;
    Ok(state)
}

pub fn save_state_to(dir: &Path, state: &RuntimeState) -> Result<()> {
    let path = state_path_in(dir);
    let body = toml::to_string_pretty(state)?;
    atomic_write_string(&path, &body)
}

/// Optional rotating file logger that creates `oled-veil.log` ONLY when `enabled` is true.
#[derive(Clone)]
pub struct DebugLogController {
    enabled: Arc<AtomicBool>,
    log_path: PathBuf,
    file: Arc<Mutex<Option<File>>>,
}

impl DebugLogController {
    pub fn new(dir: &Path, initially_enabled: bool) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(initially_enabled)),
            log_path: log_path_in(dir),
            file: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::SeqCst);
        if !on {
            *self.file.lock() = None;
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    #[allow(dead_code)]
    pub fn log_dir(&self) -> &Path {
        self.log_path.parent().unwrap_or_else(|| Path::new("."))
    }
}

pub struct DebugLogWriter {
    ctrl: DebugLogController,
}

impl Write for DebugLogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.ctrl.is_enabled() {
            return Ok(buf.len());
        }
        let mut guard = self.ctrl.file.lock();
        if guard.is_none() {
            let f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.ctrl.log_path)?;
            *guard = Some(f);
        }
        if let Some(ref mut f) = *guard {
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            if len >= MAX_LOG_BYTES {
                drop(guard);
                rotate_log_files(&self.ctrl.log_path);
                let mut guard2 = self.ctrl.file.lock();
                let mut f2 = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.ctrl.log_path)?;
                f2.write_all(buf)?;
                *guard2 = Some(f2);
                return Ok(buf.len());
            }
            f.write_all(buf)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(ref mut f) = *self.ctrl.file.lock() {
            f.flush()?;
        }
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for DebugLogController {
    type Writer = DebugLogWriter;
    fn make_writer(&'a self) -> Self::Writer {
        DebugLogWriter { ctrl: self.clone() }
    }
}

fn rotate_log_files(base: &Path) {
    let f1 = base.with_file_name("oled-veil.log.1");
    let f2 = base.with_file_name("oled-veil.log.2");
    let _ = fs::remove_file(&f2);
    if f1.exists() {
        let _ = fs::rename(&f1, &f2);
    }
    if base.exists() {
        let _ = fs::rename(base, &f1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_and_atomic_save() {
        let tmp = std::env::temp_dir().join(format!("oled_veil_cfg_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();

        let mut cfg = AppConfig::default();
        cfg.monitors.protected_ids.push("TEST_MON_1".to_string());
        cfg.auto_dim.sdr.dim_percent = 140; // should clamp to 100
        cfg.rules.never_dim_exes.push("  OBS64.EXE ".to_string());
        cfg.presets.push(AppPreset {
            name: "Gaming".to_string(),
            exes: vec!["Game.exe".to_string()],
            hdr_mode: PresetHdrMode::On,
            ..Default::default()
        });

        save_config_to(&tmp, &cfg).unwrap();
        let (loaded, existed) = load_config_from(&tmp).unwrap();
        assert!(existed);
        assert_eq!(loaded.auto_dim.sdr.dim_percent, 100);
        assert_eq!(loaded.rules.never_dim_exes, vec!["obs64.exe"]);
        assert_eq!(loaded.presets.len(), 1);
        assert_eq!(loaded.presets[0].exes, vec!["game.exe"]);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hide_tray_icon_safety_guard() {
        let mut cfg = AppConfig::default();
        cfg.system.hide_tray_icon = true;
        cfg.hotkeys.open_settings = "Ctrl+Alt+S".to_string();
        cfg.validate_and_normalize();
        assert!(cfg.system.hide_tray_icon);

        cfg.hotkeys.open_settings = "   ".to_string();
        cfg.validate_and_normalize();
        assert!(!cfg.system.hide_tray_icon);
    }

    #[test]
    fn reset_section_preserves_other_sections() {
        let mut cfg = AppConfig::default();
        cfg.monitors.protected_ids = vec!["MON_A".to_string()];
        cfg.auto_dim.sdr.dim_percent = 90;
        cfg.reset_section("auto_dim");
        assert_eq!(cfg.auto_dim.sdr.dim_percent, 65);
        assert_eq!(cfg.monitors.protected_ids, vec!["MON_A".to_string()]);
    }

    #[test]
    fn debug_log_creates_no_file_when_disabled() {
        let tmp = std::env::temp_dir().join(format!("oled_veil_log_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let ctrl = DebugLogController::new(&tmp, false);
        let mut w = ctrl.make_writer();
        w.write_all(b"should not write\n").unwrap();
        assert!(!log_path_in(&tmp).exists());

        ctrl.set_enabled(true);
        let mut w2 = ctrl.make_writer();
        w2.write_all(b"now enabled\n").unwrap();
        assert!(log_path_in(&tmp).exists());
        drop(w2);
        ctrl.set_enabled(false);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn image_adjustments_config_round_trip_and_clamping() {
        let legacy_toml = r#"
schema_version = 1
[monitors]
protected_ids = ["MON_1"]
"#;
        let legacy: AppConfig = toml::from_str(legacy_toml).unwrap();
        assert!(legacy.image_adjustments.profiles.is_empty());
        assert!(legacy.image_adjustments.per_monitor.is_empty());

        let mut cfg = AppConfig::default();
        cfg.image_adjustments.profiles.push(ImageAdjustmentProfile {
            id: "  ".to_string(),
            name: "  ".to_string(),
            mode: ImageProfileMode::Sdr,
            hdr_s_curve: true,
            midtone_boost: MidtoneBoost::High,
            shadow_lift: 12,
            min_nits_override: Some(0.01),
            max_nits_override: Some(1200.0),
        });
        cfg.image_adjustments.profiles.push(ImageAdjustmentProfile {
            id: "hdr-1".to_string(),
            name: "  Vivid HDR  ".to_string(),
            mode: ImageProfileMode::Hdr,
            hdr_s_curve: true,
            midtone_boost: MidtoneBoost::Low,
            shadow_lift: -9,
            min_nits_override: Some(-1.0),
            max_nits_override: Some(20000.0),
        });
        cfg.validate_and_normalize();

        let p0 = &cfg.image_adjustments.profiles[0];
        assert!(!p0.id.is_empty());
        assert_eq!(p0.name, "Untitled Profile");
        assert!(!p0.hdr_s_curve);
        assert_eq!(p0.shadow_lift, 5);
        assert_eq!(p0.min_nits_override, None);
        assert_eq!(p0.max_nits_override, None);

        let p1 = &cfg.image_adjustments.profiles[1];
        assert_eq!(p1.name, "Vivid HDR");
        assert!(p1.hdr_s_curve);
        assert_eq!(p1.shadow_lift, -5);
        assert_eq!(p1.min_nits_override, Some(0.0));
        assert_eq!(p1.max_nits_override, Some(10000.0));
    }

    #[test]
    fn preset_image_profiles_prune_orphans_and_dirty_icc_flags_work() {
        let legacy_preset_toml = r#"
schema_version = 1
[[presets]]
id = "p1"
name = "Legacy"
exes = ["game.exe"]
"#;
        let parsed: AppConfig = toml::from_str(legacy_preset_toml).unwrap();
        assert_eq!(parsed.presets[0].image_monitor_id, None);
        assert_eq!(parsed.presets[0].sdr_image_profile_id, None);
        assert_eq!(parsed.presets[0].hdr_image_profile_id, None);

        let mut cfg = AppConfig::default();
        cfg.image_adjustments.profiles.push(ImageAdjustmentProfile {
            id: "sdr-1".to_string(),
            name: "SDR".to_string(),
            mode: ImageProfileMode::Sdr,
            ..Default::default()
        });
        cfg.image_adjustments.profiles.push(ImageAdjustmentProfile {
            id: "hdr-1".to_string(),
            name: "HDR".to_string(),
            mode: ImageProfileMode::Hdr,
            ..Default::default()
        });
        cfg.presets.push(AppPreset {
            id: "p1".to_string(),
            name: "Game".to_string(),
            image_monitor_id: Some("   ".to_string()),
            sdr_image_profile_id: Some("sdr-1".to_string()),
            hdr_image_profile_id: Some("sdr-1".to_string()), // wrong mode -> should prune
            ..Default::default()
        });
        cfg.presets.push(AppPreset {
            id: "p2".to_string(),
            name: "Movie".to_string(),
            image_monitor_id: Some("MON_1".to_string()),
            sdr_image_profile_id: Some("missing".to_string()), // missing -> should prune
            hdr_image_profile_id: Some("hdr-1".to_string()),
            ..Default::default()
        });
        cfg.validate_and_normalize();

        assert_eq!(cfg.presets[0].image_monitor_id, None);
        assert_eq!(cfg.presets[0].sdr_image_profile_id.as_deref(), Some("sdr-1"));
        assert_eq!(cfg.presets[0].hdr_image_profile_id, None);

        assert_eq!(cfg.presets[1].image_monitor_id.as_deref(), Some("MON_1"));
        assert_eq!(cfg.presets[1].sdr_image_profile_id, None);
        assert_eq!(cfg.presets[1].hdr_image_profile_id.as_deref(), Some("hdr-1"));

        let mut st = RuntimeState::default();
        assert!(!st.has_dirty_flags());
        st.dirty_icc_restore.push(DirtyPresetIccEntry {
            monitor_id: "MON_1".to_string(),
            mode: ImageProfileMode::Sdr,
            preset_installed_filename: "OledVeil_p_1234_sdr_abcd.icm".to_string(),
            ..Default::default()
        });
        assert!(st.has_dirty_flags());
        st.clear_dirty_flags();
        assert!(!st.has_dirty_flags());
        assert!(st.dirty_icc_restore.is_empty());
    }
}
