# OLED Veil — Software Design Specification

**Version:** 1.0 (Greenfield Architecture)  
**Target Platform:** Windows 10 (1903+) & Windows 11 (22H2–24H2+), x86_64  
**Tech Stack:** Rust (background daemon & native Win32 engine) + Tauri v2 (on-demand WebView2 Settings UI)  
**Distribution:** Strictly portable single-folder deployment (`oled-veil.exe` + `config.toml` + `state.toml`)

---

## 1. Executive Summary & Design Philosophy

**OLED Veil** is a lightweight, always-on Windows OLED burn-in protection utility written in Rust. It replaces legacy script-based dimming utilities with a low-overhead, event-driven native daemon and a clean, modern dark-mode Settings interface.

### Core Principles
1. **Unified Protected-Monitor Model (Critical Invariant):** The user selects which monitor(s) to protect in **one central place** (identified stably by hardware display path/EDID). Every protection feature automatically applies to—and scopes itself to—those Protected Monitors. There are **no per-feature monitor dropdowns** and **no duplicated per-monitor settings pages**.
2. **Minimal 24/7 Footprint:** The background daemon runs purely in Rust + Win32 with zero GPU/VRAM allocation (no Direct3D/DXGI device in the daemon). The Tauri v2 WebView2 Settings window is created on demand and **destroyed completely on close**, keeping idle background memory at ~5–15 MB and CPU near 0%.
3. **Event-Driven First:** Prefer Win32 hooks and system notifications (`SetWinEventHook`, Raw Input, `WM_DISPLAYCHANGE`, `WTSRegisterSessionNotification`, `RegisterPowerSettingNotification`, GSMTC events) over high-frequency polling loops. Only poll adaptively when actively fading or when an API lacks push notifications (e.g., WASAPI audio meter peaks).
4. **Zero Game/VRR Interference:** Overlays use Win32 Layered Windows (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) with zero VRAM footprint so they never disturb VRR/G-SYNC, GPU power states, or anti-cheat hooks.
5. **Crash-Safe System Modifications:** Any feature that alters global Windows state (blanked system cursors, faded desktop icons, transparent taskbar) must be automatically restored on normal exit, logoff/shutdown, and abnormal crash via an integrated lightweight watchdog.
6. **Instant Live-Apply UX:** Settings use a modern left-sidebar layout with instant debounced live-apply — no "Apply / Save & Close / Cancel" friction.

### Explicit Non-Goals (Out of Scope)
Do **not** implement the following features:
- Sound alerts / audio chimes on dim, wake, or reminders.
- Usage statistics, dimming timers/analytics, or burn-in savings charts.
- Built-in auto-updater or self-test suites.
- Game / G-SYNC automation (NVIDIA Profile Inspector `.nip` switching or closing/reopening background apps on game launch).
- Per-feature monitor selectors or per-monitor override tabs.
- Freeform lasso/polygon zone drawing (Custom Zones support **Rectangles** and **Circles/Ellipses** only).
- MSI/NSIS installers or `%APPDATA%` config paths (strictly portable config beside `.exe`).

---

## 2. System Architecture & Technology Stack

### 2.1 High-Level Architecture

```text
+-----------------------------------------------------------------------+
|                         oled-veil.exe (Rust)                          |
|                                                                       |
|  +-----------------------------+    +------------------------------+  |
|  |   Tauri v2 App Shell        |    |  Core Protection Engine      |  |
|  |  - System Tray (always on)  |<-->|  - Monitor Topology Manager  |  |
|  |  - Settings WebView2 Window |IPC |  - Activity & Context Engine |  |
|  |    (lazy create / destroy)  |    |  - Auto-Dim State Machine    |  |
|  +-----------------------------+    |  - Browser Dimmer            |  |
|                                     |  - Taskbar Protector         |  |
|  +-----------------------------+    |  - Custom Zone Manager       |  |
|  |   Portable Persistence      |    |  - Preset & HDR Controller   |  |
|  |  - config.toml (atomic)     |    |  - OLED Care (Icons/Cursor/  |  |
|  |  - state.toml (runtime/rec) |    |    Long-Idle/Pixel Refresh)  |  |
|  +-----------------------------+    |  - Global Hotkey Manager     |  |
|                                     +--------------+---------------+  |
|                                                    |                  |
|                                     +--------------v---------------+  |
|                                     |  Win32 Overlay & Hook Thread |  |
|                                     |  - Layered HWND pool         |  |
|                                     |  - Cached BGRA DIB renderer  |  |
|                                     |  - SetWinEventHook / RawInput|  |
|                                     |  - Interactive Zone Drawer   |  |
|                                     +------------------------------+  |
+-----------------------------------------------------------------------+
                   | spawns on first global state modification
                   v
+-----------------------------------------------------------------------+
|  oled-veil.exe --watchdog <parent_pid>                                |
|  Blocks on WaitForSingleObject(parent_handle, INFINITE); on abnormal  |
|  exit restores cursors, desktop icon alpha, and taskbar alpha.        |
+-----------------------------------------------------------------------+
```

