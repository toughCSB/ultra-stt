//! Win32 clipboard transactions. Only HGLOBAL formats are snapshotted; anything
//! else prevents restoration rather than silently dropping part of a clipboard.
use std::{ffi::c_void, ptr};

const LIMIT: usize = 32 * 1024 * 1024;
const MAX_FORMATS: usize = 64;
const GMEM_MOVEABLE: u32 = 2;
const CF_UNICODETEXT: u32 = 13;

#[link(name = "user32")]
extern "system" {
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *const c_void,
    ) -> isize;
    fn DestroyWindow(window: isize) -> i32;
    fn OpenClipboard(owner: isize) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn EnumClipboardFormats(format: u32) -> u32;
    fn GetClipboardData(format: u32) -> isize;
    fn SetClipboardData(format: u32, data: isize) -> isize;
    fn GetClipboardOwner() -> isize;
    fn GetClipboardSequenceNumber() -> u32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetLastError() -> u32;
    fn SetLastError(error: u32);
    fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
    fn GlobalFree(handle: isize) -> isize;
    fn GlobalLock(handle: isize) -> *mut c_void;
    fn GlobalUnlock(handle: isize) -> i32;
    fn GlobalSize(handle: isize) -> usize;
}

pub(super) struct Snapshot(Vec<(u32, Vec<u8>)>);

struct Open;
impl Open {
    fn new() -> Option<Self> {
        if unsafe { OpenClipboard(0) } != 0 {
            Some(Self)
        } else {
            None
        }
    }
    fn owned(window: isize) -> Option<Self> {
        if unsafe { OpenClipboard(window) } != 0 {
            Some(Self)
        } else {
            None
        }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

struct Owner(isize);
impl Owner {
    fn new() -> Option<Self> {
        let class: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
        let handle = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                -3,
                0,
                0,
                ptr::null(),
            )
        };
        if handle != 0 {
            Some(Self(handle))
        } else {
            None
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

struct Buffer(isize);
impl Buffer {
    fn new(data: &[u8]) -> Option<Self> {
        // Zero-length HGLOBAL formats cannot be copied reliably.
        if data.is_empty() {
            return None;
        }
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, data.len()) };
        if handle == 0 {
            return None;
        }
        let buffer = Self(handle);
        let dst = unsafe { GlobalLock(handle) };
        if dst.is_null() {
            return None;
        }
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), dst.cast::<u8>(), data.len());
            GlobalUnlock(handle);
        }
        Some(buffer)
    }
    fn transfer(&mut self, format: u32) -> bool {
        if unsafe { SetClipboardData(format, self.0) } == 0 {
            return false;
        }
        self.0 = 0;
        true
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
}

// Standard GDI/owner-display/private formats are handles or delayed renderers.
// Registered formats and these standard formats are specified as HGLOBAL.
fn supported(format: u32) -> bool {
    matches!(format, 1 | 7 | 8 | 13 | 15 | 16 | 17) || format >= 0xc000
}

fn derived_from_dib(format: u32, retained_dib: bool) -> bool {
    retained_dib && matches!(format, 2 | 9) // CF_BITMAP / CF_PALETTE
}

pub(super) fn available() -> bool {
    Open::new().is_some()
}

pub(super) fn generation() -> Option<u64> {
    let number = unsafe { GetClipboardSequenceNumber() };
    (number != 0).then_some(u64::from(number))
}

pub(super) fn capture() -> Option<(Snapshot, u64)> {
    let _open = Open::new()?;
    let before = unsafe { GetClipboardSequenceNumber() };
    let mut formats = Vec::new();
    let mut format = 0;
    loop {
        unsafe {
            SetLastError(0);
        }
        let next = unsafe { EnumClipboardFormats(format) };
        if next == 0 {
            if unsafe { GetLastError() } != 0 {
                return None;
            }
            break;
        }
        format = next;
        if formats.len() >= MAX_FORMATS {
            return None;
        }
        formats.push(format);
    }
    // Windows may enumerate the GDI handle *before* its convertible DIB.
    // Commit the snapshot only after every required HGLOBAL has been copied.
    let has_dib = formats.iter().any(|id| matches!(*id, 8 | 17));
    let mut entries = Vec::new();
    let mut total = 0usize;
    for format in formats {
        if derived_from_dib(format, has_dib) {
            continue;
        }
        if !supported(format) {
            return None;
        }
        let handle = unsafe { GetClipboardData(format) };
        if handle == 0 {
            return None;
        } // Includes failed/delayed rendering.
        let size = unsafe { GlobalSize(handle) };
        total = total.checked_add(size)?;
        if size == 0 || total > LIMIT {
            return None;
        }
        let data = unsafe { GlobalLock(handle) };
        if data.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec();
        unsafe {
            GlobalUnlock(handle);
        }
        entries.push((format, bytes));
    }
    (unsafe { GetClipboardSequenceNumber() } == before)
        .then_some((Snapshot(entries), before as u64))
}

