use crate::config::{ImageAdjustmentProfile, ImageProfileMode, MonitorIccBackup};
use crate::features::icc::curve::{sample_lut, CurveParams};
use crate::features::icc::icc_file::{
    build_icc_profile, extract_metadata_from_icc, DisplayColorimetry, IccTagKind,
};
use crate::monitors::MonitorInfo;
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, HLOCAL, LUID,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::ColorSystem::{
    ColorProfileAddDisplayAssociation, ColorProfileGetDisplayDefault,
    ColorProfileGetDisplayUserScope, ColorProfileRemoveDisplayAssociation,
    ColorProfileSetDisplayDefaultAssociation, GetColorDirectoryW, InstallColorProfileW,
    SetDeviceGammaRamp, UninstallColorProfileW, CPST_EXTENDED_DISPLAY_COLOR_MODE,
    CPST_NONE, CPST_STANDARD_DISPLAY_COLOR_MODE, CPT_ICC, WCS_PROFILE_MANAGEMENT_SCOPE,
    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER, WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE,
};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

static ICC_OP_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn op_lock() -> &'static Mutex<()> {
    ICC_OP_LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorColorInfo {
    pub monitor_id: String,
    pub current_sdr_profile: Option<String>,
    pub current_hdr_profile: Option<String>,
    pub detected_min_nits: f32,
    pub detected_max_nits: f32,
    pub oled_veil_sdr_active: bool,
    pub oled_veil_hdr_active: bool,
    pub has_sdr_backup: bool,
    pub has_hdr_backup: bool,
    pub previous_sdr_profile: Option<String>,
    pub previous_hdr_profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IccElevationJob {
    Apply {
        temp_icm_path: PathBuf,
        install_filename: String,
        old_filename: Option<String>,
        adapter_low: u32,
        adapter_high: i32,
        source_id: u32,
        is_hdr: bool,
    },
    Restore {
        old_filename: Option<String>,
        restore_filename: Option<String>,
        adapter_low: u32,
        adapter_high: i32,
        source_id: u32,
        is_hdr: bool,
    },
}

fn utf16_ptr_to_string(ptr: PWSTR) -> Option<String> {
    if ptr.0.is_null() {
        return None;
    }
    unsafe {
        let mut len = 0usize;
        while *ptr.0.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr.0, len))
            .trim()
            .to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

pub fn color_directory() -> PathBuf {
    unsafe {
        let mut size = 0u32;
        let _ = GetColorDirectoryW(PCWSTR::null(), PWSTR::null(), &mut size);
        if size > 0 {
            let mut buf = vec![0u16; (size as usize / 2) + 2];
            if GetColorDirectoryW(PCWSTR::null(), PWSTR(buf.as_mut_ptr()), &mut size).as_bool() {
                let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
                if !s.is_empty() {
                    return PathBuf::from(s);
                }
            }
        }
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
    PathBuf::from(windir).join("System32\\spool\\drivers\\color")
}

fn query_user_scope(adapter_luid: LUID, source_id: u32) -> WCS_PROFILE_MANAGEMENT_SCOPE {
    unsafe {
        ColorProfileGetDisplayUserScope(adapter_luid, source_id)
            .unwrap_or(WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER)
    }
}

fn get_display_default_profile(
    adapter_luid: LUID,
    source_id: u32,
    is_hdr: bool,
) -> Option<String> {
    if adapter_luid.LowPart == 0 && adapter_luid.HighPart == 0 {
        return None;
    }
    let subtypes: &[windows::Win32::UI::ColorSystem::COLORPROFILESUBTYPE] = if is_hdr {
        &[CPST_EXTENDED_DISPLAY_COLOR_MODE]
    } else {
        &[CPST_STANDARD_DISPLAY_COLOR_MODE, CPST_NONE]
    };
    let preferred_scope = query_user_scope(adapter_luid, source_id);
    let scopes = if preferred_scope == WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER {
        [
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE,
        ]
    } else {
        [
            WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE,
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
        ]
    };

    for scope in scopes {
        for &subtype in subtypes {
            unsafe {
                if let Ok(pwstr) =
                    ColorProfileGetDisplayDefault(scope, adapter_luid, source_id, CPT_ICC, subtype)
                {
                    let res = utf16_ptr_to_string(pwstr);
                    let _ = LocalFree(HLOCAL(pwstr.0 as _));
                    if res.is_some() {
                        return res;
                    }
                }
            }
        }
    }
    None
}

fn probe_dxgi_colorimetry(hmonitor: isize) -> Option<DisplayColorimetry> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut adapter_idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
            adapter_idx += 1;
            let mut output_idx = 0u32;
            while let Ok(output) = adapter.EnumOutputs(output_idx) {
                output_idx += 1;
                if let Ok(output6) = output.cast::<IDXGIOutput6>() {
                    if let Ok(desc) = output6.GetDesc1() {
                        if desc.Monitor.0 as isize == hmonitor {
                            let mut col = DisplayColorimetry::hdr_default();
                            let candidate = DisplayColorimetry {
                                red_xy: [desc.RedPrimary[0] as f64, desc.RedPrimary[1] as f64],
                                green_xy: [
                                    desc.GreenPrimary[0] as f64,
                                    desc.GreenPrimary[1] as f64,
                                ],
                                blue_xy: [desc.BluePrimary[0] as f64, desc.BluePrimary[1] as f64],
                                white_xy: [desc.WhitePoint[0] as f64, desc.WhitePoint[1] as f64],
                                min_nits: if desc.MinLuminance.is_finite()
                                    && desc.MinLuminance >= 0.0
                                {
                                    (desc.MinLuminance as f64).clamp(0.0, 10.0)
                                } else {
                                    0.0005
                                },
                                max_nits: if desc.MaxLuminance.is_finite()
                                    && desc.MaxLuminance >= 50.0
                                {
                                    (desc.MaxLuminance as f64).clamp(50.0, 10000.0)
                                } else {
                                    1000.0
                                },
                            };
                            if candidate.has_valid_primaries() {
                                col = candidate;
                            } else {
                                col.min_nits = candidate.min_nits;
                                col.max_nits = candidate.max_nits;
                            }
                            return Some(col);
                        }
                    }
                }
            }
        }
    }
    None
}

