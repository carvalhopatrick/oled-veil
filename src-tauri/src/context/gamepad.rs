use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidP_GetButtonCaps, HidP_GetCaps, HidP_GetUsageValue, HidP_GetUsages, HidP_GetValueCaps,
    HidP_Input, HIDP_BUTTON_CAPS, HIDP_CAPS, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_GAMEPAD, XINPUT_STATE};
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, RAWINPUT, RIDI_DEVICEINFO, RIDI_PREPARSEDDATA, RID_DEVICE_INFO,
    RID_DEVICE_INFO_TYPE, RIM_TYPEHID,
};

const SONY_VID: u16 = 0x054C;
const DUALSENSE_PIDS: &[u16] = &[0x0CE6, 0x0DF2];
const DUALSENSE_EDGE_PID: u16 = 0x0DF2;
const DUALSHOCK4_PIDS: &[u16] = &[0x05C4, 0x09CC, 0x0BA0];

const BYTE_AXIS_THRESHOLD: i32 = 30; // ~12% of 255
const XINPUT_STICK_THRESHOLD: i32 = 5000; // ~15% of 32767
const HID_EMIT_THROTTLE_MS: u64 = 200;
const XINPUT_POLL_INTERVAL_MS: u64 = 150;
const MAX_CACHED_HID_DEVICES: usize = 32;

#[derive(Debug, Clone, Default)]
pub struct GamepadSnapshot {
    pub buttons: u64,
    /// `u8::MAX` means neutral / centered.
    pub hat: u8,
    /// `(value, threshold)` pairs for analog axes & triggers.
    pub axes: Vec<(i32, i32)>,
}

#[derive(Debug, Clone)]
pub struct GamepadDeviceState {
    initialized: bool,
    last_buttons: u64,
    last_hat: u8,
    axis_anchors: Vec<i32>,
}

impl Default for GamepadDeviceState {
    fn default() -> Self {
        Self {
            initialized: false,
            last_buttons: 0,
            last_hat: u8::MAX,
            axis_anchors: Vec::new(),
        }
    }
}

impl GamepadDeviceState {
    /// Updates state with a new controller snapshot.
    /// Returns `true` only when real user input is detected (newly pressed button,
    /// active D-pad direction change, or analog axis moving >= its threshold from anchor).
    /// The first report after creation/reconnect initializes anchors and returns `false`.
    pub fn update(&mut self, snap: &GamepadSnapshot) -> bool {
        if !self.initialized || self.axis_anchors.len() != snap.axes.len() {
            self.initialized = true;
            self.last_buttons = snap.buttons;
            self.last_hat = snap.hat;
            self.axis_anchors = snap.axes.iter().map(|(v, _)| *v).collect();
            return false;
        }

        let mut active = false;

        // Newly pressed button bit
        if (snap.buttons & !self.last_buttons) != 0 {
            active = true;
        }
        self.last_buttons = snap.buttons;

        // D-pad / hat transition to a non-neutral direction
        if snap.hat != self.last_hat && snap.hat != u8::MAX {
            active = true;
        }
        self.last_hat = snap.hat;

        // Analog axis / trigger movement >= per-axis threshold from anchor
        for (i, &(val, threshold)) in snap.axes.iter().enumerate() {
            let anchor = self.axis_anchors[i];
            if (val as i64 - anchor as i64).abs() >= threshold as i64 {
                self.axis_anchors[i] = val;
                active = true;
            }
        }

        active
    }
}

