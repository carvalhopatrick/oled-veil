# OLED Veil

OLED Veil is a portable Windows utility for preventing OLED burn-in. It runs in the background as a Rust/Win32 daemon and opens a Tauri v2 settings window only when you need it.

The app is built around one monitor list: you pick which displays to protect in a single place, and every feature (auto-dimming, browser dimming, taskbar dimming, custom zones, HDR presets, cursor hiding, and long-idle display off) automatically scopes itself to those monitors.

## Features

### Unified monitor selection
- Displays are tracked by their Windows hardware device path (`monitorDevicePath`) rather than monitor index, so unplugging, sleeping, or rearranging monitors does not mix up which screens are protected.
- Disconnected monitors stay saved in `config.toml` and reactivate when plugged back in.
- On first launch, only the primary monitor is protected by default.

### Auto-dimming
- Independent idle timers for each protected monitor, with an option to wake all protected monitors together or require a click/keypress to wake.
- Separate SDR and HDR dim levels and timeouts.
- Context-aware timeouts for desktop use, normal games, competitive games, and paused video.
- Gentle pre-dim option that dims partway a few seconds before the full dim timeout.
- Configurable fade-in duration with a separate fast wake fade-out cap (120 ms by default).
- Per-monitor mouse and keyboard activity tracking via Raw Input, so typing keeps the focused monitor awake without moving the mouse.
- Media playback detection using Windows GSMTC and a WASAPI audio fallback. Audio-only players (Spotify, foobar2000, MusicBee, iTunes) are ignored. Browser audio without a GSMTC session requires 3 seconds of continuous audio before counting as video playback, so short notification sounds do not reset the idle timer or wake a dimmed screen.
- Optional toggle to ignore system `ES_DISPLAY_REQUIRED` wake locks (useful if you run PowerToys Awake or similar tools).

### Browser toolbar and sidebar dimming
- Dims static tab bars, address bars, bookmark bars, and vertical sidebars on Chromium and Gecko browsers (Chrome, Edge, Brave, Firefox, Vivaldi, Zen, Opera, Arc, LibreWolf, Floorp, and others, plus custom executables).
- Measures the page viewport automatically via child HWND or UI Automation, with a DPI-scaled fallback height, bottom-edge feathering, and per-browser pixel overrides.
- Optional filters to dim only when a browser window is maximized or while video is playing on that monitor.
- Wakes immediately on cursor hover, open menus/popups, address bar focus, or fullscreen mode.

### Taskbar protection
- Supports a click-through black overlay (`darken`) or direct taskbar alpha (`transparent`) on protected monitors.
- Undims on hover, when Start, Search, Quick Settings, or tray flyouts open, and hides automatically under fullscreen windows.
- Includes a toggle for Windows taskbar auto-hide (Windows applies auto-hide system-wide).

### Custom zones
- Dim specific UI regions inside any application, such as chat sidebars, tool panels, or game minimaps.
- Supports rectangle and circle/ellipse shapes, normalized window coordinates, fixed-pixel edge pinning (for sidebars), per-edge expansion, inverted mode (dim everything outside the zone), and undim-on-hover.
- Includes an on-screen overlay editor to pick a window and draw or resize zones directly.
- Zones automatically fade out if you drag the app window onto an unprotected monitor.

### Per-app presets and HDR control
- Priority-ordered presets matched by running or foreground executable, with manual pinning from the settings UI or system tray.
- A preset can override never-dim, taskbar auto-hide, idle timeout, dim percentage, desktop icon delay, and HDR state (`on`, `off`, or `unchanged`).
- On Windows 11 24H2+, HDR detection uses `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2` so Windows Automatic Color Management (WCG/ACM) is not mistaken for HDR.
- Preset HDR changes apply only to HDR-capable protected monitors and revert to the previous state when the preset deactivates or the app exits.

### OLED care
- **Desktop icons:** Fades `SysListView32` icons after an idle delay, pausing while renaming an icon or while a desktop context menu is open. (Windows shares one desktop icon list across monitors.)
- **Cursor hiding:** Blanks the cursor after an idle delay only when it rests on a protected monitor and no competitive game is active. Restores immediately on movement or click.
- **Long-idle display off:** Uses standard Windows display sleep (`SC_MONITORPOWER`) when all connected monitors are protected. When only a subset of monitors is protected, sends DDC/CI VCP `0xD6` off to those monitors and falls back to a 100% black overlay if a display rejects DDC/CI.
- **Pixel refresh reminder:** Counts active, un-dimmed screen-on time across protected monitors and alerts via Windows toast or a popup when your configured interval is reached.