### 2.2 Recommended Crate & Frontend Stack
- **Rust Backend (`src-tauri/`)**
  - `tauri` (v2) with `tray-icon` feature (no updater plugin).
  - `windows` (official Microsoft Win32/WinRT bindings) covering:
    - `Win32_Foundation`, `Win32_UI_WindowsAndMessaging`, `Win32_UI_Input`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_UI_Shell`, `Win32_UI_Accessibility`, `Win32_UI_HiDpi`
    - `Win32_Graphics_Gdi`, `Win32_Devices_Display`, `Win32_System_Power`, `Win32_System_RemoteDesktop`, `Win32_System_Threading`, `Win32_System_ProcessStatus`, `Win32_System_Com`
    - `Win32_Media_Audio`, `Win32_Media_Audio_Endpoints` (WASAPI)
    - `Media_Control` (WinRT GSMTC)
  - `serde` + `toml` (config and state serialization).
  - `parking_lot` / `crossbeam-channel` (low-contention synchronization and command channels).
  - `tracing` + `tracing-subscriber` (optional rotating debug log file when enabled).
- **Settings UI Frontend (`ui/`)**
  - TypeScript + React (or Svelte/Solid) + Vite + Tailwind CSS.
  - Bundled directly into the `.exe` by `tauri-build`.
  - WebView2 runtime user-data directory explicitly configured to `%TEMP%\oled-veil-webview2` so the portable app directory stays completely clean.

### 2.3 Threading Model
1. **Main / Tauri Thread:** Owns the Tauri runtime, System Tray icon, IPC command handlers, and lazy creation/destruction of the Settings WebView2 window.
2. **Win32 Platform & Overlay Thread (STA COM initialized):** Runs a dedicated Win32 message pump (`GetMessageW` / `MsgWaitForMultipleObjectsEx`). Owns:
   - All native dimming overlay `HWND`s (full-screen, browser chrome/sidebars, taskbar darken, custom zones, interactive zone editor).
   - `SetWinEventHook` callbacks, `RegisterRawInputDevices`, `RegisterHotKey`, `WM_DISPLAYCHANGE`, `WM_WTSSESSION_CHANGE`, and `WM_POWERBROADCAST`.
   - High-precision fade timer (active **only** while at least one overlay is mid-transition; disarmed when steady-state!).
3. **Engine Coordinator Thread (MTA COM initialized):** Owns the engine state machine, per-monitor idle timers, preset evaluation, OLED Care timers, and coordinates asynchronous queries (GSMTC, WASAPI, UI Automation, DDC/CI) on bounded background tasks so slow COM/I²C calls **never** block overlay fades or UI responsiveness.

### 2.4 Proposed Module Layout
```text
oled-veil/
├── Cargo.toml
├── ui/                             # Tauri v2 frontend (TS + React + Tailwind)
│   └── src/
│       ├── pages/                  # 7 sidebar sections
│       ├── components/             # MonitorMap, Slider, HotkeyRecorder, ProcessPicker
│       └── api/                    # Typed Tauri invoke & event bindings
└── src-tauri/
    └── src/
        ├── main.rs                 # Entry point, single-instance mutex, --watchdog dispatch
        ├── config.rs               # config.toml & state.toml schemas + atomic I/O
        ├── monitors.rs             # EDID/device-path discovery, HDR info/toggle, topology
        ├── overlay/
        │   ├── mod.rs              # Overlay HWND lifecycle, Z-order, fade scheduler
        │   └── bitmap.rs           # Premultiplied BGRA DIB rasterizer (feather, rect, circle, invert)
        ├── context/
        │   ├── mod.rs              # Window classifier (desktop/game/video/paused)
        │   ├── input.rs            # Raw Input + GetLastInputInfo per-monitor activity
        │   ├── media.rs            # GSMTC + WASAPI + sustained browser audio filter
        │   └── power.rs            # ES_DISPLAY_REQUIRED check + Keep-Awake ignore toggle
        ├── features/
        │   ├── auto_dim.rs         # Per-monitor SDR/HDR 4-context state machine + pre-dim
        │   ├── browser.rs          # Browser toolbar/sidebar measurement (UIA/HWND) & dimming
        │   ├── taskbar.rs          # Taskbar darken/transparent + hover + auto-hide
        │   ├── zones.rs            # Custom Rect/Circle zones + interactive overlay editor
        │   ├── presets.rs          # Priority-ordered per-app presets + HDR apply/restore
        │   ├── desktop_icons.rs    # SysListView32 alpha fade + rename/menu guards
        │   ├── cursor.rs           # System cursor blanking + restore
        │   ├── long_idle.rs        # SC_MONITORPOWER / DDC-CI 0xD6 + blackout fallback
        │   └── pixel_refresh.rs    # Active screen-on accumulator + reminder dispatch
        ├── hotkeys.rs              # Global hotkey registration & action dispatch
        ├── watchdog.rs             # Crash-recovery child process & state journal
        ├── tray.rs                 # System tray menu & dynamic status badges
        └── ipc.rs                  # Tauri commands & throttled live-status emitter
```

---

## 3. Unified Monitor Protection Model

### 3.1 Stable Monitor Identification
Windows monitor indices (`Monitor 1`, `Monitor 2`) shift when displays sleep, reconnect, or change ports. Every physical display must be identified by a stable `MonitorId`:
1. Query `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` + `DisplayConfigGetDeviceInfo(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME)` to extract:
   - `device_path`: `monitorDevicePath` (e.g., `\\?\DISPLAY#SAM734B#...`) — **primary stable key**.
   - `friendly_name`: `monitorFriendlyDeviceName` (e.g., `"Odyssey G80SD"`).
   - `gdi_name`: matched via `DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME` (`\\.\DISPLAY1`).
   - `hmonitor`, physical `rect` (in virtual desktop px), `work_area`, `dpi_scale`, `is_primary`, `hdr_supported`, `hdr_enabled`.
2. Fallback: if `monitorDevicePath` is unavailable (rare virtual/RDP displays), derive `MonitorId` from `friendly_name + edid_manufacture_id + edid_product_code`, or finally `gdi_name`.
3. Disconnected protected monitors remain saved in `config.toml` (shown greyed out as "Disconnected" in the UI with a remove button) and automatically re-activate when reconnected.
4. **First-Run Default:** On first launch with no `config.toml`, default to protecting the **primary monitor** only (so users with an OLED primary + LCD secondary get safe defaults immediately).

### 3.2 How Each Feature Scopes to Protected Monitors

| Feature | Behavior on Protected Monitors | Behavior on Unprotected Monitors |
| :--- | :--- | :--- |
| **Auto-Dim & Blackout** | Shared global settings; **independent per-monitor idle timers** (each protected monitor dims when inactive; optional `wake_all_together` wakes all protected monitors on any input). | Never dimmed or overlaid. |
| **Manual Dim / Blackout / Peek** | Applies to all protected monitors together. | Untouched. |
| **Browser Dimming** | Dims browser windows whose center/majority area lies on a protected monitor. Fades out if dragged to an unprotected monitor. | Untouched. |
| **Taskbar Dimming** | Applies Darken or Transparent dimming only to `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` residing on protected monitors. | Untouched. |
| **Taskbar Auto-Hide** | Uses Windows' native `ABM_SETSTATE` (`ABS_AUTOHIDE`) when enabled *(Note: Windows only supports taskbar auto-hide globally; clearly noted in UI tooltip)*. | Shares Windows' global auto-hide state. |
| **Custom Zones (Rect/Circle)** | Renders zones for matching app windows while the window sits on a protected monitor; fades out if dragged off. | Untouched. |
| **Per-App Presets (HDR & Overrides)** | Overrides apply to protected monitors; Preset HDR forcing toggles HDR only on HDR-capable protected monitors. | Untouched. |
| **Long-Idle Display Off** | If **all** connected monitors are protected → `SC_MONITORPOWER` (standard Windows display sleep). If a **subset** is protected → DDC/CI VCP `0xD6` off for protected monitors only, with 100% pure-black overlay fallback if DDC/CI is rejected. | Stays powered on (subset mode). |
| **Cursor Hiding** | Triggers after idle delay only when the cursor currently rests on a protected monitor *(once blanked, restores immediately on any mouse movement/click)*. | Does not trigger while cursor rests on an unprotected monitor. |
| **Desktop Icons Hiding** | Fades Windows desktop `SysListView32` icons on idle *(Windows exposes one unified desktop icon list across monitors; clearly noted in UI tooltip)*. | Shares Windows' unified desktop icon visibility. |
| **Pixel Refresh Reminder** | Accumulates active screen-on time whenever **at least one** protected monitor is awake and not dimmed/blacked-out (and session is unlocked). | Ignored. |

---

## 4. Portable Persistence (`config.toml` & `state.toml`)

All files live in the same directory as `oled-veil.exe`:
- `config.toml` — User settings (human-readable, commented, schema-versioned).
- `state.toml` — Volatile runtime persistence (pixel refresh timer, crash-recovery flags).
- `oled-veil.log` — Created **only** when `system.debug_logging = true` (max 5 MB, 2 rotated files).

**Atomic Writes:** Every save writes to `<file>.tmp`, flushes (`sync_all`), and atomically renames over the target file to prevent corruption on power loss.

### 4.1 `config.toml` Schema

