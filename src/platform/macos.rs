use crate::{
    cache::{digest, CacheContext},
    monitor::{Monitor, Transport},
    protocol::{self, Unsupported, VcpValue},
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    ffi::{c_char, c_void, CStr},
    ptr, thread,
    time::Duration,
};

type CFRef = *const c_void;
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(value: CFRef);
    fn CFEqual(a: CFRef, b: CFRef) -> u8;
    fn CFStringCreateWithCString(allocator: CFRef, string: *const c_char, encoding: u32) -> CFRef;
    fn CFDataGetLength(data: CFRef) -> isize;
    fn CFDataGetBytePtr(data: CFRef) -> *const u8;
}
#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFRef, iterator: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFRef,
        allocator: CFRef,
        options: u32,
    ) -> CFRef;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, id: *mut u64) -> i32;
}
struct CF(CFRef);
impl Drop for CF {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}
struct IO(u32);
impl Drop for IO {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { IOObjectRelease(self.0) };
        }
    }
}
type Create = unsafe extern "C" fn(CFRef, u32) -> CFRef;
type Edid = unsafe extern "C" fn(CFRef, *mut CFRef) -> i32;
type I2c = unsafe extern "C" fn(CFRef, u32, u32, *mut u8, u32) -> i32;
struct Ioav {
    service: CF,
    write: I2c,
    read: I2c,
}

fn symbol(name: &CStr) -> Result<*mut c_void> {
    let pointer = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    ensure!(
        !pointer.is_null(),
        "Missing IOAV symbol {}; Apple Silicon macOS required",
        name.to_string_lossy()
    );
    Ok(pointer)
}
fn boot_session() -> String {
    let mut count = 0;
    unsafe {
        if libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            ptr::null_mut(),
            &mut count,
            ptr::null_mut(),
            0,
        ) != 0
            || count == 0
        {
            return String::new();
        }
        let mut bytes = vec![0u8; count];
        if libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut count,
            ptr::null_mut(),
            0,
        ) != 0
        {
            return String::new();
        }
        CStr::from_bytes_until_nul(&bytes)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}
pub fn backend_name() -> &'static str {
    "macOS IOAVService DDC/CI (Apple Silicon)"
}

