//! Video-only, single-monitor recording. The worker owns the capture device and sink.
mod clip;
mod encoder;
mod nv12;

pub use self::clip::Clip;
use self::encoder::Encoder;
use std::{
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tscs::drag::CaptureRegion;
use windows::{
    core::{factory, Error, Interface, Result},
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::*,
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIDevice},
            Gdi::*,
        },
        System::WinRT::{
            Direct3D11::*, Graphics::Capture::*, RoInitialize, RoUninitialize,
            RO_INIT_MULTITHREADED,
        },
    },
};

const FPS: u32 = 30;
const TICKS_PER_SECOND: u64 = 10_000_000;
const FRAME_BUFFERS: i32 = 3;
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const DISPLAY_CHANGED: &str = "録画対象のモニターが変更または切断されました";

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

fn mapped_frame_len(width: usize, height: usize, stride: usize) -> Option<usize> {
    let row_bytes = width.checked_mul(4)?;
    if row_bytes > stride {
        return None;
    }
    height
        .checked_sub(1)?
        .checked_mul(stride)?
        .checked_add(row_bytes)
        .filter(|&len| len <= isize::MAX as usize)
}

struct Apartment;
impl Apartment {
    fn new() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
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
    pub fn start(monitor: RECT, region: CaptureRegion) -> Result<Self> {
        let r = region.into_region();
        let size = VideoSize::new(r.w, r.h)?;
        let crop = D3D11_BOX {
            left: r.x,
            top: r.y,
            front: 0,
            right: r.x + r.w,
            bottom: r.y + r.h,
            back: 1,
        };
        let (stop, stop_rx) = mpsc::channel();
        let running = Arc::new(AtomicBool::new(false));
        let ready = running.clone();
        let task = thread::Builder::new()
            .name("tscs-recording".into())
            .spawn(move || record(monitor, crop, size, &stop_rx, &ready))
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
        self.task
            .join()
            .unwrap_or_else(|_| Err(Error::new(E_FAIL, "録画が予期せず中断されました")))
    }
}