```toml
schema_version = 1

[monitors]
# Stable monitor device paths (from DISPLAYCONFIG_TARGET_DEVICE_NAME)
protected_ids = []
# Friendly display cache for disconnected monitors (id -> last known name)
known_names = {}

[auto_dim]
enabled = true
wake_all_together = false          # If true, waking one protected monitor wakes all
click_only_wake = false            # If true, mouse movement reveals cursor for 2s; click/key wakes
gentle_pre_dim_enabled = true      # Partial heads-up dim before full dim
gentle_pre_dim_ratio = 0.45        # Fraction of target dim alpha during pre-dim
gentle_pre_dim_lead_sec = 5        # Seconds before full dim timeout to start pre-dim
fade_in_ms = 800                   # Smooth fade-in duration (0..5000)
wake_fade_ms = 120                 # Fast wake fade-out cap (0..1000)
separate_hdr_settings = true       # Use HDR dim level & timeouts when monitor is in HDR
ignore_keep_awake = false          # Ignore ES_DISPLAY_REQUIRED (PowerToys Awake, etc.)

[auto_dim.sdr]
dim_percent = 65                   # 0..100 (100 = pure blackout)
desktop_sec = 180                  # 0 = disabled
normal_game_sec = 300
comp_game_sec = 0                  # 0 = never dim during competitive games
movie_paused_sec = 120

[auto_dim.hdr]
dim_percent = 75
desktop_sec = 120
normal_game_sec = 240
comp_game_sec = 0
movie_paused_sec = 90

[browser]
enabled = false
delay_sec = 5                      # Idle seconds before dimming browser chrome
dim_percent = 60                   # 0..100 (100 = blackout)
fade_in_ms = 600                   # Fade-in duration; fade-out is always capped at auto_dim.wake_fade_ms
only_when_video_playing = false    # Only dim when a video is active on that monitor
only_when_maximized = false        # Only dim maximized browser windows
dim_sidebars = false               # Also dim vertical tab strips & sidebars
auto_detect_sidebars = true
fallback_height_px = 90            # Height at 100% DPI scaling
force_fallback_height = false      # Skip UIA/child-HWND measurement
default_feather_px = 0             # Soft gradient edge at bottom of top toolbar (0..40)
# Optional per-browser overrides keyed by lowercase exe name (e.g., "firefox.exe")
[browser.overrides]
# "firefox.exe" = { height_px = 90, feather_px = 8, left_px = -1, right_px = 0 }
# (-1 = auto-detect, 0 = disabled, >0 = explicit px at 100% DPI)

[taskbar]
dim_enabled = false
style = "darken"                   # "darken" | "transparent"
dim_percent = 60                   # 0..100
undim_on_hover = true
auto_hide = false                  # Controls Windows global taskbar auto-hide

[zones]
enabled = false
default_dim_percent = 100
default_fade_ms = 300
# [[zones.apps]]
# exe = "discord.exe"
# enabled = true
# dim_percent = 80
# fade_ms = 250
#   [[zones.apps.items]]
#   id = "uuid"
#   name = "Server Sidebar"
#   enabled = true
#   shape = "rect"                 # "rect" | "circle"
#   # Normalized [0.0..1.0] bounds relative to window rect:
#   x = 0.0
#   y = 0.0
#   w = 0.18
#   h = 1.0
#   # Optional edge pinning (rect only; px at 100% DPI from window edges):
#   pinned = false
#   pin_left = 0
#   pin_top = 0
#   pin_right = 0
#   pin_bottom = 0
#   expand_px = { left = 0, top = 0, right = 0, bottom = 0 }
#   invert = false                 # If true, dims entire window EXCEPT this zone
#   undim_on_hover = true
#   hover_return_delay_sec = 2.0

[oled_care]
hide_desktop_icons = false
hide_cursor = false
desktop_cursor_idle_sec = 10       # 0 = disabled
long_idle_off_enabled = false
long_idle_off_min = 10             # Minutes of global idle before turning displays off
pixel_refresh_enabled = false
pixel_refresh_days = 0
pixel_refresh_hours = 4
pixel_refresh_minutes = 0
pixel_refresh_alert_style = "toast" # "toast" | "popup"

[rules]
never_dim_exes = []                # Lowercase exe names that block dimming globally
comp_game_exes = []                # Treated as "comp_game" context
normal_game_exes = []              # Treated as "normal_game" context (in addition to auto-detected fullscreen games)
extra_browser_exes = []            # Added to built-in Chromium/Gecko browser list

# Ordered priority list (first matching enabled preset wins, unless one is manually pinned)
# [[presets]]
# id = "uuid"
# name = "HDR Gaming"
# enabled = true
# exes = ["cyberpunk2077.exe"]
# foreground_only = false          # false = while running; true = only while focused
# never_dim = false
# auto_hide_taskbar = false
# idle_timeout_sec = 0             # 0 = inherit global
# dim_percent = 0                  # 0 = inherit global (1..100 overrides)
# desktop_icon_delay_sec = 0       # 0 = inherit global
# hdr_mode = "unchanged"           # "unchanged" | "on" | "off"

[hotkeys]
# Standard chord strings like "Ctrl+Alt+S", or "" (empty) for unbound
open_settings = "Ctrl+Alt+S"
toggle_manual_dim = ""
toggle_manual_blackout = ""
toggle_pause = ""
peek_undim = ""
toggle_hdr = ""
toggle_browser_dim = ""
toggle_taskbar_dim = ""
emergency_restore_cursor = "Ctrl+Alt+C"

[system]
start_with_windows = false
hide_tray_icon = false             # Only allowed when hotkeys.open_settings is non-empty
debug_logging = false
```

### 4.2 `state.toml` Schema
```toml
active_ms_since_pixel_refresh = 0
last_pixel_refresh_utc = ""
pinned_preset_id = ""
# Crash-recovery journal (set before modifying global OS state, cleared on restore):
dirty_cursors_hidden = false
dirty_desktop_icons_hidden = false
dirty_taskbar_hwnds = []           # HWNDs whose WS_EX_LAYERED alpha was modified
dirty_hdr_restore = []             # [{ monitor_id, original_hdr_enabled }]
```

---

## 5. Detailed Subsystem Specifications

### 5.1 Overlay Rendering Engine (`overlay/`)
All dimming visuals are rendered using native Win32 Layered Windows owned by the dedicated Win32 thread (process DPI awareness set to `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`).

#### Window Styles
Every dimming overlay uses:
- Style: `WS_POPUP`
- Extended Styles: `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`
- Class background: solid black (`#000000`) brush (for constant-alpha windows).
- Exclusions: set `DWMWA_EXCLUDED_FROM_PEEK = TRUE` and `DWMWA_TRANSITIONS_FORCEDISABLED = TRUE` so overlays never appear in Alt+Tab, Aero Peek, or animate with Windows window-open transitions.

#### Two Rendering Modes
1. **Fast Constant-Alpha Mode (`SetLayeredWindowAttributes`):**
   - Used for solid rectangles with uniform opacity: **Full-Screen Monitor Dim / Blackout**, **Taskbar Darken**, **Unfeathered Browser Sidebars**, and **Simple Non-Inverted Rect Zones**.
   - Updating opacity during a fade is a single `SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA)` call—essentially zero CPU and zero GDI allocations.