pub fn enumerate() -> Result<Vec<Monitor>> {
    let create: Create = unsafe { std::mem::transmute(symbol(c"IOAVServiceCreateWithService")?) };
    let copy_edid: Edid = unsafe { std::mem::transmute(symbol(c"IOAVServiceCopyEDID")?) };
    let read: I2c = unsafe { std::mem::transmute(symbol(c"IOAVServiceReadI2C")?) };
    let write: I2c = unsafe { std::mem::transmute(symbol(c"IOAVServiceWriteI2C")?) };
    let location =
        CF(unsafe { CFStringCreateWithCString(ptr::null(), c"Location".as_ptr(), 0x08000100) });
    let external =
        CF(unsafe { CFStringCreateWithCString(ptr::null(), c"External".as_ptr(), 0x08000100) });
    ensure!(
        !location.0.is_null() && !external.0.is_null(),
        "Cannot allocate CF strings"
    );
    let mut iterator = IO(0);
    let matching = unsafe { IOServiceMatching(c"DCPAVServiceProxy".as_ptr()) };
    ensure!(
        !matching.is_null(),
        "Cannot create IOService matching dictionary"
    );
    io_result(unsafe { IOServiceGetMatchingServices(0, matching, &mut iterator.0) })?;
    let boot = boot_session();
    let mut monitors = vec![];
    loop {
        let entry = IO(unsafe { IOIteratorNext(iterator.0) });
        if entry.0 == 0 {
            break;
        }
        let found_location =
            CF(unsafe { IORegistryEntryCreateCFProperty(entry.0, location.0, ptr::null(), 0) });
        if found_location.0.is_null() || unsafe { CFEqual(found_location.0, external.0) } == 0 {
            continue;
        }
        let service = CF(unsafe { create(ptr::null(), entry.0) });
        if service.0.is_null() {
            eprintln!("warning: Could not open an external IOAV service");
            continue;
        }
        let mut data = CF(ptr::null());
        if unsafe { copy_edid(service.0, &mut data.0) } != 0 || data.0.is_null() {
            eprintln!("warning: Could not read EDID from an external IOAV service");
            continue;
        }
        let length = unsafe { CFDataGetLength(data.0) };
        ensure!((128..=32768).contains(&length), "Invalid EDID length");
        let bytes =
            unsafe { std::slice::from_raw_parts(CFDataGetBytePtr(data.0), length as usize) };
        let identity = match protocol::edid(bytes) {
            Ok(Some(identity)) => identity,
            Ok(None) => continue,
            Err(error) => {
                eprintln!("warning: Skipping invalid EDID: {error}");
                continue;
            }
        };
        let mut id = 0;
        io_result(unsafe { IORegistryEntryGetRegistryEntryID(entry.0, &mut id) })?;
        monitors.push(Monitor {
            identity,
            context: CacheContext {
                edid_digest: digest(bytes),
                connection: format!("ioav:{id}"),
                boot_session: boot.clone(),
            },
            transport: Box::new(Ioav {
                service,
                write,
                read,
            }),
        });
    }
    monitors.sort_by(|a, b| a.identity.id.cmp(&b.identity.id));
    Ok(monitors)
}
fn io_result(code: i32) -> Result<()> {
    ensure!(code == 0, "I2C error 0x{:08X}; enable DDC/CI, check cable, wake display or quit competing controllers", code as u32);
    Ok(())
}
fn delay(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}
fn write_sequence(
    code: u8,
    value: u16,
    mut send: impl FnMut(&[u8]) -> Result<()>,
    mut wait: impl FnMut(u64),
) -> Result<()> {
    // DDPM clears the DDC transaction state with three Get VCP 0x00 requests.
    // Without this preamble a downstream display may silently ignore Set VCP.
    for _ in 0..3 {
        wait(60);
        send(&[1, 0])?;
    }
    wait(60);
    send(&[3, code, (value >> 8) as u8, value as u8])?;
    wait(100);
    Ok(())
}
impl Ioav {
    fn send(&mut self, payload: &[u8]) -> Result<()> {
        let mut bytes = protocol::request(payload);
        io_result(unsafe {
            (self.write)(
                self.service.0,
                0x37,
                0x51,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
            )
        })
    }
    fn query<T>(
        &mut self,
        payload: &[u8],
        count: usize,
        decode: impl Fn(&[u8]) -> Result<T>,
    ) -> Result<T> {
        let mut last = None;
        for _ in 0..3 {
            let result = (|| {
                for _ in 0..2 {
                    delay(60);
                    self.send(payload)?;
                }
                delay(60);
                let mut reply = vec![0; count];
                io_result(unsafe {
                    (self.read)(self.service.0, 0x37, 0x51, reply.as_mut_ptr(), count as u32)
                })?;
                decode(&reply)
            })();
            match result {
                Ok(value) => return Ok(value),
                Err(e) if e.is::<Unsupported>() => return Err(e),
                Err(e) => {
                    last = Some(e);
                    delay(100);
                }
            }
        }
        Err(last.context("No DDC response")?)
    }
}
impl Transport for Ioav {
    fn read(&mut self, code: u8) -> Result<VcpValue> {
        self.query(&[1, code], 12, |bytes| protocol::vcp_reply(bytes, code))
    }
    fn write(&mut self, code: u8, value: u16) -> Result<()> {
        write_sequence(code, value, |payload| self.send(payload), delay)
    }
    fn capabilities(&mut self) -> Result<String> {
        let mut bytes = vec![];
        loop {
            ensure!(bytes.len() < 8192, "Capability string too large");
            let offset = bytes.len();
            let chunk = self.query(&[0xf3, (offset >> 8) as u8, offset as u8], 38, |r| {
                let p = protocol::reply(r)?;
                ensure!(p.len() >= 3 && p[0] == 0xe3, "Invalid capability reply");
                ensure!(
                    u16::from_be_bytes([p[1], p[2]]) as usize == offset,
                    "Capability offset mismatch"
                );
                Ok(p[3..].to_vec())
            })?;
            if chunk.is_empty() {
                break;
            }
            let end = chunk.iter().position(|b| *b == 0);
            bytes.extend_from_slice(&chunk[..end.unwrap_or(chunk.len())]);
            if end.is_some() {
                break;
            }
        }
        ensure!(
            bytes.len() < 8192 && !bytes.is_empty() && bytes.is_ascii(),
            "Invalid capability string"
        );
        Ok(String::from_utf8(bytes)?)
    }
}
pub fn prepare_event_loop() {
    // AppKit owns the main-thread event loop used by Carbon global hotkeys.
    unsafe {
        let app: *mut objc2::runtime::AnyObject =
            objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: bool = objc2::msg_send![app, setActivationPolicy: 2isize];
    }
}
pub fn run_event_loop() -> Result<()> {
    unsafe {
        let app: *mut objc2::runtime::AnyObject =
            objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: () = objc2::msg_send![app, run];
    }
    bail!("AppKit event loop ended")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Debug, PartialEq)]
    enum Event {
        Wait(u64),
        Send(Vec<u8>),
    }

    #[test]
    fn writes_clear_transaction_state_before_setting_vcp() {
        for code in [0x10, 0x12, 0x60, 0x66] {
            let events = RefCell::new(Vec::new());
            write_sequence(
                code,
                0x1234,
                |payload| {
                    events.borrow_mut().push(Event::Send(payload.to_vec()));
                    Ok(())
                },
                |ms| events.borrow_mut().push(Event::Wait(ms)),
            )
            .unwrap();
            assert_eq!(
                events.into_inner(),
                [
                    Event::Wait(60),
                    Event::Send(vec![1, 0]),
                    Event::Wait(60),
                    Event::Send(vec![1, 0]),
                    Event::Wait(60),
                    Event::Send(vec![1, 0]),
                    Event::Wait(60),
                    Event::Send(vec![3, code, 0x12, 0x34]),
                    Event::Wait(100),
                ]
            );
        }
    }

    #[test]
    fn failed_send_stops_the_write_sequence_immediately() {
        for fail_at in 1..=4 {
            let mut packets = Vec::new();
            let mut waits = Vec::new();
            let result = write_sequence(
                0x10,
                99,
                |payload| {
                    packets.push(payload.to_vec());
                    ensure!(packets.len() != fail_at, "injected I2C error");
                    Ok(())
                },
                |ms| waits.push(ms),
            );
            assert_eq!(result.unwrap_err().to_string(), "injected I2C error");
            assert_eq!(packets.len(), fail_at);
            assert_eq!(waits, vec![60; fail_at]);
            assert!(packets[..fail_at.min(3)].iter().all(|p| p == &[1, 0]));
        }
    }
}
