use crate::{quartz, Frame, Pixfmt};
use std::sync::{Arc, Mutex, TryLockError};
use std::{io, mem};

#[cfg(any(target_os = "macos", test))]
pub(crate) mod watchdog {
    use std::time::{Duration, Instant};

    pub const DEFAULT_BLACK_FRAME_THRESHOLD: usize = 45;
    pub const DEFAULT_BLACK_FRAME_COOLDOWN: Duration = Duration::from_secs(10);
    pub const ENV_BLACK_FRAME_THRESHOLD: &str = "TAILDESK_MACOS_BLACK_FRAME_THRESHOLD";
    const GRID_SAMPLES: usize = 16;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WatchdogDecision {
        Normal,
        BlackFrameObserved { consecutive: usize },
        TriggerStreamRecreation { consecutive: usize },
    }

    /// Deterministically samples a grid of pixels across a BGRA frame without
    /// scanning every pixel. Ignores the alpha byte so both `0x00,0x00,0x00,0x00`
    /// and opaque black `0x00,0x00,0x00,0xFF` frames are detected cleanly.
    pub fn is_sampled_bgra_frame_black(
        data: &[u8],
        width: usize,
        height: usize,
        stride: usize,
    ) -> bool {
        if width == 0 || height == 0 || data.len() < 4 {
            return false;
        }
        let Some(min_stride) = width.checked_mul(4) else {
            return false;
        };
        let row_stride = if stride >= min_stride {
            stride
        } else {
            min_stride
        };
        let Some(last_row_offset) = (height - 1).checked_mul(row_stride) else {
            return false;
        };
        let Some(required_len) = last_row_offset.checked_add(min_stride) else {
            return false;
        };
        if data.len() < required_len {
            return false;
        }

        let sample_rows = height.min(GRID_SAMPLES);
        let sample_cols = width.min(GRID_SAMPLES);

        for ry in 0..sample_rows {
            let y = if sample_rows == 1 {
                0
            } else {
                ry * (height - 1) / (sample_rows - 1)
            };
            let row_base = y * row_stride;
            for rx in 0..sample_cols {
                let x = if sample_cols == 1 {
                    0
                } else {
                    rx * (width - 1) / (sample_cols - 1)
                };
                let offset = row_base + x * 4;
                // Little-endian BGRA: [B, G, R, A]
                if data[offset] != 0 || data[offset + 1] != 0 || data[offset + 2] != 0 {
                    return false;
                }
            }
        }

        true
    }

    #[derive(Debug)]
    pub struct BlackFrameWatchdog {
        threshold: usize,
        cooldown: Duration,
        consecutive_black_frames: usize,
        last_recreation_at: Option<Instant>,
        recreation_count: u64,
    }

    impl BlackFrameWatchdog {
        pub fn new(threshold: usize, cooldown: Duration) -> Self {
            Self {
                threshold,
                cooldown,
                consecutive_black_frames: 0,
                last_recreation_at: None,
                recreation_count: 0,
            }
        }

        #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
        pub fn from_env() -> Self {
            let threshold = parse_threshold_env(std::env::var(ENV_BLACK_FRAME_THRESHOLD).ok());
            Self::new(threshold, DEFAULT_BLACK_FRAME_COOLDOWN)
        }

        pub fn threshold(&self) -> usize {
            self.threshold
        }

        pub fn consecutive_black_frames(&self) -> usize {
            self.consecutive_black_frames
        }

        pub fn recreation_count(&self) -> u64 {
            self.recreation_count
        }

        pub fn observe(
            &mut self,
            data: &[u8],
            width: usize,
            height: usize,
            stride: usize,
        ) -> WatchdogDecision {
            self.observe_at(data, width, height, stride, Instant::now())
        }

        pub fn observe_at(
            &mut self,
            data: &[u8],
            width: usize,
            height: usize,
            stride: usize,
            now: Instant,
        ) -> WatchdogDecision {
            if self.threshold == 0 {
                return WatchdogDecision::Normal;
            }

            if !is_sampled_bgra_frame_black(data, width, height, stride) {
                self.consecutive_black_frames = 0;
                return WatchdogDecision::Normal;
            }

            self.consecutive_black_frames = self.consecutive_black_frames.saturating_add(1);
            let in_cooldown = self
                .last_recreation_at
                .map_or(false, |last| now.saturating_duration_since(last) < self.cooldown);

            if self.consecutive_black_frames >= self.threshold && !in_cooldown {
                let consecutive = self.consecutive_black_frames;
                self.consecutive_black_frames = 0;
                self.last_recreation_at = Some(now);
                self.recreation_count = self.recreation_count.saturating_add(1);
                return WatchdogDecision::TriggerStreamRecreation { consecutive };
            }

            WatchdogDecision::BlackFrameObserved {
                consecutive: self.consecutive_black_frames,
            }
        }
    }

