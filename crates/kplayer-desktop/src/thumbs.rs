//! Pictures of videos, from Windows: the same that Explorer shows and keeps.

use crate::images::Pixels;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::UI::Shell::{SHCreateItemFromParsingName, SIIGBF, SIIGBF_THUMBNAILONLY};
use windows_sys::core::{GUID, HRESULT};

/// IShellItemImageFactory
const FACTORY: GUID = GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);
/// For a card, and for the whole width of the home page.
const SMALL: SIZE = SIZE { cx: 480, cy: 270 };
const LARGE: SIZE = SIZE { cx: 1280, cy: 720 };

/// The functions of IShellItemImageFactory, in the order that Windows has them.
#[repr(C)]
struct Functions {
    query: usize,
    add: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    image: unsafe extern "system" fn(*mut c_void, SIZE, SIIGBF, *mut HBITMAP) -> HRESULT,
}

/// Can take a while: Windows may have to make it.
pub fn video(path: &str, large: bool) -> Option<Pixels> {
    let size = if large { LARGE } else { SMALL };
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    // SAFETY: what is made here is given back here, on the same thread.
    unsafe {
        let ready = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let mut factory: *mut c_void = std::ptr::null_mut();
        let mut bitmap: HBITMAP = std::ptr::null_mut();
        if SHCreateItemFromParsingName(path.as_ptr(), std::ptr::null_mut(), &FACTORY, &mut factory) >= 0 && !factory.is_null() {
            let functions = &**factory.cast::<*const Functions>();
            // Without a picture there would be the icon of the program, which says nothing.
            if (functions.image)(factory, size, SIIGBF_THUMBNAILONLY, &mut bitmap) < 0 {
                bitmap = std::ptr::null_mut();
            }
            (functions.release)(factory);
        }
        let pixels = if bitmap.is_null() { None } else { read(bitmap) };
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if ready {
            CoUninitialize();
        }
        pixels
    }
}

/// SAFETY: needs a bitmap that is there.
unsafe fn read(bitmap: HBITMAP) -> Option<Pixels> {
    let mut about = BITMAP::default();
    // SAFETY: the sizes are those of what is filled in: 4 bytes for each point.
    unsafe {
        GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut about).cast());
        let (width, height) = (u32::try_from(about.bmWidth).ok()?, about.bmHeight.unsigned_abs());
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // Below zero for the top line first.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bytes = vec![0u8; (width * height * 4) as usize];
        let screen = CreateCompatibleDC(std::ptr::null_mut());
        let lines = GetDIBits(screen, bitmap, 0, height, bytes.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        DeleteDC(screen);
        if lines == 0 {
            return None;
        }
        for point in bytes.chunks_exact_mut(4) {
            point.swap(0, 2);
            point[3] = 255;
        }
        Some(Pixels::clone_from_slice(&bytes, width, height))
    }
}
