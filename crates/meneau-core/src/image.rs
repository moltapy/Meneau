//! Decoded RGBA images for the scene primitive.

use std::sync::atomic::{AtomicU64, Ordering};
use std::{fmt, sync::Arc};

static NEXT_IMAGE_CACHE_ID: AtomicU64 = AtomicU64::new(1);

/// A decoded, tightly packed RGBA8 image.
///
/// Pixels are stored top-down with sRGB-encoded colors and straight alpha.
/// The red channel of pixel `(x, y)` starts at `(y * width + x) * 4`. Meneau
/// does not decode PNG, JPEG, or other file formats; applications decode them
/// and construct this value.
///
/// The pixel buffer is shared through an [`Arc`], so cloning an image is cheap
/// and retained scenes do not copy its pixels. Equal content compares by
/// pointer first and falls back to bytes, so independently decoded copies can
/// still share a scene table entry.
#[derive(Clone)]
pub struct ImageData {
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
    hash: u64,
    cache_id: u64,
}

/// How an image is fitted into its destination box.
///
/// The fitted content is then rotated and mirrored with the element's
/// post-layout transform. Transparent regions created by [`ImageFit::Contain`]
/// show whatever was painted below the image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageFit {
    /// Stretch the image to fill the destination box, ignoring aspect ratio.
    #[default]
    Fill,
    /// Preserve aspect ratio and fit the whole image inside the box.
    ///
    /// Empty space is left on the longer axis. Samples outside the source
    /// image are discarded, not clamped, so the background remains visible.
    Contain,
    /// Preserve aspect ratio and fill the box, cropping the overflowing axis.
    Cover,
}

/// An error returned when constructing [`ImageData`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ImageError {
    /// Width or height is zero.
    #[error("image dimensions must be non-zero")]
    EmptyDimensions,
    /// The pixel count exceeds the addressable length on this platform.
    #[error("image dimensions exceed addressable memory")]
    TooLarge,
    /// The buffer length does not equal `width * height * 4`.
    #[error("RGBA8 image needs {expected} bytes but the buffer has {actual}")]
    InvalidLength {
        /// Expected number of bytes.
        expected: usize,
        /// Actual number of bytes.
        actual: usize,
    },
}

impl ImageData {
    /// Creates an image from tightly packed RGBA8 pixels.
    ///
    /// `pixels.len()` must equal `width * height * 4`. Both dimensions must be
    /// non-zero. The bytes are treated as sRGB-encoded color with straight
    /// alpha; filtering and color-space conversion are renderer concerns.
    pub fn from_rgba8(
        width: u32,
        height: u32,
        pixels: impl Into<Arc<[u8]>>,
    ) -> Result<Self, ImageError> {
        let pixels = pixels.into();
        if width == 0 || height == 0 {
            return Err(ImageError::EmptyDimensions);
        }
        let expected = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ImageError::TooLarge)?;
        let expected = usize::try_from(expected).map_err(|_| ImageError::TooLarge)?;
        if pixels.len() != expected {
            return Err(ImageError::InvalidLength {
                expected,
                actual: pixels.len(),
            });
        }
        let hash = content_hash(width, height, &pixels);
        let cache_id = NEXT_IMAGE_CACHE_ID.fetch_add(1, Ordering::Relaxed);
        Ok(Self {
            width,
            height,
            pixels,
            hash,
            cache_id,
        })
    }

    /// Stable monotonic identifier shared by clones of this decoded image.
    ///
    /// Renderers can use this as an `O(1)` texture cache key without scanning
    /// or retaining a second CPU copy of the pixel bytes.
    pub const fn cache_id(&self) -> u64 {
        self.cache_id
    }

    /// Precomputed 64-bit content hash of dimensions and RGBA8 pixels.
    pub const fn content_hash(&self) -> u64 {
        self.hash
    }

    /// Image width in pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Image height in pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The tightly packed RGBA8 pixel data.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Returns the RGBA value at `(x, y)`, or `None` when out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let offset = ((y as usize * self.width as usize) + x as usize) * 4;
        Some([
            self.pixels[offset],
            self.pixels[offset + 1],
            self.pixels[offset + 2],
            self.pixels[offset + 3],
        ])
    }

    /// Pixel width divided by pixel height.
    pub fn aspect_ratio(&self) -> f32 {
        self.width as f32 / self.height as f32
    }

    /// Returns the number of bytes stored by this image.
    pub fn byte_len(&self) -> usize {
        self.pixels.len()
    }
}