    pub fn parse_threshold_env(value: Option<String>) -> usize {
        match value {
            Some(raw) => raw
                .trim()
                .parse::<usize>()
                .unwrap_or(DEFAULT_BLACK_FRAME_THRESHOLD),
            None => DEFAULT_BLACK_FRAME_THRESHOLD,
        }
    }
}

pub struct Capturer {
    inner: Option<quartz::Capturer>,
    display: quartz::Display,
    frame: Arc<Mutex<Option<quartz::Frame>>>,
    saved_raw_data: Vec<u8>, // for faster compare and copy
    #[cfg(target_os = "macos")]
    black_watchdog: watchdog::BlackFrameWatchdog,
}

impl Capturer {
    fn create_inner(
        display: quartz::Display,
    ) -> io::Result<(quartz::Capturer, Arc<Mutex<Option<quartz::Frame>>>)> {
        let frame = Arc::new(Mutex::new(None));
        let f = frame.clone();
        let inner = quartz::Capturer::new(
            display,
            display.width(),
            display.height(),
            quartz::PixelFormat::Argb8888,
            Default::default(),
            move |inner| {
                if let Ok(mut f) = f.lock() {
                    *f = Some(inner);
                }
            },
        )
        .map_err(|_| io::Error::from(io::ErrorKind::Other))?;
        Ok((inner, frame))
    }

    pub fn new(display: Display) -> io::Result<Capturer> {
        let inner_display = display.0;
        let (inner, frame) = Self::create_inner(inner_display)?;

        Ok(Capturer {
            inner: Some(inner),
            display: inner_display,
            frame,
            saved_raw_data: Vec::new(),
            #[cfg(target_os = "macos")]
            black_watchdog: watchdog::BlackFrameWatchdog::from_env(),
        })
    }

    #[cfg(target_os = "macos")]
    fn recreate_stream(&mut self) -> io::Result<()> {
        // Stop and drop the stuck CGDisplayStream first so WindowServer tears down
        // any wedged ScreenCaptureKit proxy session before allocating a new stream.
        self.inner.take();
        self.saved_raw_data.clear();
        let (inner, frame) = Self::create_inner(self.display)?;
        self.inner = Some(inner);
        self.frame = frame;
        Ok(())
    }

    pub fn width(&self) -> usize {
        self.inner
            .as_ref()
            .map_or_else(|| self.display.width(), |c| c.width())
    }

    pub fn height(&self) -> usize {
        self.inner
            .as_ref()
            .map_or_else(|| self.display.height(), |c| c.height())
    }
}

impl crate::TraitCapturer for Capturer {
    fn frame<'a>(&'a mut self, _timeout_ms: std::time::Duration) -> io::Result<Frame<'a>> {
        #[cfg(target_os = "macos")]
        if self.inner.is_none() {
            self.recreate_stream()?;
            return Err(io::ErrorKind::WouldBlock.into());
        }

        let frame = match self.frame.try_lock() {
            Ok(mut handle) => {
                let mut frame = None;
                mem::swap(&mut frame, &mut handle);
                frame
            }
            Err(TryLockError::WouldBlock) => return Err(io::ErrorKind::WouldBlock.into()),
            Err(TryLockError::Poisoned(..)) => return Err(io::ErrorKind::Other.into()),
        };

        match frame {
            Some(mut frame) => {
                #[cfg(target_os = "macos")]
                {
                    let width = self.width();
                    let height = self.height();
                    let stride = frame.bytes_per_row();
                    if let watchdog::WatchdogDecision::TriggerStreamRecreation { consecutive } =
                        self.black_watchdog
                            .observe(frame.inner(), width, height, stride)
                    {
                        hbb_common::log::warn!(
                            "macOS CGDisplayStream produced {} consecutive all-black frames on display {}; recreating display stream to recover",
                            consecutive,
                            self.display.id()
                        );
                        drop(frame);
                        if let Err(err) = self.recreate_stream() {
                            hbb_common::log::error!(
                                "Failed to recreate macOS CGDisplayStream after black-frame streak: {}",
                                err
                            );
                            return Err(err);
                        }
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                }

                crate::would_block_if_equal(&mut self.saved_raw_data, frame.inner())?;
                frame.surface_to_bgra(self.height());
                Ok(Frame::PixelBuffer(PixelBuffer {
                    source: PixelSource::Screen(frame),
                    width: self.width(),
                    height: self.height(),
                }))
            }

            None => Err(io::ErrorKind::WouldBlock.into()),
        }
    }
}

