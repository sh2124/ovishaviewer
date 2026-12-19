//! Windows Graphics Capture backend.
//!
//! `windows-capture` pushes frames from its own thread; we copy each one into a
//! [`Frame`] and pass it through a channel of length 1, so the reader always gets
//! the newest frame and a slow encoder never builds up a queue (lower latency).

use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame as WgcFrame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};

use crate::{CaptureError, Frame, FrameSource, PixelFormat, Result};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

struct Handler {
    tx: SyncSender<Frame>,
    scratch: Vec<u8>,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = SyncSender<Frame>;
    type Error = BoxError;

    fn new(ctx: Context<Self::Flags>) -> std::result::Result<Self, Self::Error> {
        Ok(Self { tx: ctx.flags, scratch: Vec::new() })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut WgcFrame,
        capture_control: InternalCaptureControl,
    ) -> std::result::Result<(), Self::Error> {
        let captured_at = Instant::now();
        let buffer = frame.buffer()?;
        let (width, height) = (buffer.width(), buffer.height());
        let data = buffer.as_nopadding_buffer(&mut self.scratch).to_vec();
        let out = Frame { width, height, format: PixelFormat::Bgra, data, captured_at };
        match self.tx.try_send(out) {
            // Reader is busy: drop this frame, the next one is newer anyway.
            Ok(()) | Err(TrySendError::Full(_)) => Ok(()),
            Err(TrySendError::Disconnected(_)) => {
                capture_control.stop();
                Ok(())
            }
        }
    }
}

/// Captures the primary monitor with Windows Graphics Capture.
pub struct WgcSource {
    rx: Receiver<Frame>,
    control: Option<CaptureControl<Handler, BoxError>>,
    label: String,
    last: Option<Frame>,
}

impl WgcSource {
    pub fn primary() -> Result<Self> {
        let monitor = Monitor::primary().map_err(|e| CaptureError::Backend(e.to_string()))?;
        let w = monitor.width().unwrap_or(0);
        let h = monitor.height().unwrap_or(0);
        let (tx, rx) = sync_channel(1);
        let settings = Settings::new(
            monitor,
            CursorCaptureSettings::WithoutCursor, // the cursor travels separately
            DrawBorderSettings::WithoutBorder,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            tx,
        );
        let control =
            Handler::start_free_threaded(settings).map_err(|e| CaptureError::Backend(e.to_string()))?;
        Ok(Self {
            rx,
            control: Some(control),
            last: None,
            label: format!("Primary screen ({w}x{h}, Windows Graphics Capture)"),
        })
    }
}

impl FrameSource for WgcSource {
    fn name(&self) -> String {
        self.label.clone()
    }

    /// Windows only sends a frame when the screen changes. When nothing new arrives
    /// within 100 ms, the last frame is returned again so callers keep a steady pace.
    fn next_frame(&mut self) -> Result<Frame> {
        match self.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(frame) => {
                self.last = Some(frame.clone());
                Ok(frame)
            }
            Err(RecvTimeoutError::Timeout) => match &self.last {
                Some(f) => Ok(Frame { captured_at: Instant::now(), ..f.clone() }),
                None => self.rx.recv().map_err(|_| CaptureError::Stopped),
            },
            Err(RecvTimeoutError::Disconnected) => Err(CaptureError::Stopped),
        }
    }
}

impl Drop for WgcSource {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            let _ = control.stop();
        }
    }
}
