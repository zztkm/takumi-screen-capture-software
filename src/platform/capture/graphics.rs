//! Shared Windows Graphics Capture source for window stills and MP4 recording.
use super::{dimensions, window::WINDOW_ENDED, Target, Window, DISPLAY_CHANGED};
use crate::pixels::{Pixels, Region};
use std::{
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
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
        },
        System::WinRT::{
            Direct3D11::*, Graphics::Capture::*, RoInitialize, RoUninitialize,
            RO_INIT_MULTITHREADED,
        },
    },
};

const FRAME_BUFFERS: i32 = 3;
pub const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
const WINDOW_RESIZED: &str = "撮影対象のウィンドウのサイズが変わりました";

pub struct Apartment;
impl Apartment {
    pub fn new() -> Result<Self> {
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

pub struct Frame(Direct3D11CaptureFrame);
impl Drop for Frame {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

pub struct Capture {
    target: Target,
    item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    closed: Arc<AtomicBool>,
    token: i64,
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    size: SizeInt32,
    region: Region,
}
impl Capture {
    pub fn new(target: Target) -> Result<Self> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(Error::new(
                E_FAIL,
                "この環境では Windows Graphics Capture を利用できません",
            ));
        }
        unsafe {
            let factory = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = match target {
                Target::Screen(area) => factory.CreateForMonitor(area.monitor()?)?,
                Target::Window(window) if window.available() => {
                    factory.CreateForWindow(window.hwnd())?
                }
                Target::Window(_) => return Err(Error::new(E_FAIL, WINDOW_ENDED)),
            };
            let size = item.Size()?;
            let region = source_region(target, size)?;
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
            // The free-threaded frame pool also uses the device on an internal worker.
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
                    Width: region.w,
                    Height: region.h,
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
                target,
                item,
                pool,
                session,
                closed,
                token,
                context,
                staging,
                size,
                region,
            })
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.region.w, self.region.h)
    }

    pub fn start(&self, include_cursor: bool) -> Result<()> {
        // Older Windows versions don't support setting the cursor preference.
        if !include_cursor {
            let _ = self.session.SetIsCursorCaptureEnabled(false);
        }
        self.session.StartCapture()
    }

    pub fn ended(&self) -> bool {
        self.closed.load(Ordering::Acquire)
            || matches!(self.target, Target::Window(window) if !window.available())
    }

    pub fn latest(&self) -> Result<Option<Frame>> {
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
                newest = Some(Frame(Direct3D11CaptureFrame::from_raw(raw)));
            }
        }
        Ok(newest)
    }

    pub fn same_size(&self, frame: &Frame) -> Result<bool> {
        Ok(frame.0.ContentSize()? == self.size)
    }

    pub fn read<T>(
        &self,
        frame: &Frame,
        read: impl FnOnce(&[u8], usize) -> Result<T>,
    ) -> Result<T> {
        if !self.same_size(frame)? {
            let message = match self.target {
                Target::Screen(_) => DISPLAY_CHANGED,
                Target::Window(_) => WINDOW_RESIZED,
            };
            return Err(Error::new(E_FAIL, message));
        }
        let r = self.region;
        let crop = D3D11_BOX {
            left: r.x,
            top: r.y,
            front: 0,
            right: r.x + r.w,
            bottom: r.y + r.h,
            back: 1,
        };
        let surface = frame.0.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?;
        unsafe {
            let src: ID3D11Texture2D = surface.GetInterface()?;
            self.context
                .CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &src, 0, Some(&crop));
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let stride = map.RowPitch as usize;
            let len = mapped_frame_len(r.w as usize, r.h as usize, stride)
                .filter(|_| !map.pData.is_null());
            let result = if let Some(len) = len {
                // RowPitch is the distance between rows; the last row needs no trailing padding.
                let bytes = std::slice::from_raw_parts(map.pData.cast::<u8>(), len);
                read(bytes, stride)
            } else {
                Err(Error::new(E_FAIL, "撮影フレームの読み取りに失敗しました"))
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

fn source_region(target: Target, size: SizeInt32) -> Result<Region> {
    match target {
        Target::Screen(area) => {
            let (w, h) = dimensions(area.bounds)?;
            let r = area.region;
            if (size.Width, size.Height) != (w as i32, h as i32) {
                return Err(Error::new(E_FAIL, DISPLAY_CHANGED));
            }
            if r.x + r.w > w || r.y + r.h > h {
                return Err(Error::new(E_INVALIDARG, "撮影範囲がモニターの外です"));
            }
            Ok(r)
        }
        Target::Window(_) if size.Width > 0 && size.Height > 0 => Ok(Region {
            x: 0,
            y: 0,
            w: size.Width as u32,
            h: size.Height as u32,
        }),
        Target::Window(_) => Err(Error::new(
            E_INVALIDARG,
            "ウィンドウのサイズが対応範囲外です",
        )),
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

pub fn grab_window(window: Window) -> Result<Pixels> {
    let _apartment = Apartment::new()?;
    let capture = Capture::new(Target::Window(window))?;
    let (w, h) = capture.dimensions();
    let len = Pixels::len_for(w, h)?;
    capture.start(false)?;
    let deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
    loop {
        if capture.ended() {
            return Err(Error::new(E_FAIL, WINDOW_ENDED));
        }
        if let Some(frame) = capture.latest()? {
            return capture.read(&frame, |bytes, stride| {
                let mut pixels = Vec::with_capacity(len);
                let row = w as usize * 4;
                for chunk in bytes.chunks(stride) {
                    pixels.extend_from_slice(&chunk[..row]);
                }
                Ok(Pixels::new(w, h, pixels)?)
            });
        }
        if Instant::now() >= deadline {
            return Err(Error::new(E_FAIL, "ウィンドウの画像を取得できませんでした"));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_source_keeps_rectangular_crop_and_rejects_size_changes() -> Result<()> {
        use super::super::ScreenArea;
        use tscs::drag::Drag;

        let monitor = RECT {
            left: -1600,
            top: 0,
            right: 0,
            bottom: 900,
        };
        let mut drag = Drag::new(1600, 900);
        drag.begin((51, 61));
        let committed = drag
            .finish_with_capture(Some((120, 150)), || Ok::<_, Error>(()), || Ok(()), Ok)?
            .unwrap();
        let target = Target::Screen(ScreenArea::rectangle(monitor, committed));
        assert_eq!(
            source_region(
                target,
                SizeInt32 {
                    Width: 1600,
                    Height: 900
                }
            )?,
            Region {
                x: 51,
                y: 61,
                w: 69,
                h: 89
            }
        );
        assert!(source_region(
            target,
            SizeInt32 {
                Width: 1920,
                Height: 1080
            }
        )
        .is_err());
        Ok(())
    }

    #[test]
    fn mapped_frame_length_does_not_include_trailing_padding_or_overflow() {
        assert_eq!(mapped_frame_len(4, 3, 32), Some(80));
        assert_eq!(mapped_frame_len(4, 3, 15), None);
        assert_eq!(mapped_frame_len(4, 0, 32), None);
        assert_eq!(mapped_frame_len(usize::MAX, 1, usize::MAX), None);
        assert_eq!(mapped_frame_len(4, 2, isize::MAX as usize), None);
    }
}
