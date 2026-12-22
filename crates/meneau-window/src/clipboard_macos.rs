//! System clipboard access backed by macOS `NSPasteboard`.
//!
//! Shares UTF-8 text and RGBA8 images with all other macOS applications through
//! `[NSPasteboard generalPasteboard]`. Images are encoded as PNG when writing
//! and decoded from PNG or TIFF via `NSBitmapImageRep` when reading.

use meneau_core::{CapabilityStatus, ClipboardFormat, DesktopError};
use objc2::runtime::ProtocolObject;
use objc2_foundation::NSArray;
use std::path::PathBuf;

use meneau_core::{Clipboard, ClipboardContent, ClipboardFormats, ImageData};
use objc2::ClassType;
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageFileType, NSBitmapImageRep, NSCalibratedRGBColorSpace,
    NSColorRenderingIntent, NSColorSpace, NSPasteboard, NSPasteboardType, NSPasteboardTypeFileURL,
    NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF,
};
use objc2_foundation::{NSCopying, NSData, NSDictionary, NSInteger, NSString, NSURL};

/// Handle to the macOS general system pasteboard (`NSPasteboard`).
///
/// The handle holds no OS resource; each operation talks directly to the
/// process-shared system pasteboard so copies and pastes work seamlessly across
/// all macOS apps.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClipboard;

impl SystemClipboard {
    /// Creates a handle to the macOS general system pasteboard.
    pub const fn new() -> Self {
        Self
    }
}

/// Decodes PNG or TIFF bytes into straight-alpha RGBA8 [`ImageData`] via
/// `NSBitmapImageRep`.
fn decode_bitmap_data(data: &NSData) -> Option<ImageData> {
    // SAFETY: `NSBitmapImageRep::initWithData` validates the encoded image
    // bytes and returns `None` when decoding fails.
    let rep = unsafe { NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), data) }?;

    // Convert into calibrated sRGB color space so CMYK/grayscale/Display-P3
    // screenshots normalize cleanly to 8-bit sRGB channels.
    // SAFETY: `sRGBColorSpace` returns the standard AppKit color space and
    // conversion returns a newly retained rep or `None`.
    let rep = unsafe {
        let srgb = NSColorSpace::sRGBColorSpace();
        rep.bitmapImageRepByConvertingToColorSpace_renderingIntent(
            &srgb,
            NSColorRenderingIntent::Default,
        )
        .unwrap_or(rep)
    };

    // SAFETY: Reading dimensions and pixel buffer metadata from a valid
    // `NSBitmapImageRep`.
    let (width, height, samples, bytes_per_row, bits_per_pixel, format, ptr) = unsafe {
        if !interleaved_bytes(rep.bitsPerSample(), rep.isPlanar()) {
            return None;
        }
        (
            rep.pixelsWide(),
            rep.pixelsHigh(),
            rep.samplesPerPixel(),
            rep.bytesPerRow(),
            rep.bitsPerPixel(),
            rep.bitmapFormat(),
            rep.bitmapData(),
        )
    };

    if width <= 0 || height <= 0 || ptr.is_null() || bytes_per_row <= 0 {
        return None;
    }
    let w = u32::try_from(width).ok()?;
    let h = u32::try_from(height).ok()?;
    let row_stride = usize::try_from(bytes_per_row).ok()?;
    let spp = usize::try_from(samples).ok()?;
    let bpp_bytes = usize::try_from(bits_per_pixel / 8).ok()?;
    if bits_per_pixel % 8 != 0
        || bpp_bytes < spp
        || (spp != 3 && spp != 4)
        || row_stride < (w as usize).checked_mul(bpp_bytes)?
    {
        return None;
    }

    let total_src_bytes = row_stride.checked_mul(h as usize)?;
    if total_src_bytes > isize::MAX as usize {
        return None;
    }
    // SAFETY: `NSBitmapImageRep::bitmapData` points to at least
    // `bytesPerRow * pixelsHigh` readable bytes for the lifetime of `rep`.
    let src = unsafe { std::slice::from_raw_parts(ptr, total_src_bytes) };

    let alpha_first = format.contains(NSBitmapFormat::AlphaFirst);
    let non_premultiplied = format.contains(NSBitmapFormat::AlphaNonpremultiplied);

    let mut rgba = Vec::with_capacity((w as usize).checked_mul(h as usize)?.checked_mul(4)?);
    for y in 0..(h as usize) {
        let row = &src[y * row_stride..];
        for x in 0..(w as usize) {
            let off = x * bpp_bytes;
            if off + spp > row.len() {
                return None;
            }
            let (mut r, mut g, mut b, a) = if spp == 3 {
                (row[off], row[off + 1], row[off + 2], 255)
            } else if alpha_first {
                (row[off + 1], row[off + 2], row[off + 3], row[off])
            } else {
                (row[off], row[off + 1], row[off + 2], row[off + 3])
            };
            // AppKit bitmap reps default to premultiplied alpha unless
            // `NSBitmapFormatAlphaNonpremultiplied` is set; un-premultiply so
            // `ImageData` always holds straight RGBA8.
            if spp == 4 && !non_premultiplied && a > 0 && a < 255 {
                let af = f32::from(a) / 255.0;
                r = (f32::from(r) / af).round().clamp(0.0, 255.0) as u8;
                g = (f32::from(g) / af).round().clamp(0.0, 255.0) as u8;
                b = (f32::from(b) / af).round().clamp(0.0, 255.0) as u8;
            }
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }

    ImageData::from_rgba8(w, h, rgba).ok()
}