/// Parses Sony DualSense / DualSense Edge HID reports:
/// - USB Full Report `0x01` (64 bytes)
/// - Bluetooth Simple Report `0x01` (10 bytes, or padded to 78 bytes by Windows HID)
/// - Bluetooth Enhanced Report `0x31` (78 bytes, or >= 12 bytes)
/// Explicitly ignores sequence counters, IMU gyro/accel, timestamps, and battery bytes.
pub fn parse_dualsense_report(report: &[u8], is_edge: bool) -> Option<GamepadSnapshot> {
    let report_id = *report.first()?;
    let btn2_mask: u8 = if is_edge { 0xF7 } else { 0x07 };
    match report_id {
        0x01 if report.len() == 64 => {
            // USB Full Report 0x01 (64 bytes)
            let lx = report[1] as i32;
            let ly = report[2] as i32;
            let rx = report[3] as i32;
            let ry = report[4] as i32;
            let l2 = report[5] as i32;
            let r2 = report[6] as i32;
            // report[7] is sequence counter (ignored)
            let dpad_raw = report[8] & 0x0F;
            let hat = if dpad_raw < 8 { dpad_raw } else { u8::MAX };
            let buttons = ((report[8] >> 4) as u64)
                | ((report[9] as u64) << 4)
                | (((report[10] & btn2_mask) as u64) << 12);
            Some(GamepadSnapshot {
                buttons,
                hat,
                axes: vec![
                    (lx, BYTE_AXIS_THRESHOLD),
                    (ly, BYTE_AXIS_THRESHOLD),
                    (rx, BYTE_AXIS_THRESHOLD),
                    (ry, BYTE_AXIS_THRESHOLD),
                    (l2, BYTE_AXIS_THRESHOLD),
                    (r2, BYTE_AXIS_THRESHOLD),
                ],
            })
        }
        0x01 if report.len() >= 10 => {
            // Bluetooth Simple Report 0x01 (10 bytes, or padded to dwSizeHid = 78 bytes on Windows)
            let lx = report[1] as i32;
            let ly = report[2] as i32;
            let rx = report[3] as i32;
            let ry = report[4] as i32;
            let dpad_raw = report[5] & 0x0F;
            let hat = if dpad_raw < 8 { dpad_raw } else { u8::MAX };
            let buttons = ((report[5] >> 4) as u64)
                | ((report[6] as u64) << 4)
                | (((report[7] & 0x03) as u64) << 12);
            let l2 = report[8] as i32;
            let r2 = report[9] as i32;
            Some(GamepadSnapshot {
                buttons,
                hat,
                axes: vec![
                    (lx, BYTE_AXIS_THRESHOLD),
                    (ly, BYTE_AXIS_THRESHOLD),
                    (rx, BYTE_AXIS_THRESHOLD),
                    (ry, BYTE_AXIS_THRESHOLD),
                    (l2, BYTE_AXIS_THRESHOLD),
                    (r2, BYTE_AXIS_THRESHOLD),
                ],
            })
        }
        0x31 if report.len() >= 12 => {
            // Bluetooth Enhanced Report 0x31 (78 bytes)
            // report[1] is BT header/seq (ignored)
            let lx = report[2] as i32;
            let ly = report[3] as i32;
            let rx = report[4] as i32;
            let ry = report[5] as i32;
            let l2 = report[6] as i32;
            let r2 = report[7] as i32;
            // report[8] is sequence counter (ignored)
            let dpad_raw = report[9] & 0x0F;
            let hat = if dpad_raw < 8 { dpad_raw } else { u8::MAX };
            let buttons = ((report[9] >> 4) as u64)
                | ((report[10] as u64) << 4)
                | (((report[11] & btn2_mask) as u64) << 12);
            Some(GamepadSnapshot {
                buttons,
                hat,
                axes: vec![
                    (lx, BYTE_AXIS_THRESHOLD),
                    (ly, BYTE_AXIS_THRESHOLD),
                    (rx, BYTE_AXIS_THRESHOLD),
                    (ry, BYTE_AXIS_THRESHOLD),
                    (l2, BYTE_AXIS_THRESHOLD),
                    (r2, BYTE_AXIS_THRESHOLD),
                ],
            })
        }
        _ => None,
    }
}

