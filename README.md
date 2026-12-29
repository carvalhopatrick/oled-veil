<p align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="ui/public/logo-neutral-swapped-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="ui/public/logo-neutral-swapped-light.svg">
  <img src="ui/public/logo-neutral-swapped-light.svg" alt="OLED Veil Logo" width="300">
</picture></p>


<p align="center">A lightweight, portable Windows utility for preventing OLED burn-in -- so your taskbar doesn't become a permanent part of your wallpaper.</p>

## Features

### Portable & lightweight
- No installer, no-nonsense. The executable is ~11 MB and consumes <7 MB of RAM (with the settings window closed).

### Unified monitor selection
- Pick which displays to protect in one place, and every feature automatically scopes itself to those monitors.
- Tracks displays by Windows hardware device path (`monitorDevicePath`), so unplugging, sleeping, or rearranging monitors never mixes up your selection.

### Auto-dimming
- **Idle timers:** Independent, per-monitor timers with separate SDR and HDR dim levels and four contexts (desktop, normal games, competitive games, paused video).
- **Per-monitor wake:** Undim only the screen you're working on, or all together? Your choice.
- **Media playback detection:** The app won't interrupt your YouTube binge-watching. Media is detected via Windows GSMTC and a WASAPI fallback that ignores audio-only players and short browser notification chimes.
- **Long-idle display off:** Choose between DDC/CI standby, Windows display sleep, or full-screen blackout.

### Browser toolbar & sidebar dimming
- Automatically dims static tab bars, address bars, bookmark bars, and vertical sidebars on Chromium and Gecko browsers, with optional per-browser overrides.
- Wakes immediately on cursor hover, open menus/popups, address bar focus, or fullscreen mode.

### Taskbar & desktop protection
- Supports a click-through black overlay (`darken`) or direct taskbar alpha (`transparent`) on protected monitors, with hover undim, flyout/fullscreen awareness, and optional Windows auto-hide.
- Automatically hides desktop icons and blanks the cursor on protected monitors after an idle delay.

### Custom zones
- Dim specific static UI regions (chat sidebars, tool panels, or the RPG minimap slowly engraving itself into your panel) using rectangles, circles, edge-pinned panels, or inverted cutouts with hover undim.
- Includes an interactive on-screen overlay editor to pick a window and draw or resize zones directly.

### Image adjustments
- Inspired by the adjustments from Samsung monitors, OLED Veil can generate and apply per-monitor ICC tone-curve profiles with **Shadow Lift** and **Midtone Boost**, especially helpful for working/reading in low brightness + dark mode, and for improving visibility in games; and **HDR S-Curve**, for extra HDR punch in brightness-limited OLED screens.
- Save, rename, export (`.icm`/`.icc`), and quickly switch profiles from the system tray, with automatic backup and one-click restore of your previous Windows ICC profile.

### Per-app presets & HDR control
- Priority-ordered presets matched by running or foreground app (plus manual pinning from the UI or tray) that can override dim rules, taskbar auto-hide, and HDR state.
- Distinguishes true HDR from Windows Automatic Color Management (WCG/ACM) on Windows 11 24H2+ and automatically reverts preset HDR changes when deactivated or on exit.

### Panel Care 
- **Pixel refresh reminder:** Tracks active un-dimmed screen time across protected monitors and sends a polite Windows toast when your panel has earned a spa.

### Hotkeys and Crash safety
- **Hotkeys, tray & watchdog:** Configurable global hotkeys (including emergency restore), system tray quick toggles, and a lightweight `--watchdog` process that restores cursors, icons, taskbar opacity, and HDR state if the main process crashes or is killed.

### Missing anything? 
Feel free to open an issue to suggest a new feature.

## Architecture notes

- **No VRAM overhead:** Overlays are native Win32 layered windows (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) with no Direct3D or DXGI device in the daemon. They do not interfere with VRR/G-SYNC, GPU power states, or game anti-cheat hooks.
- **On-demand UI:** The Tauri v2 WebView2 window is only created when you open Settings and is destroyed when closed, leaving only the Rust daemon (~5 to 15 MB RAM, near 0% CPU at steady state).
- **Event-driven:** Relies on Win32 hooks and system notifications (`SetWinEventHook`, Raw Input, `WM_DISPLAYCHANGE`, `WTSRegisterSessionNotification`, `RegisterPowerSettingNotification`, GSMTC). The 60 Hz fade timer runs only while an overlay is actively fading and stops at steady state.
- **Portable storage:** All app files stay beside `oled-veil.exe`:
  - `config.toml` for settings (written atomically via temp file + rename)
  - `state.toml` for pixel refresh progress, pinned preset, and crash-recovery flags
  - `oled-veil.log` (created only when debug logging is enabled)
  - WebView2 runtime data is stored in `%TEMP%\oled-veil-webview2` so the app folder stays clean. Nothing is written to `%APPDATA%`.

## Requirements

- Windows 10/11, x86_64
- Microsoft Edge WebView2 Runtime (pre-installed on Windows 11 and most Windows 10 installations; only used while the Settings window is open)
- An OLED monitor (optional, though your IPS panel probably doesn't such emotional support)

## Usage

1. Grab the latest release [here](https://github.com/carvalhopatrick/oled-veil/releases).
2. Unzip it to a cool, dry place, away from direct sunlight, and where it has write permissions.
3. Run `oled-veil.exe` and set it up. 
  - On manual launch, it opens the Settings window and creates `config.toml` and `state.toml` in the same folder (use `--minimized` or `--autostart` to start directly in the system tray, as *Start with Windows* does).
4. Close the Settings window to leave the daemon running in the system tray. Click the tray icon or press `Ctrl+Alt+S` (default) to reopen Settings at any time. All changes apply live.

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
