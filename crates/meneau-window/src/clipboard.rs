//! Windows clipboard access.
//!
//! Each request attempts to open the clipboard once.
//!
//! The clipboard is shared with other processes, so its payload is not
//! trusted. A read is bounded by the size of the clipboard allocation, not
//! by a terminator the owner may omit, and a payload that does not end
//! with a terminator inside that allocation is reported as absent.
//!
//! Text travels as `CF_UNICODETEXT` and an image as `CF_DIBV5`, a packed
//! 32-bit BGRA bitmap with an sRGB color space and an alpha channel. A
//! picture written by another program as the older `CF_DIB` is read as well.
//! Both payloads can sit on the clipboard at the same time, which is what a
//! screenshot tool that also copies a caption needs.

use meneau_core::{CapabilityStatus, ClipboardFormat, DesktopError};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;

use meneau_core::{Clipboard, ClipboardContent, ClipboardFormats, ImageData};
use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::GetActiveWindow,
    WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE},
};

/// The operating-system clipboard on Windows.
///
/// Use the fallible methods to detect contention or malformed data.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClipboard;

impl SystemClipboard {
    /// Creates a clipboard handle.
    ///
    /// The handle holds no OS resource; ownership is per operation.
    pub const fn new() -> Self {
        Self
    }
}

/// The size of a `BITMAPV5HEADER` in bytes.
const V5_HEADER_SIZE: u32 = 124;

/// The size of a `BITMAPINFOHEADER` in bytes.
const INFO_HEADER_SIZE: u32 = 40;

/// The number of bytes one BGRA pixel takes.
const BYTES_PER_PIXEL: usize = 4;

/// The color space identifier of sRGB.
const LCS_SRGB: u32 = 0x7352_4742;

/// The red channel mask of a 32-bit BGRA bitmap.
const RED_MASK: u32 = 0x00FF_0000;

/// The green channel mask of a 32-bit BGRA bitmap.
const GREEN_MASK: u32 = 0x0000_FF00;

/// The blue channel mask of a 32-bit BGRA bitmap.
const BLUE_MASK: u32 = 0x0000_00FF;

/// The alpha channel mask of a 32-bit BGRA bitmap.
const ALPHA_MASK: u32 = 0xFF00_0000;

/// The offset of the channel masks inside a `BITMAPV4HEADER` or a
/// `BITMAPV5HEADER`.
const MASK_OFFSET: usize = 40;

/// The offset of the alpha channel mask inside those headers.
const ALPHA_MASK_OFFSET: usize = 52;

fn failure() -> DesktopError {
    DesktopError::Failed(std::io::Error::last_os_error().to_string())
}

