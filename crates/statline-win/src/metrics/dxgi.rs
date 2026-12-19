//! Installed dedicated GPU memory per physical adapter.

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};

/// Visit each hardware adapter's LUID and dedicated capacity. A process's
/// DXGI budget is a residency target and can differ from physical capacity.
pub(super) fn dedicated_memory(mut visit: impl FnMut(u64, u64)) -> Option<()> {
    // SAFETY: standard COM creation with a checked result.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    for index in 0.. {
        // SAFETY: the factory is live. Enumeration ends when DXGI has no
        // adapter for this zero-based index.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: GetDesc1 returns an owned description for this live adapter.
        let desc = unsafe { adapter.GetDesc1() }.ok()?;
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let luid = ((desc.AdapterLuid.HighPart as u64) << 32) | desc.AdapterLuid.LowPart as u64;
        let capacity =
            (desc.DedicatedVideoMemory as u64).saturating_add(desc.DedicatedSystemMemory as u64);
        if capacity != 0 {
            visit(luid, capacity);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_only_adapters_with_dedicated_memory() {
        let _ = dedicated_memory(|_, capacity| assert!(capacity > 0));
    }
}
