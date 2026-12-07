//! Video-only window or monitor recording. The worker owns the capture device and sink.
mod clip;
mod encoder;
mod nv12;

pub use self::clip::Clip;
use self::encoder::Encoder;
use super::capture::{
    graphics::{Apartment, Capture, FIRST_FRAME_TIMEOUT},
    Target, DISPLAY_CHANGED,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    core::{Error, Result},
    Win32::Foundation::*,
};

const FPS: u32 = 30;
const TICKS_PER_SECOND: u64 = 10_000_000;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct VideoSize {
    width: u32,
    height: u32,
    nv12_bytes: u32,
}
impl VideoSize {
    fn new(width: u32, height: u32) -> Result<Self> {
        let error = || {
            Error::new(
                E_INVALIDARG,
                format!("{width} × {height} px の録画フレームを処理できません"),
            )
        };
        let even = |n: u32| (n != 0).then_some(n)?.checked_add(n % 2);
        let (width, height) = even(width).zip(even(height)).ok_or_else(error)?;
        let luma = u64::from(width) * u64::from(height);
        // NV12 has one luma byte per pixel and one interleaved U/V pair per 2×2 block.
        // MFCreateMemoryBuffer takes a DWORD; defer actual resolution support to the driver/encoder.
        let nv12_bytes = luma
            .checked_add(luma / 2)
            .and_then(|len| u32::try_from(len).ok())
            .filter(|&len| u64::from(len) <= isize::MAX as u64)
            .ok_or_else(error)?;
        Ok(Self {
            width,
            height,
            nv12_bytes,
        })
    }
    fn nv12_len(self) -> usize {
        self.nv12_bytes as usize
    }
    fn allocate_buffer(self) -> Result<Vec<u8>> {
        let mut frame = Vec::new();
        frame.try_reserve_exact(self.nv12_len()).map_err(|_| {
            Error::new(
                E_OUTOFMEMORY,
                format!(
                    "{} × {} px の録画に必要なメモリを確保できません",
                    self.width, self.height
                ),
            )
        })?;
        frame.resize(self.nv12_len(), 0);
        Ok(frame)
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Recording,
    Finalizing,
    Discarding,
}

#[derive(Debug)]
pub enum Outcome {
    Ready(Clip),
    Discarded,
    NoFrames,
}

#[derive(Clone, Copy)]
enum StopRequest {
    Finish(Instant),
    Discard,
}
impl StopRequest {
    fn without_frames(self) -> Outcome {
        match self {
            Self::Finish(_) => Outcome::NoFrames,
            Self::Discard => Outcome::Discarded,
        }
    }
}

enum Control {
    Active(Sender<StopRequest>),
    Finalizing,
    Discarding,
}

pub struct Job {
    task: JoinHandle<Result<Outcome>>,
    control: Control,
    running: Arc<AtomicBool>,
}
impl Job {
    pub fn start(target: Target) -> Result<Self> {
        let (stop, stop_rx) = mpsc::channel();
        let running = Arc::new(AtomicBool::new(false));
        let ready = running.clone();
        let task = thread::Builder::new()
            .name("tscs-recording".into())
            .spawn(move || record(target, &stop_rx, &ready))
            .map_err(|e| Error::new(E_FAIL, format!("録画を開始できません: {e}")))?;
        Ok(Self {
            task,
            control: Control::Active(stop),
            running,
        })
    }

    pub fn stop(&mut self) {
        self.request_stop(StopRequest::Finish(Instant::now()));
    }

    pub fn discard(&mut self) {
        self.request_stop(StopRequest::Discard);
    }

    fn request_stop(&mut self, request: StopRequest) {
        if let Control::Active(stop) = &self.control {
            let _ = stop.send(request);
            self.control = match request {
                StopRequest::Finish(_) => Control::Finalizing,
                StopRequest::Discard => Control::Discarding,
            };
        }
    }