// A null owner is ambiguous between threads, and EmptyClipboard needs a real
// owner before SetClipboardData. Headless callers get a message-only window.
struct TemporaryOwner(HWND);
impl Drop for TemporaryOwner {
    fn drop(&mut self) {
        // SAFETY: This private guard owns the message window on its creating thread.
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

struct Session(Option<TemporaryOwner>);
impl Session {
    fn open() -> Result<Self, DesktopError> {
        // SAFETY: Queries only the active window of the current calling thread.
        let mut hwnd = unsafe { GetActiveWindow() };
        let mut owner = None;
        if hwnd.is_null() {
            // SAFETY: STATIC is a predefined class. No user data or window name
            // is passed. HWND_MESSAGE makes the window invisible.
            hwnd = unsafe {
                CreateWindowExW(
                    0,
                    windows_sys::w!("STATIC"),
                    ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            if hwnd.is_null() {
                return Err(failure());
            }
            owner = Some(TemporaryOwner(hwnd));
        }
        // SAFETY: Both possible HWNDs are live and owned by this thread.
        if unsafe { OpenClipboard(hwnd) } == 0 {
            return Err(DesktopError::Busy(
                std::io::Error::last_os_error().to_string(),
            ));
        }
        Ok(Self(owner))
    }

    fn replace(blocks: impl IntoIterator<Item = PreparedBlock>) -> Result<(), DesktopError> {
        let _session = Self::open()?;
        // SAFETY: The session holds the open clipboard until publication finishes.
        if unsafe { EmptyClipboard() } == 0 {
            return Err(failure());
        }
        for block in blocks {
            // SAFETY: Session is open and the block is unlocked and initialized.
            if unsafe { SetClipboardData(u32::from(block.format), block.handle) }.is_null() {
                return Err(failure());
            }
            std::mem::forget(block);
        }
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: Only constructed after successfully opening on this thread.
        unsafe {
            CloseClipboard();
        }
        drop(self.0.take());
    }
}

impl Clipboard for SystemClipboard {
    fn is_cross_process(&self) -> bool {
        true
    }
    fn capability(&self, format: ClipboardFormat) -> CapabilityStatus {
        match format {
            ClipboardFormat::PlainText
            | ClipboardFormat::ImageRgba
            | ClipboardFormat::FilePaths => CapabilityStatus::Ready,
            _ => CapabilityStatus::Unsupported,
        }
    }
    fn read_text_result(&mut self) -> Result<Option<String>, DesktopError> {
        let _session = Session::open()?;
        if !self.formats().has_text() {
            return Ok(None);
        }
        // SAFETY: Session keeps the allocation live during the bounded read.
        unsafe { read_unicode() }
            .map(Some)
            .ok_or_else(|| DesktopError::Failed("invalid clipboard text".into()))
    }
    fn write_text_result(&mut self, text: &str) -> Result<(), DesktopError> {
        Session::replace([PreparedBlock::text(text)?])
    }
    fn read_image_result(&mut self) -> Result<Option<ImageData>, DesktopError> {
        let _session = Session::open()?;
        if !self.formats().has_image() {
            return Ok(None);
        }
        // SAFETY: Session keeps the allocation live during the bounded read.
        unsafe { read_dib() }
            .map(Some)
            .ok_or_else(|| DesktopError::Failed("invalid clipboard bitmap".into()))
    }
    fn write_image_result(&mut self, image: &ImageData) -> Result<(), DesktopError> {
        let bytes =
            encode_dib_v5(image).ok_or_else(|| DesktopError::Failed("invalid bitmap".into()))?;
        Session::replace([PreparedBlock::new(CF_DIBV5, &bytes)?])
    }
    fn write_files_result(&mut self, paths: &[PathBuf]) -> Result<(), DesktopError> {
        // DROPFILES header: 20-byte offset, zero point and fNC, fWide = TRUE.
        let mut bytes = vec![0; 20];
        bytes[0] = 20;
        bytes[16] = 1;
        for path in paths {
            if !path.is_absolute() || path.as_os_str().encode_wide().any(|c| c == 0) {
                return Err(DesktopError::Failed("expected absolute file path".into()));
            }
            bytes.extend(
                path.as_os_str()
                    .encode_wide()
                    .chain(Some(0))
                    .flat_map(u16::to_le_bytes),
            );
        }
        if paths.is_empty() {
            return Err(DesktopError::Failed("empty file list".into()));
        }
        bytes.extend([0, 0]);
        Session::replace([PreparedBlock::new(CF_HDROP, &bytes)?])
    }
    fn read_files_result(&mut self) -> Result<Vec<PathBuf>, DesktopError> {
        let _session = Session::open()?;
        // SAFETY: The session owns the clipboard and buffers include the terminator.
        unsafe {
            if IsClipboardFormatAvailable(u32::from(CF_HDROP)) == 0 {
                return Ok(Vec::new());
            }
            let mut paths = Vec::new();
            let handle = GetClipboardData(u32::from(CF_HDROP));
            if handle.is_null() {
                return Err(failure());
            } else {
                let hdrop = handle as HDROP;
                let count = DragQueryFileW(hdrop, u32::MAX, ptr::null_mut(), 0);
                for index in 0..count {
                    let len = DragQueryFileW(hdrop, index, ptr::null_mut(), 0);
                    if len == 0 {
                        return Err(failure());
                    }
                    let mut buf = vec![0u16; (len as usize) + 1];
                    let written = DragQueryFileW(hdrop, index, buf.as_mut_ptr(), buf.len() as u32);
                    if written != len {
                        return Err(failure());
                    } else {
                        let os = std::ffi::OsString::from_wide(&buf[..written as usize]);
                        paths.push(PathBuf::from(os));
                    }
                }
            }

            Ok(paths)
        }
    }
    fn formats(&mut self) -> ClipboardFormats {
        let mut formats = ClipboardFormats::new();
        // SAFETY: the call only asks whether a format is present; it does
        // not touch the clipboard contents and cannot invalidate a pointer.
        unsafe {
            if IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT)) != 0 {
                formats = formats.with_text();
            }
            if IsClipboardFormatAvailable(u32::from(CF_DIBV5)) != 0
                || IsClipboardFormatAvailable(u32::from(CF_DIB)) != 0
            {
                formats = formats.with_image();
            }
        }
        formats
    }

    fn read_content(&mut self) -> ClipboardContent {
        // SAFETY: the clipboard is opened, read and closed inside the call.
        // Both payloads are read from the same session, so they belong to
        // the same clipboard owner.
        unsafe {
            let Ok(_session) = Session::open() else {
                return ClipboardContent::new();
            };
            let text = read_unicode();
            let image = read_dib();
            match (text, image) {
                (Some(text), Some(image)) => ClipboardContent::from_parts(text, image),
                (Some(text), None) => ClipboardContent::from_text(text),
                (None, Some(image)) => ClipboardContent::from_image(image),
                (None, None) => ClipboardContent::new(),
            }
        }
    }

    fn write_content(&mut self, content: &ClipboardContent) {
        let _ = self.write_content_result(content);
    }
    fn write_content_result(&mut self, content: &ClipboardContent) -> Result<(), DesktopError> {
        let text = content.text().map(PreparedBlock::text).transpose()?;
        let image = content
            .image()
            .map(|i| {
                let bytes = encode_dib_v5(i)
                    .ok_or_else(|| DesktopError::Failed("invalid bitmap".into()))?;
                PreparedBlock::new(CF_DIBV5, &bytes)
            })
            .transpose()?;
        Session::replace(text.into_iter().chain(image))
    }
    fn clear_result(&mut self) -> Result<(), DesktopError> {
        Session::replace([])
    }
    fn clear(&mut self) {
        let _ = self.clear_result();
    }
}

/// Converts the size of a clipboard block into UTF-16 code units.
///
/// Returns `None` when the block cannot hold a single code unit.
fn code_units(bytes: usize) -> Option<usize> {
    let units = bytes / size_of::<u16>();
    (units > 0).then_some(units)
}

/// Reads a little-endian `u16` at `offset`.
///
/// Returns `None` when the slice is too short.
fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let slice = bytes.get(offset..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

/// Reads a little-endian `u32` at `offset`.
///
/// Returns `None` when the slice is too short.
fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Reads a little-endian `i32` at `offset`.
///
/// Returns `None` when the slice is too short.
fn read_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    read_u32(bytes, offset).map(|value| value as i32)
}

/// Encodes an image as a `CF_DIBV5` payload.
///
/// The payload is a `BITMAPV5HEADER` followed by bottom-up rows of BGRA
/// pixels. The alpha channel is preserved, and the color space is sRGB, so
/// the picture keeps the colors Meneau renders with.
///
/// Returns `None` when the image is too large to describe.
fn encode_dib_v5(image: &ImageData) -> Option<Vec<u8>> {
    let width = i32::try_from(image.width()).ok()?;
    let height = i32::try_from(image.height()).ok()?;
    let stride = usize::try_from(image.width())
        .ok()?
        .checked_mul(BYTES_PER_PIXEL)?;
    let pixel_bytes = stride.checked_mul(usize::try_from(image.height()).ok()?)?;
    let mut out = Vec::with_capacity(V5_HEADER_SIZE as usize + pixel_bytes);

    out.extend_from_slice(&V5_HEADER_SIZE.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
    out.extend_from_slice(&u32::try_from(pixel_bytes).ok()?.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&RED_MASK.to_le_bytes());
    out.extend_from_slice(&GREEN_MASK.to_le_bytes());
    out.extend_from_slice(&BLUE_MASK.to_le_bytes());
    out.extend_from_slice(&ALPHA_MASK.to_le_bytes());
    out.extend_from_slice(&LCS_SRGB.to_le_bytes());
    out.extend_from_slice(&[0u8; 36]); // the color endpoints
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    debug_assert_eq!(out.len(), V5_HEADER_SIZE as usize);

    // A positive height means the rows are stored bottom-up, so the last
    // row of the image comes first in the payload.
    let pixels = image.pixels();
    for row in (0..image.height()).rev() {
        let start = (row as usize).checked_mul(stride)?;
        let row_bytes = pixels.get(start..start + stride)?;
        for pixel in row_bytes.as_chunks::<BYTES_PER_PIXEL>().0 {
            out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    Some(out)
}

/// Decodes a `CF_DIBV5` or `CF_DIB` payload into an image.
///
/// The payload comes from another process, so every field is checked before
/// it is used: the header must fit in the buffer, the dimensions must be
/// positive, and the pixel buffer must be present in full.
///
/// Supports uncompressed 32-bit (`BI_RGB` / `BI_BITFIELDS`) and 24-bit
/// (`BI_RGB`) bitmaps. Returns `None` for compressed or unsupported layouts.
fn decode_dib(bytes: &[u8]) -> Option<ImageData> {
    let header_size = read_u32(bytes, 0)? as usize;
    if header_size < INFO_HEADER_SIZE as usize || header_size > bytes.len() {
        return None;
    }
    let width = read_i32(bytes, 4)?;
    let height = read_i32(bytes, 8)?;
    let planes = read_u16(bytes, 12)?;
    let bit_count = read_u16(bytes, 14)?;
    let compression = read_u32(bytes, 16)?;
    if planes != 1 || (bit_count != 32 && bit_count != 24) {
        return None;
    }
    if width <= 0 || height == 0 {
        return None;
    }
    // Only the uncompressed layouts are decoded; a compressed bitmap is
    // reported as absent rather than guessed at.
    let (offset, has_alpha) = match (bit_count, compression) {
        // 24-bit or 32-bit BI_RGB: opaque pixels follow the header directly.
        (24 | 32, 0) => (header_size, false),
        // 32-bit BI_BITFIELDS: the masks say which byte holds which channel.
        // They sit inside a V4 or a V5 header, and right after the older
        // 40-byte header, which carries the three color masks only.
        (32, 3) => {
            let (masks_offset, offset) = if header_size > INFO_HEADER_SIZE as usize {
                (MASK_OFFSET, header_size)
            } else {
                (header_size, header_size + 3 * size_of::<u32>())
            };
            if read_u32(bytes, masks_offset) != Some(RED_MASK)
                || read_u32(bytes, masks_offset + 4) != Some(GREEN_MASK)
                || read_u32(bytes, masks_offset + 8) != Some(BLUE_MASK)
            {
                // The payload is not a bitmap this decoder can read.
                return None;
            }
            let has_alpha = if header_size >= ALPHA_MASK_OFFSET + size_of::<u32>() {
                read_u32(bytes, ALPHA_MASK_OFFSET)? == ALPHA_MASK
            } else {
                false
            };
            (offset, has_alpha)
        }
        _ => return None,
    };

    let top_down = height < 0;
    let width = usize::try_from(width).ok()?;
    let rows = usize::try_from(height.unsigned_abs()).ok()?;
    let out_bytes = width.checked_mul(BYTES_PER_PIXEL)?.checked_mul(rows)?;

    if bit_count == 24 {
        let row_bytes = width.checked_mul(3)?;
        // DIB rows are padded to a 4-byte boundary.
        let stride = row_bytes.checked_add(3)? & !3;
        let needed = stride.checked_mul(rows)?;
        // Validate the input buffer length before allocating the output buffer
        // so a malformed clipboard header cannot trigger an OOM abort.
        let data = bytes.get(offset..offset.checked_add(needed)?)?;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(out_bytes).ok()?;
        for index in 0..rows {
            let source_row = if top_down { index } else { rows - 1 - index };
            let start = source_row.checked_mul(stride)?;
            for pixel in data[start..start + row_bytes].as_chunks::<3>().0 {
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
        ImageData::from_rgba8(u32::try_from(width).ok()?, u32::try_from(rows).ok()?, rgba).ok()
    } else {
        let stride = width.checked_mul(BYTES_PER_PIXEL)?;
        let needed = stride.checked_mul(rows)?;
        let data = bytes.get(offset..offset.checked_add(needed)?)?;
        let mut rgba = Vec::new();
        rgba.try_reserve_exact(out_bytes).ok()?;
        for index in 0..rows {
            let source_row = if top_down { index } else { rows - 1 - index };
            let start = source_row.checked_mul(stride)?;
            for pixel in data[start..start + stride].as_chunks::<BYTES_PER_PIXEL>().0 {
                let alpha = if has_alpha { pixel[3] } else { 255 };
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], alpha]);
            }
        }
        ImageData::from_rgba8(u32::try_from(width).ok()?, u32::try_from(rows).ok()?, rgba).ok()
    }
}

/// Reads NUL-terminated UTF-16 text from a bounded block.
///
/// Returns `None` when the block holds no terminator: the scan stops at
/// the end of the block instead of running past it.
///
/// # Safety
///
/// `source` must point to `capacity` readable UTF-16 code units that stay
/// valid for the duration of the call.
unsafe fn read_terminated(source: *const u16, capacity: usize) -> Option<String> {
    let mut length = 0;
    // SAFETY: the loop condition keeps `length` below `capacity`, and
    // `source` is valid for `capacity` code units.
    while length < capacity && unsafe { *source.add(length) } != 0 {
        length += 1;
    }
    if length == capacity {
        return None;
    }
    // SAFETY: the units before the terminator are initialized.
    let units = unsafe { std::slice::from_raw_parts(source, length) };
    Some(String::from_utf16_lossy(units))
}

/// Reads `CF_UNICODETEXT` while the clipboard is already open.
///
/// # Safety
///
/// The caller must own an open clipboard and close it afterwards.
unsafe fn read_unicode() -> Option<String> {
    // SAFETY: the clipboard is open, as required by the API contract.
    let handle = unsafe { GetClipboardData(u32::from(CF_UNICODETEXT)) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: `handle` is a non-null global memory handle; `GlobalSize`
    // reports the size of that block in bytes.
    let bytes = unsafe { GlobalSize(handle) };
    let capacity = code_units(bytes)?;
    // The allocation is the hard upper bound for the string. CF_UNICODETEXT
    // is documented as NUL-terminated, but the clipboard is shared with other
    // processes: an owner that ignores that convention must not be able to
    // steer the scan past the end of the block.
    // SAFETY: `handle` is a non-null clipboard handle in CF_UNICODETEXT.
    let source = unsafe { GlobalLock(handle).cast::<u16>() };
    if source.is_null() {
        return None;
    }
    // SAFETY: the block holds `capacity` UTF-16 code units, and it stays
    // locked until the unlock below.
    let text = unsafe { read_terminated(source, capacity) };
    // SAFETY: the handle was successfully locked above.
    unsafe {
        GlobalUnlock(handle);
    }
    text
}

/// Reads the image the clipboard carries while it is already open.
///
/// The newer `CF_DIBV5` payload wins over the older `CF_DIB` one.
///
/// # Safety
///
/// The caller must own an open clipboard and close it afterwards.
unsafe fn read_dib() -> Option<ImageData> {
    for format in [CF_DIBV5, CF_DIB] {
        // SAFETY: the clipboard is open, as required by the API contract.
        let handle = unsafe { GetClipboardData(u32::from(format)) };
        if handle.is_null() {
            continue;
        }
        // SAFETY: `handle` is a non-null global memory handle; `GlobalSize`
        // reports the size of that block in bytes.
        let bytes = unsafe { GlobalSize(handle) };
        // SAFETY: `handle` is a non-null clipboard handle in a bitmap
        // format, so its block holds the header and the pixels.
        let source = unsafe { GlobalLock(handle).cast::<u8>() };
        if source.is_null() {
            continue;
        }
        // SAFETY: the block holds `bytes` readable bytes, and it stays
        // locked until the unlock below.
        let payload = unsafe { std::slice::from_raw_parts(source, bytes) };
        let image = decode_dib(payload);
        // SAFETY: the handle was successfully locked above.
        unsafe {
            GlobalUnlock(handle);
        }
        if image.is_some() {
            return image;
        }
    }
    None
}

/// A movable allocation belongs to us until SetClipboardData succeeds.
struct PreparedBlock {
    format: u16,
    handle: windows_sys::Win32::Foundation::HGLOBAL,
}

impl PreparedBlock {
    fn text(text: &str) -> Result<Self, DesktopError> {
        if text.contains('\0') {
            return Err(DesktopError::Failed("embedded NUL".into()));
        }
        let bytes: Vec<_> = text
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        Self::new(CF_UNICODETEXT, &bytes)
    }

    fn new(format: u16, bytes: &[u8]) -> Result<Self, DesktopError> {
        // SAFETY: Allocate the exact payload size and copy only while locked.
        // The guard frees even an allocation that failed to lock.
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if handle.is_null() {
                return Err(failure());
            }
            let block = Self { format, handle };
            let destination = GlobalLock(handle).cast::<u8>();
            if destination.is_null() {
                return Err(failure());
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len());
            GlobalUnlock(handle);
            Ok(block)
        }
    }
}

impl Drop for PreparedBlock {
    fn drop(&mut self) {
        // SAFETY: Only unpublished allocations remain owned by the guard.
        unsafe {
            GlobalFree(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{LazyLock, Mutex};
    use std::time::Duration;

    use super::*;

    #[test]
    fn preparation_validates_text_before_opening_the_clipboard() {
        assert!(PreparedBlock::text("bad\0text").is_err());
        let text = PreparedBlock::text("你").unwrap();
        // SAFETY: text retains ownership of the unlocked allocation.
        assert!(unsafe { GlobalSize(text.handle) } >= 4);
    }

    static LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    /// Runs `action` until it reports success.
    ///
    /// Another process can hold the clipboard open for a moment. The platform
    /// reports that as a failed read or a dropped write, not as empty
    /// content, so the tests retry instead of failing on the environment.
    fn retry_until<T>(mut action: impl FnMut() -> Option<T>) -> Option<T> {
        for _ in 0..60 {
            if let Some(value) = action() {
                return Some(value);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        None
    }

    /// Installs a raw `CF_UNICODETEXT` payload, bypassing the NUL
    /// termination that well-behaved clipboard owners follow.
    ///
    /// Returns `false` when the clipboard could not be opened.
    fn install_raw_unicode(units: &[u16]) -> bool {
        let bytes = std::mem::size_of_val(units);
        // SAFETY: the payload is copied into a moveable global block of the
        // same size, and the clipboard takes ownership of the block.
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return false;
            }
            if EmptyClipboard() == 0 {
                CloseClipboard();
                return false;
            }
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if handle.is_null() {
                CloseClipboard();
                return false;
            }
            let destination = GlobalLock(handle).cast::<u16>();
            if destination.is_null() {
                GlobalFree(handle);
                CloseClipboard();
                return false;
            }
            ptr::copy_nonoverlapping(units.as_ptr(), destination, units.len());
            GlobalUnlock(handle);
            if SetClipboardData(u32::from(CF_UNICODETEXT), handle).is_null() {
                GlobalFree(handle);
                CloseClipboard();
                return false;
            }
            CloseClipboard();
            true
        }
    }

    /// Installs a raw `CF_DIB` payload, the layout an older program
    /// writes.
    ///
    /// Returns `false` when the clipboard could not be opened.
    fn install_raw_dib(bytes: &[u8]) -> bool {
        // SAFETY: the payload is copied into a moveable global block of the
        // same size, and the clipboard takes ownership of the block.
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return false;
            }
            if EmptyClipboard() == 0 {
                CloseClipboard();
                return false;
            }
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if handle.is_null() {
                CloseClipboard();
                return false;
            }
            let destination = GlobalLock(handle).cast::<u8>();
            if destination.is_null() {
                GlobalFree(handle);
                CloseClipboard();
                return false;
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(u32::from(CF_DIB), handle).is_null() {
                GlobalFree(handle);
                CloseClipboard();
                return false;
            }
            CloseClipboard();
            true
        }
    }

    /// A two by two image with four different colors.
    fn sample_image() -> ImageData {
        ImageData::from_rgba8(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 255, 255, 255, 0,
            ],
        )
        .unwrap_or_else(|_| unreachable!())
    }

    #[test]
    fn round_trips_unicode_text_through_the_system_clipboard() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let text = "Meneau – 你好 🌍";
        let read = retry_until(|| {
            let mut clipboard = SystemClipboard::new();
            clipboard.write_text_result(text).ok()?;
            let read = clipboard.read_text_result().ok()??;
            (read == text).then_some(read)
        });
        assert_eq!(
            read.as_deref(),
            Some(text),
            "the system clipboard never became available"
        );
    }

    #[test]
    fn contention_is_reported_without_a_dropped_write() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _session = retry_until(|| Session::open().ok()).unwrap();
        let result = std::thread::spawn(|| SystemClipboard.write_text_result("blocked"))
            .join()
            .unwrap();
        assert!(matches!(result, Err(DesktopError::Busy(_))), "{result:?}");
    }

    #[test]
    fn round_trips_files_through_the_system_clipboard() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let paths = [
            PathBuf::from(r"C:\Meneau Test\one.txt"),
            PathBuf::from(r"C:\文档\two.png"),
        ];
        let read = retry_until(|| {
            SystemClipboard.write_files_result(&paths).ok()?;
            let read = SystemClipboard.read_files_result().ok()?;
            (read == paths).then_some(read)
        });
        assert_eq!(read.as_deref(), Some(paths.as_slice()));
    }

    #[test]
    fn overwriting_replaces_the_previous_text() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let read = retry_until(|| {
            let mut clipboard = SystemClipboard::new();
            clipboard.write_text("first");
            clipboard.write_text("second");
            let read = clipboard.read_text()?;
            (read == "second").then_some(read)
        });
        assert_eq!(
            read.as_deref(),
            Some("second"),
            "the system clipboard never became available"
        );
    }

    #[test]
    fn a_block_size_is_counted_in_utf16_code_units() {
        assert_eq!(code_units(4), Some(2));
        assert_eq!(code_units(5), Some(2));
        assert_eq!(code_units(2), Some(1));
        assert_eq!(code_units(1), None);
        assert_eq!(code_units(0), None);
    }

    #[test]
    fn a_block_without_a_terminator_yields_no_text() {
        // The scan must stop at the end of the block. Reading past it would
        // either run into unrelated memory or never stop at all.
        let units = [u16::from(b'x'); 64];
        // SAFETY: the vector is valid for `units.len()` code units.
        let text = unsafe { read_terminated(units.as_ptr(), units.len()) };
        assert_eq!(text, None);
    }

    #[test]
    fn a_terminator_ends_the_text_inside_the_block() {
        let mut units: Vec<u16> = "hi".encode_utf16().collect();
        units.push(0);
        units.extend(vec![u16::from(b'x'); 8]);
        // SAFETY: the vector is valid for `units.len()` code units.
        let text = unsafe { read_terminated(units.as_ptr(), units.len()) };
        assert_eq!(text.as_deref(), Some("hi"));
    }

    #[test]
    fn a_payload_with_trailing_bytes_reads_only_the_text() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut units: Vec<u16> = "hi".encode_utf16().collect();
        units.push(0);
        units.extend(vec![u16::from(b'x'); 8]);
        let read = retry_until(|| {
            if !install_raw_unicode(&units) {
                return None;
            }
            let mut clipboard = SystemClipboard::new();
            let read = clipboard.read_text()?;
            (read == "hi").then_some(read)
        });
        assert_eq!(
            read.as_deref(),
            Some("hi"),
            "the system clipboard never became available"
        );
    }