enum PixelSource<'a> {
    Screen(quartz::Frame),
    Bytes {
        data: &'a [u8],
        pixfmt: Pixfmt,
        stride: usize,
    },
}

pub struct PixelBuffer<'a> {
    source: PixelSource<'a>,
    width: usize,
    height: usize,
}

impl<'a> PixelBuffer<'a> {
    /// Wraps tightly packed data (e.g. RGBA from a camera).
    pub fn new(data: &'a [u8], pixfmt: Pixfmt, width: usize, height: usize) -> Self {
        let stride = width * pixfmt.bytes_per_pixel();
        PixelBuffer {
            source: PixelSource::Bytes {
                data,
                pixfmt,
                stride,
            },
            width,
            height,
        }
    }
}

impl<'a> crate::TraitPixelBuffer for PixelBuffer<'a> {
    fn data(&self) -> &[u8] {
        match &self.source {
            PixelSource::Screen(frame) => &**frame,
            PixelSource::Bytes { data, .. } => data,
        }
    }

    fn width(&self) -> usize {
        self.width
    }

    fn height(&self) -> usize {
        self.height
    }

    fn stride(&self) -> Vec<usize> {
        match &self.source {
            PixelSource::Screen(frame) => vec![frame.stride()],
            PixelSource::Bytes { stride, .. } => vec![*stride],
        }
    }

    fn pixfmt(&self) -> Pixfmt {
        match &self.source {
            PixelSource::Screen(_) => Pixfmt::BGRA,
            PixelSource::Bytes { pixfmt, .. } => *pixfmt,
        }
    }
}

pub struct Display(quartz::Display);

impl Display {
    pub fn primary() -> io::Result<Display> {
        Ok(Display(quartz::Display::primary()))
    }

    pub fn all() -> io::Result<Vec<Display>> {
        Ok(quartz::Display::online()
            .map_err(|_| io::Error::from(io::ErrorKind::Other))?
            .into_iter()
            .map(Display)
            .collect())
    }

    pub fn width(&self) -> usize {
        self.0.width()
    }

    pub fn height(&self) -> usize {
        self.0.height()
    }

    pub fn scale(&self) -> f64 {
        self.0.scale()
    }

    pub fn name(&self) -> String {
        self.0.id().to_string()
    }

    pub fn is_online(&self) -> bool {
        self.0.is_online()
    }

    pub fn origin(&self) -> (i32, i32) {
        let o = self.0.bounds().origin;
        (o.x as _, o.y as _)
    }

    pub fn is_primary(&self) -> bool {
        self.0.is_primary()
    }
}

#[cfg(test)]
mod tests {
    use super::watchdog::{
        is_sampled_bgra_frame_black, parse_threshold_env, BlackFrameWatchdog, WatchdogDecision,
        DEFAULT_BLACK_FRAME_COOLDOWN, DEFAULT_BLACK_FRAME_THRESHOLD, ENV_BLACK_FRAME_THRESHOLD,
    };
    use std::time::{Duration, Instant};

    fn make_bgra_frame(
        width: usize,
        height: usize,
        stride: usize,
        pixel: [u8; 4],
    ) -> Vec<u8> {
        let mut buf = vec![0u8; stride * height];
        for y in 0..height {
            let row_start = y * stride;
            for x in 0..width {
                let idx = row_start + x * 4;
                buf[idx..idx + 4].copy_from_slice(&pixel);
            }
        }
        buf
    }

    #[test]
    fn non_black_frame_resets_counter() {
        let w = 64;
        let h = 64;
        let stride = 64 * 4 + 32; // padded IOSurface row stride
        let black = make_bgra_frame(w, h, stride, [0x00, 0x00, 0x00, 0xFF]);
        let mut lit = black.clone();
        // Set a single interior pixel at (0, 0) to non-black blue.
        lit[0] = 0x10;

        let mut watchdog = BlackFrameWatchdog::new(3, Duration::from_secs(10));
        let t0 = Instant::now();

        assert_eq!(
            watchdog.observe_at(&black, w, h, stride, t0),
            WatchdogDecision::BlackFrameObserved { consecutive: 1 }
        );
        assert_eq!(
            watchdog.observe_at(&black, w, h, stride, t0),
            WatchdogDecision::BlackFrameObserved { consecutive: 2 }
        );
        assert_eq!(watchdog.consecutive_black_frames(), 2);

        // Any valid non-black frame resets the streak.
        assert_eq!(
            watchdog.observe_at(&lit, w, h, stride, t0),
            WatchdogDecision::Normal
        );
        assert_eq!(watchdog.consecutive_black_frames(), 0);
        assert_eq!(watchdog.recreation_count(), 0);
    }