    pub fn phase(&self) -> Phase {
        match self.control {
            Control::Active(_) if self.running.load(Ordering::Acquire) => Phase::Recording,
            Control::Active(_) => Phase::Starting,
            Control::Finalizing => Phase::Finalizing,
            Control::Discarding => Phase::Discarding,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }

    /// Only joined after `is_finished`; never waits for encoding on the UI thread.
    pub fn result(self) -> Result<Outcome> {
        let outcome = self
            .task
            .join()
            .unwrap_or_else(|_| Err(Error::new(E_FAIL, "録画が予期せず中断されました")))?;
        // A window can close or resize while the discard confirmation is open.
        // Honor the user's choice even if the worker already finalized the clip.
        if matches!(self.control, Control::Discarding) {
            if let Outcome::Ready(clip) = outcome {
                clip.discard()?;
            }
            return Ok(Outcome::Discarded);
        }
        Ok(outcome)
    }
}

fn elapsed_slot(elapsed: Duration) -> u64 {
    (elapsed.as_nanos() * u128::from(FPS) / 1_000_000_000) as u64
}
fn sample_time(slot: u64) -> i64 {
    (u128::from(slot) * u128::from(TICKS_PER_SECOND) / u128::from(FPS)) as i64
}
fn deadline(start: Instant, slot: u64) -> Instant {
    let ns = (u128::from(slot) * 1_000_000_000).div_ceil(u128::from(FPS));
    start + Duration::from_nanos(ns as u64)
}

fn pending_stop(stop: &Receiver<StopRequest>) -> Option<StopRequest> {
    match stop.try_recv() {
        Ok(request) => Some(request),
        // If the UI goes away without a stop command, do not publish the recording.
        Err(TryRecvError::Disconnected) => Some(StopRequest::Discard),
        Err(TryRecvError::Empty) => None,
    }
}

fn record(target: Target, stop: &Receiver<StopRequest>, running: &AtomicBool) -> Result<Outcome> {
    if let Some(request) = pending_stop(stop) {
        return Ok(request.without_frames());
    }
    let _apartment = Apartment::new()?;
    let capture = Capture::new(target).map_err(|e| {
        Error::new(
            e.code(),
            format!("録画対象の画面取得を開始できません。\n{e}"),
        )
    })?;
    let (w, h) = capture.dimensions();
    let size = VideoSize::new(w, h)?;
    let encoder = Encoder::open(&std::env::temp_dir(), size).map_err(|e| {
        Error::new(
            e.code(),
            format!(
                "{} × {} px の H.264 / MP4 録画を開始できません。\n{e}",
                size.width, size.height
            ),
        )
    })?;
    if let Some(request) = pending_stop(stop) {
        encoder.discard()?;
        return Ok(request.without_frames());
    }
    let mut buffer = size.allocate_buffer()?;
    capture.start(true)?;
    let first_deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
    let mut pending: Option<(Instant, u64)> = None;
    let request = loop {
        if let Some(request) = pending_stop(stop) {
            break request;
        }
        if capture.ended() {
            match target {
                Target::Window(_) => break StopRequest::Finish(Instant::now()),
                Target::Screen(_) => return Err(Error::new(E_FAIL, DISPLAY_CHANGED)),
            }
        }
        let latest = capture.latest()?;
        let now = Instant::now();
        if let Some(frame) = &latest {
            if !capture.same_size(frame)? {
                // MP4 dimensions cannot change mid-stream. Keep what was already recorded.
                match target {
                    Target::Window(_) => break StopRequest::Finish(now),
                    Target::Screen(_) => return Err(Error::new(E_FAIL, DISPLAY_CHANGED)),
                }
            }
        }
        let next_poll = if latest.is_none() && pending.is_none() {
            if now >= first_deadline {
                return Err(Error::new(
                    E_FAIL,
                    "撮影対象から最初の録画フレームを取得できませんでした",
                ));
            }
            now + Duration::from_millis(10)
        } else {
            let (origin, slot) = if let Some((origin, last)) = pending {
                let slot = elapsed_slot(now.duration_since(origin)).max(last + 1);
                // Give the previous frame the entire gap if capture/encoding fell behind.
                encoder.write(
                    &buffer,
                    sample_time(last),
                    sample_time(slot) - sample_time(last),
                )?;
                (origin, slot)
            } else {
                (now, 0)
            };
            if let Some(frame) = latest {
                capture.read(&frame, |bytes, stride| {
                    nv12::convert(bytes, stride, w as usize, h as usize, size, &mut buffer);
                    Ok(())
                })?;
            }
            // Static desktop: use the last NV12 frame, not a shortened MP4 timeline.
            pending = Some((origin, slot));
            running.store(true, Ordering::Release);
            deadline(origin, slot + 1)
        };
        match stop.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
            Ok(request) => break request,
            Err(RecvTimeoutError::Disconnected) => break StopRequest::Discard,
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    drop(capture);
    finish_recording(encoder, request, pending, &buffer)
}

fn finish_recording(
    encoder: Encoder,
    request: StopRequest,
    pending: Option<(Instant, u64)>,
    buffer: &[u8],
) -> Result<Outcome> {
    let StopRequest::Finish(stop_time) = request else {
        encoder.discard()?;
        return Ok(Outcome::Discarded);
    };
    let Some((origin, slot)) = pending else {
        encoder.discard()?;
        return Ok(Outcome::NoFrames);
    };
    let end = elapsed_slot(stop_time.saturating_duration_since(origin)).max(slot + 1);
    encoder.write(
        buffer,
        sample_time(slot),
        sample_time(end) - sample_time(slot),
    )?;
    Ok(Outcome::Ready(encoder.finish()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discard_request_cannot_be_replaced_by_a_later_save() -> Result<()> {
        let (send, receive) = mpsc::channel::<StopRequest>();
        let mut job = Job {
            task: thread::spawn(move || Ok(receive.recv().unwrap().without_frames())),
            control: Control::Active(send),
            running: Arc::new(AtomicBool::new(true)),
        };
        job.discard();
        job.stop();
        assert!(matches!(job.phase(), Phase::Discarding));
        assert!(matches!(job.result()?, Outcome::Discarded));
        Ok(())
    }

    #[test]
    fn discard_wins_if_the_window_already_stopped_and_finalized() -> Result<()> {
        let dir = tempfile::tempdir().unwrap();
        let file = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        let clip = Clip::new(file);
        let (send, _receive) = mpsc::channel();
        let mut job = Job {
            task: thread::spawn(move || Ok(Outcome::Ready(clip))),
            control: Control::Active(send),
            running: Arc::new(AtomicBool::new(true)),
        };
        job.discard();
        assert!(matches!(job.result()?, Outcome::Discarded));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        Ok(())
    }

    #[test]
    #[ignore = "requires a Media Foundation H.264 encoder"]
    fn discarding_recording_removes_temp_without_publishing() -> Result<()> {
        let _apartment = Apartment::new()?;
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("do not publish.mp4");
        let size = VideoSize::new(128, 96)?;
        let frame = vec![128; size.nv12_len()];
        for existing_destination in [false, true] {
            let encoder = Encoder::open(dir.path(), size)?;
            encoder.write(&frame, 0, sample_time(1))?;
            if existing_destination {
                std::fs::write(&destination, b"keep this file").unwrap();
            }
            assert!(matches!(
                finish_recording(
                    encoder,
                    StopRequest::Discard,
                    Some((Instant::now(), 1)),
                    &frame
                )?,
                Outcome::Discarded
            ));
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                usize::from(existing_destination)
            );
            if existing_destination {
                assert_eq!(std::fs::read(&destination).unwrap(), b"keep this file");
            } else {
                assert!(!destination.exists());
            }
        }
        Ok(())
    }

    #[test]
    fn video_geometry_accepts_small_and_large_regions_and_pads_odd_edges() {
        for (width, height, padded) in [
            (1, 1, (2, 2)),
            (63, 32, (64, 32)),
            (1921, 1080, (1922, 1080)),
            (3840, 2160, (3840, 2160)),
            (2160, 3840, (2160, 3840)),
            (7680, 4320, (7680, 4320)),
        ] {
            let size = VideoSize::new(width, height).unwrap();
            assert_eq!((size.width, size.height), padded);
            assert_eq!(
                size.nv12_len(),
                padded.0 as usize * padded.1 as usize * 3 / 2
            );
        }
    }

    #[test]
    fn video_geometry_rejects_empty_or_unrepresentable_buffers() {
        assert!(VideoSize::new(0, 1080).is_err());
        assert!(VideoSize::new(1920, 0).is_err());
        assert!(VideoSize::new(u32::MAX, 1080).is_err());
        assert!(VideoSize::new(u32::MAX - 1, u32::MAX - 1).is_err());
        assert!(VideoSize::new(65_536, 65_536).is_err());
    }

    #[test]
    fn sample_times_keep_real_time_even_when_slots_are_skipped() {
        assert_eq!(sample_time(30), 10_000_000);
        assert_eq!(sample_time(10) - sample_time(7), 1_000_000);
        let start = Instant::now();
        for slot in 1..1000 {
            assert_eq!(
                elapsed_slot(deadline(start, slot).duration_since(start)),
                slot
            );
        }
    }
}