fn is_oled_veil_profile_name(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("oledveil_")
}

fn update_previous_profile_backup(slot: &mut Option<String>, current: Option<&str>) {
    match current {
        Some(cur) if is_oled_veil_profile_name(cur) => {}
        Some(cur) => *slot = Some(cur.to_string()),
        None => *slot = None,
    }
}

fn read_colorimetry_from_installed(dir: &Path, filename: &str) -> Option<DisplayColorimetry> {
    let path = dir.join(filename);
    let bytes = std::fs::read(path).ok()?;
    extract_metadata_from_icc(&bytes)
}

pub fn probe_monitor_color_info(
    mon: &MonitorInfo,
    backup: Option<&MonitorIccBackup>,
) -> (MonitorColorInfo, DisplayColorimetry) {
    let luid = LUID {
        LowPart: mon.adapter_id_low,
        HighPart: mon.adapter_id_high,
    };
    let current_sdr = get_display_default_profile(luid, mon.source_id, false);
    let current_hdr = get_display_default_profile(luid, mon.source_id, true);

    let col_dir = color_directory();
    let mut colorimetry = None;
    if let Some(ref hdr_name) = current_hdr {
        if !is_oled_veil_profile_name(hdr_name) {
            colorimetry = read_colorimetry_from_installed(&col_dir, hdr_name);
        }
    }
    if colorimetry.is_none() {
        if let Some(prev) = backup.and_then(|b| b.previous_hdr_profile.as_deref()) {
            colorimetry = read_colorimetry_from_installed(&col_dir, prev);
        }
    }
    if colorimetry.is_none() {
        colorimetry = probe_dxgi_colorimetry(mon.hmonitor);
    }
    let resolved_col = colorimetry.unwrap_or_else(DisplayColorimetry::hdr_default);

    let oled_veil_sdr_active = current_sdr
        .as_deref()
        .is_some_and(|n| {
            is_oled_veil_profile_name(n)
                || backup
                    .and_then(|b| b.installed_sdr_filename.as_deref())
                    .is_some_and(|inst| inst.eq_ignore_ascii_case(n))
        });

    let oled_veil_hdr_active = current_hdr
        .as_deref()
        .is_some_and(|n| {
            is_oled_veil_profile_name(n)
                || backup
                    .and_then(|b| b.installed_hdr_filename.as_deref())
                    .is_some_and(|inst| inst.eq_ignore_ascii_case(n))
        });

    let info = MonitorColorInfo {
        monitor_id: mon.id.clone(),
        current_sdr_profile: current_sdr,
        current_hdr_profile: current_hdr,
        detected_min_nits: resolved_col.min_nits as f32,
        detected_max_nits: resolved_col.max_nits as f32,
        oled_veil_sdr_active,
        oled_veil_hdr_active,
        has_sdr_backup: backup.and_then(|b| b.previous_sdr_profile.as_ref()).is_some(),
        has_hdr_backup: backup.and_then(|b| b.previous_hdr_profile.as_ref()).is_some(),
        previous_sdr_profile: backup.and_then(|b| b.previous_sdr_profile.clone()),
        previous_hdr_profile: backup.and_then(|b| b.previous_hdr_profile.clone()),
    };

    (info, resolved_col)
}

