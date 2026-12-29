#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod context;
mod engine;
mod features;
mod hotkeys;
mod ipc;
mod monitors;
mod overlay;
mod tray;
mod updater;
mod watchdog;

use config::{load_config_from, load_state_from, portable_dir, DebugLogController};
use crossbeam_channel::Sender;
use engine::{spawn_engine_thread, EngineCmd, LiveSnapshot, SharedAppState};
use features::pixel_refresh::PixelRefreshStatus;
use ipc::IpcState;
use overlay::{spawn_win32_thread, SHOW_SETTINGS_MSG_NAME};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use tauri::RunEvent;
use tracing_subscriber::EnvFilter;
use windows::core::w;
use windows::Win32::Foundation::{BOOL, GetLastError, ERROR_ALREADY_EXISTS, LPARAM, WPARAM};
use windows::Win32::System::Console::{
    SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT,
    CTRL_SHUTDOWN_EVENT,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, RegisterWindowMessageW, HWND_BROADCAST,
};

static ENGINE_CMD_TX: OnceLock<Sender<EngineCmd>> = OnceLock::new();

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
    match ctrl_type {
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
        | CTRL_SHUTDOWN_EVENT => {
            watchdog::recover_from_dirty_state();
            if let Some(tx) = ENGINE_CMD_TX.get() {
                let _ = tx.send(EngineCmd::Quit);
            }
            BOOL::from(ctrl_type == CTRL_C_EVENT || ctrl_type == CTRL_BREAK_EVENT)
        }
        _ => BOOL(0),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // 1. Dispatch --watchdog <parent_pid> or --apply-icc <job> <res>
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--watchdog" {
        if let Ok(pid) = args[2].parse::<u32>() {
            watchdog::run_watchdog(pid);
        }
        return;
    }
    if args.len() >= 4 && args[1] == "--apply-icc" {
        let code = features::icc::run_elevated_icc_cli(&args[2], &args[3]);
        std::process::exit(code);
    }
    let start_minimized = args.iter().any(|a| a == "--minimized" || a == "--autostart");

    // 2. Single-instance mutex
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("Local\\OledVeil_SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let msg = RegisterWindowMessageW(SHOW_SETTINGS_MSG_NAME);
            if msg != 0 {
                let _ = PostMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0));
            }
            return;
        }
    }

    // 3. Startup crash recovery if previous run died abnormally
    watchdog::recover_from_dirty_state();

    // 4. Load portable config.toml & state.toml beside oled-veil.exe
    let dir = portable_dir();
    let (cfg, _) = load_config_from(&dir).unwrap_or_default();
    let rt_state = load_state_from(&dir).unwrap_or_default();

    let log_ctrl = DebugLogController::new(&dir, cfg.system.debug_logging);
    let _ = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("oled_veil=info"))
        .with_writer(log_ctrl.clone())
        .with_ansi(false)
        .try_init();

    let shared = Arc::new(SharedAppState {
        config: RwLock::new(cfg),
        runtime_state: RwLock::new(rt_state),
        live_snapshot: RwLock::new(LiveSnapshot {
            monitors: Vec::new(),
            paused: false,
            manual_dim: false,
            manual_blackout: false,
            peek_active: false,
            active_preset_id: None,
            active_preset_name: None,
            pinned_preset_id: String::new(),
            pixel_refresh_status: PixelRefreshStatus::Normal,
            pixel_refresh_percent: 0.0,
            pixel_refresh_elapsed: "0h 0m".to_string(),
            pixel_refresh_target: "4h 0m".to_string(),
            any_hdr_supported: false,
            update_status: updater::UpdateStatus::initial(),
        }),
        monitors: RwLock::new(Vec::new()),
        update_status: RwLock::new(updater::UpdateStatus::initial()),
        update_check_running: AtomicBool::new(false),
        settings_open: AtomicBool::new(false),
        quitting: AtomicBool::new(false),
        log_ctrl,
    });

    let (win32_evt_tx, win32_evt_rx) = crossbeam_channel::unbounded();
    let (engine_cmd_tx, engine_cmd_rx) = crossbeam_channel::unbounded::<EngineCmd>();
    let _ = ENGINE_CMD_TX.set(engine_cmd_tx.clone());
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
    }
    let win32_handle = spawn_win32_thread(win32_evt_tx);

    let shared_for_setup = shared.clone();
    let tx_for_setup = engine_cmd_tx.clone();
    let shared_for_run = shared.clone();

    let app = tauri::Builder::default()
        .manage(IpcState {
            shared: shared.clone(),
            engine_tx: engine_cmd_tx.clone(),
        })
        .invoke_handler(tauri::generate_handler![
            ipc::get_config,
            ipc::update_config,
            ipc::get_live_snapshot,
            ipc::list_running_apps_cmd,
            ipc::action_toggle_pause,
            ipc::action_manual_dim,
            ipc::action_manual_blackout,
            ipc::action_toggle_hdr,
            ipc::action_toggle_monitor_hdr,
            ipc::action_pin_preset,
            ipc::action_mark_pixel_refreshed,
            ipc::action_test_auto_dim,
            ipc::action_test_browser_dim,
            ipc::action_test_long_idle,
            ipc::action_test_pixel_refresh,
            ipc::action_launch_zone_editor,
            ipc::action_identify_monitors,
            ipc::action_restore_emergency,
            ipc::reset_section,
            ipc::import_config,
            ipc::export_config,
            ipc::open_log_folder,
            ipc::pick_exe_file,
            ipc::action_check_for_updates,
            ipc::open_external_url,
            ipc::get_monitor_color_info,
            ipc::apply_image_profile,
            ipc::restore_image_profile,
            ipc::export_image_profile,
            ipc::prepare_preset_icc_profiles,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let handle_for_win = handle.clone();
            let tx_for_win = tx_for_setup.clone();
            spawn_engine_thread(
                handle,
                shared_for_setup,
                win32_handle,
                win32_evt_rx,
                engine_cmd_rx,
                tx_for_setup,
            );
            if !start_minimized {
                let _ = ipc::open_settings_window(&handle_for_win, &tx_for_win);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Failed to build Tauri application");

    app.run(move |_app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if !shared_for_run.quitting.load(Ordering::SeqCst) {
                // Keep daemon & tray alive when Settings WebView2 window is destroyed
                api.prevent_exit();
            }
        }
    });
}
