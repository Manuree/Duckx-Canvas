//! Background decode of asset bytes, cached by [`AssetId`] (ROADMAP 2.10).
//!
//! The asset store keeps the original file bytes. This cache holds the decoded
//! RGBA image for that same id and does not copy the source buffer into the mesh.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use duckx_core::AssetId;

/// Decoded 8-bit RGBA image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

enum Slot {
    Pending(JoinHandle<Result<DecodedImage, String>>),
    Ready(DecodedImage),
    Failed(String),
}

/// One decode job per asset id.
#[derive(Default)]
pub struct DecodeCache {
    slots: HashMap<AssetId, Slot>,
    jobs: u64,
}

impl DecodeCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many background decodes have been started.
    pub fn job_count(&self) -> u64 {
        self.jobs
    }

    /// Starts a decode unless this asset is already pending or finished.
    pub fn request(&mut self, id: AssetId, bytes: Arc<[u8]>) {
        if self.slots.contains_key(&id) {
            return;
        }
        self.jobs += 1;
        let handle = std::thread::spawn(move || decode_png(&bytes));
        self.slots.insert(id, Slot::Pending(handle));
    }

    /// Collects finished jobs. Safe to call every frame.
    pub fn poll(&mut self) {
        let finished: Vec<AssetId> = self
            .slots
            .iter()
            .filter_map(|(id, slot)| match slot {
                Slot::Pending(handle) if handle.is_finished() => Some(*id),
                _ => None,
            })
            .collect();
        for id in finished {
            let Some(Slot::Pending(handle)) = self.slots.remove(&id) else {
                continue;
            };
            let slot = match handle.join() {
                Ok(Ok(image)) => Slot::Ready(image),
                Ok(Err(err)) => Slot::Failed(err),
                Err(_) => Slot::Failed("decode thread panicked".to_string()),
            };
            self.slots.insert(id, slot);
        }
    }

    pub fn get(&self, id: AssetId) -> Option<&DecodedImage> {
        match self.slots.get(&id) {
            Some(Slot::Ready(image)) => Some(image),
            _ => None,
        }
    }

    pub fn error(&self, id: AssetId) -> Option<&str> {
        match self.slots.get(&id) {
            Some(Slot::Failed(err)) => Some(err),
            _ => None,
        }
    }

    /// True while a decode thread has not finished.
    pub fn pending(&self) -> bool {
        self.slots
            .values()
            .any(|slot| matches!(slot, Slot::Pending(_)))
    }
}

fn decode_png(bytes: &[u8]) -> Result<DecodedImage, String> {
    let image = image::load_from_memory(bytes).map_err(|err| err.to_string())?;
    let rgba = image.to_rgba8();
    Ok(DecodedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: Arc::<[u8]>::from(rgba.into_raw()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::time::{Duration, Instant};

    fn tiny_png() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([9, 8, 7, 255]));
        let mut png = Cursor::new(Vec::new());
        image
            .write_with_encoder(image::codecs::png::PngEncoder::new(&mut png))
            .unwrap();
        png.into_inner()
    }

    #[test]
    fn decode_runs_once_and_keeps_the_pixels() {
        let bytes: Arc<[u8]> = Arc::from(tiny_png().into_boxed_slice());
        let id = duckx_core::content_digest(&bytes);
        let mut cache = DecodeCache::new();
        cache.request(id, Arc::clone(&bytes));
        cache.request(id, bytes);
        assert_eq!(cache.job_count(), 1);

        let start = Instant::now();
        while cache.get(id).is_none() {
            cache.poll();
            if let Some(err) = cache.error(id) {
                panic!("decode failed: {err}");
            }
            if start.elapsed() > Duration::from_secs(2) {
                panic!("decode timed out");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let image = cache.get(id).unwrap();
        assert_eq!((image.width, image.height), (1, 1));
        assert_eq!(&image.rgba[..], &[9, 8, 7, 255]);
        assert_eq!(cache.job_count(), 1);
    }
}
