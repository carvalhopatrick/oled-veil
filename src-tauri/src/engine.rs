use crate::config::{
    portable_dir, save_config_to, save_state_to, AppConfig, AppPreset, DebugLogController,
    ImageProfileMode, PresetHdrMode, RuntimeState,
};
use crate::context::gamepad::XInputGamepadPoller;
use crate::context::input::{
    active_gamepad_hmonitor, current_cursor_pos, currently_pressed_keyboard_vkeys,
    is_vkey_currently_down, ActivityTracker, InputEvent,
};
use crate::context::media::{MediaPoller, MediaSnapshot};
use crate::context::power::PowerRequestChecker;
use crate::context::{
    enumerate_visible_windows_cached, is_browser_exe, is_known_media_player, ContextClassifier,
    MonitorContext,
};
use crate::features::auto_dim::{AutoDimEngine, DimPhase};
use crate::features::browser::BrowserDimmer;
use crate::features::cursor::CursorHider;
use crate::features::desktop_icons::DesktopIconsController;
use crate::features::long_idle::LongIdleController;
use crate::features::pixel_refresh::{PixelRefreshStatus, PixelRefreshTracker};
use crate::features::presets::PresetController;
use crate::features::taskbar::TaskbarProtector;
use crate::features::zones::{ZoneEditorInit, ZoneEditorTargetWin, ZoneManager};
use crate::hotkeys::{HotkeyAction, HotkeyBindings};
use crate::monitors::{
    apply_first_run_monitor_defaults, enumerate_monitors, refresh_monitor_hdr_states,
    set_monitor_hdr, MonitorInfo, RectI,
};
use crate::overlay::{IdentifyDisplayItem, OverlaySpec, Win32Cmd, Win32Event, Win32Handle};
use crate::tray::TrayController;
use crate::updater::{
    check_for_updates_now, send_update_toast, UpdateCheckState, UpdateStatus, RELEASES_PAGE_URL,
};
use crate::watchdog::WatchdogController;
use crossbeam_channel::{Receiver, Sender};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Wry};
use windows::core::w;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::SystemInformation::GetTickCount64;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorLiveStatus {
    pub id: String,
    pub friendly_name: String,
    pub gdi_name: String,
    pub rect: RectI,
    pub dpi_scale: f32,
    pub refresh_hz: u32,
    pub is_primary: bool,
    pub hdr_supported: bool,
    pub hdr_enabled: bool,
    pub protected: bool,
    pub connected: bool,
    pub context: MonitorContext,
    pub phase: DimPhase,
    pub idle_sec: u64,
    pub timeout_sec: u32,
    pub current_dim_percent: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveSnapshot {
    pub monitors: Vec<MonitorLiveStatus>,
    pub paused: bool,
    pub manual_dim: bool,
    pub manual_blackout: bool,
    pub peek_active: bool,
    pub active_preset_id: Option<String>,
    pub active_preset_name: Option<String>,
    pub pinned_preset_id: String,
    pub pixel_refresh_status: PixelRefreshStatus,
    pub pixel_refresh_percent: f32,
    pub pixel_refresh_elapsed: String,
    pub pixel_refresh_target: String,
    pub any_hdr_supported: bool,
    pub update_status: UpdateStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayImageMonitor {
    pub id: String,
    pub friendly_name: String,
    pub hdr_enabled: bool,
    pub applied_profile_id: Option<String>,
    pub applied_active: bool,
}

#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    pub paused: bool,
    pub manual_dim: bool,
    pub manual_blackout: bool,
    pub any_dimmed: bool,
    pub any_hdr_supported: bool,
    pub protected_count: usize,
    pub pinned_preset_id: String,
    pub pixel_refresh_elapsed: String,
    pub pixel_refresh_target: String,
    pub pixel_refresh_overdue: bool,
    pub tray_image_monitors: Vec<TrayImageMonitor>,
}

pub enum EngineCmd {
    UpdateConfig(AppConfig),
    TogglePause,
    SetManualDim(bool),
    ToggleManualDim,
    SetManualBlackout(bool),
    ToggleManualBlackout,
    ToggleHdr,
    ToggleMonitorHdr(String),
    PinPreset(Option<String>),
    MarkPixelRefreshed,
    TestAutoDim,
    TestBrowserDim,
    TestLongIdle,
    TestPixelRefresh,
    LaunchZoneEditor,
    IdentifyMonitors,
    RestoreEmergency,
    ResetSection(String),
    ImportConfig(AppConfig),
    SaveWindowSize(u32, u32),
    EnsureRawInput,
    CheckForUpdates { notify_toast: bool },
    ApplySavedImageProfile { monitor_id: String, profile_id: String },
    RestoreMonitorImageProfile { monitor_id: String },
    EnsureWatchdog,
    RefreshSnapshot,
    Quit,
}

enum PresetIccTask {
    Transition {
        target_preset: Option<AppPreset>,
        monitors: Vec<MonitorInfo>,
        protected_set: HashSet<String>,
    },
    SyncSdrRamp {
        preset: AppPreset,
        monitors: Vec<MonitorInfo>,
        protected_set: HashSet<String>,
    },
}

fn spawn_preset_icc_worker(
    app: AppHandle<Wry>,
    shared: Arc<SharedAppState>,
    cmd_tx: Sender<EngineCmd>,
    dir: std::path::PathBuf,
) -> Sender<PresetIccTask> {
    let (tx, rx) = crossbeam_channel::unbounded::<PresetIccTask>();
    std::thread::Builder::new()
        .name("oled-veil-preset-icc".to_string())
        .spawn(move || {
            while let Ok(task) = rx.recv() {
                match task {
                    PresetIccTask::Transition {
                        target_preset,
                        monitors,
                        protected_set,
                    } => {
                        let old_entries: Vec<_> = {
                            let mut st = shared.runtime_state.write();
                            st.dirty_icc_restore.drain(..).collect()
                        };
                        let mut any_changed = !old_entries.is_empty();

                        if !old_entries.is_empty() {
                            let cfg_snap = shared.config.read().clone();
                            for entry in &old_entries {
                                if let Some(mon) =
                                    monitors.iter().find(|m| m.id == entry.monitor_id)
                                {
                                    let restore_prof = if entry.mode == ImageProfileMode::Sdr
                                        && entry.restore_oled_veil_active
                                    {
                                        entry.restore_oled_veil_profile_id.as_deref().and_then(
                                            |id| {
                                                cfg_snap
                                                    .image_adjustments
                                                    .profiles
                                                    .iter()
                                                    .find(|p| p.id == id)
                                            },
                                        )
                                    } else {
                                        None
                                    };
                                    crate::features::icc::revert_preset_icc_entry(
                                        mon,
                                        entry,
                                        restore_prof,
                                    );
                                }
                            }
                            {
                                let mut cfg = shared.config.write();
                                for entry in &old_entries {
                                    let mon_cfg = cfg
                                        .image_adjustments
                                        .per_monitor
                                        .entry(entry.monitor_id.clone())
                                        .or_default();
                                    if entry.mode == ImageProfileMode::Hdr {
                                        mon_cfg.applied_hdr_active = entry.restore_oled_veil_active;
                                        mon_cfg.applied_hdr_profile_id =
                                            entry.restore_oled_veil_profile_id.clone();
                                    } else {
                                        mon_cfg.applied_sdr_active = entry.restore_oled_veil_active;
                                        mon_cfg.applied_sdr_profile_id =
                                            entry.restore_oled_veil_profile_id.clone();
                                    }
                                }
                                let _ = save_config_to(&dir, &cfg);
                            }
                        }

                        if let Some(preset) = target_preset {
                            let has_icc = preset.sdr_image_profile_id.is_some()
                                || preset.hdr_image_profile_id.is_some();
                            if has_icc {
                                let cfg_snap = shared.config.read().clone();
                                let backups_snap =
                                    shared.runtime_state.read().icc_backups.clone();
                                let target_mons = crate::features::presets::preset_target_monitors(
                                    &preset,
                                    &monitors,
                                    &protected_set,
                                );
                                let mut new_dirty = Vec::new();
                                let mut applied_updates: Vec<(String, ImageProfileMode, String)> =
                                    Vec::new();

                                for mon in target_mons {
                                    let mut effective_mon = mon.clone();
                                    if preset.hdr_mode != PresetHdrMode::Unchanged
                                        && effective_mon.hdr_supported
                                    {
                                        effective_mon.hdr_enabled =
                                            preset.hdr_mode == PresetHdrMode::On;
                                    }
                                    for (pid_opt, expected_mode) in [
                                        (
                                            preset.sdr_image_profile_id.as_deref(),
                                            ImageProfileMode::Sdr,
                                        ),
                                        (
                                            preset.hdr_image_profile_id.as_deref(),
                                            ImageProfileMode::Hdr,
                                        ),
                                    ] {
                                        let Some(pid) = pid_opt else { continue };
                                        let Some(prof) = cfg_snap
                                            .image_adjustments
                                            .profiles
                                            .iter()
                                            .find(|p| p.id == pid && p.mode == expected_mode)
                                        else {
                                            continue;
                                        };
                                        match crate::features::icc::apply_preset_icc_profile(
                                            &effective_mon,
                                            prof,
                                            backups_snap.get(&mon.id),
                                            cfg_snap.image_adjustments.per_monitor.get(&mon.id),
                                        ) {
                                            Ok(dirty) => {
                                                new_dirty.push(dirty);
                                                applied_updates.push((
                                                    mon.id.clone(),
                                                    expected_mode,
                                                    pid.to_string(),
                                                ));
                                            }
                                            Err(e) => {
                                                tracing::warn!(
                                                    "Preset ICC apply failed for {} ({}): {e}",
                                                    mon.friendly_name,
                                                    preset.name
                                                );
                                            }
                                        }
                                    }
                                }

                                if !new_dirty.is_empty() {
                                    any_changed = true;
                                    {
                                        let mut st = shared.runtime_state.write();
                                        st.dirty_icc_restore = new_dirty;
                                        let _ = save_state_to(&dir, &st);
                                    }
                                    {
                                        let mut cfg = shared.config.write();
                                        for (mon_id, mode, pid) in applied_updates {
                                            let mon_cfg = cfg
                                                .image_adjustments
                                                .per_monitor
                                                .entry(mon_id)
                                                .or_default();
                                            if mode == ImageProfileMode::Hdr {
                                                mon_cfg.applied_hdr_active = true;
                                                mon_cfg.applied_hdr_profile_id = Some(pid);
                                            } else {
                                                mon_cfg.applied_sdr_active = true;
                                                mon_cfg.applied_sdr_profile_id = Some(pid);
                                            }
                                        }
                                        let _ = save_config_to(&dir, &cfg);
                                    }
                                    let _ = cmd_tx.send(EngineCmd::EnsureWatchdog);
                                }
                            }
                        } else if any_changed {
                            let st = shared.runtime_state.read();
                            let _ = save_state_to(&dir, &st);
                        }

                        if any_changed {
                            let _ = app.emit("veil://config-changed", ());
                            let _ = cmd_tx.send(EngineCmd::RefreshSnapshot);
                        }
                    }
                    PresetIccTask::SyncSdrRamp {
                        preset,
                        monitors,
                        protected_set,
                    } => {
                        let Some(pid) = preset.sdr_image_profile_id.as_deref() else {
                            continue;
                        };
                        let cfg_snap = shared.config.read().clone();
                        let Some(prof) = cfg_snap
                            .image_adjustments
                            .profiles
                            .iter()
                            .find(|p| p.id == pid && p.mode == ImageProfileMode::Sdr)
                        else {
                            continue;
                        };
                        for mon in crate::features::presets::preset_target_monitors(
                            &preset,
                            &monitors,
                            &protected_set,
                        ) {
                            crate::features::icc::sync_preset_sdr_gamma_ramp(mon, prof);
                        }
                    }
                }
            }
        })
        .expect("Failed to spawn Preset ICC worker thread");
    tx
}

pub struct SharedAppState {
    pub config: RwLock<AppConfig>,
    pub runtime_state: RwLock<RuntimeState>,
    pub live_snapshot: RwLock<LiveSnapshot>,
    pub monitors: RwLock<Vec<MonitorInfo>>,
    pub update_status: RwLock<UpdateStatus>,
    pub update_check_running: AtomicBool,
    pub settings_open: AtomicBool,
    pub quitting: AtomicBool,
    pub log_ctrl: DebugLogController,
}

pub fn spawn_engine_thread(
    app: AppHandle<Wry>,
    shared: Arc<SharedAppState>,
    win32: Win32Handle,
    win32_rx: Receiver<Win32Event>,
    cmd_rx: Receiver<EngineCmd>,
    cmd_tx: Sender<EngineCmd>,
) {
    std::thread::Builder::new()
        .name("oled-veil-engine".to_string())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            run_engine_loop(app, shared, win32, win32_rx, cmd_rx, cmd_tx);
            CoUninitialize();
        })
        .expect("Failed to spawn Engine Coordinator thread");
}

