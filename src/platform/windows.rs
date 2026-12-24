mod nvidia;
use crate::{
    cache::{digest, CacheContext},
    monitor::{Monitor, Transport},
    protocol::{self, Unsupported, VcpValue},
};
use anyhow::{ensure, Context, Result};
use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr, thread,
    time::Duration,
};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, Display::*},
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::*, Registry::*},
    UI::WindowsAndMessaging::*,
};

pub fn backend_name() -> &'static str {
    "Windows Dxva2 DDC/CI"
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn text(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}
fn check(ok: i32) -> Result<()> {
    if ok == 0 {
        Err(std::io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}
struct DeviceSet(HDEVINFO);
impl Drop for DeviceSet {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
struct Physical(HANDLE);
impl Drop for Physical {
    fn drop(&mut self) {
        unsafe {
            DestroyPhysicalMonitor(self.0);
        }
    }
}

fn device_edid(path: &[u16]) -> Result<Vec<u8>> {
    unsafe {
        let set = DeviceSet(SetupDiCreateDeviceInfoList(ptr::null(), ptr::null_mut()));
        ensure!(
            set.0 != INVALID_HANDLE_VALUE as isize,
            "Cannot open device information set"
        );
        let mut interface: SP_DEVICE_INTERFACE_DATA = zeroed();
        interface.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        check(SetupDiOpenDeviceInterfaceW(
            set.0,
            path.as_ptr(),
            0,
            &mut interface,
        ))?;
        let mut info: SP_DEVINFO_DATA = zeroed();
        info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        let mut required = 0;
        SetupDiGetDeviceInterfaceDetailW(
            set.0,
            &interface,
            ptr::null_mut(),
            0,
            &mut required,
            ptr::null_mut(),
        );
        ensure!(
            (8..=65536).contains(&required),
            "Invalid monitor interface size"
        );
        // usize storage keeps the variable-length Win32 structure properly aligned.
        let mut buffer = vec![0usize; (required as usize).div_ceil(size_of::<usize>())];
        let detail = buffer
            .as_mut_ptr()
            .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        check(SetupDiGetDeviceInterfaceDetailW(
            set.0,
            &interface,
            detail,
            required,
            &mut required,
            &mut info,
        ))?;
        let raw = SetupDiOpenDevRegKey(set.0, &info, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
        ensure!(
            raw != INVALID_HANDLE_VALUE,
            "Cannot read monitor EDID registry key"
        );
        let key = Key(raw);
        let mut length = 0;
        let name = wide("EDID");
        let code = RegGetValueW(
            key.0,
            ptr::null(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut length,
        );
        ensure!(
            code == ERROR_SUCCESS && (128..=32768).contains(&length),
            "Missing/invalid EDID ({code})"
        );
        let mut bytes = vec![0; length as usize];
        let code = RegGetValueW(
            key.0,
            ptr::null(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            ptr::null_mut(),
            bytes.as_mut_ptr().cast(),
            &mut length,
        );
        ensure!(code == ERROR_SUCCESS, "Cannot read EDID ({code})");
        bytes.truncate(length as usize);
        Ok(bytes)
    }
}

fn boot_session() -> String {
    // Optional boot GUID: if unavailable, capability caching is disabled.
    unsafe {
        let module = GetModuleHandleW(wide("ntdll.dll").as_ptr());
        if module.is_null() {
            return String::new();
        }
        let Some(proc) = GetProcAddress(module, c"NtQuerySystemInformation".as_ptr().cast()) else {
            return String::new();
        };
        type Query = unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;
        let query: Query = std::mem::transmute(proc);
        // SYSTEM_BOOT_ENVIRONMENT_INFORMATION starts with a GUID, then enum and flags.
        let mut buffer = [0u64; 4];
        let mut returned = 0;
        if query(90, buffer.as_mut_ptr().cast(), 32, &mut returned) < 0 || returned < 16 {
            return String::new();
        }
        let bytes = std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), 16);
        if bytes.iter().all(|b| *b == 0) {
            String::new()
        } else {
            digest(bytes)
        }
    }
}
unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
    let handles = &mut *(data as *mut Vec<HMONITOR>);
    handles.push(handle);
    1
}
fn from_logical(handle: HMONITOR, boot: &str) -> Result<Option<Monitor>> {
    unsafe {
        let mut info: MONITORINFOEXW = zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        check(GetMonitorInfoW(handle, &mut info.monitorInfo))?;
        let mut interfaces = vec![];
        for index in 0..256 {
            let mut device: DISPLAY_DEVICEW = zeroed();
            device.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            if EnumDisplayDevicesW(
                info.szDevice.as_ptr(),
                index,
                &mut device,
                EDD_GET_DEVICE_INTERFACE_NAME,
            ) == 0
            {
                break;
            }
            if device.StateFlags & DISPLAY_DEVICE_ACTIVE != 0 {
                interfaces.push(device.DeviceID);
            }
        }
        let mut count = 0;
        check(GetNumberOfPhysicalMonitorsFromHMONITOR(handle, &mut count))
            .context("Physical monitor enumeration failed; driver may not support DDC")?;
        // Neither GDI nor Dxva2 promises a positional identity mapping for clones.
        super::require_unambiguous(interfaces.len(), count as usize)?;
        let path = &interfaces[0];
        let bytes = device_edid(path)?;
        let Some(identity) = protocol::edid(&bytes)? else {
            return Ok(None);
        };
        let mut physical: PHYSICAL_MONITOR = zeroed();
        check(GetPhysicalMonitorsFromHMONITOR(handle, 1, &mut physical))?;
        Ok(Some(Monitor {
            identity,
            context: CacheContext {
                edid_digest: digest(&bytes),
                connection: format!("{}:{}", text(&info.szDevice), text(path)),
                boot_session: boot.to_owned(),
            },
            transport: Box::new(Physical(physical.hPhysicalMonitor)),
        }))
    }
}
pub fn enumerate() -> Result<Vec<Monitor>> {
    let mut handles: Vec<HMONITOR> = vec![];
    check(unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(collect),
            &mut handles as *mut _ as LPARAM,
        )
    })?;
    let boot = boot_session();
    let mut monitors = vec![];
    for handle in handles {
        match from_logical(handle, &boot) {
            Ok(Some(monitor)) => monitors.push(monitor),
            Ok(None) => {}
            Err(error) => eprintln!("warning: Skipping monitor: {error:#}"),
        }
    }
    monitors.sort_by(|a, b| a.identity.id.cmp(&b.identity.id));
    Ok(monitors)
}
pub fn mst_connection(context: &CacheContext) -> bool {
    context
        .connection
        .split_once(':')
        .is_some_and(|(name, _)| nvidia::is_mst(name))
}
pub fn i2c_failure(error: &anyhow::Error) -> bool {
    matches!(
        error
            .downcast_ref::<std::io::Error>()
            .and_then(|e| e.raw_os_error()),
        Some(ERROR_GRAPHICS_I2C_ERROR_TRANSMITTING_DATA | ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA)
    )
}
// Only retry reads. A failed write may already have reached the monitor.
fn read_ddc<T>(mut operation: impl FnMut() -> Result<T>) -> Result<T> {
    let mut delays = [60, 140].into_iter();
    loop {
        let error = match operation() {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        if i2c_failure(&error) {
            if let Some(ms) = delays.next() {
                thread::sleep(Duration::from_millis(ms));
                continue;
            }
            return Err(error).context("DDC/CI read failed after 3 attempts. Check the active input and DDC/CI in the monitor menu. For MST, try a direct GPU connection");
        }
        return Err(error);
    }
}
impl Physical {
    fn read_once(&self, code: u8) -> Result<VcpValue> {
        let (mut current, mut maximum) = (0, 0);
        let ok = unsafe {
            GetVCPFeatureAndVCPFeatureReply(
                self.0,
                code,
                ptr::null_mut(),
                &mut current,
                &mut maximum,
            )
        };
        if ok == 0 {
            let error = std::io::Error::last_os_error();
            if matches!(error.raw_os_error(), Some(code) if code == ERROR_NOT_SUPPORTED as i32 || code == ERROR_GRAPHICS_DDCCI_VCP_NOT_SUPPORTED)
            {
                return Err(Unsupported(code).into());
            }
            return Err(error.into());
        }
        Ok(VcpValue {
            current: current.try_into().context("VCP current exceeds 16 bits")?,
            maximum: maximum.try_into().context("VCP maximum exceeds 16 bits")?,
        })
    }
    fn capabilities_once(&self) -> Result<String> {
        let mut length = 0;
        check(unsafe { GetCapabilitiesStringLength(self.0, &mut length) })?;
        ensure!(
            (1..=8192).contains(&length),
            "Invalid capability string size"
        );
        let mut bytes = vec![0; length as usize];
        check(unsafe {
            CapabilitiesRequestAndCapabilitiesReply(self.0, bytes.as_mut_ptr(), length)
        })?;
        let end = bytes
            .iter()
            .position(|b| *b == 0)
            .context("Unterminated capability string")?;
        bytes.truncate(end);
        Ok(String::from_utf8(bytes)?)
    }
}
impl Transport for Physical {
    fn read(&mut self, code: u8) -> Result<VcpValue> {
        read_ddc(|| self.read_once(code))
    }
    fn capabilities(&mut self) -> Result<String> {
        read_ddc(|| self.capabilities_once())
    }
    fn write(&mut self, code: u8, value: u16) -> Result<()> {
        check(unsafe { SetVCPFeature(self.0, code, value as u32) })
            .context("VCP write failed; monitor or driver may reject this feature")?;
        thread::sleep(Duration::from_millis(100));
        Ok(())
    }
}
pub fn prepare_event_loop() {}
pub fn run_event_loop() -> Result<()> {
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            match GetMessageW(&mut message, ptr::null_mut(), 0, 0) {
                -1 => return Err(std::io::Error::last_os_error().into()),
                0 => return Ok(()),
                _ => {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_transient_i2c_errors_only() {
        let mut calls = 0;
        let result = read_ddc(|| {
            calls += 1;
            match calls {
                1 => Err(std::io::Error::from_raw_os_error(
                    ERROR_GRAPHICS_I2C_ERROR_TRANSMITTING_DATA,
                )
                .into()),
                2 => Err(std::io::Error::from_raw_os_error(
                    ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA,
                )
                .into()),
                _ => Ok(42),
            }
        });
        assert_eq!(result.unwrap(), 42);
        assert_eq!(calls, 3);

        let mut calls = 0;
        let error = read_ddc::<()>(|| {
            calls += 1;
            Err(Unsupported(0x66).into())
        })
        .unwrap_err();
        assert!(error.is::<Unsupported>());
        assert_eq!(calls, 1);
    }

    #[test]
    fn persistent_i2c_failure_preserves_system_error() {
        let mut calls = 0;
        let code = ERROR_GRAPHICS_I2C_ERROR_TRANSMITTING_DATA;
        let error = read_ddc::<()>(|| {
            calls += 1;
            Err(std::io::Error::from_raw_os_error(code).into())
        })
        .unwrap_err();
        assert_eq!(calls, 3);
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .unwrap()
                .raw_os_error(),
            Some(code)
        );
    }
}
