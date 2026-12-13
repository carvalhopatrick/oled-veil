Ran search desktop icon hide logic
Analyzed DesktopIcons.ahk:L1-451
Analyzed Cursor.ahk:L185-250

The desktop icon hiding feature is implemented primarily in [DesktopIcons.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk), with triggers in [IdleEngine.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/IdleEngine.ahk), [Wake.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/Wake.ahk), and crash-recovery in [Cursor.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/Cursor.ahk).

---

### 1. Locating the Desktop Icon List (`GetDesktopListViewHwnd`)
Windows renders desktop icons inside a `SysListView32` child of `SHELLDLL_DefView`, which lives under either `Progman` or one of the top-level `WorkerW` windows (depending on wallpaper/slideshow state).

- [GetDesktopListViewHwnd()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L378-L398) locates it using:
  - `user32!FindWindow("Progman", 0)`
  - `user32!FindWindowEx(hProgman, 0, "SHELLDLL_DefView", 0)`
  - If not under `Progman`, iterates top-level `WorkerW` windows with `FindWindowEx(0, hWorker, "WorkerW", 0)` until one contains `SHELLDLL_DefView`
  - Finally `FindWindowEx(hShell, 0, "SysListView32", 0)` to get the icon list `HWND` (cached in `desktopLvHwndCache`).

---

### 2. How Icons Are Actually Hidden / Shown (`ApplyDesktopListViewAlpha`)
Despite the legacy `Alpha` / `Fade` naming, icons are hidden and shown with plain **`ShowWindow`**, not layered transparency (switching `SysListView32` to `WS_EX_LAYERED` caused black flashes and broke the desktop selection box):

- [ApplyDesktopListViewAlpha()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L317-L336):
  1. Checks `user32!IsHungAppWindow(lvHwnd)` first so a frozen Explorer thread won't hang the script.
  2. Strips any leftover `WS_EX_LAYERED` (`0x80000`) via `GetWindowLongPtr` / `SetWindowLongPtr(..., GWL_EXSTYLE = -20, ...)` + `RedrawWindow(..., 0x0585)`.
  3. Before showing, reads `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\HideIcons` ([AreWindowsDesktopIconsEnabled()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L310-L315)) so it never overrides the user's native Windows *"Show desktop icons"* off setting.
  4. Compares `user32!IsWindowVisible(lvHwnd)` against `alpha > 0`, and calls `user32!ShowWindow(lvHwnd, show ? 8 : 0)` (`SW_SHOWNA = 8` to show without stealing focus, `SW_HIDE = 0` to hide).

---

### 3. Idle Detection & Safety Holds (`RunIconHideLogic`)
Called on every idle tick via [RunDesktopHideLogic()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L195-L198) (including during manual blackout and *"Never Dim"* presets, though disabled while `isManualPrimaryDimOn` is active):

- Uses its own independent timestamp `lastDesktopIconActiveTick` and timeout `Desktop_Idle_Sec` ([RunIconHideLogic()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L209-L243)).
- **Holds that prevent hiding while interacting with the desktop** (polled every 400 ms, plus re-checked live in [SetDesktopIconsTarget()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L248-L251)):
  - **File rename ([IsEditingFileName()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L93-L123)):** sends `LVM_GETEDITCONTROL` (`0x1018`) via `SendMessageTimeoutW` (`SMTO_ABORTIFHUNG = 0x2`, 150 ms timeout) to `lvHwnd`, or checks if the focused control on `Progman`/`WorkerW` is an `Edit` control.
  - **Context menu ([IsContextMenuOpen()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L126-L146)):** checks for classic `#32768` menus or visible, non-cloaked Windows 11 `XamlExplorerHostPopupWindow` popups using `IsWindowVisible` and `dwmapi!DwmGetWindowAttribute(..., DWMWA_CLOAKED = 14, ...)`.
  - **Shell-only foreground check ([IsShellForeground()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L26-L38)):** uses `GetForegroundWindow` so popups/edits in normal apps don't hold desktop icons visible.
  - **Stale popup timeout ([IsDesktopHoldActive()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L51-L92)):** if a rename (> 30 s) or menu (> 8 s) stays open while `A_TimeIdle` exceeds 5 s / 3 s, it's treated as a stale Explorer popup and stops blocking the hide.
  - **Drag-select guard ([RunIconHideLogic()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L226-L232)):** if `LButton` is physically held while `GetCursorPos` is over the desktop shell, icons won't hide mid-marquee selection.

---

### 4. Restoring Icons on User Activity
Icons are restored via [RestoreDesktopIconsImmediate()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L173-L181) in two places:
- **Clicking empty desktop space / icons:** both [IdleEngine.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/IdleEngine.ahk#L273-L276) and the 40 ms [FastWakePoll()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/Wake.ahk#L167-L170) check [IsPointInDesktopShell()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L148-L167), which uses `user32!WindowFromPoint` + `user32!GetAncestor(..., GA_ROOT = 2)` to verify the cursor is over `Progman`, `WorkerW`, `SHELLDLL_DefView`, or `SysListView32`.
- **Moving the mouse while the desktop is focused:** [IdleEngine.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/IdleEngine.ahk#L277-L282) and [Wake.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/Wake.ahk#L184-L187) check [IsDesktopFocused()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L41-L49) (`GetForegroundWindow` is `Progman` or `WorkerW`).

---

### 5. Preventing Explorer from Re-showing Hidden Icons
Explorer periodically re-shows `SysListView32` on shell/wallpaper refreshes. Two mechanisms keep icons hidden:
1. **WinEvent hook ([StartDesktopIconWinEventHook()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L402-L411)):** registers `user32!SetWinEventHook` for `EVENT_OBJECT_SHOW` (`0x8002`, `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS = 0x2`). In [DesktopIconWinEventProc()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L425-L446), if `areDesktopIconsHidden` is true and the shown window matches `desktopLvHwndCache` (or has class `SysListView32` with `GetParent` class `SHELLDLL_DefView` via `GetClassNameW`), it schedules an immediate `-1` ms timer ([ReassertIconsNow()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L448-L451)) to re-hide it.
2. **Periodic enforcement ([EnforceDesktopIconAlpha()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L344-L376)):** called from [IdleEngine.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/IdleEngine.ahk#L129) and [Wake.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/Wake.ahk#L127) (throttled by `ICON_ENFORCE_MS`), re-queries the list view and re-applies `SW_HIDE`.

---

### 6. Exit & Crash Recovery
- **Normal exit / shutdown:** [AppLifecycle.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/AppLifecycle.ahk#L41) and [AppLifecycle.ahk](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/AppLifecycle.ahk#L105) call `RestoreDesktopIconsImmediate()`.
- **Crash / Task Manager kill:** When icons are hidden, [SetDesktopIconsTarget()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/DesktopIcons.ahk#L258-L260) spawns [StartCursorWatchdog()](file:///c:/Users/Patrick/Desktop/coding/OLED-Engine/scripts/Cursor.ahk#L193-L230), a hidden PowerShell process running `Wait-Process -Id <pid>`. As soon as OLED Engine exits for any reason, it finds `SysListView32` via `FindWindow`/`FindWindowEx` and calls `SetLayeredWindowAttributes($lv, 0, 255, 3)` and `ShowWindow($lv, 8)` (`SW_SHOWNA`) to restore the icons (along with `SystemParametersInfo(0x57, ...)` for cursors).