fn registered(name: &str) -> Option<u32> {
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let id = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
    (id != 0).then_some(id)
}

fn allocate_snapshot(snapshot: &Snapshot) -> Result<Vec<(u32, Buffer)>, String> {
    snapshot
        .0
        .iter()
        .map(|(format, data)| {
            Buffer::new(data)
                .map(|b| (*format, b))
                .ok_or("Restore allocation failed".into())
        })
        .collect()
}

fn set_all(buffers: &mut [(u32, Buffer)]) -> bool {
    let mut ok = true;
    for (format, buffer) in buffers {
        if !buffer.transfer(*format) {
            ok = false;
        }
    }
    ok
}

pub(super) fn write_text(
    text: &str,
    temporary: bool,
    expected: Option<u64>,
    rollback: Option<&Snapshot>,
) -> Result<(u64, bool), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let bytes = unsafe { std::slice::from_raw_parts(utf16.as_ptr().cast::<u8>(), utf16.len() * 2) };
    let mut payload = Buffer::new(bytes).ok_or("Clipboard allocation failed")?;
    let metadata = if temporary {
        let history =
            registered("CanIncludeInClipboardHistory").ok_or("History format unavailable")?;
        let cloud = registered("CanUploadToCloudClipboard").ok_or("Cloud format unavailable")?;
        Some((
            history,
            cloud,
            Buffer::new(&0u32.to_le_bytes()).ok_or("History allocation failed")?,
            Buffer::new(&0u32.to_le_bytes()).ok_or("Cloud allocation failed")?,
        ))
    } else {
        None
    };
    let mut rollback = rollback.map(allocate_snapshot).transpose()?;
    let owner = Owner::new().ok_or("Clipboard owner creation failed")?;
    let _open = Open::owned(owner.0).ok_or("Clipboard is busy")?;
    if expected.is_some_and(|id| id != unsafe { GetClipboardSequenceNumber() } as u64) {
        return Err("Clipboard changed before temporary paste".into());
    }
    if unsafe { EmptyClipboard() } == 0 {
        return Err("EmptyClipboard failed".into());
    }
    let mut ok = payload.transfer(CF_UNICODETEXT);
    if let Some((history, cloud, mut h, mut c)) = metadata {
        ok = h.transfer(history) && c.transfer(cloud) && ok;
    }
    if !ok {
        if let Some(saved) = rollback.as_mut() {
            let restored = unsafe { EmptyClipboard() } != 0 && set_all(saved);
            return Err(if restored {
                "Temporary write failed; original clipboard restored"
            } else {
                "Temporary write and rollback failed"
            }
            .into());
        }
        return Err("Clipboard write failed after clearing clipboard".into());
    }
    // CloseClipboard publishes the complete set of formats. Read its resulting
    // sequence while our owner HWND is still alive. An intervening copy by
    // another application must never become our restore token.
    drop(_open);
    let sequence = generation().ok_or("Clipboard sequence unavailable")?;
    if unsafe { GetClipboardOwner() } != owner.0 {
        return Err("Clipboard changed after temporary write".into());
    }
    Ok((sequence, expected.is_some()))
}

pub(super) fn restore(snapshot: &Snapshot, expected: u64) -> Result<(), String> {
    // Allocate every payload before EmptyClipboard, so OOM cannot erase the user data.
    let mut buffers = allocate_snapshot(snapshot)?;
    let owner = Owner::new().ok_or("Clipboard owner creation failed")?;
    let _open = Open::owned(owner.0).ok_or("Clipboard is busy")?;
    if unsafe { GetClipboardSequenceNumber() } as u64 != expected {
        return Err("Clipboard changed after temporary paste".into());
    }
    if unsafe { EmptyClipboard() } == 0 {
        return Err("EmptyClipboard failed".into());
    }
    if set_all(&mut buffers) {
        Ok(())
    } else {
        Err("One or more formats failed to restore".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bitmap_is_omitted_only_after_retained_dib() {
        assert!(!derived_from_dib(2, false));
        assert!(derived_from_dib(2, true));
        assert!(derived_from_dib(9, true));
        assert!(!derived_from_dib(13, true));
    }
    #[test]
    fn history_marker_is_serialized_dword_zero() {
        assert_eq!(0u32.to_le_bytes(), [0, 0, 0, 0]);
    }
}