2. **Cached Premultiplied BGRA DIB Mode (`UpdateLayeredWindow`):**
   - Used for overlays requiring per-pixel alpha geometry:
     - **Feathered Browser Top Toolbar** (solid black strip tapering smoothly to transparent over `feather_px` at the bottom edge using a smoothstep alpha curve).
     - **Circle / Ellipse Custom Zones** (analytic signed-distance-field anti-aliased edge for crisp circles/ellipses at any DPI).
     - **Inverted Zones** (solid black covering the target app window with anti-aliased transparent cutouts for the app's inverted rect/circle zones).
   - **Caching Optimization:** The premultiplied BGRA 32-bit DIB (`CreateDIBSection`) is rasterized **only when geometry/size changes**. During fades, the engine simply calls `UpdateLayeredWindow` passing the cached memory DC and updating `BLENDFUNCTION.SourceConstantAlpha = current_alpha`!

#### Fade Scheduler
- Uses an eased interpolation curve (`easeOutCubic` on fade-in; linear or fast `easeOutQuad` on wake fade-out).
- **Wake Fade-Out Cap:** Whenever dimming is clearing (user wakes monitor, hovers browser toolbar, hovers zone/taskbar), fade-out duration is strictly capped at `auto_dim.wake_fade_ms` (default `120 ms`), even if `fade_in_ms` is set to `1000+ ms`.
- **Adaptive Timer:** Fade tick timer runs at ~60 Hz (`16 ms`) **only** while `any_overlay.current_alpha != target_alpha`. The moment all overlays reach their target alpha, the fade timer is disarmed completely (0 wakeups/sec at steady state).
- When `current_alpha == 0` and `target_alpha == 0`, call `ShowWindow(hwnd, SW_HIDE)` so invisible overlays do not participate in DWM composition.
- When visible (`alpha > 0`), ensure topmost ordering (`SetWindowPos(HWND_TOPMOST, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE)`) on window activation events so overlays stay above borderless windows, **except** custom zones and browser strips which must be positioned immediately above their target window (`SetWindowPos` after target's Z-order, or clipped cleanly so unrelated foreground windows are never obscured by a background browser/app's strip!).

> **Important Z-Order Rule for Window-Attached Overlays (Browser & Zones):**  
> Never make a background browser's toolbar overlay or background app's custom zone overlay float on top of an unrelated active foreground window! Either:
> - Place the overlay immediately above its owner/target window in the Z-order (non-topmost, synced via `EVENT_SYSTEM_FOREGROUND` and `EVENT_OBJECT_LOCATIONCHANGE`), **or**
> - Compute the visible uncovered region of the target window (or hide/clip strips when occluded by higher Z-order windows). Placing non-topmost overlays directly above the target window via `SetWindowPos(overlay, GetWindow(target, GW_HWNDPREV), ...)` handles occlusion natively via DWM!

---

### 5.2 Input, Activity & Context Detection Engine (`context/`)

#### Activity Tracking (Mouse + Keyboard)
- Register Raw Input (`RIDEV_INPUTSINK`) for Mouse (`HID_USAGE_GENERIC_MOUSE`) and Keyboard (`HID_USAGE_GENERIC_KEYBOARD`) on the message-only window, supplemented by `GetLastInputInfo` as a fallback/sanity check.
- **Per-Monitor Activity Attribution:**
  - **Mouse move / click / wheel:** Determines which monitor contains the cursor (`MonitorFromPoint`) and resets `last_active_tick` for **that** monitor. (Jitter filter: ignore sub-pixel or 1–2 px noise while dimmed unless real movement ≥ 4 px occurs.)
  - **Keyboard keypress:** Determines which monitor contains the current foreground window (`MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST)`) and resets `last_active_tick` for **that** monitor! This guarantees typing in an editor, browser, or terminal prevents auto-dim even without touching the mouse.
  - If `auto_dim.wake_all_together` is true, any qualifying wake event resets `last_active_tick` across **all** protected monitors.
  - If `auto_dim.click_only_wake` is true while a monitor is dimmed: mouse movement does not wake the monitor (instead temporarily reveals the cursor for 2 s if cursor-hiding is active); mouse click or keyboard keypress wakes the monitor.

#### Window & Context Classification
Each protected monitor is continuously classified into one of five contexts:
1. `comp_game` — A running/visible fullscreen or foreground window matches `rules.comp_game_exes`.
2. `normal_game` — Matches `rules.normal_game_exes`, OR a non-browser/non-shell/non-media-player window covers ≥ 98% of the monitor's full rect (borderless/exclusive fullscreen) and is not a standard desktop/UWP shell frame.
3. `movie_playing` — Active media playback detected on that monitor (see Media Detection below). **Prevents auto-dimming** on that monitor.
4. `movie_paused` — Media player or browser on that monitor has a **paused** GSMTC session (or was recently `movie_playing` and stopped/paused within the last 30 minutes while the window remains open on that monitor). Uses the `movie_paused_sec` timeout.
5. `desktop` — Default context for ordinary desktop/app usage.

#### Media Playback Detection (GSMTC + WASAPI + Anti-Notification Filter)
To accurately distinguish real video playback from background music or brief notification sounds:
1. **Windows GSMTC (`GlobalSystemMediaTransportControlsSessionManager`):**
   - Query active sessions and match `SourceAppUserModelId` to the browser or media player `.exe` visible on the monitor.
   - `Playing` → `movie_playing`; `Paused` → `movie_paused`.
   - Ignore audio-only players (e.g., `spotify.exe`, `foobar2000.exe`, `musicbee.exe`, `itunes.exe`) so listening to music does not stop the OLED screen from dimming.
2. **WASAPI Audio Session Fallback (`IAudioSessionManager2` + `IAudioMeterInformation`):**
   - Used when a media player or browser is visible/uncovered on a monitor and has no GSMTC session (e.g., embedded HTML5 players without MediaSession API, VLC without SMTC plugin).
   - Poll peak level (`GetPeakValue() > 0.0001`) only when a candidate window is present (cached ~500–800 ms).
   - **Critical Browser Notification Filter (`SustainedBrowserAudio`):** Browser web notifications (e.g., Chrome/Edge/Firefox ping chimes) produce brief (< 2 s) WASAPI audio spikes with no GSMTC session. For **browser** processes, WASAPI fallback must **only** report active playback after **3,000 ms of continuous audible output** (resetting the streak immediately on silence or > 2,000 ms gap). This ensures short notification sounds never reset the idle timer, never wake a dimmed screen, and never taint `movie_paused` history.
3. **System Power Request (`ES_DISPLAY_REQUIRED`) + Keep-Awake Compatibility:**
   - Check `CallNtPowerInformation(SystemExecutionState, ...)` bit `0x2` (`ES_DISPLAY_REQUIRED`) as a secondary signal for apps holding display wake locks (e.g., fullscreen video players).
   - Because Windows exposes `ES_DISPLAY_REQUIRED` only as a system-wide bitmask without elevation, keep-awake utilities like **Microsoft PowerToys Awake** set bit `0x2` permanently, which would falsely mark browsers/monitors as `movie_playing`.
   - When `auto_dim.ignore_keep_awake = true`:
     - `IsDisplayRequestedByApp()` immediately returns `false` and clears its debounce state.
     - Uncovered windowed browsers with no GSMTC session gracefully fall back to `SustainedBrowserAudio` (3 s threshold) so genuine HTML5 videos still prevent dimming while PowerToys Awake is active.

---

### 5.3 Core Auto-Dim, Gentle Pre-Dim & Blackout (`features/auto_dim.rs`)

For each **protected monitor** independently:

```text
   +---------+    idle >= (T - lead)     +---------+    idle >= T      +---------+
   | ACTIVE  | ------------------------> | PRE_DIM | ----------------> | DIMMED  |
   | (a = 0) | <------------------------ | (a=p*T) | <---------------- | (a = D) |
   +---------+         activity          +---------+      activity     +---------+
        |                                                                   ^
        | manual dim / blackout hotkey                                      |
        v                                                                   |
   +--------------------+                                                   |
   | MANUAL_DIM/BLACKOUT| (exempt from idle auto-wake; toggled by hotkey    |
   |                    |  or tray menu; optional Peek temporarily clears)  |
   +--------------------+
```

- **Effective Timeout `T` & Target Dim `D`:**
  1. Check if auto-dim is paused, session is locked (`WTS_SESSION_LOCK`), or a global Never-Dim condition applies (`rules.never_dim_exes` running/visible on monitor, or active Preset has `never_dim = true`). If so → target alpha = `0`.
  2. Check active Preset overrides (`idle_timeout_sec`, `dim_percent`). Non-zero preset values override the global SDR/HDR matrix (except `movie_paused` still respects paused timeout unless overridden).
  3. Otherwise, determine if the monitor is currently in HDR (`monitors.is_hdr_enabled(id) && auto_dim.separate_hdr_settings`). Select `[auto_dim.hdr]` or `[auto_dim.sdr]`.
  4. Look up timeout `T` for the monitor's current context (`desktop_sec`, `normal_game_sec`, `comp_game_sec`, `movie_paused_sec`). If `T == 0`, monitor does not auto-dim in this context.
  5. If `context == movie_playing`, do not auto-dim (fade back to `0` if currently dimmed).
  6. Compute target alpha `D = round(dim_percent * 2.55)`.
  7. **Gentle Pre-Dim:** If `gentle_pre_dim_enabled` and `T > gentle_pre_dim_lead_sec`, entering `idle >= T - gentle_pre_dim_lead_sec` fades smoothly to `max(1, round(D * gentle_pre_dim_ratio))` as a subtle heads-up before full dim at `idle >= T`.

---

### 5.4 Browser Toolbar & Sidebar Dimming (`features/browser.rs`)

Protects OLED panels from static browser tab bars, address bars, bookmark bars, and vertical tab sidebars while reading or watching windowed video.

- **Eligible Windows:**
  - Visible, non-minimized, non-fullscreen top-level windows belonging to built-in known browsers (Chrome, Edge, Brave, Firefox, Vivaldi, Zen, Opera, Arc, LibreWolf, Waterfox, Floorp, Thorium, Chromium, Mullvad, DuckDuckGo, Yandex, etc.) plus `rules.extra_browser_exes`.
  - Window class verification (`Chrome_*` or `MozillaWindowClass`) so auxiliary helper windows or Electron apps are never falsely targeted.
  - Window must reside on a **Protected Monitor**.
  - If `browser.only_when_maximized = true`, only target windows where `IsZoomed(hwnd)` is true.
  - If `browser.only_when_video_playing = true`, only dim while that browser's monitor has `context == movie_playing`.
- **Toolbar & Sidebar Geometry Measurement:**
  - **Automatic mode** (when `!force_fallback_height` and no explicit per-browser pixel override):
    - Chromium-based: locate `Chrome_RenderWidgetHostHWND` child (or query `IUIAutomation` for the Document/WebArea element) to get the exact webpage viewport rect `V` inside window rect `W`.
      - `top_height = V.top - W.top`
      - `left_sidebar = V.left - W.left` (if `dim_sidebars && auto_detect_sidebars`)
      - `right_sidebar = W.right - V.right` (if `dim_sidebars && auto_detect_sidebars`)
    - Gecko-based (Firefox/Zen/Floorp/LibreWolf): attempt `IUIAutomation` Document bounds; if unavailable or slow, fall back cleanly to `fallback_height_px * dpi_scale`.
  - **Per-Browser Overrides:** Keyed by lowercase `.exe` (`height_px`, `feather_px`, `left_px`, `right_px`, all specified in 100%-DPI logical px and scaled per monitor DPI).
- **Overlays & Feathering:**
  - Top toolbar strip (with optional bottom-edge alpha feather gradient `feather_px` via cached BGRA DIB).
  - Optional left and right sidebar strips (below `top_height` to avoid double-dimming corners!).
  - Fade-in uses `browser.fade_in_ms`; wake fade-out is strictly capped at `auto_dim.wake_fade_ms` (120 ms).
- **Instant Wake Conditions (per browser window):**
  - Mouse cursor enters the toolbar strip or an active sidebar strip (with brief ~350 ms leave hysteresis).
  - An owned popup/dropdown/extension menu window is open above the browser (`#32768`, `Chrome_WidgetWin_2`, `MozillaDropShadowWindowClass`).
  - Address bar has focus (detected via UIA focus event or address-bar shortcut keys: `Ctrl+L`, `Ctrl+T`, `Ctrl+K`, `Alt+D`, `F6`).
  - Browser enters fullscreen (immediately hidden).
- **Preview Mode:** Settings UI includes a **"Test Dim (3s)"** button that triggers a 3-second preview overlay on currently open browser windows on protected monitors.

---

### 5.5 Taskbar Protection (`features/taskbar.rs`)

- **Targets:** `Shell_TrayWnd` (primary taskbar) and all `Shell_SecondaryTrayWnd` windows whose monitor is in `monitors.protected_ids`. Re-enumerated on `WM_DISPLAYCHANGE` and Explorer restart (`TaskbarCreated` registered window message).
- **Styles:**
  - **`darken` (default):** Places a click-through black layered overlay matching the taskbar's exact screen rect (clipped/tracked smoothly when Windows auto-hide slides the taskbar in/out). Works even over bright wallpapers.
  - **`transparent`:** Applies `WS_EX_LAYERED` + `SetLayeredWindowAttributes` directly to the taskbar `HWND` (`alpha = round((100 - dim_percent) * 2.55)`). Records modified `HWND`s in `state.toml` and activates the crash watchdog.
- **Smart Visibility Rules:**
  - If `taskbar.undim_on_hover = true`: smoothly brightens (`120 ms`) when mouse enters taskbar bounds, holds for `350 ms` after leaving, then fades back (`450 ms`).
  - Always undims while Start menu, Search, Quick Settings, Notification Center, or Tray Overflow flyouts have foreground focus.
  - Automatically restores/hides overlay when a fullscreen window covers that monitor, when Windows is locked, and on app exit.
- **Auto-Hide Toggle:** `taskbar.auto_hide` reads/writes Windows' `SHAppBarMessage(ABM_SETSTATE)` `ABS_AUTOHIDE` flag cleanly (and interacts smoothly with Presets that enable `auto_hide_taskbar`, restoring the user's prior setting when the preset deactivates).

