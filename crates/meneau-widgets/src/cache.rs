use meneau_kernel::core::ImageData;
use std::collections::VecDeque;

/// Application-owned least-recently-used cache of decoded images.
/// Use an asset ID and revision as key. Decode in a worker before insertion.
pub struct ImageCache<K> {
    entries: VecDeque<(K, ImageData)>,
    limit: usize,
    used: usize,
}
impl<K: Eq> ImageCache<K> {
    /// Bound retained pixel storage. Clones held by live scenes remain valid.
    pub fn new(byte_budget: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            limit: byte_budget,
            used: 0,
        }
    }
    /// Pixel bytes currently held by the cache.
    pub fn bytes(&self) -> usize {
        self.used
    }
    /// Invalidate a replaced asset.
    pub fn remove(&mut self, key: &K) -> Option<ImageData> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        let (_, image) = self.entries.remove(index)?;
        self.used -= image.byte_len();
        Some(image)
    }
    /// Get a shared handle and promote the entry.
    pub fn get(&mut self, key: &K) -> Option<ImageData> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(index)?;
        let handle = entry.1.clone();
        self.entries.push_back(entry);
        Some(handle)
    }
    /// Store a decoded image. Oversized images leave the cache unchanged.
    pub fn insert(&mut self, key: K, image: ImageData) -> bool {
        let size = image.byte_len();
        if size > self.limit {
            return false;
        }
        self.remove(&key);
        while self.used > self.limit - size {
            if let Some((_, old)) = self.entries.pop_front() {
                self.used -= old.byte_len()
            } else {
                break;
            }
        }
        self.used += size;
        self.entries.push_back((key, image));
        true
    }
}
