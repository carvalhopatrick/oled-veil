use crate::config::{
    atomic_write_string, portable_dir, save_config_to, save_state_to, AppConfig,
    ImageAdjustmentProfile, ImageProfileMode,
};
use crate::context::{list_running_apps, RunningAppInfo};
use crate::engine::{EngineCmd, LiveSnapshot, SharedAppState};
use crate::features::icc::{
    apply_profile_to_monitor, generate_profile_bytes_for_monitor, prepare_preset_icc_profiles as prepare_preset_iccs_impl,
    probe_monitor_color_info, restore_monitor_profile, MonitorColorInfo,
};
use crossbeam_channel::Sender;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, State, Theme, WebviewUrl, WebviewWindowBuilder,
    WindowEvent, Wry,
};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const SETTINGS_BG_COLOR: Color = Color(11, 12, 15, 255); // #0B0C0F

pub struct IpcState {
    pub shared: Arc<SharedAppState>,
    pub engine_tx: Sender<EngineCmd>,
}

pub fn open_settings_window(
    app: &AppHandle<Wry>,
    engine_tx: &Sender<EngineCmd>,
) -> tauri::Result<()> {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }

    let shared = app.state::<IpcState>().shared.clone();
    let (w, h) = {
        let st = shared.runtime_state.read();
        (
            st.settings_window_width.unwrap_or(940).max(780) as f64,
            st.settings_window_height.unwrap_or(680).max(540) as f64,
        )
    };

    let webview_data_dir = std::env::temp_dir().join("oled-veil-webview2");
    let win = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html".into()))
        .title("OLED Veil — Settings")
        .inner_size(w, h)
        .min_inner_size(780.0, 540.0)
        .resizable(true)
        .theme(Some(Theme::Dark))
        .background_color(SETTINGS_BG_COLOR)
        .data_directory(webview_data_dir)
        .build()?;

    shared.settings_open.store(true, Ordering::Release);
    let _ = engine_tx.send(EngineCmd::EnsureRawInput);

    let win_clone = win.clone();
    let shared_clone = shared.clone();
    let tx_clone = engine_tx.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_exit_or_close_workaround(&win_clone, &shared_clone);
            let _ = tx_clone.send(EngineCmd::EnsureRawInput);
        }
        WindowEvent::Resized(size) => {
            if size.width >= 780 && size.height >= 540 {
                let scale = win_clone.scale_factor().unwrap_or(1.0);
                let lw = (size.width as f64 / scale).round() as u32;
                let lh = (size.height as f64 / scale).round() as u32;
                let _ = tx_clone.send(EngineCmd::SaveWindowSize(lw, lh));
            }
        }
        _ => {}
    });

    let _ = LogicalSize::new(w, h);
    Ok(())
}

trait CloseDestroyHelper {
    fn prevent_exit_or_close_workaround(
        &self,
        win: &tauri::WebviewWindow<Wry>,
        shared: &Arc<SharedAppState>,
    );
}

impl CloseDestroyHelper for tauri::CloseRequestApi {
    fn prevent_exit_or_close_workaround(
        &self,
        win: &tauri::WebviewWindow<Wry>,
        shared: &Arc<SharedAppState>,
    ) {
        self.prevent_close();
        shared.settings_open.store(false, Ordering::Release);
        let _ = win.destroy();
    }
}

#[tauri::command]
pub fn get_config(state: State<'_, IpcState>) -> AppConfig {
    state.shared.config.read().clone()
}

#[tauri::command]
pub fn update_config(patch: AppConfig, state: State<'_, IpcState>) -> Result<(), String> {
    state
        .engine_tx
        .send(EngineCmd::UpdateConfig(patch))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_live_snapshot(state: State<'_, IpcState>) -> LiveSnapshot {
    state.shared.live_snapshot.read().clone()
}

#[tauri::command]
pub fn list_running_apps_cmd(state: State<'_, IpcState>) -> Vec<RunningAppInfo> {
    let mons = state.shared.monitors.read().clone();
    list_running_apps(&mons)
}

#[tauri::command]
pub fn action_toggle_pause(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::TogglePause);
}

#[tauri::command]
pub fn action_manual_dim(enable: bool, state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::SetManualDim(enable));
}

#[tauri::command]
pub fn action_manual_blackout(enable: bool, state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::SetManualBlackout(enable));
}

#[tauri::command]
pub fn action_toggle_hdr(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::ToggleHdr);
}

#[tauri::command]
pub fn action_toggle_monitor_hdr(monitor_id: String, state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::ToggleMonitorHdr(monitor_id));
}