/// Encodes straight-alpha RGBA8 [`ImageData`] as PNG bytes via
/// `NSBitmapImageRep`.
fn encode_png_data(image: &ImageData) -> Option<objc2::rc::Retained<NSData>> {
    let w = NSInteger::try_from(image.width()).ok()?;
    let h = NSInteger::try_from(image.height()).ok()?;
    if w <= 0 || h <= 0 {
        return None;
    }
    let bytes_per_row = NSInteger::try_from(image.width().checked_mul(4)?).ok()?;
    let mut pixels = image.pixels().to_vec();
    let mut plane = pixels.as_mut_ptr();

    // SAFETY: `plane` points to a contiguous mutable RGBA8 buffer of size
    // `bytes_per_row * h` that remains live for the duration of
    // `representationUsingType_properties` below.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            &mut plane,
            w,
            h,
            8,
            4,
            true,
            false,
            NSCalibratedRGBColorSpace,
            NSBitmapFormat::AlphaNonpremultiplied,
            bytes_per_row,
            32,
        )
    }?;

    // Retag the raw sRGB RGBA8 buffer as `sRGBColorSpace` so macOS ColorSync
    // does not misinterpret it as legacy Generic RGB (gamma 1.8) when encoding PNG.
    // SAFETY: `sRGBColorSpace` is a standard AppKit color space and retagging
    // leaves the underlying pixel buffer untouched while fixing the ICC tag.
    let rep = unsafe {
        let srgb = NSColorSpace::sRGBColorSpace();
        rep.bitmapImageRepByRetaggingWithColorSpace(&srgb)
            .unwrap_or(rep)
    };

    // SAFETY: `rep` is a valid bitmap image rep backed by `pixels`, and the
    // empty `NSDictionary` requests default PNG encoding properties.
    unsafe {
        let props = NSDictionary::new();
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props)
    }
}

fn rejected() -> DesktopError {
    DesktopError::Failed("pasteboard operation failed".into())
}

fn unavailable() -> DesktopError {
    DesktopError::Unavailable("macOS general pasteboard is unavailable".into())
}

fn general_pasteboard() -> Result<objc2::rc::Retained<NSPasteboard>, DesktopError> {
    // SAFETY: `+[NSPasteboard generalPasteboard]` is a standard AppKit class
    // method that returns an autoreleased `NSPasteboard` or `nil` when the
    // pasteboard service is unavailable in a headless or sandboxed session.
    let pb: Option<objc2::rc::Retained<NSPasteboard>> =
        unsafe { objc2::msg_send_id![NSPasteboard::class(), generalPasteboard] };
    pb.ok_or_else(unavailable)
}