    #[test]
    fn zeroed_bgra_with_opaque_alpha_triggers_recovery_at_threshold() {
        let w = 32;
        let h = 32;
        let stride = w * 4;
        let opaque_black = make_bgra_frame(w, h, stride, [0x00, 0x00, 0x00, 0xFF]);
        assert!(is_sampled_bgra_frame_black(&opaque_black, w, h, stride));

        let mut watchdog = BlackFrameWatchdog::new(3, Duration::from_secs(10));
        let t0 = Instant::now();

        assert_eq!(
            watchdog.observe_at(&opaque_black, w, h, stride, t0),
            WatchdogDecision::BlackFrameObserved { consecutive: 1 }
        );
        assert_eq!(
            watchdog.observe_at(&opaque_black, w, h, stride, t0),
            WatchdogDecision::BlackFrameObserved { consecutive: 2 }
        );
        assert_eq!(
            watchdog.observe_at(&opaque_black, w, h, stride, t0),
            WatchdogDecision::TriggerStreamRecreation { consecutive: 3 }
        );
        assert_eq!(watchdog.consecutive_black_frames(), 0);
        assert_eq!(watchdog.recreation_count(), 1);
    }

    #[test]
    fn cooldown_prevents_thrashing_on_genuinely_black_screen() {
        let w = 16;
        let h = 16;
        let stride = w * 4;
        let black = make_bgra_frame(w, h, stride, [0x00, 0x00, 0x00, 0xFF]);
        let mut watchdog = BlackFrameWatchdog::new(2, Duration::from_secs(10));
        let t0 = Instant::now();

        // First recovery triggers at t0.
        assert_eq!(
            watchdog.observe_at(&black, w, h, stride, t0),
            WatchdogDecision::BlackFrameObserved { consecutive: 1 }
        );
        assert_eq!(
            watchdog.observe_at(&black, w, h, stride, t0),
            WatchdogDecision::TriggerStreamRecreation { consecutive: 2 }
        );
        assert_eq!(watchdog.recreation_count(), 1);

        // Still inside 10s cooldown: must NOT trigger recreation loops.
        for sec in 1..10 {
            let decision = watchdog.observe_at(
                &black,
                w,
                h,
                stride,
                t0 + Duration::from_secs(sec),
            );
            assert!(matches!(
                decision,
                WatchdogDecision::BlackFrameObserved { .. }
            ));
        }
        assert_eq!(watchdog.recreation_count(), 1);

        // After cooldown elapses, next black observation triggers one more recovery.
        assert_eq!(
            watchdog.observe_at(&black, w, h, stride, t0 + Duration::from_secs(10)),
            WatchdogDecision::TriggerStreamRecreation { consecutive: 10 }
        );
        assert_eq!(watchdog.recreation_count(), 2);
    }

    #[test]
    fn threshold_zero_disables_watchdog_and_invalid_buffers_are_ignored() {
        let black = vec![0u8; 16 * 16 * 4];
        assert!(!is_sampled_bgra_frame_black(&black[..8], 16, 16, 64));
        assert!(!is_sampled_bgra_frame_black(&black, 0, 16, 64));

        assert_eq!(parse_threshold_env(Some("0".to_string())), 0);
        assert_eq!(parse_threshold_env(Some("90".to_string())), 90);
        assert_eq!(
            parse_threshold_env(Some("invalid".to_string())),
            DEFAULT_BLACK_FRAME_THRESHOLD
        );

        let mut disabled = BlackFrameWatchdog::new(0, DEFAULT_BLACK_FRAME_COOLDOWN);
        assert_eq!(disabled.threshold(), 0);
        assert_eq!(
            ENV_BLACK_FRAME_THRESHOLD,
            "TAILDESK_MACOS_BLACK_FRAME_THRESHOLD"
        );
        for _ in 0..10 {
            assert_eq!(
                disabled.observe(&black, 16, 16, 64),
                WatchdogDecision::Normal
            );
        }
        assert_eq!(disabled.recreation_count(), 0);
    }
}
