pub mod bitmap;

use crate::context::input::{handle_wm_input, register_raw_input, InputEvent};
use crate::hotkeys::HotkeyBindings;
use crate::monitors::RectI;
use crate::overlay::bitmap::{CachedDib, DibShape};
use crossbeam_channel::{Receiver, Sender};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::time::Instant;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_EXCLUDED_FROM_PEEK, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    FrameRect, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER,
    DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, FF_SWISS, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HDC,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
    POWERBROADCAST_SETTING,
};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindow, GetWindowLongPtrW, GetWindowLongW, IsWindow, IsWindowVisible, KillTimer,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowLongW, SetWindowPos,
    ShowWindow, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_FOCUS, EVENT_OBJECT_SHOW,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MOVESIZEEND, GWL_EXSTYLE, GWLP_USERDATA, GW_HWNDPREV,
    HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, LWA_ALPHA, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND,
    PBT_POWERSETTINGCHANGE, REGISTER_NOTIFICATION_FLAGS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY,
    WM_INPUT, WM_NCDESTROY, WM_PAINT, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_OVERLAPPED, WS_POPUP, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

const WM_APP_WAKE: u32 = WM_APP + 1;
const FADE_TIMER_ID: usize = 1;
const FADE_INTERVAL_MS: u32 = 16;
const IDENTIFY_TIMER_ID: usize = 2;
const IDENTIFY_DURATION_MS: u32 = 3000;

pub const SHOW_SETTINGS_MSG_NAME: PCWSTR = w!("OledVeil_ShowSettings");
const CONTROL_CLASS_NAME: PCWSTR = w!("OledVeilControlWnd");
const OVERLAY_CLASS_NAME: PCWSTR = w!("OledVeilOverlayWnd");
const IDENTIFY_CLASS_NAME: PCWSTR = w!("OledVeilIdentifyWnd");