    #[test]
    fn an_encoded_picture_decodes_back_into_the_same_pixels() {
        let image = sample_image();
        let bytes = encode_dib_v5(&image).unwrap_or_else(|| unreachable!());
        assert_eq!(bytes.len(), V5_HEADER_SIZE as usize + 16);
        let decoded = decode_dib(&bytes);
        assert_eq!(decoded, Some(image));
    }

    #[test]
    fn the_encoded_header_describes_a_32_bit_srgb_bitmap() {
        let image = sample_image();
        let bytes = encode_dib_v5(&image).unwrap_or_else(|| unreachable!());
        assert_eq!(read_u32(&bytes, 0), Some(V5_HEADER_SIZE));
        assert_eq!(read_i32(&bytes, 4), Some(2));
        assert_eq!(read_i32(&bytes, 8), Some(2));
        assert_eq!(read_u16(&bytes, 12), Some(1));
        assert_eq!(read_u16(&bytes, 14), Some(32));
        assert_eq!(read_u32(&bytes, 16), Some(3));
        assert_eq!(read_u32(&bytes, MASK_OFFSET), Some(RED_MASK));
        assert_eq!(read_u32(&bytes, MASK_OFFSET + 4), Some(GREEN_MASK));
        assert_eq!(read_u32(&bytes, MASK_OFFSET + 8), Some(BLUE_MASK));
        assert_eq!(read_u32(&bytes, ALPHA_MASK_OFFSET), Some(ALPHA_MASK));
    }

