//! Phase 18 (T4): Windows 11 24H2 Timer Throttling Disable & Dynamic P-Core Pinning.
//!
//! On Windows:
//! - Disables background execution speed & timer resolution throttling (`ProcessPowerThrottling`).
//! - Queries `GetSystemCpuSetInformation` (8-byte aligned `Vec<u64>` buffer) and pins the
//!   real-time runner thread to the highest `EfficiencyClass` (P-cores), safely falling back
//!   to no-op when `min_eff == max_eff` (non-hybrid CPUs or VMs).

use serde::{Deserialize, Serialize};
use std::io;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PCorePinResult {
    pub pinned: bool,
    pub p_core_logical_indices: Vec<u8>,
}

#[cfg(target_os = "windows")]
mod win_rt {
    use super::PCorePinResult;
    use std::io;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{GetLastError, ERROR_INSUFFICIENT_BUFFER};
    use windows_sys::Win32::System::SystemInformation::{
        GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, ProcessPowerThrottling, SetProcessInformation,
        SetThreadSelectedCpuSets, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
    };

    pub fn disable_process_timer_throttling() -> io::Result<()> {
        let throttling = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        let ok = unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                &throttling as *const _ as *const _,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn pin_current_thread_to_p_cores() -> io::Result<PCorePinResult> {
        let mut returned_len: u32 = 0;
        unsafe {
            GetSystemCpuSetInformation(null_mut(), 0, &mut returned_len, GetCurrentProcess(), 0);
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_INSUFFICIENT_BUFFER || returned_len == 0 {
            return Err(io::Error::from_raw_os_error(err as i32));
        }

        let u64_len = (returned_len as usize).div_ceil(std::mem::size_of::<u64>());
        let mut buffer = vec![0u64; u64_len];
        let ok = unsafe {
            GetSystemCpuSetInformation(
                buffer.as_mut_ptr() as *mut SYSTEM_CPU_SET_INFORMATION,
                returned_len,
                &mut returned_len,
                GetCurrentProcess(),
                0,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }

        let raw_bytes = buffer.as_ptr() as *const u8;
        let mut offset = 0usize;
        let mut sets: Vec<(u32, u8, u8)> = Vec::new();
        let info_size = std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>();
        while offset.saturating_add(info_size) <= returned_len as usize {
            let info = unsafe {
                std::ptr::read_unaligned(raw_bytes.add(offset) as *const SYSTEM_CPU_SET_INFORMATION)
            };
            if info.Size == 0 {
                break;
            }
            if info.Type == 0 {
                let cpu_set = unsafe { info.Anonymous.CpuSet };
                sets.push((
                    cpu_set.Id,
                    cpu_set.LogicalProcessorIndex,
                    cpu_set.EfficiencyClass,
                ));
            }
            offset = offset.saturating_add(info.Size as usize);
        }

        if sets.is_empty() {
            return Ok(PCorePinResult {
                pinned: false,
                p_core_logical_indices: Vec::new(),
            });
        }

        let min_eff = sets.iter().map(|&(_, _, e)| e).min().unwrap_or(0);
        let max_eff = sets.iter().map(|&(_, _, e)| e).max().unwrap_or(0);
        if min_eff == max_eff {
            return Ok(PCorePinResult {
                pinned: false,
                p_core_logical_indices: sets.into_iter().map(|(_, idx, _)| idx).collect(),
            });
        }

        let mut p_ids = Vec::new();
        let mut p_indices = Vec::new();
        for (id, idx, eff) in sets {
            if eff == max_eff {
                p_ids.push(id);
                p_indices.push(idx);
            }
        }
        let ok = unsafe {
            SetThreadSelectedCpuSets(GetCurrentThread(), p_ids.as_ptr(), p_ids.len() as u32)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(PCorePinResult {
            pinned: true,
            p_core_logical_indices: p_indices,
        })
    }
}

pub fn disable_process_timer_throttling() -> io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        win_rt::disable_process_timer_throttling()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(())
    }
}

pub fn pin_current_thread_to_p_cores() -> io::Result<PCorePinResult> {
    #[cfg(target_os = "windows")]
    {
        win_rt::pin_current_thread_to_p_cores()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(PCorePinResult {
            pinned: false,
            p_core_logical_indices: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rt_affinity_and_timer_throttling_execute_safely_on_host() {
        assert!(disable_process_timer_throttling().is_ok());
        let res = pin_current_thread_to_p_cores().expect("p-core query should succeed");
        // Either pinned (hybrid CPU) or cleanly fell back (single-class/VM/non-Windows)
        let _ = (res.pinned, res.p_core_logical_indices.len());
    }
}