---

### 5.6 Custom Zone Dimming (`features/zones.rs`)

Allows users to dim static panels, chat sidebars, tool palettes, or circular game minimaps/HUD elements inside any specific application.

- **Data Model:** Grouped by target application `.exe` (with app-level `enabled`, `dim_percent`, `fade_ms`). Each app owns a list of Zones:
  - `shape`: **`Rect`** or **`Circle`** (axis-aligned ellipse fitting the bounding box; Shift-drag locks to a 1:1 circle).
  - Coordinates stored normalized (`0.0..1.0`) relative to the target window's rect so zones track moving, resizing, and DPI changes automatically.
  - For `Rect`, optional **Edge Pinning** (`pinned = true`) stores fixed DPI-scaled pixel offsets from the window's edges (ideal for fixed-width sidebars that shouldn't scale proportionally when resizing a window).
  - `expand_px`: per-edge fine adjustment (`left`, `top`, `right`, `bottom`).
  - `invert`: dims the **entire target window except** the zone(s). Multiple inverted zones on the same window combine via union cutout on a single cached BGRA overlay!
  - `undim_on_hover` + `hover_return_delay_sec`: clears the zone cleanly when the mouse hovers over it, returning after the configured delay.
- **Automatic Protected-Monitor Scoping:**
  - Track target windows via `SetWinEventHook` (`EVENT_OBJECT_LOCATIONCHANGE`, `EVENT_SYSTEM_FOREGROUND`, `EVENT_OBJECT_DESTROY`).
  - Only show zones while the target window's monitor is in `monitors.protected_ids`. Dragging the window onto an unprotected monitor fades the zones out smoothly; dragging it back fades them in.