    #[test]
    fn the_rows_of_an_encoded_picture_are_stored_bottom_up() {
        let image = ImageData::from_rgba8(1, 2, vec![1, 2, 3, 4, 5, 6, 7, 8])
            .unwrap_or_else(|_| unreachable!());
        let bytes = encode_dib_v5(&image).unwrap_or_else(|| unreachable!());
        let pixels = &bytes[V5_HEADER_SIZE as usize..];
        // The bottom row of the image comes first in the payload, and a
        // pixel is stored as blue, green, red, alpha.
        assert_eq!(&pixels[0..4], &[7, 6, 5, 8]);
        assert_eq!(&pixels[4..8], &[3, 2, 1, 4]);
    }

    #[test]
    fn a_plain_bitmap_info_header_picture_is_read_as_opaque() {
        // A 40-byte header and one bottom-up BGRA pixel, the layout an
        // older program writes.
        let mut payload = Vec::new();
        payload.extend_from_slice(&INFO_HEADER_SIZE.to_le_bytes());
        payload.extend_from_slice(&1i32.to_le_bytes());
        payload.extend_from_slice(&1i32.to_le_bytes());
        payload.extend_from_slice(&1u16.to_le_bytes());
        payload.extend_from_slice(&32u16.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&4u32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&[9, 8, 7, 0]);
        let decoded = decode_dib(&payload);
        let image = decoded.unwrap_or_else(|| unreachable!());
        // The fourth byte of a BI_RGB pixel is undefined, so it is read as
        // opaque rather than as a transparent hole.
        assert_eq!(image.pixel(0, 0), Some([7, 8, 9, 255]));
    }