fn pasteboard_types(types: &[&NSPasteboardType]) -> objc2::rc::Retained<NSArray<NSPasteboardType>> {
    NSArray::from_vec(types.iter().map(|ty| ty.copy()).collect())
}

impl Clipboard for SystemClipboard {
    fn is_cross_process(&self) -> bool {
        true
    }
    fn capability(&self, format: ClipboardFormat) -> CapabilityStatus {
        match format {
            ClipboardFormat::PlainText
            | ClipboardFormat::ImageRgba
            | ClipboardFormat::FilePaths => {
                if general_pasteboard().is_ok() {
                    CapabilityStatus::Ready
                } else {
                    CapabilityStatus::Unavailable
                }
            }
            _ => CapabilityStatus::Unsupported,
        }
    }
    fn read_text_result(&mut self) -> Result<Option<String>, DesktopError> {
        let pb = general_pasteboard()?;
        // SAFETY: Static AppKit types and the retained pasteboard outlive this query.
        unsafe {
            if pb
                .availableTypeFromArray(&pasteboard_types(&[NSPasteboardTypeString]))
                .is_none()
            {
                return Ok(None);
            }
            pb.stringForType(NSPasteboardTypeString)
                .map(|s| Some(s.to_string()))
                .ok_or_else(rejected)
        }
    }
    fn write_text_result(&mut self, text: &str) -> Result<(), DesktopError> {
        let pb = general_pasteboard()?;
        let text = NSString::from_str(text);
        // SAFETY: AppKit copies the live string into the general pasteboard.
        unsafe {
            pb.clearContents();
            pb.setString_forType(&text, NSPasteboardTypeString)
                .then_some(())
                .ok_or_else(rejected)
        }
    }
    fn read_image_result(&mut self) -> Result<Option<ImageData>, DesktopError> {
        let pb = general_pasteboard()?;
        // SAFETY: Both types describe data accepted by NSBitmapImageRep.
        unsafe {
            if pb
                .availableTypeFromArray(&pasteboard_types(&[
                    NSPasteboardTypePNG,
                    NSPasteboardTypeTIFF,
                ]))
                .is_none()
            {
                return Ok(None);
            }
            for ty in [NSPasteboardTypePNG, NSPasteboardTypeTIFF] {
                if let Some(data) = pb.dataForType(ty)
                    && let Some(image) = decode_bitmap_data(&data)
                {
                    return Ok(Some(image));
                }
            }
            Err(rejected())
        }
    }
    fn write_image_result(&mut self, image: &ImageData) -> Result<(), DesktopError> {
        let pb = general_pasteboard()?;
        let png = encode_png_data(image).ok_or_else(rejected)?;
        // SAFETY: The retained PNG buffer is valid until setData returns.
        unsafe {
            pb.clearContents();
            pb.setData_forType(Some(&png), NSPasteboardTypePNG)
                .then_some(())
                .ok_or_else(rejected)
        }
    }
    fn read_files_result(&mut self) -> Result<Vec<PathBuf>, DesktopError> {
        let pb = general_pasteboard()?;
        let mut paths = Vec::new();
        // SAFETY: Retained pasteboard items and URLs outlive the copied paths.
        unsafe {
            if pb
                .availableTypeFromArray(&pasteboard_types(&[NSPasteboardTypeFileURL]))
                .is_none()
            {
                return Ok(paths);
            }
            for item in pb.pasteboardItems().ok_or_else(rejected)? {
                if let Some(s) = item.stringForType(NSPasteboardTypeFileURL) {
                    let path = NSURL::URLWithString(&s)
                        .filter(|url| url.isFileURL())
                        .and_then(|url| url.filePathURL().unwrap_or(url).path())
                        .ok_or_else(rejected)?;
                    paths.push(path.to_string().into());
                }
            }
        }
        if paths.is_empty() {
            return Err(rejected());
        }
        Ok(paths)
    }
    fn write_files_result(&mut self, paths: &[PathBuf]) -> Result<(), DesktopError> {
        if paths.is_empty() {
            return Err(rejected());
        }
        let pb = general_pasteboard()?;
        let mut urls = Vec::new();
        // SAFETY: NSURL conforms to NSPasteboardWriting and NSArray retains the URLs.
        unsafe {
            for path in paths {
                let path = NSString::from_str(path.to_str().ok_or_else(rejected)?);
                urls.push(ProtocolObject::from_retained(NSURL::fileURLWithPath(&path)));
            }
            pb.clearContents();
            pb.writeObjects(&NSArray::from_vec(urls))
                .then_some(())
                .ok_or_else(rejected)
        }
    }
    fn formats(&mut self) -> ClipboardFormats {
        let Ok(pb) = general_pasteboard() else {
            return ClipboardFormats::new();
        };
        let mut formats = ClipboardFormats::new();
        // SAFETY: Queries available pasteboard types without materializing full
        // promised payloads from other applications.
        unsafe {
            if pb
                .availableTypeFromArray(&pasteboard_types(&[NSPasteboardTypeString]))
                .is_some()
            {
                formats = formats.with_text();
            }
            if pb
                .availableTypeFromArray(&pasteboard_types(&[
                    NSPasteboardTypePNG,
                    NSPasteboardTypeTIFF,
                ]))
                .is_some()
            {
                formats = formats.with_image();
            }
        }
        formats
    }