### Hotkeys, tray, and crash recovery
- Global hotkeys for opening settings (`Ctrl+Alt+S`), manual dim, manual blackout, pause, peek undim, HDR toggle, browser dim toggle, taskbar dim toggle, and emergency restore (`Ctrl+Alt+C`). Any hotkey can be unbound.
- System tray icon with status indicators and quick toggles. Hiding the tray icon is only allowed while an `Open Settings` hotkey is bound.
- Whenever a feature modifies global Windows state (blanked cursors, faded desktop icons, transparent taskbar, or preset HDR changes), OLED Veil spawns a small `oled-veil.exe --watchdog <pid>` process. If the main app crashes or is force-killed, the watchdog reads `state.toml` and restores cursors, desktop icons, taskbar opacity, and HDR state.

## Architecture notes

- **No VRAM overhead:** Overlays are native Win32 layered windows (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) with no Direct3D or DXGI device in the daemon. They do not interfere with VRR/G-SYNC, GPU power states, or anti-cheat hooks.
- **On-demand UI:** The Tauri v2 WebView2 window is only created when you open Settings and is destroyed when closed, leaving only the Rust daemon (~5 to 15 MB RAM, near 0% CPU at steady state).
- **Event-driven:** Relies on Win32 hooks and system notifications (`SetWinEventHook`, Raw Input, `WM_DISPLAYCHANGE`, `WTSRegisterSessionNotification`, `RegisterPowerSettingNotification`, GSMTC). The 60 Hz fade timer runs only while an overlay is actively fading and stops at steady state.
- **Portable storage:** All app files stay beside `oled-veil.exe`:
  - `config.toml` for settings (written atomically via temp file + rename)
  - `state.toml` for pixel refresh progress, pinned preset, and crash-recovery flags
  - `oled-veil.log` (created only when debug logging is enabled)
  - WebView2 runtime data is stored in `%TEMP%\oled-veil-webview2` so the app folder stays clean. Nothing is written to `%APPDATA%`.

## Requirements

- Windows 10 (1903 or later) or Windows 11 (22H2 to 24H2+), x86_64
- Microsoft Edge WebView2 Runtime (pre-installed on Windows 11 and most Windows 10 installations; only used while the Settings window is open)

## Usage

1. Place `oled-veil.exe` in any folder where it has write permissions.
2. Run `oled-veil.exe`. On manual launch, it opens the Settings window and creates `config.toml` and `state.toml` in the same folder (use `--minimized` or `--autostart` to start directly in the system tray, as *Start with Windows* does).
3. Close the Settings window to leave the daemon running in the system tray. Click the tray icon or press `Ctrl+Alt+S` to reopen Settings at any time. All changes apply live.
4. Press `Ctrl+Alt+C` at any time if you need to force-restore the cursor, desktop icons, and taskbar opacity.

## Building from source

Prerequisites:
- [Rust toolchain](https://rustup.rs/) (`x86_64-pc-windows-msvc` target)
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) (*Desktop development with C++* + Windows 10/11 SDK). Run `cargo` from a Visual Studio Developer Command Prompt (or initialize `vcvars64.bat`) if `link.exe` is not on `PATH`.
- [Node.js](https://nodejs.org/) (for building the Svelte/Vite frontend)

Build the frontend first, then compile the Rust binary (Tauri embeds `ui/dist` into the executable). Make sure any running `oled-veil.exe` instance is closed before building so the linker can overwrite it:

```powershell
cd ui
npm install
npm run build
cd ..
cargo build --release
```

The portable executable is output to `target/release/oled-veil.exe`.

For UI development with live reload, run the Vite dev server in one terminal and launch the Rust app without the embedded `custom-protocol` feature in another:

```powershell
# Terminal 1
cd ui
npm run dev

# Terminal 2 (repo root)
cargo run --no-default-features
```

## Non-goals

The following are intentionally out of scope:
- Sound alerts or audio chimes
- Usage statistics, dimming analytics, or burn-in savings charts
- Built-in auto-updater
- Game profile switching (such as NVIDIA Profile Inspector `.nip` switching) or closing/relaunching apps on game launch
- Per-feature monitor selectors or duplicated per-monitor settings tabs
- Freeform lasso or polygon custom zones (rectangles and circles/ellipses only)
- MSI/NSIS installers or `%APPDATA%` config directories