fn fnv1a_32(s: &str) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for b in s.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

#[derive(Debug)]
enum JobExecError {
    AccessDenied,
    Other(anyhow::Error),
}

fn last_win32_is_access_denied() -> bool {
    unsafe { GetLastError() == ERROR_ACCESS_DENIED }
}

fn execute_install_or_uninstall_only(job: &IccElevationJob) -> std::result::Result<(), JobExecError> {
    unsafe {
        match job {
            IccElevationJob::Apply {
                temp_icm_path,
                old_filename,
                install_filename,
                ..
            } => {
                let path_h = HSTRING::from(temp_icm_path.to_string_lossy().as_ref());
                if !InstallColorProfileW(PCWSTR::null(), &path_h).as_bool() {
                    if last_win32_is_access_denied() {
                        return Err(JobExecError::AccessDenied);
                    }
                    let err = GetLastError();
                    return Err(JobExecError::Other(anyhow!(
                        "InstallColorProfileW failed (Win32 error {})",
                        err.0
                    )));
                }
                if let Some(old) = old_filename {
                    if !old.eq_ignore_ascii_case(install_filename) {
                        let old_h = HSTRING::from(old.as_str());
                        let _ = UninstallColorProfileW(PCWSTR::null(), &old_h, true);
                    }
                }
            }
            IccElevationJob::Restore { old_filename, .. } => {
                if let Some(old) = old_filename {
                    let old_h = HSTRING::from(old.as_str());
                    if !UninstallColorProfileW(PCWSTR::null(), &old_h, true).as_bool()
                        && last_win32_is_access_denied()
                    {
                        return Err(JobExecError::AccessDenied);
                    }
                }
            }
        }
    }
    Ok(())
}