fn run_engine_loop(
    app: AppHandle<Wry>,
    shared: Arc<SharedAppState>,
    win32: Win32Handle,
    win32_rx: Receiver<Win32Event>,
    cmd_rx: Receiver<EngineCmd>,
    cmd_tx: Sender<EngineCmd>,
) {
    let dir = portable_dir();
    let now_ms = unsafe { GetTickCount64() };

    let mut monitors = enumerate_monitors();
    {
        let mut cfg = shared.config.write();
        if !crate::config::config_path_in(&dir).exists() {
            apply_first_run_monitor_defaults(&mut cfg, &monitors);
            let _ = save_config_to(&dir, &cfg);
        } else {
            for m in &monitors {
                cfg.monitors
                    .known_names
                    .insert(m.id.clone(), m.friendly_name.clone());
            }
        }
        *shared.monitors.write() = monitors.clone();
        win32.send(Win32Cmd::UpdateHotkeys(HotkeyBindings::from_config(&cfg.hotkeys)));
        sync_start_with_windows(cfg.system.start_with_windows);
    }

    let mut activity = ActivityTracker::new(now_ms);
    for m in &monitors {
        activity.ensure_monitor(&m.id, now_ms);
    }
    let mut ctx_classifier = ContextClassifier::default();
    let mut power_checker = PowerRequestChecker::default();
    let mut auto_dim = AutoDimEngine::default();
    let mut browser_dim = BrowserDimmer::default();
    let mut taskbar_prot = TaskbarProtector::default();
    let mut zone_mgr = ZoneManager::default();
    let mut preset_ctrl = PresetController::default();
    let mut desktop_icons = DesktopIconsController::default();
    let mut cursor_hider = CursorHider::default();
    let mut long_idle = LongIdleController::default();
    let mut pixel_refresh = PixelRefreshTracker::default();
    let mut watchdog = WatchdogController::default();
    let mut xinput_poller = XInputGamepadPoller::default();

    let mut session_locked = false;
    let mut display_power_on = true;
    let mut last_tick_ms = now_ms;
    let mut last_media_poll_ms = 0u64;
    let mut media_snapshot = MediaSnapshot::default();
    let media_poller = MediaPoller::spawn();
    let preset_icc_tx = spawn_preset_icc_worker(app.clone(), shared.clone(), cmd_tx.clone(), dir.clone());
    let mut pid_exe_cache: HashMap<u32, String> = HashMap::new();
    let mut last_had_overlays = false;

    let mut config_dirty_since: Option<Instant> = None;
    let mut last_ui_emit = Instant::now();
    let mut last_raw_input_check = Instant::now();

    // Re-claim Raw Input after Tauri/tao event loop initializes
    win32.send(Win32Cmd::EnsureRawInput);

    // Optional startup update check (runs asynchronously after a short delay)
    if shared.config.read().system.notify_updates {
        spawn_update_check_thread(shared.clone(), cmd_tx.clone(), dir.clone(), 3_000, true);
    }

    let initial_tray_snap = EngineSnapshot {
        paused: false,
        manual_dim: false,
        manual_blackout: false,
        any_dimmed: false,
        any_hdr_supported: monitors.iter().any(|m| m.hdr_supported),
        protected_count: shared.config.read().monitors.protected_ids.len(),
        pinned_preset_id: shared.runtime_state.read().pinned_preset_id.clone(),
        pixel_refresh_elapsed: PixelRefreshTracker::format_elapsed(&shared.runtime_state.read()),
        pixel_refresh_target: format_target_duration(&shared.config.read()),
        pixel_refresh_overdue: false,
        tray_image_monitors: build_tray_image_monitors(&monitors, &shared.config.read()),
    };
    let mut tray_ctrl = TrayController::new(&app, &shared.config.read(), &initial_tray_snap, cmd_tx.clone()).ok();

    let mut last_full_eval = Instant::now() - Duration::from_millis(200);
    let mut last_blacked_out_ids: HashSet<String> = HashSet::new();
    loop {
        let mut pending_win32 = Vec::new();
        let mut pending_cmds = Vec::new();

        crossbeam_channel::select! {
            recv(win32_rx) -> ev => {
                if let Ok(e) = ev {
                    pending_win32.push(e);
                }
            }
            recv(cmd_rx) -> cmd => {
                if let Ok(c) = cmd {
                    pending_cmds.push(c);
                }
            }
            default(Duration::from_millis(120)) => {}
        }

        while let Ok(e) = win32_rx.try_recv() {
            pending_win32.push(e);
        }
        while let Ok(c) = cmd_rx.try_recv() {
            pending_cmds.push(c);
        }

        let mut immediate_eval = !pending_cmds.is_empty();
        let now_ms = unsafe { GetTickCount64() };

        // 1. Process Win32 events
        for ev in pending_win32 {
            match ev {
                Win32Event::Input(inp) => {
                    match inp {
                        InputEvent::KeyRelease { vkey, .. } => {
                            auto_dim.on_blackout_key_released(vkey, now_ms);
                        }
                        InputEvent::KeyPress { vkey, tick_ms, .. }
                            if auto_dim.is_blackout_key_suppressed(vkey) =>
                        {
                            activity.record_raw_input_seen(tick_ms);
                            continue;
                        }
                        _ => {}
                    }
                    let cfg = shared.config.read();
                    let out = activity.on_input(
                        &inp,
                        &monitors,
                        &cfg.monitors.protected_ids,
                        cfg.auto_dim.wake_all_together,
                        cfg.auto_dim.click_only_wake,
                    );
                    if out.clicked_or_keyed || out.real_mouse_moved {
                        let pos = match inp {
                            InputEvent::MouseMove { x, y, .. }
                            | InputEvent::MouseClick { x, y, .. } => (x, y),
                            InputEvent::KeyPress { .. }
                            | InputEvent::KeyRelease { .. }
                            | InputEvent::GamepadInput { .. } => {
                                let c = current_cursor_pos();
                                (c.0, c.1)
                            }
                        };
                        let fallback_mon = monitors
                            .iter()
                            .find(|m| m.rect.contains_point(pos.0, pos.1))
                            .map(|m| m.id.as_str());
                        let target_mon = out.target_monitor_id.as_deref().or(fallback_mon);

                        if long_idle.is_in_grace(now_ms) || auto_dim.is_blackout_in_grace(now_ms) {
                            if let Some(id) = target_mon {
                                if last_blacked_out_ids.contains(id) {
                                    activity.update_monitor_dimmed_anchor(id, pos);
                                }
                            }
                        } else {
                            let wake_all = cfg.auto_dim.wake_all_together;
                            let mut woken = long_idle.on_user_activity(target_mon, wake_all, now_ms);
                            woken.extend(auto_dim.wake_manual_blackout(target_mon, wake_all, now_ms));
                            if let Some(id) = target_mon {
                                if last_blacked_out_ids.contains(id) {
                                    woken.push(id.to_string());
                                }
                            }
                            for wid in woken {
                                activity.wake_monitor(
                                    &wid,
                                    now_ms,
                                    &cfg.monitors.protected_ids,
                                    wake_all,
                                );
                            }
                        }

                        if !out.is_gamepad {
                            let mut st = shared.runtime_state.write();
                            desktop_icons.on_user_input(
                                pos,
                                out.clicked_or_keyed,
                                out.real_mouse_moved,
                                now_ms,
                                &mut st,
                            );
                        }
                        immediate_eval = true;
                    }
                    if out.clicked_or_keyed {
                        auto_dim.peek_active = false;
                    }
                }
                Win32Event::DisplayChanged => {
                    monitors = enumerate_monitors();
                    *shared.monitors.write() = monitors.clone();
                    let mut cfg = shared.config.write();
                    for m in &monitors {
                        activity.ensure_monitor(&m.id, now_ms);
                        cfg.monitors
                            .known_names
                            .insert(m.id.clone(), m.friendly_name.clone());
                    }
                    taskbar_prot.refresh_taskbars(&monitors);
                    immediate_eval = true;
                }
                Win32Event::SessionLocked(locked) => {
                    session_locked = locked;
                    if !locked {
                        pixel_refresh.on_session_unlock();
                    }
                    immediate_eval = true;
                }
                Win32Event::DisplayPowerOn(on) => {
                    display_power_on = on;
                    immediate_eval = true;
                }
                Win32Event::SystemSuspend => {
                    let st = shared.runtime_state.read();
                    let _ = save_state_to(&dir, &st);
                }
                Win32Event::SystemResume => {
                    monitors = enumerate_monitors();
                    *shared.monitors.write() = monitors.clone();
                    for m in &monitors {
                        activity.wake_monitor(&m.id, now_ms, &[], false);
                    }
                    taskbar_prot.refresh_taskbars(&monitors);
                    immediate_eval = true;
                }
                Win32Event::TaskbarCreated => {
                    taskbar_prot.refresh_taskbars(&monitors);
                    desktop_icons.invalidate_cache();
                    immediate_eval = true;
                }
                Win32Event::WindowDestroyed(h) => {
                    browser_dim.invalidate_window(h);
                    immediate_eval = true;
                }
                Win32Event::FocusChanged(_) | Win32Event::ForegroundChanged(_) => {
                    immediate_eval = true;
                }
                Win32Event::DesktopListViewShown(h) => {
                    desktop_icons.on_listview_shown(h);
                }
                Win32Event::WindowMoveSizeEnd(h) => {
                    browser_dim.invalidate_window(h);
                    immediate_eval = true;
                }
                Win32Event::WindowLocationChanged(_) => {}
                Win32Event::HotkeyTriggered(id) => {
                    if let Some(action) = HotkeyAction::from_id(id) {
                        handle_hotkey_action(
                            action,
                            &app,
                            &shared,
                            &cmd_tx,
                            &mut auto_dim,
                            &mut cursor_hider,
                            &mut desktop_icons,
                            &mut taskbar_prot,
                            &monitors,
                            &mut config_dirty_since,
                        );
                        immediate_eval = true;
                    }
                }
                Win32Event::ShowSettingsRequested => {
                    let _ = crate::ipc::open_settings_window(&app, &cmd_tx);
                }
                Win32Event::ZoneEditorSaved(apps) => {
                    {
                        let mut cfg = shared.config.write();
                        cfg.zones.apps = apps;
                        cfg.validate_and_normalize();
                    }
                    config_dirty_since = Some(Instant::now());
                    let _ = app.emit("veil://config-changed", ());
                    immediate_eval = true;
                }
                Win32Event::SessionEnding => {
                    pending_cmds.push(EngineCmd::Quit);
                    immediate_eval = true;
                }
            }
        }

        // 2. Process Engine/IPC commands
        for cmd in pending_cmds {
            match cmd {
                EngineCmd::UpdateConfig(mut new_cfg) => {
                    new_cfg.validate_and_normalize();
                    let prev_hotkeys = shared.config.read().hotkeys.clone();
                    let prev_start = shared.config.read().system.start_with_windows;
                    let prev_debug = shared.config.read().system.debug_logging;

                    if prev_hotkeys != new_cfg.hotkeys {
                        win32.send(Win32Cmd::UpdateHotkeys(HotkeyBindings::from_config(
                            &new_cfg.hotkeys,
                        )));
                    }
                    if prev_start != new_cfg.system.start_with_windows {
                        sync_start_with_windows(new_cfg.system.start_with_windows);
                    }
                    if prev_debug != new_cfg.system.debug_logging {
                        shared.log_ctrl.set_enabled(new_cfg.system.debug_logging);
                    }
                    *shared.config.write() = new_cfg;
                    config_dirty_since = Some(Instant::now());
                }
                EngineCmd::TogglePause => {
                    auto_dim.paused = !auto_dim.paused;
                    if auto_dim.paused {
                        let mut st = shared.runtime_state.write();
                        cursor_hider.restore_if_needed(&mut st);
                        desktop_icons.restore_if_needed(&mut st);
                        taskbar_prot.restore_transparent_taskbars(&mut st);
                    }
                }
                EngineCmd::SetManualDim(v) => {
                    auto_dim.manual_dim = v;
                    if v {
                        auto_dim.set_manual_blackout(false, &[], HashSet::new(), now_ms);
                    }
                }
                EngineCmd::ToggleManualDim => {
                    auto_dim.manual_dim = !auto_dim.manual_dim;
                    if auto_dim.manual_dim {
                        auto_dim.set_manual_blackout(false, &[], HashSet::new(), now_ms);
                    }
                }
                EngineCmd::SetManualBlackout(v) => {
                    let prot_ids = shared.config.read().monitors.protected_ids.clone();
                    let held = if v {
                        currently_pressed_keyboard_vkeys()
                    } else {
                        HashSet::new()
                    };
                    auto_dim.set_manual_blackout(v, &prot_ids, held, now_ms);
                }
                EngineCmd::ToggleManualBlackout => {
                    let prot_ids = shared.config.read().monitors.protected_ids.clone();
                    let held = if !auto_dim.manual_blackout {
                        currently_pressed_keyboard_vkeys()
                    } else {
                        HashSet::new()
                    };
                    auto_dim.toggle_manual_blackout(&prot_ids, held, now_ms);
                }
                EngineCmd::ToggleHdr => {
                    let cfg = shared.config.read();
                    let prot: HashSet<&str> =
                        cfg.monitors.protected_ids.iter().map(|s| s.as_str()).collect();
                    let target_on = !monitors
                        .iter()
                        .any(|m| prot.contains(m.id.as_str()) && m.hdr_supported && m.hdr_enabled);
                    for m in &monitors {
                        if prot.contains(m.id.as_str()) && m.hdr_supported {
                            let _ = set_monitor_hdr(m, target_on);
                        }
                    }
                    monitors = enumerate_monitors();
                    *shared.monitors.write() = monitors.clone();
                }
                EngineCmd::ToggleMonitorHdr(monitor_id) => {
                    if let Some(m) = monitors
                        .iter()
                        .find(|m| m.id == monitor_id && m.hdr_supported)
                    {
                        let _ = set_monitor_hdr(m, !m.hdr_enabled);
                        monitors = enumerate_monitors();
                        *shared.monitors.write() = monitors.clone();
                    }
                }
                EngineCmd::PinPreset(pid) => {
                    let mut st = shared.runtime_state.write();
                    st.pinned_preset_id = pid.unwrap_or_default();
                    let _ = save_state_to(&dir, &st);
                }
                EngineCmd::MarkPixelRefreshed => {
                    let mut st = shared.runtime_state.write();
                    pixel_refresh.mark_refreshed(&mut st);
                    let _ = save_state_to(&dir, &st);
                }
                EngineCmd::TestAutoDim => {
                    let fade_ms = shared.config.read().auto_dim.fade_in_ms;
                    auto_dim.start_test_preview(now_ms, fade_ms);
                }
                EngineCmd::TestBrowserDim => {
                    browser_dim.start_test_preview(now_ms);
                }
                EngineCmd::TestLongIdle => {
                    long_idle.trigger_test(now_ms);
                }
                EngineCmd::TestPixelRefresh => {
                    let st = shared.runtime_state.read();
                    pixel_refresh.trigger_test(&st);
                }
                EngineCmd::LaunchZoneEditor => {
                    let cfg = shared.config.read();
                    let prot: HashSet<&str> =
                        cfg.monitors.protected_ids.iter().map(|s| s.as_str()).collect();
                    let windows = enumerate_visible_windows_cached(&monitors, &mut pid_exe_cache);
                    let vbounds = compute_protected_bounds(&monitors, &prot);
                    let targets = windows
                        .into_iter()
                        .filter(|w| w.monitor_id.as_deref().is_some_and(|id| prot.contains(id)))
                        .map(|w| ZoneEditorTargetWin {
                            hwnd: w.hwnd,
                            exe: w.exe,
                            title: w.title,
                            rect: w.rect,
                        })
                        .collect();
                    win32.send(Win32Cmd::LaunchZoneEditor(ZoneEditorInit {
                        virtual_bounds: vbounds,
                        windows: targets,
                        existing_apps: cfg.zones.apps.clone(),
                    }));
                }
                EngineCmd::IdentifyMonitors => {
                    let prot: HashSet<String> = shared
                        .config
                        .read()
                        .monitors
                        .protected_ids
                        .iter()
                        .cloned()
                        .collect();
                    let items: Vec<IdentifyDisplayItem> = monitors
                        .iter()
                        .enumerate()
                        .map(|(idx, mon)| {
                            let is_protected = prot.contains(&mon.id);
                            let gdi_label = mon.gdi_name.trim_start_matches(r"\\.\").to_string();
                            let detail = format!(
                                "{}\u{00D7}{} \u{00B7} {} Hz{}{}",
                                mon.rect.width(),
                                mon.rect.height(),
                                mon.refresh_hz,
                                if mon.is_primary { " \u{00B7} Primary" } else { "" },
                                if is_protected { " \u{00B7} Protected" } else { "" },
                            );
                            IdentifyDisplayItem {
                                index: idx + 1,
                                friendly_name: mon.friendly_name.clone(),
                                gdi_label,
                                detail,
                                rect: mon.rect,
                                dpi_scale: mon.dpi_scale,
                                protected: is_protected,
                            }
                        })
                        .collect();
                    win32.send(Win32Cmd::ShowIdentifyOverlays(items));
                }
                EngineCmd::RestoreEmergency => {
                    let mut st = shared.runtime_state.write();
                    cursor_hider.restore_if_needed(&mut st);
                    desktop_icons.restore_if_needed(&mut st);
                    taskbar_prot.restore_transparent_taskbars(&mut st);
                    preset_ctrl.restore_hdr_if_needed(&mut st, &monitors);
                    let cfg_snap = shared.config.read().clone();
                    crate::features::presets::restore_icc_sync(&mut st, &cfg_snap, &monitors);
                    auto_dim.manual_dim = false;
                    auto_dim.set_manual_blackout(false, &[], HashSet::new(), now_ms);
                    auto_dim.peek_active = false;
                    auto_dim.cancel_test_preview();
                    long_idle.on_user_activity(None, true, u64::MAX);
                    let _ = save_state_to(&dir, &st);
                }
                EngineCmd::ResetSection(section) => {
                    {
                        let mut cfg = shared.config.write();
                        cfg.reset_section(&section);
                        if section == "monitors" {
                            apply_first_run_monitor_defaults(&mut cfg, &monitors);
                        }
                        win32.send(Win32Cmd::UpdateHotkeys(HotkeyBindings::from_config(
                            &cfg.hotkeys,
                        )));
                        sync_start_with_windows(cfg.system.start_with_windows);
                        shared.log_ctrl.set_enabled(cfg.system.debug_logging);
                    }
                    config_dirty_since = Some(Instant::now());
                    let _ = app.emit("veil://config-changed", ());
                }
                EngineCmd::ImportConfig(mut imported) => {
                    imported.validate_and_normalize();
                    win32.send(Win32Cmd::UpdateHotkeys(HotkeyBindings::from_config(
                        &imported.hotkeys,
                    )));
                    sync_start_with_windows(imported.system.start_with_windows);
                    shared.log_ctrl.set_enabled(imported.system.debug_logging);
                    *shared.config.write() = imported;
                    config_dirty_since = Some(Instant::now());
                    let _ = app.emit("veil://config-changed", ());
                }
                EngineCmd::SaveWindowSize(w, h) => {
                    let mut st = shared.runtime_state.write();
                    st.settings_window_width = Some(w);
                    st.settings_window_height = Some(h);
                    let _ = save_state_to(&dir, &st);
                }
                EngineCmd::EnsureRawInput => {
                    win32.send(Win32Cmd::EnsureRawInput);
                }
                EngineCmd::CheckForUpdates { notify_toast } => {
                    spawn_update_check_thread(
                        shared.clone(),
                        cmd_tx.clone(),
                        dir.clone(),
                        0,
                        notify_toast,
                    );
                }
                EngineCmd::ApplySavedImageProfile {
                    monitor_id,
                    profile_id,
                } => {
                    let sh = shared.clone();
                    let tx = cmd_tx.clone();
                    let app_h = app.clone();
                    let dir_c = dir.clone();
                    std::thread::spawn(move || {
                        let mon_opt = sh.monitors.read().iter().find(|m| m.id == monitor_id).cloned();
                        let prof_opt = sh
                            .config
                            .read()
                            .image_adjustments
                            .profiles
                            .iter()
                            .find(|p| p.id == profile_id)
                            .cloned();
                        let (Some(mon), Some(prof)) = (mon_opt, prof_opt) else {
                            return;
                        };
                        let mut backup = sh
                            .runtime_state
                            .read()
                            .icc_backups
                            .get(&monitor_id)
                            .cloned()
                            .unwrap_or_default();
                        if let Err(e) = crate::features::icc::apply_profile_to_monitor(
                            &mon,
                            &prof,
                            &mut backup,
                        ) {
                            tracing::warn!("Tray image profile apply failed: {e}");
                            return;
                        }
                        {
                            let mut st = sh.runtime_state.write();
                            st.icc_backups.insert(monitor_id.clone(), backup);
                            let _ = save_state_to(&dir_c, &st);
                        }
                        {
                            let mut cfg = sh.config.write();
                            let entry = cfg
                                .image_adjustments
                                .per_monitor
                                .entry(monitor_id)
                                .or_default();
                            if prof.mode == crate::config::ImageProfileMode::Hdr {
                                entry.applied_hdr_active = true;
                                entry.applied_hdr_profile_id = Some(profile_id);
                            } else {
                                entry.applied_sdr_active = true;
                                entry.applied_sdr_profile_id = Some(profile_id);
                            }
                            let _ = save_config_to(&dir_c, &cfg);
                        }
                        let _ = app_h.emit("veil://config-changed", ());
                        let _ = tx.send(EngineCmd::RefreshSnapshot);
                    });
                }
                EngineCmd::RestoreMonitorImageProfile { monitor_id } => {
                    let sh = shared.clone();
                    let tx = cmd_tx.clone();
                    let app_h = app.clone();
                    let dir_c = dir.clone();
                    std::thread::spawn(move || {
                        let Some(mon) = sh
                            .monitors
                            .read()
                            .iter()
                            .find(|m| m.id == monitor_id)
                            .cloned()
                        else {
                            return;
                        };
                        let mode = if mon.hdr_enabled {
                            crate::config::ImageProfileMode::Hdr
                        } else {
                            crate::config::ImageProfileMode::Sdr
                        };
                        let mut backup = sh
                            .runtime_state
                            .read()
                            .icc_backups
                            .get(&monitor_id)
                            .cloned()
                            .unwrap_or_default();
                        if let Err(e) =
                            crate::features::icc::restore_monitor_profile(&mon, mode, &mut backup)
                        {
                            tracing::warn!("Tray image profile restore failed: {e}");
                            return;
                        }
                        {
                            let mut st = sh.runtime_state.write();
                            st.icc_backups.insert(monitor_id.clone(), backup);
                            let _ = save_state_to(&dir_c, &st);
                        }
                        {
                            let mut cfg = sh.config.write();
                            if let Some(entry) =
                                cfg.image_adjustments.per_monitor.get_mut(&monitor_id)
                            {
                                if mode == crate::config::ImageProfileMode::Hdr {
                                    entry.applied_hdr_active = false;
                                    entry.applied_hdr_profile_id = None;
                                } else {
                                    entry.applied_sdr_active = false;
                                    entry.applied_sdr_profile_id = None;
                                }
                            }
                            let _ = save_config_to(&dir_c, &cfg);
                        }
                        let _ = app_h.emit("veil://config-changed", ());
                        let _ = tx.send(EngineCmd::RefreshSnapshot);
                    });
                }
                EngineCmd::EnsureWatchdog => {
                    let st = shared.runtime_state.read();
                    watchdog.ensure_running_and_save_state(&st);
                }
                EngineCmd::RefreshSnapshot => {
                    last_ui_emit = Instant::now() - Duration::from_millis(500);
                }
                EngineCmd::Quit => {
                    shared.quitting.store(true, Ordering::SeqCst);
                    {
                        let mut st = shared.runtime_state.write();
                        cursor_hider.restore_if_needed(&mut st);
                        desktop_icons.restore_if_needed(&mut st);
                        taskbar_prot.restore_transparent_taskbars(&mut st);
                        preset_ctrl.restore_hdr_if_needed(&mut st, &monitors);
                        let cfg_snap = shared.config.read().clone();
                        crate::features::presets::restore_icc_sync(&mut st, &cfg_snap, &monitors);
                        st.clear_dirty_flags();
                        let _ = save_state_to(&dir, &st);
                    }
                    let cfg = shared.config.read();
                    let _ = save_config_to(&dir, &cfg);
                    watchdog.signal_clean_shutdown();
                    win32.send(Win32Cmd::Quit);
                    app.exit(0);
                    return;
                }
            }
        }

        // Debounced atomic config.toml write (120 ms)
        if let Some(since) = config_dirty_since {
            if since.elapsed() >= Duration::from_millis(120) {
                let cfg = shared.config.read();
                let _ = save_config_to(&dir, &cfg);
                config_dirty_since = None;
            }
        }

        // Coalesce high-frequency Win32 events: run full evaluation immediately on commands/wakes,
        // or at least every ~60 ms / 120 ms idle tick.
        if !immediate_eval && last_full_eval.elapsed() < Duration::from_millis(60) {
            continue;
        }
        last_full_eval = Instant::now();
        let delta_ms = now_ms.saturating_sub(last_tick_ms);
        last_tick_ms = now_ms;

        // 3. Collect async media snapshot & schedule next ~1000 ms poll if candidate windows exist
        media_poller.drain_latest(&mut media_snapshot);

        let cfg_snap = shared.config.read().clone();
        let protected_set: HashSet<String> = cfg_snap.monitors.protected_ids.iter().cloned().collect();
        let windows = enumerate_visible_windows_cached(&monitors, &mut pid_exe_cache);

        let has_media_candidate = windows.iter().any(|w| {
            is_browser_exe(&w.exe, &cfg_snap.rules.extra_browser_exes)
                || is_known_media_player(&w.exe)
        });
        let need_media = !auto_dim.paused
            && !session_locked
            && (cfg_snap.auto_dim.enabled || cfg_snap.oled_care.long_idle_off_enabled)
            && has_media_candidate;
        if !need_media {
            if !media_snapshot.gsmtc_by_exe.is_empty() {
                media_snapshot.gsmtc_by_exe.clear();
            }
            if !media_snapshot.active_audio_pids.is_empty() {
                media_snapshot.active_audio_pids.clear();
            }
        } else if now_ms.saturating_sub(last_media_poll_ms) >= 1000 {
            last_media_poll_ms = now_ms;
            media_poller.poll_if_idle(true);
        }

        let display_req = power_checker.is_display_requested_by_app(cfg_snap.auto_dim.ignore_keep_awake);
        let contexts = ctx_classifier.classify_all(
            &monitors,
            &windows,
            &cfg_snap.rules,
            &media_snapshot,
            display_req,
            now_ms,
        );

        let preset_overrides = {
            let mut st = shared.runtime_state.write();
            preset_ctrl.evaluate(
                &cfg_snap,
                &mut st,
                &monitors,
                &protected_set,
                &windows,
                &mut watchdog,
            )
        };
        if preset_overrides.preset_changed {
            let _ = preset_icc_tx.send(PresetIccTask::Transition {
                target_preset: preset_overrides.matched_preset.clone(),
                monitors: monitors.clone(),
                protected_set: protected_set.clone(),
            });
        }

        taskbar_prot.sync_auto_hide(&cfg_snap, preset_overrides.auto_hide_taskbar);

        // Periodically verify Raw Input registration wasn't overwritten by tao/WebView2
        // and refresh HDR state in case Windows Settings or Win+Alt+B toggled it without WM_DISPLAYCHANGE.
        if last_raw_input_check.elapsed() >= Duration::from_secs(2) {
            last_raw_input_check = Instant::now();
            win32.send(Win32Cmd::EnsureRawInput);
            if refresh_monitor_hdr_states(&mut monitors) {
                *shared.monitors.write() = monitors.clone();
                if let Some(ref active_preset) = preset_overrides.matched_preset {
                    if active_preset.sdr_image_profile_id.is_some() {
                        let _ = preset_icc_tx.send(PresetIccTask::SyncSdrRamp {
                            preset: active_preset.clone(),
                            monitors: monitors.clone(),
                            protected_set: protected_set.clone(),
                        });
                    }
                }
            }
        }

        // 4. Evaluate Auto-Dim, Browser, Taskbar, Zones, Long-Idle -> OverlaySpecs
        auto_dim.sync_blackout_held_keys(now_ms, is_vkey_currently_down);
        activity.record_raw_hid_seen(win32.last_raw_hid_seen_ms());
        let cursor_pos_full = current_cursor_pos();
        let cursor_xy = (cursor_pos_full.0, cursor_pos_full.1);
        let fallback_out = activity.sync_from_system_fallback(
            &monitors,
            &cfg_snap.monitors.protected_ids,
            cfg_snap.auto_dim.wake_all_together,
            cfg_snap.auto_dim.click_only_wake,
            cursor_pos_full,
        );
        let suppress_fallback_key = fallback_out.clicked_or_keyed
            && !fallback_out.real_mouse_moved
            && auto_dim.is_blackout_fallback_in_grace(now_ms);
        if !suppress_fallback_key && (fallback_out.clicked_or_keyed || fallback_out.real_mouse_moved)
        {
            let fallback_mon = monitors
                .iter()
                .find(|m| m.rect.contains_point(cursor_xy.0, cursor_xy.1))
                .map(|m| m.id.as_str());
            let target_mon = fallback_out.target_monitor_id.as_deref().or(fallback_mon);

            if long_idle.is_in_grace(now_ms) || auto_dim.is_blackout_in_grace(now_ms) {
                if let Some(id) = target_mon {
                    if last_blacked_out_ids.contains(id) {
                        activity.update_monitor_dimmed_anchor(id, cursor_xy);
                    }
                }
            } else {
                let wake_all = cfg_snap.auto_dim.wake_all_together;
                let mut woken = long_idle.on_user_activity(target_mon, wake_all, now_ms);
                woken.extend(auto_dim.wake_manual_blackout(target_mon, wake_all, now_ms));
                if let Some(id) = target_mon {
                    if last_blacked_out_ids.contains(id) {
                        woken.push(id.to_string());
                    }
                }
                for wid in woken {
                    activity.wake_monitor(
                        &wid,
                        now_ms,
                        &cfg_snap.monitors.protected_ids,
                        wake_all,
                    );
                }
            }

            let mut st = shared.runtime_state.write();
            desktop_icons.on_user_input(
                cursor_xy,
                fallback_out.clicked_or_keyed,
                fallback_out.real_mouse_moved,
                now_ms,
                &mut st,
            );
        }
        if !suppress_fallback_key && fallback_out.clicked_or_keyed {
            auto_dim.peek_active = false;
        }

        if xinput_poller.poll(now_ms) {
            let gp_ev = InputEvent::GamepadInput {
                fg_hmonitor: active_gamepad_hmonitor(),
                tick_ms: now_ms,
            };
            let gp_out = activity.on_input(
                &gp_ev,
                &monitors,
                &cfg_snap.monitors.protected_ids,
                cfg_snap.auto_dim.wake_all_together,
                cfg_snap.auto_dim.click_only_wake,
            );
            if gp_out.clicked_or_keyed {
                let fallback_mon = monitors
                    .iter()
                    .find(|m| m.rect.contains_point(cursor_xy.0, cursor_xy.1))
                    .map(|m| m.id.as_str());
                let target_mon = gp_out.target_monitor_id.as_deref().or(fallback_mon);

                if long_idle.is_in_grace(now_ms) || auto_dim.is_blackout_in_grace(now_ms) {
                    if let Some(id) = target_mon {
                        if last_blacked_out_ids.contains(id) {
                            activity.update_monitor_dimmed_anchor(id, cursor_xy);
                        }
                    }
                } else {
                    let wake_all = cfg_snap.auto_dim.wake_all_together;
                    let mut woken = long_idle.on_user_activity(target_mon, wake_all, now_ms);
                    woken.extend(auto_dim.wake_manual_blackout(target_mon, wake_all, now_ms));
                    if let Some(id) = target_mon {
                        if last_blacked_out_ids.contains(id) {
                            woken.push(id.to_string());
                        }
                    }
                    for wid in woken {
                        activity.wake_monitor(
                            &wid,
                            now_ms,
                            &cfg_snap.monitors.protected_ids,
                            wake_all,
                        );
                    }
                }
                auto_dim.peek_active = false;
            }
        }
        let mut all_specs: Vec<OverlaySpec> = Vec::new();
        let mut monitor_statuses = Vec::new();
        let mut any_dimmed = false;
        let mut per_monitor_idle_sec: HashMap<String, u64> = HashMap::new();
        let mut never_dim_monitors: HashSet<String> = HashSet::new();
        let mut dimmed_monitor_ids: HashSet<String> = HashSet::new();
        let mut blacked_out_ids: HashSet<String> = HashSet::new();
        let mut auto_dim_alphas: HashMap<String, u8> = HashMap::new();

        for mon in &monitors {
            let is_prot = protected_set.contains(&mon.id);
            let ctx = contexts.get(&mon.id).copied().unwrap_or(MonitorContext::Desktop);
            let idle_sec = activity.idle_sec_for(&mon.id, now_ms);
            per_monitor_idle_sec.insert(mon.id.clone(), idle_sec);

            let never_dim_on_mon = windows.iter().any(|w| {
                w.monitor_id.as_deref() == Some(&mon.id)
                    && cfg_snap.rules.never_dim_exes.contains(&w.exe)
            });
            if never_dim_on_mon {
                never_dim_monitors.insert(mon.id.clone());
            }

            if is_prot {
                let decision = auto_dim.evaluate_monitor(
                    mon,
                    &cfg_snap,
                    ctx,
                    idle_sec,
                    session_locked,
                    never_dim_on_mon,
                    &preset_overrides,
                    now_ms,
                );
                let dimmed_now = decision.target_alpha > 0;
                if dimmed_now {
                    any_dimmed = true;
                    dimmed_monitor_ids.insert(mon.id.clone());
                }
                if decision.target_alpha >= 255 {
                    blacked_out_ids.insert(mon.id.clone());
                }
                auto_dim_alphas.insert(mon.id.clone(), decision.target_alpha);
                all_specs.push(AutoDimEngine::build_overlay_spec(mon, &decision));
                monitor_statuses.push(MonitorLiveStatus {
                    id: mon.id.clone(),
                    friendly_name: mon.friendly_name.clone(),
                    gdi_name: mon.gdi_name.clone(),
                    rect: mon.rect,
                    dpi_scale: mon.dpi_scale,
                    refresh_hz: mon.refresh_hz,
                    is_primary: mon.is_primary,
                    hdr_supported: mon.hdr_supported,
                    hdr_enabled: mon.hdr_enabled,
                    protected: true,
                    connected: true,
                    context: ctx,
                    phase: decision.phase,
                    idle_sec,
                    timeout_sec: decision.timeout_sec,
                    current_dim_percent: ((decision.target_alpha as f32 / 255.0) * 100.0).round() as u8,
                });
            } else {
                monitor_statuses.push(MonitorLiveStatus {
                    id: mon.id.clone(),
                    friendly_name: mon.friendly_name.clone(),
                    gdi_name: mon.gdi_name.clone(),
                    rect: mon.rect,
                    dpi_scale: mon.dpi_scale,
                    refresh_hz: mon.refresh_hz,
                    is_primary: mon.is_primary,
                    hdr_supported: mon.hdr_supported,
                    hdr_enabled: mon.hdr_enabled,
                    protected: false,
                    connected: true,
                    context: ctx,
                    phase: DimPhase::Active,
                    idle_sec,
                    timeout_sec: 0,
                    current_dim_percent: 0,
                });
            }
        }

        // Evaluate Long-Idle Display Off before cursor hiding and anchor updates so blackout state is current
        let global_idle = activity.global_idle_sec(now_ms);
        all_specs.extend(long_idle.update(
            &cfg_snap,
            &monitors,
            &protected_set,
            &contexts,
            &per_monitor_idle_sec,
            global_idle,
            auto_dim.paused,
            session_locked,
            preset_overrides.never_dim,
            &never_dim_monitors,
        ));
        blacked_out_ids.extend(long_idle.blacked_out_monitor_ids());
        last_blacked_out_ids = blacked_out_ids.clone();

        let in_blackout_grace =
            long_idle.is_in_grace(now_ms) || auto_dim.is_blackout_in_grace(now_ms);
        let mut any_protected_awake_unblacked = false;
        for mon in &monitors {
            let is_prot = protected_set.contains(&mon.id);
            let is_blacked = blacked_out_ids.contains(&mon.id);
            let is_dimmed = dimmed_monitor_ids.contains(&mon.id);
            if is_prot {
                let alpha = auto_dim_alphas.get(&mon.id).copied().unwrap_or(0);
                if alpha < 250 && !long_idle.is_monitor_off_or_blacked_out(&mon.id) {
                    any_protected_awake_unblacked = true;
                }
                let cursor_inside = mon.rect.contains_point(cursor_xy.0, cursor_xy.1);
                if (is_dimmed || is_blacked) && cursor_inside {
                    if is_blacked && in_blackout_grace {
                        activity.update_monitor_dimmed_anchor(&mon.id, cursor_xy);
                    } else {
                        activity.set_monitor_dimmed_anchor(&mon.id, true, cursor_xy);
                    }
                } else {
                    activity.set_monitor_dimmed_anchor(&mon.id, false, cursor_xy);
                }
            } else {
                activity.set_monitor_dimmed_anchor(&mon.id, false, cursor_xy);
            }
        }

        // Include disconnected protected monitors in UI list
        for pid in &cfg_snap.monitors.protected_ids {
            if !monitors.iter().any(|m| &m.id == pid) {
                let name = cfg_snap
                    .monitors
                    .known_names
                    .get(pid)
                    .cloned()
                    .unwrap_or_else(|| pid.clone());
                monitor_statuses.push(MonitorLiveStatus {
                    id: pid.clone(),
                    friendly_name: name,
                    gdi_name: String::new(),
                    rect: RectI::default(),
                    dpi_scale: 1.0,
                    refresh_hz: 0,
                    is_primary: false,
                    hdr_supported: false,
                    hdr_enabled: false,
                    protected: true,
                    connected: false,
                    context: MonitorContext::Desktop,
                    phase: DimPhase::Active,
                    idle_sec: 0,
                    timeout_sec: 0,
                    current_dim_percent: 0,
                });
            }
        }

        all_specs.extend(browser_dim.evaluate(
            &cfg_snap,
            &monitors,
            &protected_set,
            &windows,
            cursor_xy,
            activity.address_bar_recently_focused(now_ms),
            auto_dim.paused,
            session_locked,
            now_ms,
        ));

        {
            let mut st = shared.runtime_state.write();
            all_specs.extend(taskbar_prot.evaluate(
                &cfg_snap,
                &monitors,
                &protected_set,
                &windows,
                cursor_xy,
                auto_dim.paused,
                session_locked,
                now_ms,
                &mut st,
                &mut watchdog,
            ));

            let global_idle = activity.global_idle_sec(now_ms);
            desktop_icons.update(
                &cfg_snap,
                preset_overrides.desktop_icon_delay_sec,
                global_idle,
                cursor_xy,
                auto_dim.paused,
                session_locked,
                now_ms,
                &mut st,
                &mut watchdog,
            );
            cursor_hider.update(
                &cfg_snap,
                &monitors,
                &protected_set,
                &blacked_out_ids,
                &contexts,
                cursor_pos_full.2,
                global_idle,
                activity.is_cursor_peek_active(now_ms),
                auto_dim.paused,
                session_locked,
                &mut st,
                &mut watchdog,
            );
        }

        all_specs.extend(zone_mgr.evaluate(
            &cfg_snap,
            &monitors,
            &protected_set,
            &windows,
            cursor_xy,
            auto_dim.paused,
            session_locked,
            now_ms,
        ));

        let has_overlays = !all_specs.is_empty();
        if has_overlays || last_had_overlays {
            win32.send(Win32Cmd::ApplyOverlays {
                specs: all_specs,
                remove_fade_ms: cfg_snap.auto_dim.wake_fade_ms,
            });
            last_had_overlays = has_overlays;
        }

        // 5. Pixel refresh accumulator & status
        let (pr_status, pr_pct, pr_elapsed) = {
            let mut st = shared.runtime_state.write();
            let should_flush = pixel_refresh.tick(
                delta_ms,
                &cfg_snap,
                &mut st,
                session_locked,
                display_power_on,
                any_protected_awake_unblacked,
                now_ms,
            );
            if should_flush {
                let _ = save_state_to(&dir, &st);
            }
            let (s, p) = pixel_refresh.status(&cfg_snap, &st);
            (s, p, PixelRefreshTracker::format_elapsed(&st))
        };

        let pr_target = format_target_duration(&cfg_snap);
        let pinned_id = shared.runtime_state.read().pinned_preset_id.clone();
        let any_hdr_sup = monitors
            .iter()
            .any(|m| protected_set.contains(&m.id) && m.hdr_supported);

        let live = LiveSnapshot {
            monitors: monitor_statuses,
            paused: auto_dim.paused,
            manual_dim: auto_dim.manual_dim,
            manual_blackout: auto_dim.manual_blackout,
            peek_active: auto_dim.peek_active,
            active_preset_id: preset_overrides.active_preset_id,
            active_preset_name: preset_overrides.active_preset_name,
            pinned_preset_id: pinned_id.clone(),
            pixel_refresh_status: pr_status,
            pixel_refresh_percent: pr_pct,
            pixel_refresh_elapsed: pr_elapsed.clone(),
            pixel_refresh_target: pr_target.clone(),
            any_hdr_supported: any_hdr_sup,
            update_status: shared.update_status.read().clone(),
        };
        *shared.live_snapshot.write() = live.clone();

        if let Some(ref mut tc) = tray_ctrl {
            let es = EngineSnapshot {
                paused: auto_dim.paused,
                manual_dim: auto_dim.manual_dim,
                manual_blackout: auto_dim.manual_blackout,
                any_dimmed,
                any_hdr_supported: any_hdr_sup,
                protected_count: protected_set.len(),
                pinned_preset_id: pinned_id,
                pixel_refresh_elapsed: pr_elapsed,
                pixel_refresh_target: pr_target,
                pixel_refresh_overdue: pr_status == PixelRefreshStatus::Overdue,
                tray_image_monitors: build_tray_image_monitors(&monitors, &cfg_snap),
            };
            tc.sync(&app, &cfg_snap, &es);
        }

        // 6. Emit ~4 Hz live snapshot ONLY while Settings window is open
        if shared.settings_open.load(Ordering::Acquire)
            && last_ui_emit.elapsed() >= Duration::from_millis(250)
        {
            last_ui_emit = Instant::now();
            if app.get_webview_window("settings").is_some() {
                let _ = app.emit("veil://status-tick", &live);
            } else {
                shared.settings_open.store(false, Ordering::Release);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_hotkey_action(
    action: HotkeyAction,
    app: &AppHandle<Wry>,
    shared: &Arc<SharedAppState>,
    cmd_tx: &Sender<EngineCmd>,
    auto_dim: &mut AutoDimEngine,
    cursor_hider: &mut CursorHider,
    desktop_icons: &mut DesktopIconsController,
    taskbar_prot: &mut TaskbarProtector,
    _monitors: &[MonitorInfo],
    config_dirty_since: &mut Option<Instant>,
) {
    match action {
        HotkeyAction::OpenSettings => {
            let _ = crate::ipc::open_settings_window(app, cmd_tx);
        }
        HotkeyAction::ToggleManualDim => {
            let _ = cmd_tx.send(EngineCmd::ToggleManualDim);
        }
        HotkeyAction::ToggleManualBlackout => {
            let _ = cmd_tx.send(EngineCmd::ToggleManualBlackout);
        }
        HotkeyAction::TogglePause => {
            let _ = cmd_tx.send(EngineCmd::TogglePause);
        }
        HotkeyAction::PeekUndim => {
            auto_dim.peek_active = !auto_dim.peek_active;
        }
        HotkeyAction::ToggleHdr => {
            let _ = cmd_tx.send(EngineCmd::ToggleHdr);
        }
        HotkeyAction::ToggleMonitorHdr => {
            if let Some(id) = shared.config.read().hotkeys.toggle_monitor_hdr_id.clone() {
                if !id.is_empty() {
                    let _ = cmd_tx.send(EngineCmd::ToggleMonitorHdr(id));
                }
            }
        }
        HotkeyAction::ToggleBrowserDim => {
            {
                let mut cfg = shared.config.write();
                cfg.browser.enabled = !cfg.browser.enabled;
            }
            *config_dirty_since = Some(Instant::now());
            let _ = app.emit("veil://config-changed", ());
        }
        HotkeyAction::ToggleTaskbarDim => {
            {
                let mut cfg = shared.config.write();
                cfg.taskbar.dim_enabled = !cfg.taskbar.dim_enabled;
            }
            *config_dirty_since = Some(Instant::now());
            let _ = app.emit("veil://config-changed", ());
        }
        HotkeyAction::EmergencyRestoreCursor => {
            let mut st = shared.runtime_state.write();
            cursor_hider.restore_if_needed(&mut st);
            desktop_icons.restore_if_needed(&mut st);
            taskbar_prot.restore_transparent_taskbars(&mut st);
            auto_dim.manual_dim = false;
            auto_dim.set_manual_blackout(false, &[], HashSet::new(), 0);
            auto_dim.peek_active = false;
        }
    }
}

fn build_tray_image_monitors(monitors: &[MonitorInfo], cfg: &AppConfig) -> Vec<TrayImageMonitor> {
    monitors
        .iter()
        .filter_map(|m| {
            let settings = cfg.image_adjustments.per_monitor.get(&m.id)?;
            if !settings.show_in_tray {
                return None;
            }
            let (applied_profile_id, applied_active) = if m.hdr_enabled {
                (
                    settings.applied_hdr_profile_id.clone(),
                    settings.applied_hdr_active,
                )
            } else {
                (
                    settings.applied_sdr_profile_id.clone(),
                    settings.applied_sdr_active,
                )
            };
            Some(TrayImageMonitor {
                id: m.id.clone(),
                friendly_name: m.friendly_name.clone(),
                hdr_enabled: m.hdr_enabled,
                applied_profile_id,
                applied_active,
            })
        })
        .collect()
}

fn compute_protected_bounds(monitors: &[MonitorInfo], prot: &HashSet<&str>) -> RectI {
    let mut l = i32::MAX;
    let mut t = i32::MAX;
    let mut r = i32::MIN;
    let mut b = i32::MIN;
    for m in monitors {
        if prot.contains(m.id.as_str()) {
            l = l.min(m.rect.left);
            t = t.min(m.rect.top);
            r = r.max(m.rect.right);
            b = b.max(m.rect.bottom);
        }
    }
    if l >= r || t >= b {
        RectI {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    } else {
        RectI {
            left: l,
            top: t,
            right: r,
            bottom: b,
        }
    }
}

fn format_target_duration(cfg: &AppConfig) -> String {
    let d = cfg.oled_care.pixel_refresh_days;
    let h = cfg.oled_care.pixel_refresh_hours;
    let m = cfg.oled_care.pixel_refresh_minutes;
    if d > 0 {
        format!("{}d {}h {}m", d, h, m)
    } else {
        format!("{}h {}m", h, m)
    }
}

pub fn sync_start_with_windows(enable: bool) {
    unsafe {
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return;
        }

        if enable {
            if let Ok(exe) = std::env::current_exe() {
                let val = format!("\"{}\" --minimized", exe.display());
                let wide: Vec<u16> = val.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes =
                    std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                let _ = RegSetValueExW(hkey, w!("OledVeil"), 0, REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(hkey, w!("OledVeil"));
        }
        let _ = RegCloseKey(hkey);
    }
}

fn spawn_update_check_thread(
    shared: Arc<SharedAppState>,
    cmd_tx: Sender<EngineCmd>,
    dir: std::path::PathBuf,
    delay_ms: u64,
    notify_toast: bool,
) {
    if shared
        .update_check_running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }

    {
        let next = shared.update_status.read().checking();
        *shared.update_status.write() = next;
    }
    let _ = cmd_tx.send(EngineCmd::RefreshSnapshot);

    let _ = std::thread::Builder::new()
        .name("oled-veil-updater".to_string())
        .spawn(move || {
            let mut remaining = delay_ms;
            while remaining > 0 {
                if shared.quitting.load(Ordering::Acquire) {
                    shared.update_check_running.store(false, Ordering::Release);
                    return;
                }
                let step = remaining.min(250);
                std::thread::sleep(Duration::from_millis(step));
                remaining -= step;
            }

            if shared.quitting.load(Ordering::Acquire) {
                shared.update_check_running.store(false, Ordering::Release);
                return;
            }

            let result = check_for_updates_now();
            *shared.update_status.write() = result.clone();

            if notify_toast
                && result.state == UpdateCheckState::UpdateAvailable
                && shared.config.read().system.notify_updates
            {
                if let Some(tag) = result.latest_tag.as_deref() {
                    let should_toast = {
                        let mut st = shared.runtime_state.write();
                        if st.last_notified_update_tag != tag {
                            st.last_notified_update_tag = tag.to_string();
                            let _ = save_state_to(&dir, &st);
                            true
                        } else {
                            false
                        }
                    };
                    if should_toast {
                        let url = result.latest_url.as_deref().unwrap_or(RELEASES_PAGE_URL);
                        unsafe {
                            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                            send_update_toast(tag, url);
                            CoUninitialize();
                        }
                    }
                }
            }

            shared.update_check_running.store(false, Ordering::Release);
            let _ = cmd_tx.send(EngineCmd::RefreshSnapshot);
        });
}