/// Parses Sony DualShock 4 HID reports:
/// - USB / BT Simple Report `0x01` (>= 10 bytes)
/// - Bluetooth Enhanced Report `0x11` (>= 12 bytes)
pub fn parse_dualshock4_report(report: &[u8]) -> Option<GamepadSnapshot> {
    let report_id = *report.first()?;
    match report_id {
        0x01 if report.len() >= 10 => {
            let lx = report[1] as i32;
            let ly = report[2] as i32;
            let rx = report[3] as i32;
            let ry = report[4] as i32;
            let dpad_raw = report[5] & 0x0F;
            let hat = if dpad_raw < 8 { dpad_raw } else { u8::MAX };
            let buttons = ((report[5] >> 4) as u64)
                | ((report[6] as u64) << 4)
                | (((report[7] & 0x03) as u64) << 12);
            let l2 = report[8] as i32;
            let r2 = report[9] as i32;
            Some(GamepadSnapshot {
                buttons,
                hat,
                axes: vec![
                    (lx, BYTE_AXIS_THRESHOLD),
                    (ly, BYTE_AXIS_THRESHOLD),
                    (rx, BYTE_AXIS_THRESHOLD),
                    (ry, BYTE_AXIS_THRESHOLD),
                    (l2, BYTE_AXIS_THRESHOLD),
                    (r2, BYTE_AXIS_THRESHOLD),
                ],
            })
        }
        0x11 if report.len() >= 12 => {
            let lx = report[3] as i32;
            let ly = report[4] as i32;
            let rx = report[5] as i32;
            let ry = report[6] as i32;
            let dpad_raw = report[7] & 0x0F;
            let hat = if dpad_raw < 8 { dpad_raw } else { u8::MAX };
            let buttons = ((report[7] >> 4) as u64)
                | ((report[8] as u64) << 4)
                | (((report[9] & 0x03) as u64) << 12);
            let l2 = report[10] as i32;
            let r2 = report[11] as i32;
            Some(GamepadSnapshot {
                buttons,
                hat,
                axes: vec![
                    (lx, BYTE_AXIS_THRESHOLD),
                    (ly, BYTE_AXIS_THRESHOLD),
                    (rx, BYTE_AXIS_THRESHOLD),
                    (ry, BYTE_AXIS_THRESHOLD),
                    (l2, BYTE_AXIS_THRESHOLD),
                    (r2, BYTE_AXIS_THRESHOLD),
                ],
            })
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeviceKind {
    DualSense { is_edge: bool },
    DualShock4,
    GenericHid,
}

#[derive(Debug, Clone)]
struct GenericAxisCap {
    report_id: u8,
    usage_page: u16,
    usage: u16,
    is_hat: bool,
    bit_size: u16,
    logical_min: i32,
    logical_max: i32,
    threshold: i32,
}

struct HidDeviceEntry {
    vid: u16,
    pid: u16,
    kind: DeviceKind,
    preparsed: Vec<u8>,
    button_caps: Vec<(u8, u16)>,
    value_caps: Vec<GenericAxisCap>,
    state: GamepadDeviceState,
}

pub fn compute_hid_axis_threshold(bit_size: u16, logical_min: i32, logical_max: i32) -> i32 {
    let range = if logical_max > logical_min {
        (logical_max as i64 - logical_min as i64).abs()
    } else {
        (1i64 << bit_size.clamp(1, 31)) - 1
    };
    ((range / 8).max(8)).min(i32::MAX as i64) as i32
}

pub fn decode_hid_axis_value(raw_val: u32, bit_size: u16, logical_min: i32) -> i32 {
    if logical_min < 0 && (1..=31).contains(&bit_size) {
        let sign_bit = 1u32 << (bit_size - 1);
        let mask = (1u32 << bit_size) - 1;
        let v = raw_val & mask;
        if (v & sign_bit) != 0 {
            (v | !mask) as i32
        } else {
            v as i32
        }
    } else {
        raw_val as i32
    }
}

#[derive(Default)]
pub struct HidGamepadTracker {
    devices: HashMap<isize, Option<HidDeviceEntry>>,
    last_emitted_ms: u64,
}

impl HidGamepadTracker {
    /// Processes a `RIM_TYPEHID` raw input packet. Returns `true` if real gamepad activity
    /// occurred (and was not throttled by the 200 ms emit window).
    pub unsafe fn process_raw_hid(
        &mut self,
        raw: &RAWINPUT,
        raw_bytes: &[u8],
        tick_ms: u64,
    ) -> bool {
        let hdev_raw = raw.header.hDevice.0 as isize;
        if hdev_raw == 0 {
            return false;
        }

        if !self.devices.contains_key(&hdev_raw) {
            if self.devices.len() >= MAX_CACHED_HID_DEVICES {
                self.devices.clear();
            }
            let entry = inspect_hid_device(raw.header.hDevice);
            self.devices.insert(hdev_raw, entry);
        }

        let Some(Some(entry)) = self.devices.get_mut(&hdev_raw) else {
            return false;
        };

        let dw_size_hid = raw.data.hid.dwSizeHid as usize;
        let dw_count = raw.data.hid.dwCount as usize;
        if dw_size_hid == 0 || dw_count == 0 {
            return false;
        }
        let Some(total_hid_bytes) = dw_size_hid.checked_mul(dw_count) else {
            return false;
        };

        let base_ptr = raw as *const RAWINPUT as usize;
        let data_ptr = std::ptr::addr_of!(raw.data.hid.bRawData) as usize;
        let Some(data_offset) = data_ptr.checked_sub(base_ptr) else {
            return false;
        };
        let Some(end_offset) = data_offset.checked_add(total_hid_bytes) else {
            return false;
        };
        if end_offset > raw_bytes.len() {
            return false;
        }

        let hid_slice = &raw_bytes[data_offset..end_offset];
        let mut any_active = false;
        let mut last_report_id = 0u8;

        for report in hid_slice.chunks_exact(dw_size_hid) {
            if let Some(&rid) = report.first() {
                last_report_id = rid;
            }
            let snap_opt = match entry.kind {
                DeviceKind::DualSense { is_edge } => parse_dualsense_report(report, is_edge),
                DeviceKind::DualShock4 => parse_dualshock4_report(report),
                DeviceKind::GenericHid => parse_generic_hid_report(entry, report),
            };
            if let Some(snap) = snap_opt {
                if entry.state.update(&snap) {
                    any_active = true;
                }
            }
        }

        if any_active && tick_ms.saturating_sub(self.last_emitted_ms) >= HID_EMIT_THROTTLE_MS {
            self.last_emitted_ms = tick_ms;
            tracing::debug!(
                "HID gamepad activity: VID={:04X} PID={:04X} kind={:?} report_id=0x{:02X} size={}",
                entry.vid,
                entry.pid,
                entry.kind,
                last_report_id,
                dw_size_hid
            );
            return true;
        }
        false
    }
}

unsafe fn inspect_hid_device(hdevice: HANDLE) -> Option<HidDeviceEntry> {
    let mut dev_info = RID_DEVICE_INFO {
        cbSize: size_of::<RID_DEVICE_INFO>() as u32,
        dwType: RID_DEVICE_INFO_TYPE(0),
        Anonymous: Default::default(),
    };
    let mut info_sz = size_of::<RID_DEVICE_INFO>() as u32;
    if GetRawInputDeviceInfoW(
        hdevice,
        RIDI_DEVICEINFO,
        Some(&mut dev_info as *mut _ as *mut c_void),
        &mut info_sz,
    ) == u32::MAX
    {
        return None;
    }
    if dev_info.dwType != RIM_TYPEHID {
        return None;
    }

    let hid_info = dev_info.Anonymous.hid;
    if hid_info.usUsagePage != 0x01 || !matches!(hid_info.usUsage, 0x04 | 0x05 | 0x08) {
        return None;
    }

    let vid = hid_info.dwVendorId as u16;
    let pid = hid_info.dwProductId as u16;
    let kind = if vid == SONY_VID && DUALSENSE_PIDS.contains(&pid) {
        DeviceKind::DualSense {
            is_edge: pid == DUALSENSE_EDGE_PID,
        }
    } else if vid == SONY_VID && DUALSHOCK4_PIDS.contains(&pid) {
        DeviceKind::DualShock4
    } else {
        DeviceKind::GenericHid
    };

    let mut pp_sz = 0u32;
    let _ = GetRawInputDeviceInfoW(hdevice, RIDI_PREPARSEDDATA, None, &mut pp_sz);
    let mut preparsed = Vec::new();
    let mut button_caps = Vec::new();
    let mut value_caps = Vec::new();

    if pp_sz > 0 {
        preparsed.resize(pp_sz as usize, 0u8);
        if GetRawInputDeviceInfoW(
            hdevice,
            RIDI_PREPARSEDDATA,
            Some(preparsed.as_mut_ptr() as *mut c_void),
            &mut pp_sz,
        ) != u32::MAX
        {
            let pp = PHIDP_PREPARSED_DATA(preparsed.as_mut_ptr() as isize);
            let mut caps = HIDP_CAPS::default();
            if HidP_GetCaps(pp, &mut caps) == HIDP_STATUS_SUCCESS {
                if caps.NumberInputButtonCaps > 0 {
                    let mut btn_len = caps.NumberInputButtonCaps;
                    let mut btn_caps = vec![HIDP_BUTTON_CAPS::default(); btn_len as usize];
                    if HidP_GetButtonCaps(HidP_Input, btn_caps.as_mut_ptr(), &mut btn_len, pp)
                        == HIDP_STATUS_SUCCESS
                    {
                        for bc in btn_caps.iter().take(btn_len as usize) {
                            if bc.UsagePage < 0xFF00 {
                                let pair = (bc.ReportID, bc.UsagePage);
                                if !button_caps.contains(&pair) {
                                    button_caps.push(pair);
                                }
                            }
                        }
                    }
                }

                if caps.NumberInputValueCaps > 0 {
                    let mut val_len = caps.NumberInputValueCaps;
                    let mut val_caps = vec![HIDP_VALUE_CAPS::default(); val_len as usize];
                    if HidP_GetValueCaps(HidP_Input, val_caps.as_mut_ptr(), &mut val_len, pp)
                        == HIDP_STATUS_SUCCESS
                    {
                        for vc in val_caps.iter().take(val_len as usize) {
                            if vc.UsagePage >= 0xFF00 {
                                continue;
                            }
                            let (u_min, u_max) = if vc.IsRange.as_bool() {
                                let r = vc.Anonymous.Range;
                                (r.UsageMin, r.UsageMax)
                            } else {
                                let nr = vc.Anonymous.NotRange;
                                (nr.Usage, nr.Usage)
                            };
                            let lmin = vc.LogicalMin;
                            let lmax = vc.LogicalMax;
                            let threshold =
                                compute_hid_axis_threshold(vc.BitSize, lmin, lmax);

                            for u in u_min..=u_max {
                                let is_std_axis = vc.UsagePage == 0x01
                                    && matches!(u, 0x30..=0x39);
                                let is_sim_axis = vc.UsagePage == 0x02
                                    && matches!(u, 0xBA | 0xBB | 0xC4 | 0xC5 | 0xC8);
                                if !is_std_axis && !is_sim_axis {
                                    continue;
                                }
                                if value_caps.iter().any(|c: &GenericAxisCap| {
                                    c.report_id == vc.ReportID
                                        && c.usage_page == vc.UsagePage
                                        && c.usage == u
                                }) {
                                    continue;
                                }
                                value_caps.push(GenericAxisCap {
                                    report_id: vc.ReportID,
                                    usage_page: vc.UsagePage,
                                    usage: u,
                                    is_hat: vc.UsagePage == 0x01 && u == 0x39,
                                    bit_size: vc.BitSize,
                                    logical_min: lmin,
                                    logical_max: lmax,
                                    threshold,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    tracing::debug!(
        "Cached HID gamepad: VID={:04X} PID={:04X} kind={:?} usage=0x{:04X} btn_caps={} val_caps={}",
        vid,
        pid,
        kind,
        hid_info.usUsage,
        button_caps.len(),
        value_caps.len()
    );

    Some(HidDeviceEntry {
        vid,
        pid,
        kind,
        preparsed,
        button_caps,
        value_caps,
        state: GamepadDeviceState::default(),
    })
}

unsafe fn parse_generic_hid_report(entry: &HidDeviceEntry, report: &[u8]) -> Option<GamepadSnapshot> {
    if entry.preparsed.is_empty() || report.is_empty() {
        return None;
    }
    let pp = PHIDP_PREPARSED_DATA(entry.preparsed.as_ptr() as isize);

    // HidP_GetUsages / HidP_GetUsageValue take PSTR (mutable *mut u8) in windows 0.58.
    // Copy into a stack buffer for safe mutable access without heap allocation for typical reports.
    let mut stack_buf = [0u8; 256];
    let mut heap_buf;
    let report_mut: &mut [u8] = if report.len() <= stack_buf.len() {
        stack_buf[..report.len()].copy_from_slice(report);
        &mut stack_buf[..report.len()]
    } else {
        heap_buf = report.to_vec();
        &mut heap_buf
    };

    let rid = report[0];
    let mut matched_any = false;
    let mut buttons: u64 = 0;
    let mut bit_offset: u32 = 0;
    for &(cap_rid, page) in &entry.button_caps {
        if cap_rid != 0 && cap_rid != rid {
            continue;
        }
        matched_any = true;
        let mut usages = [0u16; 64];
        let mut usage_len = usages.len() as u32;
        let status = HidP_GetUsages(
            HidP_Input,
            page,
            0,
            usages.as_mut_ptr(),
            &mut usage_len,
            pp,
            report_mut,
        );
        if status == HIDP_STATUS_SUCCESS {
            for &u in usages.iter().take(usage_len as usize) {
                let idx = bit_offset.saturating_add(u.saturating_sub(1) as u32);
                if idx < 64 {
                    buttons |= 1u64 << idx;
                }
            }
        }
        bit_offset = bit_offset.saturating_add(32);
    }

    let mut hat = u8::MAX;
    let mut axes = Vec::with_capacity(entry.value_caps.len());
    for cap in &entry.value_caps {
        if cap.report_id != 0 && cap.report_id != rid {
            continue;
        }
        matched_any = true;
        let mut val: u32 = 0;
        let status = HidP_GetUsageValue(
            HidP_Input,
            cap.usage_page,
            0,
            cap.usage,
            &mut val,
            pp,
            report_mut,
        );
        if status != HIDP_STATUS_SUCCESS {
            continue;
        }
        let sval = decode_hid_axis_value(val, cap.bit_size, cap.logical_min);
        if cap.is_hat {
            if sval >= cap.logical_min && sval <= cap.logical_max {
                hat = (sval - cap.logical_min).clamp(0, 254) as u8;
            } else {
                hat = u8::MAX;
            }
        } else {
            axes.push((sval, cap.threshold));
        }
    }

    if !matched_any {
        return None;
    }

    Some(GamepadSnapshot { buttons, hat, axes })
}

#[derive(Debug, Default)]
struct XInputSlot {
    connected: bool,
    last_packet: u32,
    state: GamepadDeviceState,
}

#[derive(Debug, Default)]
pub struct XInputGamepadPoller {
    slots: [XInputSlot; 4],
    last_poll_ms: u64,
}

impl XInputGamepadPoller {
    /// Polls XInput slots `0..4` (throttled to every 150 ms).
    /// Returns `true` if any connected controller had real input activity.
    pub fn poll(&mut self, now_ms: u64) -> bool {
        if now_ms.saturating_sub(self.last_poll_ms) < XINPUT_POLL_INTERVAL_MS {
            return false;
        }
        self.last_poll_ms = now_ms;

        let mut any_active = false;
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            let mut xstate = XINPUT_STATE::default();
            let res = unsafe { XInputGetState(idx as u32, &mut xstate) };
            if res == ERROR_SUCCESS.0 {
                if slot.connected && xstate.dwPacketNumber == slot.last_packet {
                    continue;
                }
                slot.connected = true;
                slot.last_packet = xstate.dwPacketNumber;
                let snap = xinput_gamepad_to_snapshot(&xstate.Gamepad);
                if slot.state.update(&snap) {
                    tracing::debug!("XInput gamepad activity on slot {}", idx);
                    any_active = true;
                }
            } else if slot.connected {
                slot.connected = false;
                slot.last_packet = 0;
                slot.state = GamepadDeviceState::default();
            }
        }
        any_active
    }
}

pub fn xinput_gamepad_to_snapshot(gp: &XINPUT_GAMEPAD) -> GamepadSnapshot {
    GamepadSnapshot {
        buttons: gp.wButtons.0 as u64,
        hat: u8::MAX,
        axes: vec![
            (gp.sThumbLX as i32, XINPUT_STICK_THRESHOLD),
            (gp.sThumbLY as i32, XINPUT_STICK_THRESHOLD),
            (gp.sThumbRX as i32, XINPUT_STICK_THRESHOLD),
            (gp.sThumbRY as i32, XINPUT_STICK_THRESHOLD),
            (gp.bLeftTrigger as i32, BYTE_AXIS_THRESHOLD),
            (gp.bRightTrigger as i32, BYTE_AXIS_THRESHOLD),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::XboxController::XINPUT_GAMEPAD_BUTTON_FLAGS;

    #[test]
    fn dualsense_usb_report_ignores_imu_counter_and_stick_drift_detects_real_input() {
        let mut state = GamepadDeviceState::default();
        let mut r = [0u8; 64];
        r[0] = 0x01; // USB report
        r[1] = 128; // lx
        r[2] = 128; // ly
        r[3] = 128; // rx
        r[4] = 128; // ry
        r[8] = 0x08; // D-pad neutral (8) + no face buttons

        // Initial baseline must not trigger
        let snap0 = parse_dualsense_report(&r, false).unwrap();
        assert!(!state.update(&snap0));

        // Changing sequence counter (byte 7), IMU/timestamp/battery (bytes 11..64),
        // upper vendor/Edge bits in report[10] (0xF0), and 5px stick drift must NOT trigger
        r[7] = 99;
        r[10] = 0xF0;
        r[11] = 0xAA;
        r[20] = 0x55;
        r[1] = 133;
        let snap_noise = parse_dualsense_report(&r, false).unwrap();
        assert!(!state.update(&snap_noise));

        // Pressing Cross (bit 5 -> byte 8 bit 5 = 0x20) triggers
        r[8] = 0x28;
        let snap_btn = parse_dualsense_report(&r, false).unwrap();
        assert!(state.update(&snap_btn));

        // Holding Cross while counter ticks does not re-trigger
        r[7] = 100;
        let snap_hold = parse_dualsense_report(&r, false).unwrap();
        assert!(!state.update(&snap_hold));

        // Releasing Cross does not trigger
        r[8] = 0x08;
        let snap_rel = parse_dualsense_report(&r, false).unwrap();
        assert!(!state.update(&snap_rel));

        // Deflecting left stick >= 30 from anchor triggers
        r[1] = 180;
        let snap_stick = parse_dualsense_report(&r, false).unwrap();
        assert!(state.update(&snap_stick));

        // Pressing D-pad Up (0) triggers, returning to neutral (8) does not
        r[8] = 0x00;
        assert!(state.update(&parse_dualsense_report(&r, false).unwrap()));
        r[8] = 0x08;
        assert!(!state.update(&parse_dualsense_report(&r, false).unwrap()));
    }

    #[test]
    fn dualsense_bt_enhanced_0x31_and_simple_0x01_reports() {
        let mut state = GamepadDeviceState::default();

        // BT Enhanced 0x31 (78 bytes)
        let mut r31 = [0u8; 78];
        r31[0] = 0x31;
        r31[2] = 128;
        r31[3] = 128;
        r31[4] = 128;
        r31[5] = 128;
        r31[9] = 0x08; // neutral dpad
        assert!(!state.update(&parse_dualsense_report(&r31, false).unwrap()));

        // Noise in byte 1, byte 8, upper bits of byte 11 (0xF0), and bytes 12..78 must be ignored
        r31[1] = 0x42;
        r31[8] = 0x77;
        r31[11] = 0xF0;
        r31[16] = 0xFF;
        assert!(!state.update(&parse_dualsense_report(&r31, false).unwrap()));

        // R2 trigger press (byte 7) >= 30 triggers
        r31[7] = 200;
        assert!(state.update(&parse_dualsense_report(&r31, false).unwrap()));

        // BT Simple 0x01 (10 bytes)
        let mut r10 = [0u8; 10];
        r10[0] = 0x01;
        r10[1] = 128;
        r10[2] = 128;
        r10[3] = 128;
        r10[4] = 128;
        r10[5] = 0x08;
        let mut bt_simple_state = GamepadDeviceState::default();
        assert!(!bt_simple_state.update(&parse_dualsense_report(&r10, false).unwrap()));
        r10[6] = 0x01; // L1
        assert!(bt_simple_state.update(&parse_dualsense_report(&r10, false).unwrap()));

        // BT Simple 0x01 padded to 78 bytes by Windows Raw Input (dwSizeHid = 78)
        let mut r78_simple = [0u8; 78];
        r78_simple[0] = 0x01;
        r78_simple[1] = 128;
        r78_simple[2] = 128;
        r78_simple[3] = 128;
        r78_simple[4] = 128;
        r78_simple[5] = 0x08;
        let mut bt_padded_state = GamepadDeviceState::default();
        assert!(!bt_padded_state.update(&parse_dualsense_report(&r78_simple, false).unwrap()));
        // Rolling counter / upper bits in report[7] (0xFC) and padding bytes 10..78 must NOT trigger
        r78_simple[7] = 0xFC;
        r78_simple[10] = 0x55;
        r78_simple[40] = 0xAA;
        assert!(!bt_padded_state.update(&parse_dualsense_report(&r78_simple, false).unwrap()));
        // Pressing L1 (report[6] bit 0) DOES trigger
        r78_simple[6] = 0x01;
        assert!(bt_padded_state.update(&parse_dualsense_report(&r78_simple, false).unwrap()));
    }

    #[test]
    fn dualshock4_usb_and_bt_0x11_reports() {
        let mut state = GamepadDeviceState::default();
        let mut r11 = [0u8; 78];
        r11[0] = 0x11;
        r11[3] = 128;
        r11[4] = 128;
        r11[5] = 128;
        r11[6] = 128;
        r11[7] = 0x08;
        assert!(!state.update(&parse_dualshock4_report(&r11).unwrap()));

        // Triangle (bit 7 -> byte 7 bit 7 = 0x80)
        r11[7] = 0x88;
        assert!(state.update(&parse_dualshock4_report(&r11).unwrap()));

        // USB 0x01
        let mut r01 = [0u8; 64];
        r01[0] = 0x01;
        r01[1] = 128;
        r01[2] = 128;
        r01[3] = 128;
        r01[4] = 128;
        r01[5] = 0x08;
        let mut usb_state = GamepadDeviceState::default();
        assert!(!usb_state.update(&parse_dualshock4_report(&r01).unwrap()));
        r01[9] = 100; // R2
        assert!(usb_state.update(&parse_dualshock4_report(&r01).unwrap()));
    }

    #[test]
    fn xinput_snapshot_deadzone_and_button_transitions() {
        let mut state = GamepadDeviceState::default();
        let mut gp = XINPUT_GAMEPAD::default();

        // First poll initializes baseline
        assert!(!state.update(&xinput_gamepad_to_snapshot(&gp)));

        // Small stick drift below XINPUT_STICK_THRESHOLD (5000) does not trigger
        gp.sThumbLX = 3500;
        gp.sThumbRY = -4000;
        assert!(!state.update(&xinput_gamepad_to_snapshot(&gp)));

        // Large stick movement >= 5000 triggers
        gp.sThumbLX = 8000;
        assert!(state.update(&xinput_gamepad_to_snapshot(&gp)));

        // A button press (0x1000) triggers; release does not
        gp.wButtons = XINPUT_GAMEPAD_BUTTON_FLAGS(0x1000);
        assert!(state.update(&xinput_gamepad_to_snapshot(&gp)));
        gp.wButtons = XINPUT_GAMEPAD_BUTTON_FLAGS(0);
        assert!(!state.update(&xinput_gamepad_to_snapshot(&gp)));
    }

    #[test]
    fn generic_hid_16bit_unsigned_and_signed_axis_decoding_and_thresholds() {
        // Unsigned 16-bit where HID descriptor encodes LogicalMax = -1 (0..65535)
        let u16_thresh = compute_hid_axis_threshold(16, 0, -1);
        assert_eq!(u16_thresh, 8191);

        // Signed 16-bit (-32768..32767)
        let s16_thresh = compute_hid_axis_threshold(16, -32768, 32767);
        assert_eq!(s16_thresh, 8191);

        assert_eq!(decode_hid_axis_value(0xFFFF, 16, -32768), -1);
        assert_eq!(decode_hid_axis_value(1, 16, -32768), 1);

        let mut state = GamepadDeviceState::default();
        let make_snap = |s_raw: u32, u_val: i32| GamepadSnapshot {
            buttons: 0,
            hat: u8::MAX,
            axes: vec![
                (decode_hid_axis_value(s_raw, 16, -32768), s16_thresh),
                (u_val, u16_thresh),
            ],
        };

        // Initial baseline at 0 and 32768
        assert!(!state.update(&make_snap(0, 32768)));

        // 0 <-> -1 signed noise and 32768 <-> 32900 unsigned noise must NOT trigger
        assert!(!state.update(&make_snap(0xFFFF, 32900)));
        assert!(!state.update(&make_snap(1, 32600)));

        // Real stick deflection >= 8191 DOES trigger
        assert!(state.update(&make_snap(0, 45000)));
    }
}