fn apply_user_display_associations(job: &IccElevationJob) -> Result<()> {
    unsafe {
        match job {
            IccElevationJob::Apply {
                install_filename,
                old_filename,
                adapter_low,
                adapter_high,
                source_id,
                is_hdr,
                ..
            } => {
                let luid = LUID {
                    LowPart: *adapter_low,
                    HighPart: *adapter_high,
                };
                let scope = query_user_scope(luid, *source_id);
                let subtypes: &[windows::Win32::UI::ColorSystem::COLORPROFILESUBTYPE] = if *is_hdr {
                    &[CPST_EXTENDED_DISPLAY_COLOR_MODE]
                } else {
                    &[CPST_STANDARD_DISPLAY_COLOR_MODE, CPST_NONE]
                };
                let name_h = HSTRING::from(install_filename.as_str());
                ColorProfileAddDisplayAssociation(scope, &name_h, luid, *source_id, true, *is_hdr)
                    .map_err(|e| anyhow!("ColorProfileAddDisplayAssociation failed: {e}"))?;
                for &subtype in subtypes {
                    if ColorProfileSetDisplayDefaultAssociation(
                        scope,
                        &name_h,
                        CPT_ICC,
                        subtype,
                        luid,
                        *source_id,
                    )
                    .is_ok()
                    {
                        break;
                    }
                }

                if let Some(old) = old_filename {
                    if !old.eq_ignore_ascii_case(install_filename) {
                        let old_h = HSTRING::from(old.as_str());
                        let _ = ColorProfileRemoveDisplayAssociation(
                            scope, &old_h, luid, *source_id, *is_hdr,
                        );
                    }
                }
            }
            IccElevationJob::Restore {
                old_filename,
                restore_filename,
                adapter_low,
                adapter_high,
                source_id,
                is_hdr,
            } => {
                let luid = LUID {
                    LowPart: *adapter_low,
                    HighPart: *adapter_high,
                };
                let scope = query_user_scope(luid, *source_id);
                let subtypes: &[windows::Win32::UI::ColorSystem::COLORPROFILESUBTYPE] = if *is_hdr {
                    &[CPST_EXTENDED_DISPLAY_COLOR_MODE]
                } else {
                    &[CPST_STANDARD_DISPLAY_COLOR_MODE, CPST_NONE]
                };
                if let Some(old) = old_filename {
                    let old_h = HSTRING::from(old.as_str());
                    let _ = ColorProfileRemoveDisplayAssociation(
                        scope, &old_h, luid, *source_id, *is_hdr,
                    );
                }
                if let Some(prev) = restore_filename {
                    let prev_path = color_directory().join(prev);
                    if prev_path.exists() {
                        let prev_h = HSTRING::from(prev.as_str());
                        let _ = ColorProfileAddDisplayAssociation(
                            scope, &prev_h, luid, *source_id, true, *is_hdr,
                        );
                        for &subtype in subtypes {
                            if ColorProfileSetDisplayDefaultAssociation(
                                scope,
                                &prev_h,
                                CPT_ICC,
                                subtype,
                                luid,
                                *source_id,
                            )
                            .is_ok()
                            {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn run_with_elevation_fallback(job: &IccElevationJob) -> Result<()> {
    match execute_install_or_uninstall_only(job) {
        Ok(()) => {
            apply_user_display_associations(job)?;
            return Ok(());
        }
        Err(JobExecError::Other(e)) => return Err(e),
        Err(JobExecError::AccessDenied) => {}
    }

    // Elevated one-shot helper installs/uninstalls the .icm in System32\spool\drivers\color
    let id = uuid::Uuid::new_v4();
    let job_path = std::env::temp_dir().join(format!("oled-veil-icc-job-{id}.json"));
    let res_path = std::env::temp_dir().join(format!("oled-veil-icc-res-{id}.txt"));
    let json = serde_json::to_string(job)?;
    std::fs::write(&job_path, json)?;

    let exe = std::env::current_exe()?;
    let exe_h = HSTRING::from(exe.to_string_lossy().as_ref());
    let params = format!(
        "--apply-icc \"{}\" \"{}\"",
        job_path.to_string_lossy(),
        res_path.to_string_lossy()
    );
    let params_h = HSTRING::from(params);

    let launch_res: Result<()> = unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe_h.as_ptr()),
            lpParameters: PCWSTR(params_h.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if ShellExecuteExW(&mut sei).is_err() {
            Err(anyhow!("Administrator permission (UAC) was cancelled or denied"))
        } else {
            if !sei.hProcess.is_invalid() {
                let _ = WaitForSingleObject(sei.hProcess, 60_000);
                let _ = CloseHandle(sei.hProcess);
            }
            Ok(())
        }
    };

    let helper_err = std::fs::read_to_string(&res_path).ok();
    let _ = std::fs::remove_file(&job_path);
    let _ = std::fs::remove_file(&res_path);

    launch_res?;
    if let Some(msg) = helper_err {
        let trimmed = msg.trim();
        if !trimmed.is_empty() && trimmed != "OK" {
            return Err(anyhow!("{trimmed}"));
        }
    } else {
        return Err(anyhow!("Elevated ICC helper did not complete"));
    }

    // Apply display association in the active desktop user session scope
    apply_user_display_associations(job)?;
    Ok(())
}

pub fn run_elevated_icc_cli(job_path: &str, result_path: &str) -> i32 {
    let outcome = (|| -> Result<()> {
        let raw = std::fs::read_to_string(job_path)?;
        let job: IccElevationJob = serde_json::from_str(&raw)?;
        match execute_install_or_uninstall_only(&job) {
            Ok(()) => Ok(()),
            Err(JobExecError::AccessDenied) => Err(anyhow!("Access denied even when elevated")),
            Err(JobExecError::Other(e)) => Err(e),
        }
    })();

    match outcome {
        Ok(()) => {
            let _ = std::fs::write(result_path, "OK");
            0
        }
        Err(e) => {
            let _ = std::fs::write(result_path, format!("{e}"));
            1
        }
    }
}

fn apply_sdr_gamma_ramp(gdi_name: &str, lut_256: Option<&[f64]>) {
    if gdi_name.is_empty() {
        return;
    }
    let mut ramp = [0u16; 768];
    for i in 0..256 {
        let val = match lut_256 {
            Some(lut) if i < lut.len() => (lut[i].clamp(0.0, 1.0) * 65535.0).round() as u16,
            _ => (i * 257) as u16,
        };
        ramp[i] = val;
        ramp[256 + i] = val;
        ramp[512 + i] = val;
    }
    unsafe {
        let dev_h = HSTRING::from(gdi_name);
        let hdc = CreateDCW(w!("DISPLAY"), &dev_h, PCWSTR::null(), None);
        if !hdc.is_invalid() {
            let _ = SetDeviceGammaRamp(hdc, ramp.as_ptr() as *const _);
            let _ = DeleteDC(hdc);
        }
    }
}

fn build_profile_bytes_with_colorimetry(
    mon: &MonitorInfo,
    profile: &ImageAdjustmentProfile,
    mut colorimetry: DisplayColorimetry,
) -> Vec<u8> {
    let is_hdr = profile.mode == ImageProfileMode::Hdr;
    if is_hdr {
        if let Some(min_n) = profile.min_nits_override {
            colorimetry.min_nits = (min_n as f64).clamp(0.0, 10.0);
        }
        if let Some(max_n) = profile.max_nits_override {
            colorimetry.max_nits = (max_n as f64).clamp(50.0, 10000.0);
        }
        if colorimetry.max_nits < colorimetry.min_nits + 1.0 {
            colorimetry.max_nits = (colorimetry.min_nits + 1.0).clamp(50.0, 10000.0);
        }
    } else {
        colorimetry.min_nits = 0.0;
        colorimetry.max_nits = colorimetry.max_nits.max(80.0);
    }

    let use_mhc2 = is_hdr || mon.acm_enabled;
    let tag_kind = if use_mhc2 {
        IccTagKind::Mhc2Only
    } else {
        IccTagKind::VcgtOnly
    };
    if !is_hdr && !use_mhc2 {
        // Standard SDR (ACM off): match neutral sRGB primaries so color-managed apps don't shift saturation.
        colorimetry = DisplayColorimetry::sdr_default();
    }

    let curve_params = CurveParams {
        mode: profile.mode,
        hdr_s_curve: profile.hdr_s_curve,
        midtone_boost: profile.midtone_boost,
        shadow_lift: profile.shadow_lift,
    };
    let lut_1024 = sample_lut(&curve_params, 1024);
    let mode_tag = if is_hdr { "HDR" } else { "SDR" };
    let desc = format!("OLED Veil - {} ({})", profile.name, mode_tag);
    build_icc_profile(&desc, profile.mode, tag_kind, &lut_1024, &colorimetry)
}

pub fn generate_profile_bytes_for_monitor(
    mon: &MonitorInfo,
    profile: &ImageAdjustmentProfile,
    backup: Option<&MonitorIccBackup>,
) -> Vec<u8> {
    let (_, colorimetry) = probe_monitor_color_info(mon, backup);
    build_profile_bytes_with_colorimetry(mon, profile, colorimetry)
}

pub fn apply_profile_to_monitor(
    mon: &MonitorInfo,
    profile: &ImageAdjustmentProfile,
    backup: &mut MonitorIccBackup,
) -> Result<MonitorColorInfo> {
    let _guard = op_lock().lock();
    let is_hdr = profile.mode == ImageProfileMode::Hdr;

    let (probed, colorimetry) = probe_monitor_color_info(mon, Some(backup));

    // Record current non-OLED-Veil default profile before overwriting
    if is_hdr {
        update_previous_profile_backup(
            &mut backup.previous_hdr_profile,
            probed.current_hdr_profile.as_deref(),
        );
    } else {
        update_previous_profile_backup(
            &mut backup.previous_sdr_profile,
            probed.current_sdr_profile.as_deref(),
        );
    }

    let use_mhc2 = is_hdr || mon.acm_enabled;
    let curve_params = CurveParams {
        mode: profile.mode,
        hdr_s_curve: profile.hdr_s_curve,
        midtone_boost: profile.midtone_boost,
        shadow_lift: profile.shadow_lift,
    };
    let icm_bytes = build_profile_bytes_with_colorimetry(mon, profile, colorimetry);

    backup.generation_counter = backup.generation_counter.wrapping_add(1);
    let mon_hash = fnv1a_32(&mon.id);
    let mode_lower = if is_hdr { "hdr" } else { "sdr" };
    let install_filename = format!(
        "OledVeil_{mon_hash:08x}_{mode_lower}_{}.icm",
        backup.generation_counter
    );

    let temp_icm_path = std::env::temp_dir().join(&install_filename);
    std::fs::write(&temp_icm_path, &icm_bytes)?;

    let old_filename = if is_hdr {
        backup.installed_hdr_filename.clone()
    } else {
        backup.installed_sdr_filename.clone()
    };

    let job = IccElevationJob::Apply {
        temp_icm_path: temp_icm_path.clone(),
        install_filename: install_filename.clone(),
        old_filename,
        adapter_low: mon.adapter_id_low,
        adapter_high: mon.adapter_id_high,
        source_id: mon.source_id,
        is_hdr,
    };

    let res = run_with_elevation_fallback(&job);
    let _ = std::fs::remove_file(&temp_icm_path);
    res?;

    if is_hdr {
        backup.installed_hdr_filename = Some(install_filename);
    } else {
        backup.installed_sdr_filename = Some(install_filename);
        if !mon.hdr_enabled {
            if use_mhc2 {
                // ACM is active: Windows applies MHC2 in DWM. Reset legacy GDI ramp to identity
                // so the curve is never double-applied.
                apply_sdr_gamma_ramp(&mon.gdi_name, None);
            } else {
                // Legacy SDR (vcgt-only): apply directly to GDI gamma ramp for immediate effect.
                // Overwriting the GDI ramp is idempotent with Windows Calibration Loader.
                let lut_256 = sample_lut(&curve_params, 256);
                apply_sdr_gamma_ramp(&mon.gdi_name, Some(&lut_256));
            }
        }
    }

    let (updated_info, _) = probe_monitor_color_info(mon, Some(backup));
    Ok(updated_info)
}

pub fn restore_monitor_profile(
    mon: &MonitorInfo,
    mode: ImageProfileMode,
    backup: &mut MonitorIccBackup,
) -> Result<MonitorColorInfo> {
    let _guard = op_lock().lock();
    let is_hdr = mode == ImageProfileMode::Hdr;

    let (probed, _) = probe_monitor_color_info(mon, Some(backup));
    let mut old_filename = if is_hdr {
        backup.installed_hdr_filename.clone()
    } else {
        backup.installed_sdr_filename.clone()
    };

    // Also catch any active OledVeil_* profile even if state.toml lost track of it
    let current_active = if is_hdr {
        probed.current_hdr_profile
    } else {
        probed.current_sdr_profile
    };
    if old_filename.is_none() {
        if let Some(cur) = current_active {
            if is_oled_veil_profile_name(&cur) {
                old_filename = Some(cur);
            }
        }
    }

    let restore_filename = if is_hdr {
        backup.previous_hdr_profile.clone()
    } else {
        backup.previous_sdr_profile.clone()
    };

    let job = IccElevationJob::Restore {
        old_filename,
        restore_filename,
        adapter_low: mon.adapter_id_low,
        adapter_high: mon.adapter_id_high,
        source_id: mon.source_id,
        is_hdr,
    };

    run_with_elevation_fallback(&job)?;

    if is_hdr {
        backup.installed_hdr_filename = None;
    } else {
        backup.installed_sdr_filename = None;
        if !mon.hdr_enabled {
            apply_sdr_gamma_ramp(&mon.gdi_name, None);
        }
    }

    let (updated_info, _) = probe_monitor_color_info(mon, Some(backup));
    Ok(updated_info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_profile_backup_updates_for_external_changes_and_preserves_on_oled_veil() {
        let mut slot: Option<String> = Some("OldMonitor.icm".to_string());

        // Switching between OledVeil profiles preserves the saved original
        update_previous_profile_backup(&mut slot, Some("OledVeil_1234abcd_sdr_1.icm"));
        assert_eq!(slot.as_deref(), Some("OldMonitor.icm"));

        // External change in Windows Color Management updates the backup
        update_previous_profile_backup(&mut slot, Some("Calibrated_D65.icm"));
        assert_eq!(slot.as_deref(), Some("Calibrated_D65.icm"));

        // User cleared custom profile in Windows -> backup clears to None
        update_previous_profile_backup(&mut slot, None);
        assert_eq!(slot, None);
    }
}