    fn read_content(&mut self) -> ClipboardContent {
        let text = self.read_text();
        let image = self.read_image();
        match (text, image) {
            (Some(text), Some(image)) => ClipboardContent::from_parts(text, image),
            (Some(text), None) => ClipboardContent::from_text(text),
            (None, Some(image)) => ClipboardContent::from_image(image),
            (None, None) => ClipboardContent::new(),
        }
    }

    fn write_content(&mut self, content: &ClipboardContent) {
        let _ = self.write_content_result(content);
    }
    fn write_content_result(&mut self, content: &ClipboardContent) -> Result<(), DesktopError> {
        let pb = general_pasteboard()?;
        let ns_text = content.text().map(NSString::from_str);
        let png = content
            .image()
            .map(|i| encode_png_data(i).ok_or_else(rejected))
            .transpose()?;
        // SAFETY: Clears the general pasteboard and publishes all requested
        // representations (`NSPasteboardTypeString` and/or `NSPasteboardTypePNG`).
        unsafe {
            pb.clearContents();
            if let Some(ref s) = ns_text {
                pb.setString_forType(s, NSPasteboardTypeString)
                    .then_some(())
                    .ok_or_else(rejected)?;
            }
            if let Some(ref data) = png {
                pb.setData_forType(Some(data), NSPasteboardTypePNG)
                    .then_some(())
                    .ok_or_else(rejected)?;
            }
        }
        Ok(())
    }
    fn clear_result(&mut self) -> Result<(), DesktopError> {
        self.write_content_result(&ClipboardContent::new())
    }
    fn clear(&mut self) {
        let _ = self.clear_result();
    }
}

fn interleaved_bytes(bits_per_sample: isize, planar: bool) -> bool {
    bits_per_sample == 8 && !planar
}

#[cfg(test)]
#[test]
fn reject_planar_and_high_depth_bitmap_data() {
    assert!(interleaved_bytes(8, false));
    assert!(!interleaved_bytes(16, false));
    assert!(!interleaved_bytes(8, true));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_bitmap_codec_round_trips_rgba8_without_touching_pasteboard() {
        let pixels = vec![
            255, 0, 0, 255, // opaque red
            0, 255, 0, 255, // opaque green
            0, 0, 255, 255, // opaque blue
            240, 200, 120, 255, // opaque gold
        ];
        let image = ImageData::from_rgba8(2, 2, pixels).expect("valid 2x2 RGBA8");
        let encoded = encode_png_data(&image).expect("encode PNG via NSBitmapImageRep");
        let decoded = decode_bitmap_data(&encoded).expect("decode PNG via NSBitmapImageRep");
        assert_eq!(decoded.width(), 2);
        assert_eq!(decoded.height(), 2);
        // Verify all 4 pixel channels survived sRGB PNG roundtrip bit-exact.
        assert_eq!(decoded.pixels(), image.pixels());
    }

    #[test]
    fn unavailable_error_reports_unavailable_variant() {
        assert!(matches!(unavailable(), DesktopError::Unavailable(_)));
    }
}