- **Interactive On-Screen Zone Editor:**
  - Launched from Settings → Zones ("Draw Zones on Screen").
  - Spawns a translucent interactive overlay across protected monitors allowing the user to:
    1. Click any visible window to select it (or pick from the app dropdown).
    2. Choose **Rectangle** or **Circle** tool.
    3. Click-and-drag directly over the app to create zones; drag handles to resize/reposition; press `Shift` for perfect circles/squares; `Delete` to remove; `Esc` or "Done" button to exit and save immediately.

---

### 5.7 Per-App Presets & HDR Detection / Control (`features/presets.rs`, `monitors.rs`)

#### Per-App Presets
- Presets are evaluated in list order (top = highest priority), unless the user **manually pins** a preset from the UI or System Tray.
- Matching: checks whether any exe in `preset.exes` is currently running (or foreground if `foreground_only = true`).
- Each preset can override any subset of:
  - `never_dim` (blocks Auto-Dim & Long-Idle Display Off)
  - `auto_hide_taskbar` (temporarily enables Windows taskbar auto-hide, restoring previous state on exit)
  - `idle_timeout_sec` (overrides auto-dim timeout)
  - `dim_percent` (overrides auto-dim level)
  - `desktop_icon_delay_sec` (overrides desktop icon hide delay)
  - `hdr_mode` (`"unchanged"` | `"on"` | `"off"`)

#### HDR Detection & Toggling
- **Detection (per monitor):**
  - On **Windows 11 24H2+ (build ≥ 26100):** Call `DisplayConfigGetDeviceInfo` with `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2` (type `15`) to distinguish genuine **HDR** (`activeColorMode == 2` / `hdrEnabled`) from Windows Automatic Color Management (**WCG/ACM**, `activeColorMode == 1`).
  - On **older Windows 10/11 builds:** Fall back to `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO` (type `9`).
- **Toggling:**
  - Uses `DisplayConfigSetDeviceInfo` (`DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE` on 24H2+ / `DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE` fallback) targeting only HDR-capable **Protected Monitors**.
  - When a Preset switches HDR (`on`/`off`), record the monitor's prior HDR state in `state.toml` (`dirty_hdr_restore`) and automatically restore it when the preset deactivates or on app exit.

---

### 5.8 OLED Care (`features/desktop_icons.rs`, `cursor.rs`, `long_idle.rs`, `pixel_refresh.rs`)

#### Desktop Icons Hiding
- Locates the desktop icon `SysListView32` (`SHELLDLL_DefView` child of `Progman` or `WorkerW`).
- Checks `IsHungAppWindow` before sending any message to Explorer so a frozen Explorer never stalls the daemon.
- Smoothly fades desktop icon visibility using `WS_EX_LAYERED` alpha on `SysListView32` after `desktop_cursor_idle_sec` of idle.
- **Wake & Hold Guards:**
  - Wakes immediately on mouse movement over the desktop or when desktop gains focus.
  - Holds icons visible while renaming an icon (`LVM_GETEDITCONTROL != 0`) or while a desktop context menu (`#32768`) is open (with a 30-second stale-menu timeout so orphaned Explorer popups cannot block hiding forever).
  - Installs a `SetWinEventHook` listener to re-assert hidden alpha if Explorer refreshes icons while hidden.
- Records dirty state for crash watchdog restoration.

#### Cursor Hiding
- When `hide_cursor = true` and `desktop_cursor_idle_sec > 0`:
  - Triggers after idle delay **only if** the cursor currently sits on a **Protected Monitor** and no `comp_game` is active.
  - Replaces standard system cursor IDs (`OCR_NORMAL`, `OCR_IBEAM`, `OCR_WAIT`, `OCR_CROSS`, `OCR_HAND`, `OCR_APPSTARTING`, `OCR_SIZE*`, etc.) with an invisible 1×1 blank cursor via `SetSystemCursor`.
  - Restores immediately on real mouse movement (≥ 4 px), mouse click, competitive game launch, or `emergency_restore_cursor` hotkey via `SystemParametersInfoW(SPI_SETCURSORS, 0, NULL, 0)`.
  - Marks `dirty_cursors_hidden = true` and ensures the crash watchdog is running before blanking.

#### Long-Idle Display Off
- Monitors global system idle (blocked if paused, session locked, Never-Dim active, `comp_game` active, or `movie_playing` on any protected monitor).
- Once global idle ≥ `long_idle_off_min` minutes:
  - **Case A — All connected monitors are protected:** Send `PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER, 2)` (standard Windows display sleep; Windows wakes displays automatically on input).
  - **Case B — Only a subset of monitors are protected:** Send DDC/CI VCP code `0xD6` value `4` (Standby/Off) via `SetVCPFeature` (`dxva2.dll`) to each protected monitor's physical handle (`GetPhysicalMonitorsFromHMONITOR`).
    - If a monitor rejects DDC/CI (returns failure), immediately apply a **100% pure-black overlay blackout** on that monitor as a graceful fallback.
    - Arm a lightweight wake watcher: on the next mouse/keyboard input, send DDC/CI `0xD6` value `1` (Power On) to each powered-off monitor and clear any fallback blackout overlays.

#### Pixel Refresh Reminder
- Tracks cumulative active screen-on milliseconds (`active_ms_since_pixel_refresh` in `state.toml`, flushed every 60 s and on shutdown/sleep).
- Increments **only** while session is unlocked, display power is ON, and **at least one** protected monitor is awake and not fully dimmed/blacked-out.
- Threshold `T = days*86400 + hours*3600 + minutes*60` seconds.
- Status states:
  - `< 85%`: Normal.
  - `85% .. 99.9%`: Warning (amber status pill in UI & subtle tray tooltip/badge).
  - `≥ 100%`: Overdue (red badge + fires reminder once per interval/unlock via Windows native Toast notification or a clean non-intrusive popup window, per `pixel_refresh_alert_style`). No sound chime.
- **"Mark Pixel Refreshed"** button (in UI, tray menu, and toast/popup action) resets `active_ms_since_pixel_refresh = 0` and records `last_pixel_refresh_utc`.

---

### 5.9 Global Hotkeys, System Tray & Crash Watchdog (`hotkeys.rs`, `tray.rs`, `watchdog.rs`)

