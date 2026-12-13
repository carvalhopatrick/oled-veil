use std::ffi::c_void;
use windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState};

const ES_DISPLAY_REQUIRED_BIT: u32 = 0x0000_0002;

#[derive(Debug, Default)]
pub struct PowerRequestChecker {
    consecutive_true: u8,
}

impl PowerRequestChecker {
    /// Checks `ES_DISPLAY_REQUIRED` (`0x2`).
    /// When `ignore_keep_awake` is true, immediately returns `false` and clears debounce state
    /// so utilities like PowerToys Awake cannot block auto-dimming.
    pub fn is_display_requested_by_app(&mut self, ignore_keep_awake: bool) -> bool {
        if ignore_keep_awake {
            self.consecutive_true = 0;
            return false;
        }

        let mut exec_state: u32 = 0;
        let status = unsafe {
            CallNtPowerInformation(
                SystemExecutionState,
                None,
                0,
                Some(&mut exec_state as *mut u32 as *mut c_void),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if status.0 == 0 && (exec_state & ES_DISPLAY_REQUIRED_BIT) != 0 {
            self.consecutive_true = self.consecutive_true.saturating_add(1);
            self.consecutive_true >= 2
        } else {
            self.consecutive_true = 0;
            false
        }
    }
}
