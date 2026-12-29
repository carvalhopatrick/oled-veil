use crate::config::{load_config_from, load_state_from, portable_dir, save_state_to, ImageProfileMode, RuntimeState};
use crate::features::cursor::restore_system_cursors;
use crate::features::desktop_icons::restore_desktop_icons;
use crate::features::icc::revert_preset_icc_entry;
use crate::features::taskbar::restore_taskbar_hwnd_alpha;
use crate::monitors::{enumerate_monitors, set_monitor_hdr};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateEventW, OpenEventW, OpenProcess, SetEvent, WaitForMultipleObjects,
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, EVENT_MODIFY_STATE,
    INFINITE, PROCESS_SYNCHRONIZE, SYNCHRONIZATION_ACCESS_RIGHTS,
};

fn clean_event_name(pid: u32) -> String {
    format!("Local\\OledVeil_CleanShutdown_{pid}")
}

#[derive(Default)]
pub struct WatchdogController {
    child: Option<Child>,
    clean_event: Option<HANDLE>,
}

impl WatchdogController {
    pub fn ensure_running_and_save_state(&mut self, state: &RuntimeState) {
        let dir = portable_dir();
        let _ = save_state_to(&dir, state);

        if let Some(ref mut child) = self.child {
            if let Ok(None) = child.try_wait() {
                return;
            }
        }

        let pid = std::process::id();
        let ev_name_wide: Vec<u16> = clean_event_name(pid)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            if self.clean_event.is_none() {
                if let Ok(h) = CreateEventW(None, true, false, PCWSTR(ev_name_wide.as_ptr())) {
                    self.clean_event = Some(h);
                }
            }
        }

        if let Ok(exe) = std::env::current_exe() {
            let detached_flags = (DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).0;
            let breakaway_flags =
                (DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB).0;

            let spawn_with_flags = |flags: u32| {
                Command::new(&exe)
                    .arg("--watchdog")
                    .arg(pid.to_string())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(flags)
                    .spawn()
            };

            // Try breaking away from any parent Job Object so console/job kills don't terminate the watchdog;
            // fall back to detached + new process group if the job disallows breakaway.
            if let Ok(child) = spawn_with_flags(breakaway_flags).or_else(|_| spawn_with_flags(detached_flags)) {
                self.child = Some(child);
            }
        }
    }

    pub fn signal_clean_shutdown(&mut self) {
        if let Some(h) = self.clean_event.take() {
            unsafe {
                let _ = SetEvent(h);
                let _ = CloseHandle(h);
            }
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.wait();
        }
    }
}

impl Drop for WatchdogController {
    fn drop(&mut self) {
        self.signal_clean_shutdown();
    }
}

/// Runs inside `oled-veil.exe --watchdog <parent_pid>`.
/// Sleeps at ~0% CPU until either the clean-shutdown event is signaled or the parent process dies.
pub fn run_watchdog(parent_pid: u32) {
    let ev_name_wide: Vec<u16> = clean_event_name(parent_pid)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let Ok(parent_handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) else {
            // Parent already gone: run recovery immediately
            recover_from_dirty_state();
            return;
        };

        let clean_event = OpenEventW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000) | EVENT_MODIFY_STATE,
            false,
            PCWSTR(ev_name_wide.as_ptr()),
        )
        .ok();

        let wait_idx = if let Some(ev) = clean_event {
            let handles = [parent_handle, ev];
            WaitForMultipleObjects(&handles, false, INFINITE).0
        } else {
            windows::Win32::System::Threading::WaitForSingleObject(parent_handle, INFINITE).0
        };

        let _ = CloseHandle(parent_handle);
        if let Some(ev) = clean_event {
            let _ = CloseHandle(ev);
        }

        // Index 0 = parent process handle signaled (parent exited/crashed without signaling clean event)
        if wait_idx == WAIT_OBJECT_0.0 {
            recover_from_dirty_state();
        }
    }
}

pub fn recover_from_dirty_state() {
    let dir = portable_dir();
    let Ok(mut state) = load_state_from(&dir) else {
        return;
    };
    if !state.has_dirty_flags() {
        return;
    }

    if state.dirty_cursors_hidden {
        restore_system_cursors();
    }
    if state.dirty_desktop_icons_hidden {
        restore_desktop_icons();
    }
    for hwnd_raw in state.dirty_taskbar_hwnds.drain(..) {
        restore_taskbar_hwnd_alpha(hwnd_raw);
    }
    if !state.dirty_hdr_restore.is_empty() || !state.dirty_icc_restore.is_empty() {
        let mons = enumerate_monitors();
        for entry in state.dirty_hdr_restore.drain(..) {
            if let Some(m) = mons.iter().find(|m| m.id == entry.monitor_id) {
                if m.hdr_enabled != entry.original_hdr_enabled {
                    let _ = set_monitor_hdr(m, entry.original_hdr_enabled);
                }
            }
        }
        if !state.dirty_icc_restore.is_empty() {
            let cfg_opt = load_config_from(&dir).ok().map(|(c, _)| c);
            for entry in state.dirty_icc_restore.drain(..) {
                if let Some(m) = mons.iter().find(|m| m.id == entry.monitor_id) {
                    let restore_prof = if entry.mode == ImageProfileMode::Sdr
                        && entry.restore_oled_veil_active
                    {
                        cfg_opt.as_ref().and_then(|c| {
                            entry.restore_oled_veil_profile_id.as_deref().and_then(|id| {
                                c.image_adjustments.profiles.iter().find(|p| p.id == id)
                            })
                        })
                    } else {
                        None
                    };
                    revert_preset_icc_entry(m, &entry, restore_prof);
                }
            }
        }
    }

    state.clear_dirty_flags();
    let _ = save_state_to(&dir, &state);
}