#### Global Hotkeys
- Registered via `RegisterHotKey` on the Win32 message thread.
- Any hotkey can be cleared/unbound (`""`) cleanly—clearing unregisters immediately and never silently reverts to defaults.
- Supported actions:
  1. `open_settings` (default `Ctrl+Alt+S`)
  2. `toggle_manual_dim` (toggles manual dim across all protected monitors)
  3. `toggle_manual_blackout` (toggles 100% blackout across all protected monitors)
  4. `toggle_pause` (pauses/resumes all automated dimming & OLED care)
  5. `peek_undim` (temporarily clears dimming until next idle cycle or second press)
  6. `toggle_hdr` (toggles Windows HDR on HDR-capable protected monitors)
  7. `toggle_browser_dim` (quick toggle for browser toolbar dimming)
  8. `toggle_taskbar_dim` (quick toggle for taskbar dimming)
  9. `emergency_restore_cursor` (default `Ctrl+Alt+C`; immediately restores system cursors + desktop icons + taskbar alpha)

#### System Tray
- Always-on tray icon with crisp monochrome/accent status variants (Normal / Paused / Dimmed / Pixel Refresh Due).
- Double-click (or left-click) opens the Settings window.
- Right-click context menu:
  - **Open Settings**
  - *(separator)*
  - **Pause Protection** (checkable)
  - **Manual Dim Protected Monitors** (checkable)
  - **Blackout Protected Monitors** (checkable)
  - **Toggle HDR** (enabled if any protected monitor supports HDR)
  - **Active Preset** submenu (Auto + list of presets to manually pin)
  - *(separator)*
  - **Mark Pixel Refreshed** (shows elapsed time, e.g., `3h 42m / 4h 00m`)
  - **Restore Cursor & Icons**
  - *(separator)*
  - **Quit OLED Veil**
- **Hide Tray Icon Safety Guard:** `system.hide_tray_icon` can only be enabled when `hotkeys.open_settings` is non-empty. Clearing `open_settings` automatically unchecks `hide_tray_icon` and restores the tray icon so the user can never lock themselves out.

#### Crash-Safety Watchdog (`--watchdog`)
- Single-instance enforcement via a named Win32 mutex (`Local\OledVeil_SingleInstance`).
- Whenever any OS-mutating feature is active (`hide_cursor`, `hide_desktop_icons`, or `taskbar.style == "transparent"`), the daemon spawns itself as a tiny sleeping child process: `oled-veil.exe --watchdog <parent_pid>`.
- The watchdog consumes ~0% CPU (~1.5 MB RAM), blocking on `WaitForSingleObject(parent_process_handle, INFINITE)`:
  - If the parent signals clean shutdown (via named event) → watchdog exits silently.
  - If the parent process dies unexpectedly (crash / Task Manager kill) → watchdog reads `state.toml`, immediately executes `SystemParametersInfoW(SPI_SETCURSORS)`, restores `SysListView32` alpha to 255, strips `WS_EX_LAYERED` / restores alpha 255 on any recorded taskbar `HWND`s, clears dirty flags, and exits.
- On next startup, the main app also checks `state.toml` dirty flags and runs recovery if needed.

---

## 6. Settings UI & UX Specification (Tauri v2)

### 6.1 Window Lifecycle & Performance
- **Startup:** Starts minimized to the System Tray (no WebView2 window created at boot).
- **Open:** Clicking tray / pressing `open_settings` hotkey creates the WebView2 window (`940 × 680` default, minimum `780 × 540`, resizable, remembers size in `state.toml`), connects to the live status event stream (`~4 Hz` throttled snapshots), and renders immediately.
- **Close:** Clicking `X` destroys the WebView2 window completely (`window.destroy()`) while keeping the Rust daemon and tray alive.
- **Single Settings Instance:** Re-triggering Open Settings while already open focuses and brings the existing window to foreground.

### 6.2 Aesthetic & Design System
- **OLED-Native Dark Palette:**
  - Window canvas: `#0B0C0F`
  - Sidebar surface: `#101217`
  - Card / section surface: `#151820` with subtle `1px solid rgba(255,255,255,0.07)` border
  - Primary accent: Teal/Cyan `#14B8A6` (hover `#2DD4BF`)
  - Semantic status pills: Active (`#22C55E`), Pre-Dim/Warning (`#F59E0B`), Dimmed/Active Protection (`#14B8A6`), Paused/Overdue (`#EF4444`)
- **Typography & Spacing:** `Segoe UI Variable` / system sans-serif, generous padding (`16–20px` cards, `12px` vertical rhythm), Flexbox/Grid responsive layouts—zero fixed pixel overlaps or clipped labels at any Windows DPI scaling (100%–250%).
- **Live-Apply Feedback:** Controls update immediately (sliders debounced `120 ms` for disk write, instant in-memory preview for live tuning). Each section header includes a subtle **"Reset Section"** action with confirmation.

### 6.3 Left Sidebar Information Architecture (7 Sections)

1. **Monitors & Status** *(Landing Page)*
   - **Visual Multi-Monitor Map:** Scaled interactive schematic matching Windows' physical monitor arrangement. Each monitor card displays its friendly name (e.g., `Odyssey G80SD`), resolution/refresh, `Primary` badge, `HDR` / `SDR` badge, and a prominent **Protect This Monitor** toggle switch.
   - **Live Status Strip** (per protected monitor): current context (`Desktop`, `Normal Game`, `Comp Game`, `Video Playing`, `Video Paused`), idle countdown / dimming state (`Active`, `Pre-Dim`, `Dimmed 65%`, `Blackout`), and active Preset name.
   - **Quick Controls Bar:** Master **Pause Protection** switch, **Dim Now**, **Blackout Now**, and **Toggle HDR** buttons.
2. **Auto-Dim**
   - Master enable toggle.
   - **SDR / HDR Tabbed Card** (with `Separate HDR Settings` switch):
     - Dim Level slider (`0–100%`) + quick **Blackout (100%)** toggle.
     - Clean 2×2 grid for the 4 context timeouts: **Desktop**, **Normal Game**, **Competitive Game**, **Paused Video** (formatted in `min / sec`, `0 = Disabled`).
   - **Transitions & Pre-Dim Card:** Fade-in speed slider, Wake fade-out cap slider (`default 120 ms`), Gentle Pre-Dim toggle + lead time & intensity.
   - **Behavior & Compatibility Card:** `Wake all protected monitors together`, `Click/key only wake`, and `Ignore keep-awake display requests (PowerToys Awake, etc.)` with clear helper text.
3. **Browser & Taskbar**
   - **Browser Dimming Card:** Master toggle, Idle Delay, Dim Level + Blackout, Fade-in Speed, **Test Dim (3s)** button.
     - Clean vertical toggle list (no cramped side-by-side collisions): `Only while a video is playing on this monitor`, `Only when the browser window is maximized`, `Also dim vertical tabs & sidebars`, `Force fallback height`.
     - Global Fallback Height & Default Feather inputs.
     - Collapsible **Per-Browser Overrides** table (Browser selector, Height px, Feather px, Left/Right sidebar px, Add/Delete).
   - **Taskbar Protection Card:** Dim Taskbar toggle, Style segmented control (`Darken` vs `Transparent`), Dim Level slider, `Undim on hover` toggle, `Auto-hide Windows taskbar` toggle (with subtle info note that Windows auto-hide is system-wide).
4. **Zones**
   - Master toggle + prominent **"Draw Zones on Screen"** button (launches interactive Rect/Circle overlay editor).
   - Split master-detail view:
     - Left: App list (`discord.exe`, `obs64.exe`, etc.) with expand/collapse child zones, per-app Dim Level / Blackout / Fade Speed.
     - Right: Selected zone properties — Shape (`Rectangle` / `Circle`), Name, Normalized/Pinned coordinates, Edge Expand (`L/T/R/B`), `Invert (dim outside zone)`, `Undim on hover` + return delay, Delete.