#[tauri::command]
pub fn action_pin_preset(preset_id: Option<String>, state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::PinPreset(preset_id));
}

#[tauri::command]
pub fn action_mark_pixel_refreshed(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::MarkPixelRefreshed);
}

#[tauri::command]
pub fn action_test_auto_dim(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::TestAutoDim);
}

#[tauri::command]
pub fn action_test_browser_dim(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::TestBrowserDim);
}

#[tauri::command]
pub fn action_test_long_idle(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::TestLongIdle);
}

#[tauri::command]
pub fn action_test_pixel_refresh(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::TestPixelRefresh);
}

#[tauri::command]
pub fn action_launch_zone_editor(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::LaunchZoneEditor);
}

#[tauri::command]
pub fn action_identify_monitors(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::IdentifyMonitors);
}

#[tauri::command]
pub fn action_restore_emergency(state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::RestoreEmergency);
}

#[tauri::command]
pub fn reset_section(section_name: String, state: State<'_, IpcState>) {
    let _ = state.engine_tx.send(EngineCmd::ResetSection(section_name));
}

#[tauri::command]
pub fn import_config(state: State<'_, IpcState>) -> Result<bool, String> {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("TOML Config", &["toml"])
        .pick_file()
    else {
        return Ok(false);
    };
    let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let cfg: AppConfig = toml::from_str(&raw).map_err(|e| e.to_string())?;
    state
        .engine_tx
        .send(EngineCmd::ImportConfig(cfg))
        .map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
pub fn export_config(state: State<'_, IpcState>) -> Result<bool, String> {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("TOML Config", &["toml"])
        .set_file_name("oled-veil-config.toml")
        .save_file()
    else {
        return Ok(false);
    };
    let mut cfg = state.shared.config.read().clone();
    cfg.validate_and_normalize();
    let body = toml::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    atomic_write_string(&path, &body).map_err(|e| e.to_string())?;
    Ok(true)
}

#[tauri::command]
pub fn open_log_folder() {
    let dir: PathBuf = portable_dir();
    let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
}

#[tauri::command]
pub fn pick_exe_file() -> Option<String> {
    rfd::FileDialog::new()
        .add_filter("Executable", &["exe"])
        .pick_file()
        .and_then(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase())
        })
}

