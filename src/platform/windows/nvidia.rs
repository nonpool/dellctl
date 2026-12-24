//! Optional NVIDIA topology query. Only used after repeated I2C failures.
//! NV_GPU_DISPLAYIDS.isDynamic identifies an MST display, including a working
//! first screen. Never infer MST from a model, the display order or I2C alone.
use std::{
    ffi::{c_void, CString},
    ptr,
};
use windows_sys::Win32::{Foundation::FreeLibrary, System::LibraryLoader::*};

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Display {
    version: u32,
    connector: u32,
    id: u32,
    flags: u32,
}

pub(super) fn is_mst(name: &str) -> bool {
    // Use the system driver only. Missing NVAPI or a changed topology is
    // inconclusive, so keep the original error in those cases.
    unsafe {
        let module = LoadLibraryExW(
            super::wide("nvapi64.dll").as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return false;
        }
        let result =
            GetProcAddress(module, c"nvapi_QueryInterface".as_ptr().cast()).and_then(|entry| {
                probe(
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(entry),
                    name,
                )
            });
        FreeLibrary(module);
        result.unwrap_or(false)
    }
}

type Query = unsafe extern "C" fn(u32) -> *const c_void;
type Gpu = *mut c_void;

unsafe fn probe(query: Query, name: &str) -> Option<bool> {
    // Function IDs from NVIDIA's nvapi_interface.h, signatures from nvapi.h.
    macro_rules! api {
        ($id:expr, $ty:ty) => {{
            let address = query($id);
            if address.is_null() {
                return None;
            }
            std::mem::transmute::<*const c_void, $ty>(address)
        }};
    }
    let init = api!(0x0150e828, unsafe extern "C" fn() -> i32);
    let unload = api!(0xd22bdd7e, unsafe extern "C" fn() -> i32);
    let display_id = api!(0xae457190, unsafe extern "C" fn(*const i8, *mut u32) -> i32);
    let gpu_for_id = api!(
        0x112ba1a5,
        unsafe extern "C" fn(u32, *mut Gpu, *mut u32) -> i32
    );
    let connected = api!(
        0x0078dba2,
        unsafe extern "C" fn(Gpu, *mut Display, *mut u32, u32) -> i32
    );
    let name = CString::new(name).ok()?;
    if init() != 0 {
        return None;
    }
    let result = (|| {
        let (mut id, mut gpu, mut output, mut count) = (0, ptr::null_mut(), 0, 0);
        if display_id(name.as_ptr(), &mut id) != 0
            || gpu_for_id(id, &mut gpu, &mut output) != 0
            || connected(gpu, ptr::null_mut(), &mut count, 0) != 0
            || !(1..=256).contains(&count)
        {
            return None;
        }
        let mut displays = vec![Display::default(); count as usize];
        // NV_GPU_DISPLAYIDS_VER2 uses ABI revision 3.
        displays[0].version = (3 << 16) | size_of::<Display>() as u32;
        if connected(gpu, displays.as_mut_ptr(), &mut count, 0) != 0 {
            return None;
        }
        dynamic_display(displays.get(..count as usize)?, id)
    })();
    unload();
    result
}

fn dynamic_display(displays: &[Display], id: u32) -> Option<bool> {
    displays
        .iter()
        .find(|d| d.id == id)
        .map(|d| d.flags & 1 != 0)
}

#[test]
fn mst_requires_the_matching_dynamic_display() {
    let displays = [
        Display {
            id: 7,
            flags: 0x12,
            ..Default::default()
        },
        Display {
            id: 9,
            flags: 0x24055,
            ..Default::default()
        },
        Display {
            id: 4,
            flags: 0x54,
            ..Default::default()
        },
    ];
    assert_eq!(dynamic_display(&displays, 9), Some(true));
    assert_eq!(dynamic_display(&displays, 7), Some(false));
    assert_eq!(dynamic_display(&displays, 4), Some(false));
    assert_eq!(dynamic_display(&displays, 1), None);
}