5. **OLED Care**
   - **Desktop Icons & Cursor Card:** `Hide desktop icons on idle`, `Hide mouse cursor on idle`, shared Idle Delay (`s`).
   - **Long-Idle Display Off Card:** Enable toggle, Delay (`minutes`), automatic scope summary badge (e.g., *"Uses Windows Display Sleep (all monitors protected)"* or *"Uses DDC/CI per-monitor off + blackout fallback (1 of 2 monitors protected)"*), **Test** button.
   - **Pixel Refresh Reminder Card:** Enable toggle, Interval (`days / hours / minutes`), Alert Style (`Windows Toast` / `Popup`), visual progress bar (`2h 15m / 4h 00m`), and **Mark Pixel Refreshed** button.
6. **Presets & Rules**
   - **Per-App Presets Card:** Drag-to-reorder priority list; each row shows Preset name, matched `.exe` badges, override summary, **Pin** button, Enable switch, Edit/Delete. Modal/drawer editor for exe picker ("Pick Running App" + file browse) and override fields (`Never Dim`, `Auto-Hide Taskbar`, `Timeout`, `Dim %`, `Desktop Icon Delay`, `HDR Mode`).
   - **App Classification Lists Card** (tabbed clean chips/lists with "Pick Running App" button):
     - `Never-Dim Apps`
     - `Competitive Games`
     - `Normal Games`
     - `Extra Browsers`
7. **Hotkeys & System**
   - **Global Hotkeys Card:** Clean two-column table of all 9 hotkey actions with interactive key-chord recorder input + one-click **Clear (`×`)** button.
   - **System & Portability Card:** `Start with Windows` (writes HKCU `Run` key pointing to portable `.exe`), `Hide Tray Icon` (disabled with explanation if `Open Settings` hotkey is empty), `Debug Logging` toggle + "Open Log Folder" button, **Import / Export `config.toml`** buttons, and **Reset All Settings**.

### 6.4 Tauri IPC Contract (Summary)
- **Commands (`invoke`):**
  - `get_config() -> AppConfig`
  - `update_config(patch: AppConfig) -> Result<(), String>` (validates, applies live to engine, debounces atomic `config.toml` write)
  - `get_live_snapshot() -> LiveSnapshot` (connected monitors + protected flags + HDR states + per-monitor context/idle/alpha + active preset + pixel refresh progress)
  - `list_running_apps() -> Vec<RunningAppInfo>` (exe name, window title, icon base64/path)
  - `action_toggle_pause()`, `action_manual_dim(bool)`, `action_manual_blackout(bool)`, `action_toggle_hdr()`, `action_pin_preset(Option<String>)`, `action_mark_pixel_refreshed()`, `action_test_browser_dim()`, `action_test_long_idle()`, `action_launch_zone_editor()`, `action_restore_emergency()`
  - `import_config(path)`, `export_config(path)`, `reset_section(section_name)`
- **Events (`emit` to Settings window only while open):**
  - `veil://status-tick` (throttled ~4 Hz, carries `LiveSnapshot`)
  - `veil://config-changed` (fired when hotkeys or tray menu mutate config/state externally so UI stays in sync)

---

## 7. Implementation Roadmap & Verification Checklist

### Recommended Phased Implementation Order
1. **Phase 1 — Foundation & Overlay Engine:** Cargo/Tauri v2 skeleton, portable `config.toml`/`state.toml` atomic I/O, single-instance mutex, `monitors.rs` (EDID/device-path discovery + HDR detection), `overlay/` layered HWND pool + cached BGRA DIB renderer + adaptive fade scheduler.
2. **Phase 2 — Input, Context & Auto-Dim:** Raw Input keyboard+mouse per-monitor activity tracking, `SetWinEventHook` window monitor, GSMTC + WASAPI + 3-second sustained browser audio filter, `ES_DISPLAY_REQUIRED` + Keep-Awake toggle, full SDR/HDR 4-context Auto-Dim + Gentle Pre-Dim state machine.
3. **Phase 3 — Browser & Taskbar Protection:** Browser chrome/sidebar measurement (UIA/HWND + fallbacks + per-browser overrides + feathering + maximized/video filters + wake triggers), Taskbar Darken & Transparent styles + hover + auto-hide.
4. **Phase 4 — OLED Care, Hotkeys & Crash Watchdog:** Desktop icon fade + rename/menu guards, cursor blanking (protected-monitor scoped), Long-Idle Display Off (`SC_MONITORPOWER` + DDC/CI `0xD6` + blackout fallback), Pixel Refresh tracker & toast/popup, Global Hotkeys, System Tray, `--watchdog` crash recovery process.
5. **Phase 5 — Presets, HDR Control & Custom Zones:** Priority-ordered Presets + HDR switching/restoration, Custom Zone Dimming (`Rect` & `Circle`, invert, edge-pin, hover-undim) + interactive on-screen zone editor.
6. **Phase 6 — Settings UI Polish & Integration Testing:** Build all 7 Tauri v2 sidebar pages, Monitor Map, Hotkey Recorder, Process Picker, live status streaming, DPI scaling audit (100%–200%), and memory/CPU profiling.

### Mandatory Verification & Regression Checklist
- [ ] **Idle Footprint:** With Settings window closed, `Task Manager` shows 0 WebView2 processes for OLED Veil, ≤ 20 MB private working set, and < 0.2% average CPU at steady state.
- [ ] **Unified Monitor Scope:** Toggling a monitor off in **Monitors & Status** immediately clears Auto-Dim, Browser strips, Taskbar dim, and Custom Zones on that monitor without touching any other settings page.
- [ ] **Monitor Reconnect Stability:** Unplugging/reconnecting or rearranging monitors preserves `protected_ids` accurately via `monitorDevicePath`.
- [ ] **Keyboard Activity:** Continuous typing without moving the mouse keeps the foreground window's monitor awake indefinitely.
- [ ] **Browser Notification Immunity:** Receiving a short (< 2 s) Chrome/Firefox web notification sound neither resets the idle timer nor wakes an already-dimmed screen.
- [ ] **PowerToys Awake Compatibility:** With `ignore_keep_awake = true` and PowerToys Awake "Keep screen on" active, idle browsers still auto-dim, while browsers actively playing video (GSMTC or ≥ 3 s sustained audio) remain awake.
- [ ] **Fast Wake Fade-Out:** With `fade_in_ms = 1500` and `wake_fade_ms = 120`, both full-screen Auto-Dim and Browser Dimming fade in slowly (`1500 ms`) and wake rapidly (`≤ 120 ms`).
- [ ] **Custom Zone Shapes & Scoping:** Both `Rect` and `Circle` zones (normal and inverted) track window move/resize, undim on hover, and fade out smoothly when dragged to an unprotected monitor.
- [ ] **Crash Recovery:** Force-killing `oled-veil.exe` (`taskkill /F`) while system cursors are hidden, desktop icons are faded, and taskbar is transparent causes `--watchdog` to restore all three within 1 second.
- [ ] **Hide Tray Icon Safety:** Attempting to clear `open_settings` hotkey while `hide_tray_icon = true` automatically restores the tray icon.
- [ ] **Portability:** Moving the folder containing `oled-veil.exe` + `config.toml` to another directory preserves all settings and leaves zero config files in `%APPDATA%`.