#[tauri::command]
pub fn action_check_for_updates(state: State<'_, IpcState>) {
    let _ = state
        .engine_tx
        .send(EngineCmd::CheckForUpdates { notify_toast: false });
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    let allowed = trimmed == "https://ko-fi.com/C8Q22CCME3"
        || trimmed == "https://github.com/carvalhopatrick/oled-veil"
        || trimmed.starts_with("https://github.com/carvalhopatrick/oled-veil/");
    if !allowed {
        return Err("URL is not allowed".to_string());
    }
    unsafe {
        let res = ShellExecuteW(
            HWND::default(),
            w!("open"),
            &HSTRING::from(trimmed),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if (res.0 as isize) <= 32 {
            return Err("Failed to open browser".to_string());
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn get_monitor_color_info(
    monitor_id: String,
    state: State<'_, IpcState>,
) -> Result<MonitorColorInfo, String> {
    let mon = state
        .shared
        .monitors
        .read()
        .iter()
        .find(|m| m.id == monitor_id)
        .cloned()
        .ok_or_else(|| "Monitor not found".to_string())?;
    let backup = state
        .shared
        .runtime_state
        .read()
        .icc_backups
        .get(&monitor_id)
        .cloned();

    tauri::async_runtime::spawn_blocking(move || {
        let (info, _) = probe_monitor_color_info(&mon, backup.as_ref());
        info
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn apply_image_profile(
    monitor_id: String,
    profile: ImageAdjustmentProfile,
    saved_profile_id: Option<String>,
    app: AppHandle<Wry>,
    state: State<'_, IpcState>,
) -> Result<MonitorColorInfo, String> {
    let mon = state
        .shared
        .monitors
        .read()
        .iter()
        .find(|m| m.id == monitor_id)
        .cloned()
        .ok_or_else(|| "Monitor not found".to_string())?;
    let mut backup = state
        .shared
        .runtime_state
        .read()
        .icc_backups
        .get(&monitor_id)
        .cloned()
        .unwrap_or_default();

    let mode = profile.mode;
    let (info, updated_backup) = tauri::async_runtime::spawn_blocking(move || {
        let info = apply_profile_to_monitor(&mon, &profile, &mut backup)
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((info, backup))
    })
    .await
    .map_err(|e| e.to_string())??;

    let dir = portable_dir();
    {
        let mut st = state.shared.runtime_state.write();
        st.icc_backups.insert(monitor_id.clone(), updated_backup);
        let _ = save_state_to(&dir, &st);
    }
    {
        let mut cfg = state.shared.config.write();
        let entry = cfg
            .image_adjustments
            .per_monitor
            .entry(monitor_id)
            .or_default();
        if mode == ImageProfileMode::Hdr {
            entry.applied_hdr_active = true;
            entry.applied_hdr_profile_id = saved_profile_id;
        } else {
            entry.applied_sdr_active = true;
            entry.applied_sdr_profile_id = saved_profile_id;
        }
        cfg.validate_and_normalize();
        let _ = save_config_to(&dir, &cfg);
    }

    let _ = app.emit("veil://config-changed", ());
    let _ = state.engine_tx.send(EngineCmd::RefreshSnapshot);
    Ok(info)
}

#[tauri::command]
pub async fn restore_image_profile(
    monitor_id: String,
    mode: ImageProfileMode,
    app: AppHandle<Wry>,
    state: State<'_, IpcState>,
) -> Result<MonitorColorInfo, String> {
    let mon = state
        .shared
        .monitors
        .read()
        .iter()
        .find(|m| m.id == monitor_id)
        .cloned()
        .ok_or_else(|| "Monitor not found".to_string())?;
    let mut backup = state
        .shared
        .runtime_state
        .read()
        .icc_backups
        .get(&monitor_id)
        .cloned()
        .unwrap_or_default();

    let (info, updated_backup) = tauri::async_runtime::spawn_blocking(move || {
        let info = restore_monitor_profile(&mon, mode, &mut backup)
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((info, backup))
    })
    .await
    .map_err(|e| e.to_string())??;

    let dir = portable_dir();
    {
        let mut st = state.shared.runtime_state.write();
        st.icc_backups.insert(monitor_id.clone(), updated_backup);
        let _ = save_state_to(&dir, &st);
    }
    {
        let mut cfg = state.shared.config.write();
        if let Some(entry) = cfg.image_adjustments.per_monitor.get_mut(&monitor_id) {
            if mode == ImageProfileMode::Hdr {
                entry.applied_hdr_active = false;
                entry.applied_hdr_profile_id = None;
            } else {
                entry.applied_sdr_active = false;
                entry.applied_sdr_profile_id = None;
            }
        }
        let _ = save_config_to(&dir, &cfg);
    }

    let _ = app.emit("veil://config-changed", ());
    let _ = state.engine_tx.send(EngineCmd::RefreshSnapshot);
    Ok(info)
}

#[tauri::command]
pub async fn export_image_profile(
    monitor_id: String,
    profile: ImageAdjustmentProfile,
    state: State<'_, IpcState>,
) -> Result<Option<String>, String> {
    let mon = state
        .shared
        .monitors
        .read()
        .iter()
        .find(|m| m.id == monitor_id)
        .cloned()
        .ok_or_else(|| "Monitor not found".to_string())?;
    let backup = state
        .shared
        .runtime_state
        .read()
        .icc_backups
        .get(&monitor_id)
        .cloned();

    tauri::async_runtime::spawn_blocking(move || {
        let safe_name: String = profile
            .name
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else if c.is_whitespace() {
                    '-'
                } else {
                    '_'
                }
            })
            .collect();
        let safe_name = if safe_name.is_empty() {
            "custom".to_string()
        } else {
            safe_name
        };
        let mode_str = if profile.mode == ImageProfileMode::Hdr {
            "hdr"
        } else {
            "sdr"
        };
        let default_name = format!("oled-veil-{safe_name}-{mode_str}.icm");

        let Some(path) = rfd::FileDialog::new()
            .add_filter("ICC Color Profile", &["icm", "icc"])
            .set_file_name(&default_name)
            .save_file()
        else {
            return Ok(None);
        };

        let bytes = generate_profile_bytes_for_monitor(&mon, &profile, backup.as_ref());
        std::fs::write(&path, &bytes).map_err(|e| format!("Failed to write ICC profile: {e}"))?;
        Ok(Some(path.to_string_lossy().to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn prepare_preset_icc_profiles(state: State<'_, IpcState>) -> Result<usize, String> {
    let cfg = state.shared.config.read().clone();
    let mons = state.shared.monitors.read().clone();
    let backups = state.shared.runtime_state.read().icc_backups.clone();

    tauri::async_runtime::spawn_blocking(move || {
        prepare_preset_iccs_impl(&cfg, &mons, &backups).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