    #[test]
    fn a_top_down_picture_keeps_its_row_order() {
        // A negative height means the rows are stored top-down, so the first
        // row of the payload is the first row of the picture.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&V5_HEADER_SIZE.to_le_bytes());
        bytes.extend_from_slice(&1i32.to_le_bytes());
        bytes.extend_from_slice(&(-2i32).to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&32u16.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&0i32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&RED_MASK.to_le_bytes());
        bytes.extend_from_slice(&GREEN_MASK.to_le_bytes());
        bytes.extend_from_slice(&BLUE_MASK.to_le_bytes());
        bytes.extend_from_slice(&ALPHA_MASK.to_le_bytes());
        bytes.extend_from_slice(&LCS_SRGB.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 36]);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(bytes.len(), V5_HEADER_SIZE as usize);
        bytes.extend_from_slice(&[3, 2, 1, 4]);
        bytes.extend_from_slice(&[7, 6, 5, 8]);
        let decoded = decode_dib(&bytes);
        let image = decoded.unwrap_or_else(|| unreachable!());
        assert_eq!(image.pixel(0, 0), Some([1, 2, 3, 4]));
        assert_eq!(image.pixel(0, 1), Some([5, 6, 7, 8]));
    }

    #[test]
    fn a_picture_without_pixels_is_rejected() {
        let mut bytes = encode_dib_v5(&sample_image()).unwrap_or_else(|| unreachable!());
        bytes.truncate(V5_HEADER_SIZE as usize);
        assert_eq!(decode_dib(&bytes), None);
    }

    #[test]
    fn a_header_that_does_not_fit_is_rejected() {
        assert_eq!(decode_dib(&[0u8; 8]), None);
    }

    #[test]
    fn a_compressed_picture_is_rejected() {
        let mut bytes = encode_dib_v5(&sample_image()).unwrap_or_else(|| unreachable!());
        bytes[16..20].copy_from_slice(&5u32.to_le_bytes()); // BI_PNG
        assert_eq!(decode_dib(&bytes), None);
    }

    #[test]
    fn a_picture_with_unexpected_masks_is_rejected() {
        let mut bytes = encode_dib_v5(&sample_image()).unwrap_or_else(|| unreachable!());
        // The payload stays a valid bitmap, but one whose channels sit in
        // other bytes. The decoder does not read it rather than decoding it
        // into the wrong colors.
        bytes[MASK_OFFSET..MASK_OFFSET + 4].copy_from_slice(&BLUE_MASK.to_le_bytes());
        bytes[MASK_OFFSET + 8..MASK_OFFSET + 12].copy_from_slice(&RED_MASK.to_le_bytes());
        assert_eq!(decode_dib(&bytes), None);
    }

    #[test]
    fn reads_a_picture_written_in_the_older_format() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // A 40-byte header and two bottom-up BGRA pixels: the layout a
        // program that predates CF_DIBV5 writes.
        let mut payload = Vec::new();
        payload.extend_from_slice(&INFO_HEADER_SIZE.to_le_bytes());
        payload.extend_from_slice(&2i32.to_le_bytes());
        payload.extend_from_slice(&1i32.to_le_bytes());
        payload.extend_from_slice(&1u16.to_le_bytes());
        payload.extend_from_slice(&32u16.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&8u32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&[9, 8, 7, 0]);
        payload.extend_from_slice(&[6, 5, 4, 0]);
        let read = retry_until(|| {
            if !install_raw_dib(&payload) {
                return None;
            }
            let mut clipboard = SystemClipboard::new();
            let read = clipboard.read_image()?;
            (read.width() == 2 && read.height() == 1).then_some(read)
        });
        let image = read.unwrap_or_else(|| panic!("the system clipboard never became available"));
        // The older format carries no alpha channel, so the picture is
        // opaque.
        assert_eq!(image.pixel(0, 0), Some([7, 8, 9, 255]));
        assert_eq!(image.pixel(1, 0), Some([4, 5, 6, 255]));
    }
    #[test]
    fn round_trips_an_image_through_the_system_clipboard() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let image = sample_image();
        let read = retry_until(|| {
            let mut clipboard = SystemClipboard::new();
            clipboard.write_image_result(&image).ok()?;
            let read = clipboard.read_image_result().ok()??;
            (read == image).then_some(read)
        });
        assert_eq!(
            read,
            Some(image),
            "the system clipboard never became available"
        );
    }

    #[test]
    fn carries_text_and_an_image_at_the_same_time() {
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let image = sample_image();
        let read = retry_until(|| {
            let mut clipboard = SystemClipboard::new();
            clipboard
                .write_content_result(&ClipboardContent::from_parts("caption", image.clone()))
                .ok()?;
            let read = clipboard.read_content();
            (read.text() == Some("caption") && read.image() == Some(&image)).then_some(read)
        });
        let content = read.unwrap_or_else(|| unreachable!());
        assert_eq!(content.text(), Some("caption"));
        assert_eq!(content.image(), Some(&image));
    }

    #[test]
    fn decodes_a_24bit_dib_with_four_byte_row_padding() {
        // 3x2 bottom-up 24-bit BI_RGB bitmap: 3*3 = 9 bytes per row padded to 12 bytes.
        let mut payload = Vec::new();
        payload.extend_from_slice(&INFO_HEADER_SIZE.to_le_bytes());
        payload.extend_from_slice(&3i32.to_le_bytes());
        payload.extend_from_slice(&2i32.to_le_bytes());
        payload.extend_from_slice(&1u16.to_le_bytes());
        payload.extend_from_slice(&24u16.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        payload.extend_from_slice(&24u32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        // Bottom row (y = 1): BGR pixels + 3 padding bytes
        payload.extend_from_slice(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 0, 0, 0]);
        // Top row (y = 0): BGR pixels + 3 padding bytes
        payload.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0, 0]);

        let image = decode_dib(&payload).expect("24-bit DIB should decode");
        assert_eq!((image.width(), image.height()), (3, 2));
        assert_eq!(image.pixel(0, 0), Some([3, 2, 1, 255]));
        assert_eq!(image.pixel(2, 0), Some([9, 8, 7, 255]));
        assert_eq!(image.pixel(0, 1), Some([30, 20, 10, 255]));
        assert_eq!(image.pixel(2, 1), Some([90, 80, 70, 255]));
    }

    #[test]
    fn rejects_malformed_huge_dib_header_without_allocating() {
        // Claims 65536x65536 (16 GiB RGBA) inside a 40-byte payload.
        let mut payload = Vec::new();
        payload.extend_from_slice(&INFO_HEADER_SIZE.to_le_bytes());
        payload.extend_from_slice(&65536i32.to_le_bytes());
        payload.extend_from_slice(&65536i32.to_le_bytes());
        payload.extend_from_slice(&1u16.to_le_bytes());
        payload.extend_from_slice(&32u16.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(decode_dib(&payload), None);
    }

    #[test]
    fn decodes_v2_bitfields_header_without_reading_pixel_as_alpha_mask() {
        // 52-byte BITMAPV2INFOHEADER carries RGB masks only (no alpha mask at offset 52).
        let mut payload = Vec::new();
        payload.extend_from_slice(&52u32.to_le_bytes());
        payload.extend_from_slice(&1i32.to_le_bytes());
        payload.extend_from_slice(&1i32.to_le_bytes());
        payload.extend_from_slice(&1u16.to_le_bytes());
        payload.extend_from_slice(&32u16.to_le_bytes());
        payload.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
        payload.extend_from_slice(&4u32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&RED_MASK.to_le_bytes());
        payload.extend_from_slice(&GREEN_MASK.to_le_bytes());
        payload.extend_from_slice(&BLUE_MASK.to_le_bytes());
        // Single BGRX pixel with X = 0 (must decode opaque, not transparent).
        payload.extend_from_slice(&[10, 20, 30, 0]);

        let image = decode_dib(&payload).expect("V2 bitfields DIB should decode");
        assert_eq!(image.pixel(0, 0), Some([30, 20, 10, 255]));
    }
}