impl PartialEq for ImageData {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.hash == other.hash
            && (Arc::ptr_eq(&self.pixels, &other.pixels) || self.pixels == other.pixels)
    }
}

impl Eq for ImageData {}

impl fmt::Debug for ImageData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ImageData")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.pixels.len())
            .finish()
    }
}

fn content_hash(width: u32, height: u32, pixels: &[u8]) -> u64 {
    // Word-wise 64-bit mixing (8 bytes per iteration) avoids byte-at-a-time
    // FNV-1a bottlenecks on 4K images while staying 100% safe Rust.
    const K1: u64 = 0x9e37_79b9_7f4a_7c15;
    const K2: u64 = 0xbf58_476d_1ce4_e5b9;
    const K3: u64 = 0x94d0_49bb_1331_11eb;

    let mut hash = ((u64::from(width) << 32) | u64::from(height)).wrapping_mul(K1)
        ^ (pixels.len() as u64).wrapping_mul(K2);

    let (chunks, remainder) = pixels.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        hash = (hash ^ word.wrapping_mul(K2))
            .rotate_left(27)
            .wrapping_mul(K1);
    }
    if !remainder.is_empty() {
        let mut tail = 0u64;
        for (i, &b) in remainder.iter().enumerate() {
            tail |= u64::from(b) << (i * 8);
        }
        hash = (hash ^ tail.wrapping_mul(K3))
            .rotate_left(31)
            .wrapping_mul(K2);
    }

    // SplitMix64 avalanche finalizer.
    hash ^= hash >> 30;
    hash = hash.wrapping_mul(K2);
    hash ^= hash >> 27;
    hash = hash.wrapping_mul(K3);
    hash ^ (hash >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_dimensions() {
        assert_eq!(
            ImageData::from_rgba8(0, 1, vec![]).unwrap_err(),
            ImageError::EmptyDimensions
        );
        assert_eq!(
            ImageData::from_rgba8(1, 0, vec![]).unwrap_err(),
            ImageError::EmptyDimensions
        );
    }

    #[test]
    fn rejects_mismatched_pixel_lengths() {
        assert_eq!(
            ImageData::from_rgba8(2, 2, vec![0; 15]).unwrap_err(),
            ImageError::InvalidLength {
                expected: 16,
                actual: 15
            }
        );
        assert_eq!(
            ImageData::from_rgba8(1, 1, vec![0; 5]).unwrap_err(),
            ImageError::InvalidLength {
                expected: 4,
                actual: 5
            }
        );
    }

    #[test]
    fn exposes_pixels_and_aspect_ratio() {
        let image = ImageData::from_rgba8(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        assert_eq!(image.width(), 2);
        assert_eq!(image.height(), 1);
        assert_eq!(image.aspect_ratio(), 2.0);
        assert_eq!(image.byte_len(), 8);
        assert_eq!(image.pixel(0, 0), Some([1, 2, 3, 4]));
        assert_eq!(image.pixel(1, 0), Some([5, 6, 7, 8]));
        assert_eq!(image.pixel(2, 0), None);
        assert_eq!(image.pixel(0, 1), None);
    }

    #[test]
    fn independently_allocated_equal_images_compare_equal() {
        let first = ImageData::from_rgba8(1, 1, vec![9, 8, 7, 6]).unwrap();
        let second = ImageData::from_rgba8(1, 1, vec![9, 8, 7, 6]).unwrap();
        let different = ImageData::from_rgba8(1, 1, vec![9, 8, 7, 5]).unwrap();
        assert_eq!(first, second);
        assert_ne!(first, different);
        assert_eq!(
            format!("{first:?}"),
            "ImageData { width: 1, height: 1, bytes: 4 }"
        );
    }
}
