use std::time::Instant;

use crate::{CaptureError, Frame, FrameSource, PixelFormat, Result};

/// Linux and macOS capture through `xcap`. Simple and portable; slower than the
/// native PipeWire / ScreenCaptureKit backends planned for later sprints.
pub struct XcapSource {
    monitor: xcap::Monitor,
    label: String,
}

impl XcapSource {
    pub fn primary() -> Result<Self> {
        let monitors = xcap::Monitor::all().map_err(|e| CaptureError::Backend(e.to_string()))?;
        let mut primary = None;
        for m in monitors {
            let is_primary = m.is_primary().unwrap_or(false);
            if is_primary || primary.is_none() {
                primary = Some(m);
            }
            if is_primary {
                break;
            }
        }
        let monitor = primary.ok_or(CaptureError::NoScreen)?;
        let w = monitor.width().unwrap_or(0);
        let h = monitor.height().unwrap_or(0);
        Ok(Self { monitor, label: format!("Primary screen ({w}x{h}, xcap)") })
    }
}

impl FrameSource for XcapSource {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn next_frame(&mut self) -> Result<Frame> {
        let image = self.monitor.capture_image().map_err(|e| CaptureError::Backend(e.to_string()))?;
        let captured_at = Instant::now();
        let (width, height) = image.dimensions();
        Ok(Frame { width, height, format: PixelFormat::Rgba, data: image.into_raw(), captured_at })
    }
}
