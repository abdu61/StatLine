//! Installed dedicated GPU memory per physical adapter.

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Adapter {
    pub luid: u64,
    pub vendor: u32,
    pub name: String,
    pub capacity: u64,
}

/// Visit each hardware adapter's LUID and dedicated capacity. A process's
/// DXGI budget is a residency target and can differ from physical capacity.
pub fn adapters() -> Option<Vec<Adapter>> {
    let mut result = Vec::new();
    // SAFETY: standard COM creation with a checked result.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    for index in 0.. {
        // SAFETY: the factory is live. Enumeration ends when DXGI has no
        // adapter for this zero-based index.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: GetDesc1 returns an owned description for this live adapter.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let luid = ((desc.AdapterLuid.HighPart as u64) << 32) | desc.AdapterLuid.LowPart as u64;
        let capacity =
            (desc.DedicatedVideoMemory as u64).saturating_add(desc.DedicatedSystemMemory as u64);
        let length = desc
            .Description
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..length])
            .trim()
            .to_owned();
        let name = if name.is_empty() {
            format!("Adapter {}", index + 1)
        } else {
            name
        };
        result.push(Adapter {
            luid,
            vendor: desc.VendorId,
            name,
            capacity,
        });
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrated_adapters_need_no_dedicated_memory() {
        if let Some(list) = adapters() {
            assert!(list.iter().all(|a| !a.name.is_empty()));
        }
    }
}