#[derive(Debug, Clone)]
pub struct IdentifyDisplayItem {
    pub index: usize,
    pub friendly_name: String,
    pub gdi_label: String,
    pub detail: String,
    pub rect: RectI,
    pub dpi_scale: f32,
    pub protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OverlayKey {
    FullScreen(String),
    LongIdleFallback(String),
    BrowserTop(isize),
    BrowserLeft(isize),
    BrowserRight(isize),
    Taskbar(isize),
    Zone(isize, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum OverlayVisual {
    SolidRect,
    Shaped(DibShape),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayZOrder {
    Topmost,
    TopmostAbove(isize),
    AboveTarget(isize),
}

#[derive(Debug, Clone)]
pub struct OverlaySpec {
    pub key: OverlayKey,
    pub rect: RectI,
    pub target_alpha: u8,
    pub fade_ms: u32,
    pub visual: OverlayVisual,
    pub z_order: OverlayZOrder,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum Win32Cmd {
    ApplyOverlays {
        specs: Vec<OverlaySpec>,
        /// Any active keys NOT in `specs` will fade out over `remove_fade_ms` (capped at wake_fade_ms)
        remove_fade_ms: u32,
    },
    RemoveOverlay {
        key: OverlayKey,
        fade_ms: u32,
    },
    RemoveOverlaysByPrefix {
        prefix: OverlayPrefix,
        fade_ms: u32,
    },
    UpdateHotkeys(HotkeyBindings),
    EnsureRawInput,
    LaunchZoneEditor(crate::features::zones::ZoneEditorInit),
    ShowIdentifyOverlays(Vec<IdentifyDisplayItem>),
    Quit,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayPrefix {
    All,
    Browser,
    Taskbar,
    Zones,
    LongIdleFallback,
}

impl OverlayPrefix {
    pub fn matches(&self, key: &OverlayKey) -> bool {
        match self {
            OverlayPrefix::All => true,
            OverlayPrefix::Browser => matches!(
                key,
                OverlayKey::BrowserTop(_) | OverlayKey::BrowserLeft(_) | OverlayKey::BrowserRight(_)
            ),
            OverlayPrefix::Taskbar => matches!(key, OverlayKey::Taskbar(_)),
            OverlayPrefix::Zones => matches!(key, OverlayKey::Zone(_, _)),
            OverlayPrefix::LongIdleFallback => matches!(key, OverlayKey::LongIdleFallback(_)),
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum Win32Event {
    Input(InputEvent),
    DisplayChanged,
    SessionLocked(bool),
    DisplayPowerOn(bool),
    SystemSuspend,
    SystemResume,
    TaskbarCreated,
    ForegroundChanged(isize),
    WindowLocationChanged(isize),
    WindowDestroyed(isize),
    WindowMoveSizeEnd(isize),
    FocusChanged(isize),
    DesktopListViewShown(isize),
    HotkeyTriggered(i32),
    ShowSettingsRequested,
    ZoneEditorSaved(Vec<crate::config::ZoneAppConfig>),
    SessionEnding,
}

struct OverlaySlot {
    hwnd: HWND,
    rect: RectI,
    visual: OverlayVisual,
    z_order: OverlayZOrder,
    cached_dib: Option<CachedDib>,
    current_alpha: u8,
    start_alpha: u8,
    target_alpha: u8,
    fade_start: Instant,
    fade_duration_ms: u32,
    visible: bool,
    pending_remove: bool,
}

#[derive(Clone)]
pub struct Win32Handle {
    cmd_tx: Sender<Win32Cmd>,
    control_hwnd: ArcControlHwnd,
    last_raw_hid_seen_ms: std::sync::Arc<AtomicU64>,
}

#[derive(Clone)]
struct ArcControlHwnd(std::sync::Arc<AtomicIsize>);

impl Win32Handle {
    pub fn send(&self, cmd: Win32Cmd) {
        let _ = self.cmd_tx.send(cmd);
        let raw = self.control_hwnd.0.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut c_void), WM_APP_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn last_raw_hid_seen_ms(&self) -> u64 {
        self.last_raw_hid_seen_ms.load(Ordering::Acquire)
    }
}

struct ThreadState {
    cmd_rx: Receiver<Win32Cmd>,
    evt_tx: Sender<Win32Event>,
    control_hwnd: HWND,
    msg_taskbar_created: u32,
    msg_show_settings: u32,
    slots: HashMap<OverlayKey, OverlaySlot>,
    owned_hwnds: HashSet<isize>,
    identify_hwnds: Vec<HWND>,
    fade_timer_active: bool,
    hotkeys: HotkeyBindings,
    hid_gamepad: crate::context::gamepad::HidGamepadTracker,
    last_raw_hid_seen_ms: std::sync::Arc<AtomicU64>,
}

thread_local! {
    static THREAD_STATE: std::cell::RefCell<Option<Box<ThreadState>>> = const { std::cell::RefCell::new(None) };
    static EVT_TX_HOOK: std::cell::RefCell<Option<Sender<Win32Event>>> = const { std::cell::RefCell::new(None) };
}

pub fn spawn_win32_thread(evt_tx: Sender<Win32Event>) -> Win32Handle {
    let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
    let control_hwnd_arc = std::sync::Arc::new(AtomicIsize::new(0));
    let control_hwnd_clone = control_hwnd_arc.clone();
    let last_raw_hid_seen_ms = std::sync::Arc::new(AtomicU64::new(0));
    let last_raw_hid_seen_ms_clone = last_raw_hid_seen_ms.clone();

    std::thread::Builder::new()
        .name("oled-veil-win32".to_string())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            run_win32_loop(cmd_rx, evt_tx, control_hwnd_clone, last_raw_hid_seen_ms_clone);
            CoUninitialize();
        })
        .expect("Failed to spawn Win32 overlay thread");

    Win32Handle {
        cmd_tx,
        control_hwnd: ArcControlHwnd(control_hwnd_arc),
        last_raw_hid_seen_ms,
    }
}

unsafe fn run_win32_loop(
    cmd_rx: Receiver<Win32Cmd>,
    evt_tx: Sender<Win32Event>,
    control_hwnd_out: std::sync::Arc<AtomicIsize>,
    last_raw_hid_seen_ms: std::sync::Arc<AtomicU64>,
) {
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let black_brush = CreateSolidBrush(COLORREF(0));

    let ctrl_wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(control_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: CONTROL_CLASS_NAME,
        ..Default::default()
    };
    RegisterClassExW(&ctrl_wc);

    let ovl_wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(overlay_wnd_proc),
        hInstance: hinstance.into(),
        hbrBackground: black_brush,
        lpszClassName: OVERLAY_CLASS_NAME,
        ..Default::default()
    };
    RegisterClassExW(&ovl_wc);

    let id_wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(identify_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: IDENTIFY_CLASS_NAME,
        ..Default::default()
    };
    RegisterClassExW(&id_wc);

    // Hidden top-level WS_OVERLAPPED window (NOT HWND_MESSAGE) so broadcasts are delivered.
    let control_hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        CONTROL_CLASS_NAME,
        w!("OLED Veil Control"),
        WS_OVERLAPPED,
        0,
        0,
        0,
        0,
        None,
        None,
        hinstance,
        None,
    )
    .expect("Failed to create Win32 control window");

    let msg_taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
    let msg_show_settings = RegisterWindowMessageW(SHOW_SETTINGS_MSG_NAME);

    register_raw_input(control_hwnd);
    let _ = WTSRegisterSessionNotification(control_hwnd, NOTIFY_FOR_THIS_SESSION);
    let power_notify: HPOWERNOTIFY = RegisterPowerSettingNotification(
        control_hwnd,
        &GUID_CONSOLE_DISPLAY_STATE,
        REGISTER_NOTIFICATION_FLAGS(0),
    )
    .unwrap_or_default();

    EVT_TX_HOOK.with(|cell| {
        *cell.borrow_mut() = Some(evt_tx.clone());
    });

    let hooks = install_win_event_hooks();

    THREAD_STATE.with(|cell| {
        *cell.borrow_mut() = Some(Box::new(ThreadState {
            cmd_rx,
            evt_tx,
            control_hwnd,
            msg_taskbar_created,
            msg_show_settings,
            slots: HashMap::new(),
            owned_hwnds: HashSet::new(),
            identify_hwnds: Vec::new(),
            fade_timer_active: false,
            hotkeys: HotkeyBindings::default(),
            hid_gamepad: crate::context::gamepad::HidGamepadTracker::default(),
            last_raw_hid_seen_ms,
        }));
    });

    control_hwnd_out.store(control_hwnd.0 as isize, Ordering::Release);
    // Drain any commands queued before HWND was stored
    let _ = PostMessageW(control_hwnd, WM_APP_WAKE, WPARAM(0), LPARAM(0));

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    for h in hooks {
        if !h.is_invalid() {
            let _ = UnhookWinEvent(h);
        }
    }
    if !power_notify.is_invalid() {
        let _ = UnregisterPowerSettingNotification(power_notify);
    }
    let _ = WTSUnRegisterSessionNotification(control_hwnd);

    THREAD_STATE.with(|cell| {
        if let Some(mut state) = cell.borrow_mut().take() {
            state.hotkeys.unregister_all(state.control_hwnd);
            for (_, slot) in state.slots.drain() {
                let _ = DestroyWindow(slot.hwnd);
            }
        }
    });
    EVT_TX_HOOK.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

unsafe fn install_win_event_hooks() -> Vec<HWINEVENTHOOK> {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let events = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
        (EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS),
        (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW),
    ];
    events
        .iter()
        .map(|&(min, max)| SetWinEventHook(min, max, None, Some(win_event_proc), 0, 0, flags))
        .collect()
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 || hwnd.is_invalid() {
        return;
    }
    let raw = hwnd.0 as isize;
    EVT_TX_HOOK.with(|cell| {
        if let Some(ref tx) = *cell.borrow() {
            let ev = match event {
                EVENT_SYSTEM_FOREGROUND => Some(Win32Event::ForegroundChanged(raw)),
                EVENT_OBJECT_DESTROY => Some(Win32Event::WindowDestroyed(raw)),
                EVENT_SYSTEM_MOVESIZEEND => Some(Win32Event::WindowMoveSizeEnd(raw)),
                EVENT_OBJECT_FOCUS => Some(Win32Event::FocusChanged(raw)),
                EVENT_OBJECT_SHOW => {
                    if crate::features::desktop_icons::is_desktop_listview_hwnd(hwnd) {
                        Some(Win32Event::DesktopListViewShown(raw))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(e) = ev {
                let _ = tx.send(e);
            }
        }
    });
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn control_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_QUERYENDSESSION {
        return LRESULT(1);
    }

    let mut handled = false;
    let mut deferred_zone_editor: Option<(
        crate::features::zones::ZoneEditorInit,
        Sender<Win32Event>,
    )> = None;

    THREAD_STATE.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return;
        };
        let Some(ref mut state) = *borrow else {
            return;
        };

        if msg == state.msg_taskbar_created && msg != 0 {
            let _ = state.evt_tx.send(Win32Event::TaskbarCreated);
            handled = true;
            return;
        }
        if msg == state.msg_show_settings && msg != 0 {
            let _ = state.evt_tx.send(Win32Event::ShowSettingsRequested);
            handled = true;
            return;
        }

        match msg {
            WM_APP_WAKE => {
                deferred_zone_editor = process_commands(state);
                handled = true;
            }
            WM_TIMER if wparam.0 == FADE_TIMER_ID => {
                tick_fades(state);
                handled = true;
            }
            WM_TIMER if wparam.0 == IDENTIFY_TIMER_ID => {
                clear_identify_overlays(state);
                handled = true;
            }
            WM_INPUT => {
                if let Some(ev) = handle_wm_input(
                    lparam,
                    &mut state.hid_gamepad,
                    &state.last_raw_hid_seen_ms,
                ) {
                    let _ = state.evt_tx.send(Win32Event::Input(ev));
                }
                // DefWindowProcW must still run for WM_INPUT cleanup
            }
            WM_HOTKEY => {
                let _ = state.evt_tx.send(Win32Event::HotkeyTriggered(wparam.0 as i32));
                handled = true;
            }
            WM_DISPLAYCHANGE => {
                let _ = state.evt_tx.send(Win32Event::DisplayChanged);
                handled = true;
            }
            WM_WTSSESSION_CHANGE => {
                match wparam.0 as u32 {
                    WTS_SESSION_LOCK => {
                        let _ = state.evt_tx.send(Win32Event::SessionLocked(true));
                    }
                    WTS_SESSION_UNLOCK => {
                        let _ = state.evt_tx.send(Win32Event::SessionLocked(false));
                    }
                    _ => {}
                }
                handled = true;
            }
            WM_POWERBROADCAST => {
                match wparam.0 as u32 {
                    PBT_APMSUSPEND => {
                        let _ = state.evt_tx.send(Win32Event::SystemSuspend);
                    }
                    PBT_APMRESUMEAUTOMATIC => {
                        let _ = state.evt_tx.send(Win32Event::SystemResume);
                    }
                    PBT_POWERSETTINGCHANGE => {
                        let pbs = &*(lparam.0 as *const POWERBROADCAST_SETTING);
                        if pbs.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && pbs.DataLength >= 4 {
                            let val = *(pbs.Data.as_ptr() as *const u32);
                            // 0 = off, 1 = on, 2 = dimmed
                            let _ = state.evt_tx.send(Win32Event::DisplayPowerOn(val != 0));
                        }
                    }
                    _ => {}
                }
                handled = true;
            }
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    crate::watchdog::recover_from_dirty_state();
                    let _ = state.evt_tx.send(Win32Event::SessionEnding);
                }
                handled = true;
            }
            WM_DESTROY => {
                clear_identify_overlays(state);
                PostQuitMessage(0);
                handled = true;
            }
            _ => {}
        }
    });

    if let Some((init, tx)) = deferred_zone_editor {
        crate::features::zones::launch_native_zone_editor(init, tx);
    }

    if handled {
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe fn process_commands(
    state: &mut ThreadState,
) -> Option<(crate::features::zones::ZoneEditorInit, Sender<Win32Event>)> {
    let mut deferred_zone_editor = None;
    while let Ok(cmd) = state.cmd_rx.try_recv() {
        match cmd {
            Win32Cmd::ApplyOverlays {
                specs,
                remove_fade_ms,
            } => {
                let active_keys: HashSet<OverlayKey> =
                    specs.iter().map(|s| s.key.clone()).collect();
                for (k, slot) in state.slots.iter_mut() {
                    if !active_keys.contains(k) && !slot.pending_remove {
                        slot.pending_remove = true;
                        set_slot_target(slot, 0, remove_fade_ms);
                    }
                }
                for spec in specs {
                    apply_overlay_spec(state, spec);
                }
                ensure_fade_timer(state);
            }
            Win32Cmd::RemoveOverlay { key, fade_ms } => {
                if let Some(slot) = state.slots.get_mut(&key) {
                    slot.pending_remove = true;
                    set_slot_target(slot, 0, fade_ms);
                    ensure_fade_timer(state);
                }
            }
            Win32Cmd::RemoveOverlaysByPrefix { prefix, fade_ms } => {
                for (k, slot) in state.slots.iter_mut() {
                    if prefix.matches(k) && !slot.pending_remove {
                        slot.pending_remove = true;
                        set_slot_target(slot, 0, fade_ms);
                    }
                }
                ensure_fade_timer(state);
            }
            Win32Cmd::UpdateHotkeys(new_bindings) => {
                state.hotkeys.apply(state.control_hwnd, new_bindings);
            }
            Win32Cmd::EnsureRawInput => {
                crate::context::input::ensure_raw_input_registered(state.control_hwnd);
            }
            Win32Cmd::LaunchZoneEditor(init) => {
                deferred_zone_editor = Some((init, state.evt_tx.clone()));
            }
            Win32Cmd::ShowIdentifyOverlays(items) => {
                show_identify_overlays(state, items);
            }
            Win32Cmd::Quit => {
                let _ = DestroyWindow(state.control_hwnd);
            }
        }
    }
    deferred_zone_editor
}

unsafe fn create_overlay_hwnd(rect: RectI, topmost: bool) -> Option<HWND> {
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let mut ex_style =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
    if topmost {
        ex_style |= WS_EX_TOPMOST;
    }
    let hwnd = CreateWindowExW(
        ex_style,
        OVERLAY_CLASS_NAME,
        w!("OLED Veil Overlay"),
        WS_POPUP,
        rect.left,
        rect.top,
        rect.width().max(1),
        rect.height().max(1),
        None,
        None,
        hinstance,
        None,
    )
    .ok()?;

    let val: i32 = 1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_EXCLUDED_FROM_PEEK,
        &val as *const _ as *const c_void,
        std::mem::size_of::<i32>() as u32,
    );
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_TRANSITIONS_FORCEDISABLED,
        &val as *const _ as *const c_void,
        std::mem::size_of::<i32>() as u32,
    );
    Some(hwnd)
}

unsafe fn apply_overlay_spec(state: &mut ThreadState, spec: OverlaySpec) {
    let is_topmost = matches!(
        spec.z_order,
        OverlayZOrder::Topmost | OverlayZOrder::TopmostAbove(_)
    );

    if !state.slots.contains_key(&spec.key) {
        if spec.target_alpha == 0 {
            return;
        }
        let Some(hwnd) = create_overlay_hwnd(spec.rect, is_topmost) else {
            return;
        };
        state.owned_hwnds.insert(hwnd.0 as isize);
        let mut slot = OverlaySlot {
            hwnd,
            rect: spec.rect,
            visual: spec.visual.clone(),
            z_order: spec.z_order,
            cached_dib: None,
            current_alpha: 0,
            start_alpha: 0,
            target_alpha: 0,
            fade_start: Instant::now(),
            fade_duration_ms: 0,
            visible: false,
            pending_remove: false,
        };
        rebuild_slot_dib_if_needed(&mut slot);
        set_slot_target(&mut slot, spec.target_alpha, spec.fade_ms);
        render_slot(&mut slot, &state.owned_hwnds);
        state.slots.insert(spec.key, slot);
        return;
    }

    let needs_restack = {
        let slot = &state.slots[&spec.key];
        slot.visible
            && (slot.current_alpha > 0 || slot.target_alpha > 0)
            && !is_slot_z_order_correct(slot.hwnd, spec.z_order, &state.owned_hwnds)
    };

    let slot = state.slots.get_mut(&spec.key).unwrap();
    slot.pending_remove = false;
    let rect_changed = slot.rect != spec.rect;
    let visual_changed = slot.visual != spec.visual;
    let mode_changed = std::mem::discriminant(&slot.visual) != std::mem::discriminant(&spec.visual);
    let z_changed = slot.z_order != spec.z_order;

    if mode_changed {
        // Win32 requires resetting WS_EX_LAYERED before switching between SetLayeredWindowAttributes and UpdateLayeredWindow
        let ex = GetWindowLongW(slot.hwnd, GWL_EXSTYLE) as u32;
        SetWindowLongW(slot.hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as i32);
        SetWindowLongW(slot.hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as i32);
    }

    slot.rect = spec.rect;
    slot.visual = spec.visual;
    slot.z_order = spec.z_order;

    if visual_changed || rect_changed {
        rebuild_slot_dib_if_needed(slot);
    }
    let target_changed = slot.target_alpha != spec.target_alpha;
    if target_changed {
        set_slot_target(slot, spec.target_alpha, spec.fade_ms);
    }
    if rect_changed || visual_changed || z_changed || (target_changed && spec.fade_ms == 0) {
        render_slot(slot, &state.owned_hwnds);
    } else if needs_restack {
        restack_slot(slot, &state.owned_hwnds);
    }
}

fn rebuild_slot_dib_if_needed(slot: &mut OverlaySlot) {
    match &slot.visual {
        OverlayVisual::SolidRect => {
            slot.cached_dib = None;
        }
        OverlayVisual::Shaped(shape) => {
            let needs_rebuild = match &slot.cached_dib {
                Some(dib) => &dib.shape != shape,
                None => true,
            };
            if needs_rebuild {
                slot.cached_dib = CachedDib::new(shape.clone());
            }
        }
    }
}

fn set_slot_target(slot: &mut OverlaySlot, target: u8, fade_ms: u32) {
    slot.start_alpha = slot.current_alpha;
    slot.target_alpha = target;
    slot.fade_start = Instant::now();
    slot.fade_duration_ms = fade_ms;
    if fade_ms == 0 {
        slot.current_alpha = target;
    }
}

unsafe fn tick_fades(state: &mut ThreadState) {
    let now = Instant::now();
    let mut any_fading = false;
    let mut to_remove = Vec::new();

    for (key, slot) in state.slots.iter_mut() {
        if slot.current_alpha != slot.target_alpha {
            let elapsed_ms = now.duration_since(slot.fade_start).as_secs_f32() * 1000.0;
            let dur = slot.fade_duration_ms.max(1) as f32;
            let t = (elapsed_ms / dur).clamp(0.0, 1.0);
            let eased = if slot.target_alpha > slot.start_alpha {
                // easeOutCubic on fade-in
                1.0 - (1.0 - t).powi(3)
            } else {
                // easeOutQuad on fast wake fade-out
                1.0 - (1.0 - t).powi(2)
            };
            let diff = slot.target_alpha as f32 - slot.start_alpha as f32;
            let next_alpha = (slot.start_alpha as f32 + diff * eased).round().clamp(0.0, 255.0) as u8;
            slot.current_alpha = if t >= 1.0 { slot.target_alpha } else { next_alpha };
            render_slot(slot, &state.owned_hwnds);
        }

        if slot.current_alpha != slot.target_alpha {
            any_fading = true;
        } else if slot.pending_remove && slot.current_alpha == 0 {
            to_remove.push(key.clone());
        }
    }

    for k in to_remove {
        if let Some(slot) = state.slots.remove(&k) {
            state.owned_hwnds.remove(&(slot.hwnd.0 as isize));
            let _ = DestroyWindow(slot.hwnd);
        }
    }

    if !any_fading {
        let _ = KillTimer(state.control_hwnd, FADE_TIMER_ID);
        state.fade_timer_active = false;
    }
}

unsafe fn ensure_fade_timer(state: &mut ThreadState) {
    let any_fading = state
        .slots
        .values()
        .any(|s| s.current_alpha != s.target_alpha || s.pending_remove);
    if any_fading && !state.fade_timer_active {
        SetTimer(state.control_hwnd, FADE_TIMER_ID, FADE_INTERVAL_MS, None);
        state.fade_timer_active = true;
    }
}

unsafe fn render_slot(slot: &mut OverlaySlot, owned_hwnds: &HashSet<isize>) {
    if slot.current_alpha == 0 && slot.target_alpha == 0 {
        if slot.visible {
            let _ = ShowWindow(slot.hwnd, SW_HIDE);
            slot.visible = false;
        }
        return;
    }

    let w = slot.rect.width().max(1);
    let h = slot.rect.height().max(1);

    let (band_switch, insert_after) =
        compute_z_order_placement(slot.hwnd, slot.z_order, owned_hwnds);
    if let Some(band_hwnd) = band_switch {
        let _ = SetWindowPos(
            slot.hwnd,
            band_hwnd,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
    let mut flags = SWP_NOACTIVATE;
    if !slot.visible {
        flags |= SWP_SHOWWINDOW;
        slot.visible = true;
    }
    let _ = SetWindowPos(
        slot.hwnd,
        insert_after,
        slot.rect.left,
        slot.rect.top,
        w,
        h,
        flags,
    );

    match (&slot.visual, &slot.cached_dib) {
        (OverlayVisual::Shaped(_), Some(dib)) => {
            let pt_dst = POINT {
                x: slot.rect.left,
                y: slot.rect.top,
            };
            let size = SIZE {
                cx: dib.width,
                cy: dib.height,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: slot.current_alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                slot.hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                dib.hdc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
        _ => {
            let _ = SetLayeredWindowAttributes(slot.hwnd, COLORREF(0), slot.current_alpha, LWA_ALPHA);
        }
    }
}

/// Re-applies only Z-order for an already-visible overlay whose target window jumped ahead of it
/// (e.g. switching away from a dimmed browser window and back to it).
unsafe fn restack_slot(slot: &OverlaySlot, owned_hwnds: &HashSet<isize>) {
    let (band_switch, insert_after) =
        compute_z_order_placement(slot.hwnd, slot.z_order, owned_hwnds);
    if let Some(band_hwnd) = band_switch {
        let _ = SetWindowPos(
            slot.hwnd,
            band_hwnd,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
    let _ = SetWindowPos(
        slot.hwnd,
        insert_after,
        0,
        0,
        0,
        0,
        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
    );
}

/// Checks whether `slot_hwnd` is still stacked immediately above its target window (allowing only
/// our own overlay windows and invisible windows in the same topmost band between them).
unsafe fn is_slot_z_order_correct(
    slot_hwnd: HWND,
    z_order: OverlayZOrder,
    owned_hwnds: &HashSet<isize>,
) -> bool {
    match z_order {
        OverlayZOrder::Topmost => {
            let ex = GetWindowLongW(slot_hwnd, GWL_EXSTYLE) as u32;
            (ex & WS_EX_TOPMOST.0) != 0
        }
        OverlayZOrder::TopmostAbove(target_raw) => {
            let ex = GetWindowLongW(slot_hwnd, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_TOPMOST.0) == 0 {
                return false;
            }
            let target = HWND(target_raw as *mut c_void);
            if !target.is_invalid()
                && IsWindow(target).as_bool()
                && IsWindowVisible(target).as_bool()
            {
                let mut cur = GetWindow(slot_hwnd, GW_HWNDPREV).unwrap_or_default();
                let mut steps = 0usize;
                while !cur.is_invalid() && steps < 256 {
                    steps += 1;
                    if cur == target {
                        return false;
                    }
                    cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
                }
            }
            true
        }
        OverlayZOrder::AboveTarget(target_raw) => {
            let target = HWND(target_raw as *mut c_void);
            if target.is_invalid() || !IsWindow(target).as_bool() {
                return true;
            }
            let target_topmost =
                (GetWindowLongW(target, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            let slot_topmost =
                (GetWindowLongW(slot_hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            if target_topmost != slot_topmost {
                return false;
            }
            let mut cur = GetWindow(target, GW_HWNDPREV).unwrap_or_default();
            let mut steps = 0usize;
            while !cur.is_invalid() && steps < 256 {
                steps += 1;
                if cur == slot_hwnd {
                    return true;
                }
                let cur_topmost =
                    (GetWindowLongW(cur, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                if cur_topmost != target_topmost {
                    return false;
                }
                if !owned_hwnds.contains(&(cur.0 as isize)) && IsWindowVisible(cur).as_bool() {
                    return false;
                }
                cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
            }
            false
        }
    }
}

/// Computes an optional topmost-band transition HWND plus the `hWndInsertAfter` HWND for `SetWindowPos`.
/// For window-attached overlays (Browser/Zones), walks `GW_HWNDPREV` above the target window within the
/// target's topmost/non-topmost band (skipping our own overlay HWNDs) so unrelated foreground windows
/// naturally occlude background strips while foreground targets get `HWND_TOP`/`HWND_TOPMOST`.
unsafe fn compute_z_order_placement(
    slot_hwnd: HWND,
    z_order: OverlayZOrder,
    owned_hwnds: &HashSet<isize>,
) -> (Option<HWND>, HWND) {
    match z_order {
        OverlayZOrder::Topmost | OverlayZOrder::TopmostAbove(_) => (None, HWND_TOPMOST),
        OverlayZOrder::AboveTarget(target_raw) => {
            let target = HWND(target_raw as *mut c_void);
            if target.is_invalid() || !IsWindow(target).as_bool() {
                return (None, HWND_TOP);
            }
            let target_topmost =
                (GetWindowLongW(target, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            let slot_topmost =
                (GetWindowLongW(slot_hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;

            let mut prev = GetWindow(target, GW_HWNDPREV).unwrap_or_default();
            let mut steps = 0usize;
            while !prev.is_invalid() && steps < 256 {
                steps += 1;
                let prev_topmost =
                    (GetWindowLongW(prev, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                if prev_topmost != target_topmost {
                    // Crossed band boundary: target is at the top of its band.
                    prev = HWND::default();
                    break;
                }
                if owned_hwnds.contains(&(prev.0 as isize)) {
                    prev = GetWindow(prev, GW_HWNDPREV).unwrap_or_default();
                    continue;
                }
                break;
            }

            if target_topmost {
                let band_switch = (!slot_topmost).then_some(HWND_TOPMOST);
                let insert_after = if prev.is_invalid() {
                    HWND_TOPMOST
                } else {
                    prev
                };
                (band_switch, insert_after)
            } else {
                let band_switch = slot_topmost.then_some(HWND_NOTOPMOST);
                let insert_after = if prev.is_invalid() { HWND_TOP } else { prev };
                (band_switch, insert_after)
            }
        }
    }
}

unsafe fn clear_identify_overlays(state: &mut ThreadState) {
    let _ = KillTimer(state.control_hwnd, IDENTIFY_TIMER_ID);
    for hwnd in state.identify_hwnds.drain(..) {
        let _ = DestroyWindow(hwnd);
    }
}

unsafe fn show_identify_overlays(state: &mut ThreadState, items: Vec<IdentifyDisplayItem>) {
    clear_identify_overlays(state);
    if items.is_empty() {
        return;
    }

    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let val_one: i32 = 1;
    let round_pref = DWMWCP_ROUND;

    for item in items {
        let scale = item.dpi_scale.clamp(1.0, 3.0);
        let card_w = ((440.0 * scale).round() as i32)
            .min(item.rect.width().saturating_sub(32))
            .max(240);
        let card_h = ((230.0 * scale).round() as i32)
            .min(item.rect.height().saturating_sub(32))
            .max(150);
        let x = item.rect.left + (item.rect.width() - card_w) / 2;
        let y = item.rect.top + (item.rect.height() - card_h) / 2;

        let data_ptr = Box::into_raw(Box::new(item));
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            IDENTIFY_CLASS_NAME,
            w!("OLED Veil Identify"),
            WS_POPUP,
            x,
            y,
            card_w,
            card_h,
            None,
            None,
            hinstance,
            None,
        ) else {
            drop(Box::from_raw(data_ptr));
            continue;
        };

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, data_ptr as isize);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_EXCLUDED_FROM_PEEK,
            &val_one as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &val_one as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round_pref as *const _ as *const c_void,
            std::mem::size_of_val(&round_pref) as u32,
        );
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 238, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        state.identify_hwnds.push(hwnd);
    }

    if !state.identify_hwnds.is_empty() {
        let _ = SetTimer(
            state.control_hwnd,
            IDENTIFY_TIMER_ID,
            IDENTIFY_DURATION_MS,
            None,
        );
    }
}

unsafe fn draw_centered_text(
    hdc: HDC,
    text: &str,
    rect: &mut RECT,
    font_px: i32,
    weight: i32,
    color: COLORREF,
) {
    let font = CreateFontW(
        -font_px,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        CLEARTYPE_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
        w!("Segoe UI"),
    );
    let old_font = SelectObject(hdc, font);
    SetTextColor(hdc, color);
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if !wide.is_empty() {
        let _ = DrawTextW(
            hdc,
            &mut wide,
            rect,
            DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
    }
    SelectObject(hdc, old_font);
    let _ = DeleteObject(font);
}

unsafe extern "system" fn identify_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);

            let bg_brush = CreateSolidBrush(COLORREF(0x0019_1310));
            let _ = FillRect(hdc, &rc, bg_brush);
            let _ = DeleteObject(bg_brush);

            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const IdentifyDisplayItem;
            if !ptr.is_null() {
                let data = &*ptr;
                let border_color = if data.protected {
                    COLORREF(0x00A6_B814) // #14B8A6
                } else {
                    COLORREF(0x0069_5547) // #475569
                };
                let border_brush = CreateSolidBrush(border_color);
                let _ = FrameRect(hdc, &rc, border_brush);
                let inner = RECT {
                    left: rc.left + 1,
                    top: rc.top + 1,
                    right: rc.right - 1,
                    bottom: rc.bottom - 1,
                };
                let _ = FrameRect(hdc, &inner, border_brush);
                let _ = DeleteObject(border_brush);

                SetBkMode(hdc, TRANSPARENT);
                let scale = data.dpi_scale.clamp(1.0, 3.0);
                let w = (rc.right - rc.left).max(1);
                let h = (rc.bottom - rc.top).max(1);
                let pad_x = (16.0 * scale).round() as i32;
                let pad_top = (12.0 * scale).round() as i32;

                let mut num_rc = RECT {
                    left: pad_x,
                    top: pad_top,
                    right: (w - pad_x).max(pad_x + 1),
                    bottom: (h * 54) / 100,
                };
                draw_centered_text(
                    hdc,
                    &data.index.to_string(),
                    &mut num_rc,
                    (96.0 * scale).round() as i32,
                    FW_BOLD.0 as i32,
                    COLORREF(0x00FF_FFFF),
                );

                let mut name_rc = RECT {
                    left: pad_x,
                    top: (h * 55) / 100,
                    right: (w - pad_x).max(pad_x + 1),
                    bottom: (h * 74) / 100,
                };
                draw_centered_text(
                    hdc,
                    &data.friendly_name,
                    &mut name_rc,
                    (26.0 * scale).round() as i32,
                    FW_SEMIBOLD.0 as i32,
                    COLORREF(0x00F5_F4F4),
                );

                let subtitle = format!("{} \u{00B7} {}", data.gdi_label, data.detail);
                let sub_color = if data.protected {
                    COLORREF(0x00BF_D42D) // #2DD4BF
                } else {
                    COLORREF(0x00B8_A394) // #94A3B8
                };
                let mut sub_rc = RECT {
                    left: pad_x,
                    top: (h * 75) / 100,
                    right: (w - pad_x).max(pad_x + 1),
                    bottom: (h * 92) / 100,
                };
                draw_centered_text(
                    hdc,
                    &subtitle,
                    &mut sub_rc,
                    (16.0 * scale).round() as i32,
                    FW_NORMAL.0 as i32,
                    sub_color,
                );
            }

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut IdentifyDisplayItem;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
