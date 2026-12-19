//! Video codecs for OvishaViewer.
//!
//! Sprint 1 ships the software H.264 path (OpenH264), which works on every PC and
//! is the fallback when no hardware encoder is found. Hardware encoders (NVENC,
//! Quick Sync, AMF) arrive in sprint 2 behind the same [`H264Encoder`] shape.

use openh264::OpenH264API;
use openh264::decoder::Decoder;
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, RateControlMode, UsageType,
};
use openh264::formats::{BgraSliceU8, RgbaSliceU8, YUVBuffer, YUVSource};
use ov_capture::{Frame, PixelFormat};

#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("H.264 error: {0}")]
    H264(#[from] openh264::Error),
    #[error("frame is {got_w}x{got_h} but the encoder was set up for {want_w}x{want_h}")]
    SizeChanged { got_w: u32, got_h: u32, want_w: u32, want_h: u32 },
    #[error("frame too small to encode")]
    TooSmall,
}

pub type Result<T> = std::result::Result<T, CodecError>;

/// Settings for a low-latency screen stream.
#[derive(Debug, Clone, Copy)]
pub struct EncoderSettings {
    pub fps: f32,
    pub bitrate_bps: u32,
    /// Frames between forced keyframes. Long, because the viewer asks for one on loss.
    pub keyframe_interval: u32,
}

impl Default for EncoderSettings {
    fn default() -> Self {
        Self { fps: 60.0, bitrate_bps: 6_000_000, keyframe_interval: 600 }
    }
}

/// Software H.264 encoder tuned for screen content and low latency (no B-frames).
pub struct H264Encoder {
    encoder: Encoder,
    width: u32,
    height: u32,
}

impl H264Encoder {
    pub fn new(width: u32, height: u32, settings: EncoderSettings) -> Result<Self> {
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(settings.bitrate_bps))
            .max_frame_rate(FrameRate::from_hz(settings.fps))
            .complexity(Complexity::Low)
            .intra_frame_period(IntraFramePeriod::from_num_frames(settings.keyframe_interval))
            // Let the encoder drop a frame rather than overshoot the bitrate on a slow link.
            .skip_frames(true)
            // Not supported for screen content; turning them off avoids a warning per encoder.
            .adaptive_quantization(false)
            .background_detection(false);
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), config)?;
        Ok(Self { encoder, width, height })
    }

    /// Encodes one frame and returns its H.264 Annex-B bytes (empty if the encoder skipped it).
    ///
    /// H.264 needs even dimensions, so an odd last row or column is dropped.
    pub fn encode(&mut self, frame: &Frame) -> Result<Vec<u8>> {
        if frame.width != self.width || frame.height != self.height {
            return Err(CodecError::SizeChanged {
                got_w: frame.width,
                got_h: frame.height,
                want_w: self.width,
                want_h: self.height,
            });
        }
        let yuv = to_yuv(frame)?;
        Ok(self.encoder.encode(&yuv)?.to_vec())
    }

    /// Makes the next frame a keyframe, e.g. after the viewer reports packet loss.
    pub fn force_keyframe(&mut self) {
        self.encoder.force_intra_frame();
    }
}

/// Converts a captured frame to I420, cropping to even width and height.
fn to_yuv(frame: &Frame) -> Result<YUVBuffer> {
    let w = (frame.width & !1) as usize;
    let h = (frame.height & !1) as usize;
    if w < 2 || h < 2 {
        return Err(CodecError::TooSmall);
    }
    let cropped;
    let data: &[u8] = if w == frame.width as usize && h == frame.height as usize {
        &frame.data
    } else {
        let mut buf = Vec::with_capacity(w * h * 4);
        for row in frame.data.chunks_exact(frame.stride()).take(h) {
            buf.extend_from_slice(&row[..w * 4]);
        }
        cropped = buf;
        &cropped
    };
    Ok(match frame.format {
        // The 8-bit paths use SIMD: about 20x faster than the generic per-pixel one, same output.
        PixelFormat::Bgra => YUVBuffer::from_bgra8_source(BgraSliceU8::new(data, (w, h))),
        PixelFormat::Rgba => YUVBuffer::from_rgba8_source(RgbaSliceU8::new(data, (w, h))),
    })
}

/// A decoded picture, RGBA, tightly packed.
pub struct DecodedPicture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Software H.264 decoder for the viewer side.
pub struct H264Decoder {
    decoder: Decoder,
}

impl H264Decoder {
    pub fn new() -> Result<Self> {
        Ok(Self { decoder: Decoder::new()? })
    }

    /// Feeds Annex-B bytes; returns a picture when one is complete.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<DecodedPicture>> {
        let Some(yuv) = self.decoder.decode(packet)? else {
            return Ok(None);
        };
        let (w, h) = yuv.dimensions();
        let mut rgba = vec![0u8; w * h * 4];
        yuv.write_rgba8(&mut rgba);
        Ok(Some(DecodedPicture { width: w as u32, height: h as u32, rgba }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ov_capture::{FrameSource, TestPattern};

    #[test]
    fn round_trip_keeps_size_and_colour() {
        let (w, h) = (320, 180);
        let mut source = TestPattern::new(w, h);
        let mut enc = H264Encoder::new(w, h, EncoderSettings { fps: 30.0, ..Default::default() }).unwrap();
        let mut dec = H264Decoder::new().unwrap();

        let mut last = None;
        for _ in 0..5 {
            let frame = source.next_frame().unwrap();
            let bytes = enc.encode(&frame).unwrap();
            if let Some(pic) = dec.decode(&bytes).unwrap() {
                last = Some((frame, pic));
            }
        }
        let (frame, pic) = last.expect("decoder produced no picture");
        assert_eq!((pic.width, pic.height), (w, h));

        // Average error per channel stays small (lossy, but recognisable).
        let mut total = 0u64;
        for (src, out) in frame.data.as_chunks::<4>().0.iter().zip(pic.rgba.as_chunks::<4>().0) {
            // source is BGRA, decoded is RGBA
            total += u64::from(src[2].abs_diff(out[0]));
            total += u64::from(src[1].abs_diff(out[1]));
            total += u64::from(src[0].abs_diff(out[2]));
        }
        let mean = total as f64 / (w * h * 3) as f64;
        assert!(mean < 12.0, "mean error {mean} too high");
    }

    #[test]
    fn odd_sizes_are_cropped_not_rejected() {
        let mut source = TestPattern::new(101, 51);
        let mut enc = H264Encoder::new(101, 51, EncoderSettings::default()).unwrap();
        let bytes = enc.encode(&source.next_frame().unwrap()).unwrap();
        assert!(!bytes.is_empty());
    }
}