struct Capture {
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    closed: Arc<AtomicBool>,
    token: i64,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    size: SizeInt32,
    crop: D3D11_BOX,
}
impl Capture {
    fn new(monitor: RECT, crop: D3D11_BOX) -> Result<Self> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(Error::new(
                E_FAIL,
                "この環境では Windows Graphics Capture を利用できません",
            ));
        }
        unsafe {
            let handle = MonitorFromRect(&monitor, MONITOR_DEFAULTTONULL);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if handle.is_invalid()
                || !GetMonitorInfoW(handle, &mut info).as_bool()
                || info.rcMonitor != monitor
            {
                return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
            }
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                    .CreateForMonitor(handle)?;
            let size = item.Size()?;
            if size.Width != monitor.right - monitor.left
                || size.Height != monitor.bottom - monitor.top
            {
                return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
            }
            let mut device = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device = device.ok_or_else(|| Error::from_hresult(E_POINTER))?;
            let context = device.GetImmediateContext()?;
            // The free-threaded frame pool can use the device from an internal worker as well.
            let multithread = context
                .cast::<ID3D11Multithread>()
                .or_else(|_| device.cast())?;
            let _ = multithread.SetMultithreadProtected(true);
            let dxgi = device.cast::<IDXGIDevice>()?;
            let winrt_device: IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let mut staging = None;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: crop.right - crop.left,
                    Height: crop.bottom - crop.top,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut staging),
            )?;
            let staging = staging.ok_or_else(|| Error::from_hresult(E_POINTER))?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                FRAME_BUFFERS,
                size,
            )?;
            let session = pool.CreateCaptureSession(&item)?;
            let closed = Arc::new(AtomicBool::new(false));
            let flag = closed.clone();
            let token = item.Closed(&TypedEventHandler::new(move |_, _| {
                flag.store(true, Ordering::Release);
                Ok(())
            }))?;
            Ok(Self {
                item,
                pool,
                session,
                closed,
                token,
                context,
                staging,
                size,
                crop,
            })
        }
    }

    fn latest(&self) -> Result<Option<Direct3D11CaptureFrame>> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
        }
        let mut newest = None;
        // The projection rejects a null interface. Here S_OK + null means no new frame.
        // Drain at most the fixed pool depth; a producer cannot starve the stop check.
        for _ in 0..FRAME_BUFFERS {
            let mut raw = ptr::null_mut();
            unsafe {
                (Interface::vtable(&self.pool).TryGetNextFrame)(self.pool.as_raw(), &mut raw)
                    .ok()?;
                if raw.is_null() {
                    break;
                }
                let frame = Direct3D11CaptureFrame::from_raw(raw);
                if let Some(old) = newest.replace(frame) {
                    let _ = Direct3D11CaptureFrame::Close(&old);
                }
            }
        }
        Ok(newest)
    }

    fn read(
        &self,
        frame: &Direct3D11CaptureFrame,
        size: VideoSize,
        output: &mut [u8],
    ) -> Result<()> {
        let sz = frame.ContentSize()?;
        if sz.Width != self.size.Width || sz.Height != self.size.Height {
            return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
        }
        let surface = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?;
        unsafe {
            let src: ID3D11Texture2D = surface.GetInterface()?;
            // Only the selected region is read back to CPU memory. Any NV12 padding is synthetic black.
            self.context.CopySubresourceRegion(
                &self.staging,
                0,
                0,
                0,
                0,
                &src,
                0,
                Some(&self.crop),
            );
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let (w, h) = (
                (self.crop.right - self.crop.left) as usize,
                (self.crop.bottom - self.crop.top) as usize,
            );
            let stride = map.RowPitch as usize;
            let len = mapped_frame_len(w, h, stride).filter(|_| !map.pData.is_null());
            let result = if let Some(len) = len {
                // For a mapped 2D resource, RowPitch is the distance between rows. Don't read trailing padding.
                let bytes = std::slice::from_raw_parts(map.pData.cast::<u8>(), len);
                nv12::convert(bytes, stride, w, h, size, output);
                Ok(())
            } else {
                Err(Error::new(E_FAIL, "録画フレームの読み取りに失敗しました"))
            };
            self.context.Unmap(&self.staging, 0);
            result
        }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.item.RemoveClosed(self.token);
        let _ = self.session.Close();
        let _ = self.pool.Close();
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

fn record(
    monitor: RECT,
    crop: D3D11_BOX,
    size: VideoSize,
    stop: &Receiver<StopRequest>,
    running: &AtomicBool,
) -> Result<Outcome> {
    if let Some(request) = pending_stop(stop) {
        return Ok(request.without_frames());
    }
    let _apartment = Apartment::new()?;
    let capture = Capture::new(monitor, crop).map_err(|e| {
        Error::new(
            e.code(),
            format!(
                "{} × {} px の画面取得を開始できません。\n{e}",
                crop.right - crop.left,
                crop.bottom - crop.top
            ),
        )
    })?;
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
    capture.session.StartCapture()?;
    let first_deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
    let mut pending: Option<(Instant, u64)> = None;
    let request = loop {
        if let Some(request) = pending_stop(stop) {
            break request;
        }
        let latest = capture.latest()?;
        let now = Instant::now();
        let next_poll = if latest.is_none() && pending.is_none() {
            if now >= first_deadline {
                return Err(Error::new(
                    E_FAIL,
                    "モニターから最初の録画フレームを取得できませんでした",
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
                let result = capture.read(&frame, size, &mut buffer);
                let _ = frame.Close();
                result?;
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
    fn mapped_frame_length_does_not_include_trailing_padding_or_overflow() {
        assert_eq!(mapped_frame_len(4, 3, 32), Some(80));
        assert_eq!(mapped_frame_len(4, 3, 15), None);
        assert_eq!(mapped_frame_len(4, 0, 32), None);
        assert_eq!(mapped_frame_len(usize::MAX, 1, usize::MAX), None);
        assert_eq!(mapped_frame_len(4, 2, isize::MAX as usize), None);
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
