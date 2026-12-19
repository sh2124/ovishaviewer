//! Screen capture for OvishaViewer.
//!
//! Every backend hands out [`Frame`]s through the same [`FrameSource`] trait, so the
//! session and codec code never care which OS they run on.
//!
//! * Windows: Windows Graphics Capture (GPU-backed, via `windows-capture`).
//! * Linux and macOS: `xcap` for now; native PipeWire / ScreenCaptureKit backends come later.
//! * Everywhere: [`TestPattern`], a moving synthetic image for tests, CI and benchmarks.

use std::time::Instant;

mod test_pattern;
pub use test_pattern::TestPattern;

#[cfg(windows)]
mod windows;
#[cfg(not(windows))]
mod xcap_backend;

/// Byte order of the four bytes of each pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra,
    Rgba,
}

/// One captured screen image, tightly packed (no row padding), 4 bytes per pixel.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub data: Vec<u8>,
    /// When the backend got the frame, for latency measurement.
    pub captured_at: Instant,
}

impl Frame {
    /// Bytes per row.
    pub fn stride(&self) -> usize {
        self.width as usize * 4
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("no screen found to capture")]
    NoScreen,
    #[error("capture backend stopped")]
    Stopped,
    #[error("capture backend error: {0}")]
    Backend(String),
}

pub type Result<T> = std::result::Result<T, CaptureError>;

/// A source of screen frames.
pub trait FrameSource: Send {
    /// A short human-readable name, e.g. "Primary screen (1920x1080)".
    fn name(&self) -> String;
    /// Blocks until the next frame is ready and returns it.
    fn next_frame(&mut self) -> Result<Frame>;
}

/// Opens the primary screen with the best backend for this OS.
pub fn primary_screen() -> Result<Box<dyn FrameSource>> {
    #[cfg(windows)]
    {
        Ok(Box::new(windows::WgcSource::primary()?))
    }
    #[cfg(not(windows))]
    {
        Ok(Box::new(xcap_backend::XcapSource::primary()?))
    }
}
