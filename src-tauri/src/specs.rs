use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSpecs {
    pub cpu_name: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub total_ram_gb: f64,
    pub available_ram_gb: f64,
    pub tier: String,
    pub tier_label: String,
    pub summary: String,
}

#[derive(Debug, Clone)]
pub struct ModelFit {
    pub fit: &'static str,
    pub reason: String,
}

pub fn detect_system_specs() -> SystemSpecs {
    let cpu_name = detect_cpu_name();
    let logical_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    let physical_cores = detect_physical_cores(logical_cores);
    let (total_ram_gb, available_ram_gb) = detect_ram_gb();

    let (tier, tier_label) = classify_pc_tier(total_ram_gb, logical_cores);
    let summary =
        format!("{cpu_name} · {physical_cores}C/{logical_cores}T · {total_ram_gb:.1} GB RAM");

    SystemSpecs {
        cpu_name,
        physical_cores,
        logical_cores,
        total_ram_gb,
        available_ram_gb,
        tier: tier.to_string(),
        tier_label: tier_label.to_string(),
        summary,
    }
}

pub fn classify_pc_tier(total_ram_gb: f64, logical_cores: usize) -> (&'static str, &'static str) {
    if total_ram_gb < 7.5 || logical_cores <= 2 {
        ("low", "Low-End PC")
    } else if total_ram_gb < 14.5 || logical_cores < 6 {
        ("mid", "Balanced PC")
    } else {
        ("high", "High-End PC")
    }
}

pub fn evaluate_model_fit(
    model_id: &str,
    category: &str,
    model_tier: &str,
    min_ram_gb: f64,
    ram_usage_label: &str,
    specs: &SystemSpecs,
) -> ModelFit {
    if category == "text" {
        return ModelFit {
            fit: "recommended",
            reason: format!("Ultra-lightweight ({ram_usage_label}) — fast on every PC"),
        };
    }

    if specs.total_ram_gb > 0.0 && specs.total_ram_gb + 0.25 < min_ram_gb {
        return ModelFit {
            fit: "heavy",
            reason: format!(
                "Needs ~{min_ram_gb:.0} GB+ RAM ({ram_usage_label}) — lighter edition recommended"
            ),
        };
    }

    match (specs.tier.as_str(), category, model_tier, model_id) {
        (_, "voice", _, "moonshine-base-onnx") => ModelFit {
            fit: "recommended",
            reason: format!(
                "Recommended for live hands-free English dictation ({ram_usage_label}) — 10× faster than Whisper"
            ),
        },
        ("low", "voice", "low", _) => ModelFit {
            fit: "recommended",
            reason: format!("Recommended for your PC ({ram_usage_label}) — fast & light"),
        },
        ("low", "voice", "mid", _) => ModelFit {
            fit: "works",
            reason: format!("Runs on your PC ({ram_usage_label}); Whisper Tiny is faster"),
        },
        ("low", "voice", _, _) => ModelFit {
            fit: "heavy",
            reason: format!("Heavy for low-end PCs ({ram_usage_label}) — pick Whisper Tiny"),
        },
        ("low", "translate", "low", _) => ModelFit {
            fit: "recommended",
            reason: format!("Recommended for low-end PCs ({ram_usage_label}) — fast CPU speed"),
        },
        ("low", "translate", _, _) => ModelFit {
            fit: "heavy",
            reason: format!("Heavy for low-end PCs ({ram_usage_label}) — pick OPUS-MT"),
        },

        ("mid", "voice", "mid", _) => ModelFit {
            fit: "recommended",
            reason: format!(
                "Recommended balance of speed & Hindi/English accuracy ({ram_usage_label})"
            ),
        },
        ("mid", "voice", "low", _) => ModelFit {
            fit: "works",
            reason: format!("Very fast ({ram_usage_label}); Whisper Base gives better accuracy"),
        },
        ("mid", "voice", _, _) => ModelFit {
            fit: "works",
            reason: format!("Higher accuracy ({ram_usage_label}), noticeably slower on CPU"),
        },
        ("mid", "translate", "low", _) => ModelFit {
            fit: "recommended",
            reason: format!("Fast & light ({ram_usage_label}) — great for instant translation"),
        },
        ("mid", "translate", _, _) => ModelFit {
            fit: "works",
            reason: format!("Best phrasing quality ({ram_usage_label}), slower per sentence"),
        },

        ("high", "voice", "high", _) => ModelFit {
            fit: "recommended",
            reason: format!("Recommended for your PC ({ram_usage_label}) — best Hindi accuracy"),
        },
        ("high", "voice", "mid", _) => ModelFit {
            fit: "works",
            reason: format!("Faster than Small ({ram_usage_label}) with solid accuracy"),
        },
        ("high", "voice", _, _) => ModelFit {
            fit: "works",
            reason: format!(
                "Ultra-fast ({ram_usage_label}); Whisper Base/Small give higher accuracy"
            ),
        },
        ("high", "translate", "high", _) => ModelFit {
            fit: "recommended",
            reason: format!("Recommended for your PC ({ram_usage_label}) — highest Indic quality"),
        },
        ("high", "translate", _, _) => ModelFit {
            fit: "works",
            reason: format!("Fast lightweight alternative ({ram_usage_label})"),
        },

        _ => ModelFit {
            fit: "works",
            reason: format!("Compatible with your PC ({ram_usage_label})"),
        },
    }
}

