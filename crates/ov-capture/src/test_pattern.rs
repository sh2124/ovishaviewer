use std::time::Instant;

use crate::{Frame, FrameSource, PixelFormat, Result};

/// A synthetic moving image: a colour gradient with a bar sweeping across it.
///
/// It needs no screen, so tests, CI and benchmarks run anywhere and give the same
/// frames every time.
pub struct TestPattern {
    width: u32,
    height: u32,
    index: u64,
}

impl TestPattern {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, index: 0 }
    }

    /// The pixel at (x, y) of frame `index`, as (r, g, b).
    pub fn pixel(&self, x: u32, y: u32, index: u64) -> (u8, u8, u8) {
        let bar_x = (index * 8 % u64::from(self.width.max(1))) as u32;
        if x.abs_diff(bar_x) < 24 {
            return (255, 106, 19);
        }
        let r = (x * 255 / self.width.max(1)) as u8;
        let g = (y * 255 / self.height.max(1)) as u8;
        (r, g, 96)
    }
}

impl FrameSource for TestPattern {
    fn name(&self) -> String {
        format!("Test pattern ({}x{})", self.width, self.height)
    }

    fn next_frame(&mut self) -> Result<Frame> {
        let mut data = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for y in 0..self.height {
            for x in 0..self.width {
                let (r, g, b) = self.pixel(x, y, self.index);
                data.extend_from_slice(&[b, g, r, 255]);
            }
        }
        self.index += 1;
        Ok(Frame {
            width: self.width,
            height: self.height,
            format: PixelFormat::Bgra,
            data,
            captured_at: Instant::now(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_have_the_right_size_and_move() {
        let mut p = TestPattern::new(64, 32);
        let a = p.next_frame().unwrap();
        let b = p.next_frame().unwrap();
        assert_eq!(a.data.len(), 64 * 32 * 4);
        assert_eq!(a.stride(), 256);
        assert_ne!(a.data, b.data, "the bar should move between frames");
    }
}
