use serde_json::{Value, json};

#[cfg(windows)]
pub fn memory() -> Value {
    use windows::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of_val(&counters) as u32;
    // Current process pseudo handle; the buffer lives through the synchronous call.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) }.as_bool() {
        json!({"workingSetBytes":counters.WorkingSetSize,"processPeakBytes":counters.PeakWorkingSetSize})
    } else {
        Value::Null
    }
}
#[cfg(not(windows))]
pub fn memory() -> Value {
    Value::Null
}

#[cfg(windows)]
pub fn identity() -> anyhow::Result<Value> {
    use windows::{
        Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1},
        core::Interface,
    };
    // Same DXGI ordinal as DirectML::with_device_id(0). Never substitute a display name for a driver version.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| anyhow::anyhow!("{e}"))?;
        let adapter = factory
            .EnumAdapters1(0)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let d = adapter.GetDesc1().map_err(|e| anyhow::anyhow!("{e}"))?;
        let version = adapter
            .CheckInterfaceSupport(&IDXGIDevice::IID)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        anyhow::ensure!(version != 0, "未知驱动");
        Ok(
            json!({"device":format!("{}:{}:{}:{}:{}:{}",d.VendorId,d.DeviceId,d.SubSysId,d.Revision,d.AdapterLuid.HighPart,d.AdapterLuid.LowPart),"driver":version.to_string()}),
        )
    }
}
#[cfg(not(windows))]
pub fn identity() -> anyhow::Result<Value> {
    anyhow::bail!("未知设备")
}
