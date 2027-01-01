//! Small Win32 helpers shared by the Windows backends.

/// UTF-16, NUL-terminated copy of `s` for the `...W` APIs.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copy `s` into a fixed UTF-16 field, truncated and always NUL-terminated.
pub fn copy_wide(dst: &mut [u16], s: &str) {
    let mut n = 0;
    for unit in s.encode_utf16().take(dst.len() - 1) {
        dst[n] = unit;
        n += 1;
    }
    // never end on half of a surrogate pair
    if n > 0 && (0xD800..0xDC00).contains(&dst[n - 1]) {
        n -= 1;
    }
    dst[n] = 0;
}

/// On a CPU that mixes performance and efficiency cores, keep this process on
/// the performance cores: recognition is mostly one busy thread, and Windows
/// otherwise often runs it on a slow core. Returns how many logical CPUs that
/// leaves, or None when all cores are alike (nothing is changed then).
pub fn prefer_performance_cores() -> Option<usize> {
    use windows_sys::Win32::System::SystemInformation::{GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessDefaultCpuSets};

    static CPUS: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *CPUS.get_or_init(|| {
        // SAFETY: the buffer is 8-byte aligned and as long as the system asked for; entries
        // are read only inside the length it returned.
        unsafe {
            let process = GetCurrentProcess();
            let mut bytes = 0u32;
            GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut bytes, process, 0);
            let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
            if bytes == 0 || GetSystemCpuSetInformation(buffer.as_mut_ptr().cast(), bytes, &mut bytes, process, 0) == 0 {
                return None;
            }
            // (CPU set id, efficiency class: higher is faster)
            let mut sets: Vec<(u32, u8)> = Vec::new();
            let mut at = 0usize;
            while at + std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>() <= bytes as usize {
                let info = &*buffer.as_ptr().cast::<u8>().add(at).cast::<SYSTEM_CPU_SET_INFORMATION>();
                if info.Size == 0 {
                    break;
                }
                sets.push((info.Anonymous.CpuSet.Id, info.Anonymous.CpuSet.EfficiencyClass));
                at += info.Size as usize;
            }
            let fastest = sets.iter().map(|s| s.1).max()?;
            if sets.iter().all(|s| s.1 == fastest) {
                return None;
            }
            let ids: Vec<u32> = sets.iter().filter(|s| s.1 == fastest).map(|s| s.0).collect();
            (SetProcessDefaultCpuSets(process, ids.as_ptr(), ids.len() as u32) != 0).then_some(ids.len())
        }
    })
}