#[cfg(windows)]
fn detect_cpu_name() -> String {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
    };

    let subkey: Vec<u16> = "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0\0"
        .encode_utf16()
        .collect();
    let value_name: Vec<u16> = "ProcessorNameString\0".encode_utf16().collect();

    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return "Windows CPU".to_string();
        }
        let mut reg_type: u32 = 0;
        let mut byte_len: u32 = 512;
        let mut buf: Vec<u16> = vec![0u16; 256];
        let status = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            buf.as_mut_ptr() as *mut u8,
            &mut byte_len,
        );
        RegCloseKey(hkey);

        if status == 0 && reg_type == REG_SZ {
            let len_u16 = (byte_len as usize / 2).min(buf.len());
            let trimmed = &buf[..len_u16];
            let end = trimmed
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(trimmed.len());
            let name = String::from_utf16_lossy(&trimmed[..end]).trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
    }
    "Windows CPU".to_string()
}

#[cfg(not(windows))]
fn detect_cpu_name() -> String {
    "CPU".to_string()
}

#[cfg(windows)]
fn detect_ram_gb() -> (f64, f64) {
    #[repr(C)]
    #[allow(non_snake_case)]
    struct MEMORYSTATUSEX {
        dwLength: u32,
        dwMemoryLoad: u32,
        ullTotalPhys: u64,
        ullAvailPhys: u64,
        ullTotalPageFile: u64,
        ullAvailPageFile: u64,
        ullTotalVirtual: u64,
        ullAvailVirtual: u64,
        ullAvailExtendedVirtual: u64,
    }

    extern "system" {
        fn GlobalMemoryStatusEx(lpBuffer: *mut MEMORYSTATUSEX) -> i32;
    }

    unsafe {
        let mut mem: MEMORYSTATUSEX = std::mem::zeroed();
        mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut mem) != 0 {
            let gb = 1024.0 * 1024.0 * 1024.0;
            return (
                (mem.ullTotalPhys as f64 / gb * 100.0).round() / 100.0,
                (mem.ullAvailPhys as f64 / gb * 100.0).round() / 100.0,
            );
        }
    }
    (8.0, 4.0)
}

#[cfg(not(windows))]
fn detect_ram_gb() -> (f64, f64) {
    (8.0, 4.0)
}

#[cfg(windows)]
fn detect_physical_cores(logical_cores: usize) -> usize {
    #[repr(C)]
    #[derive(Clone, Copy)]
    #[allow(non_snake_case)]
    struct SYSTEM_LOGICAL_PROCESSOR_INFORMATION {
        ProcessorMask: usize,
        Relationship: u32,
        Reserved: [u64; 2],
    }

    extern "system" {
        fn GetLogicalProcessorInformation(
            Buffer: *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
            ReturnedLength: *mut u32,
        ) -> i32;
    }

    unsafe {
        let mut len: u32 = 0;
        GetLogicalProcessorInformation(std::ptr::null_mut(), &mut len);
        if len == 0 {
            return (logical_cores / 2).max(1);
        }
        let item_size = std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
        let count = (len as usize) / item_size;
        if count == 0 {
            return (logical_cores / 2).max(1);
        }
        let mut buf: Vec<SYSTEM_LOGICAL_PROCESSOR_INFORMATION> =
            vec![std::mem::zeroed(); count + 1];
        if GetLogicalProcessorInformation(buf.as_mut_ptr(), &mut len) != 0 {
            let actual = ((len as usize) / item_size).min(buf.len());
            let phys = buf[..actual]
                .iter()
                .filter(|info| info.Relationship == 0) // RelationProcessorCore
                .count();
            if phys > 0 {
                return phys;
            }
        }
    }
    (logical_cores / 2).max(1)
}

#[cfg(not(windows))]
fn detect_physical_cores(logical_cores: usize) -> usize {
    (logical_cores / 2).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_real_windows_specs_and_classifies_tiers() {
        let specs = detect_system_specs();
        assert!(!specs.cpu_name.is_empty());
        assert!(specs.logical_cores >= 1);
        assert!(specs.physical_cores >= 1);
        assert!(specs.total_ram_gb > 0.5);
        println!(
            "SYSTEM_SPECS | cpu={:?} | phys={} | log={} | total_ram={:.2}GB | avail_ram={:.2}GB | tier={}",
            specs.cpu_name,
            specs.physical_cores,
            specs.logical_cores,
            specs.total_ram_gb,
            specs.available_ram_gb,
            specs.tier
        );

        assert_eq!(classify_pc_tier(4.0, 2), ("low", "Low-End PC"));
        assert_eq!(classify_pc_tier(8.0, 4), ("mid", "Balanced PC"));
        assert_eq!(classify_pc_tier(16.0, 8), ("high", "High-End PC"));
    }
}
