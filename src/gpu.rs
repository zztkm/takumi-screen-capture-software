use crate::pixels::Pixels;
use std::{
    collections::HashMap,
    rc::{Rc, Weak},
};
use windows::Win32::{Graphics::Imaging::*, System::Com::*};
type ImageCache = Option<(Weak<Pixels>, ID2D1Bitmap)>;
use windows::{
    core::{w, Interface, Result},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
        },
    },
};
use windows_numerics::{Matrix3x2, Vector2};

pub type Point = (f32, f32);
#[derive(Clone, Copy, Default, Debug)]
pub struct Box2(pub f32, pub f32, pub f32, pub f32); // left, top, width, height, in DIPs
impl Box2 {
    pub fn hit(self, p: Point) -> bool {
        p.0 >= self.0 && p.0 < self.0 + self.2 && p.1 >= self.1 && p.1 < self.1 + self.3
    }
    fn rect(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.0,
            top: self.1,
            right: self.0 + self.2,
            bottom: self.1 + self.3,
        }
    }
}
fn color(c: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 255) as f32 / 255.,
        g: ((c >> 8) & 255) as f32 / 255.,
        b: (c & 255) as f32 / 255.,
        a: 1.,
    }
}
fn pt(p: Point) -> Vector2 {
    Vector2 { X: p.0, Y: p.1 }
}

pub struct Gpu {
    chain: IDXGISwapChain1,
    factory: ID2D1Factory,
    write: IDWriteFactory,
    target: Option<(ID2D1RenderTarget, ID2D1SolidColorBrush)>,
    formats: HashMap<(u16, bool), IDWriteTextFormat>,
    image: ImageCache,
    size: (u32, u32),
    pub driver: &'static str,
}
impl Gpu {
    pub unsafe fn new(hwnd: HWND) -> Result<Self> {
        let mut dev = None;
        let mut create = |ty| {
            D3D11CreateDevice(
                None,
                ty,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )
        };
        let driver = if create(D3D_DRIVER_TYPE_HARDWARE).is_ok() {
            "D3D11"
        } else {
            create(D3D_DRIVER_TYPE_WARP)?;
            "D3D11 · WARP"
        };
        let dev = dev.unwrap();
        let dx: IDXGIDevice = dev.cast()?;
        let factory: IDXGIFactory2 = dx.GetAdapter()?.GetParent()?;
        let chain = factory.CreateSwapChainForHwnd(
            &dev,
            hwnd,
            &DXGI_SWAP_CHAIN_DESC1 {
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            },
            None,
            None,
        )?;
        factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
        Ok(Self {
            chain,
            factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
            write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            target: None,
            formats: HashMap::new(),
            image: None,
            size: (0, 0),
            driver,
        })
    }
    pub unsafe fn begin(&mut self, w: u32, h: u32, dpi: f32) -> Result<Pen<'_>> {
        if self.size != (w, h) || self.target.is_none() {
            self.image = None;
            self.target = None;
            self.chain
                .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
            let surface: IDXGISurface = self.chain.GetBuffer(0)?;
            let rt = self.factory.CreateDxgiSurfaceRenderTarget(
                &surface,
                &D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    ..Default::default()
                },
            )?;
            let brush = rt.CreateSolidColorBrush(&color(0), None)?;
            self.target = Some((rt, brush));
            self.size = (w, h);
        }
        let (rt, b) = self.target.as_ref().unwrap();
        rt.SetDpi(dpi, dpi);
        rt.BeginDraw();
        let p = Pen {
            rt,
            b,
            write: &self.write,
            formats: &mut self.formats,
            image: &mut self.image,
        };
        p.transform(1., 0., 0.);
        Ok(p)
    }
    pub fn forget_bitmap(&mut self) {
        self.image = None;
    }
    pub unsafe fn end(&self) -> Result<()> {
        self.target.as_ref().unwrap().0.EndDraw(None, None)?;
        self.chain.Present(1, DXGI_PRESENT(0)).ok()
    }
}
pub struct Pen<'a> {
    rt: &'a ID2D1RenderTarget,
    b: &'a ID2D1SolidColorBrush,
    write: &'a IDWriteFactory,
    formats: &'a mut HashMap<(u16, bool), IDWriteTextFormat>,
    image: &'a mut ImageCache,
}
/// Render just the document at source resolution using the same drawing code as the editor.
pub fn offscreen(w: u32, h: u32, draw: impl FnOnce(&mut Pen) -> Result<()>) -> Result<Pixels> {
    unsafe {
        let len = Pixels::len_for(w, h)?;
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let dst = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let rt = factory.CreateWicBitmapRenderTarget(
            &dst,
            &D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                ..Default::default()
            },
        )?;
        let b = rt.CreateSolidColorBrush(&color(0), None)?;
        let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        rt.BeginDraw();
        let result = draw(&mut Pen {
            rt: &rt,
            b: &b,
            write: &write,
            formats: &mut HashMap::new(),
            image: &mut None,
        });
        rt.EndDraw(None, None)?;
        result?;
        drop(rt);
        let mut bytes = vec![0; len];
        dst.CopyPixels(std::ptr::null(), w * 4, &mut bytes)?;
        Ok(Pixels::new(w, h, bytes)?)
    }
}
impl Pen<'_> {
    pub fn bitmap(&mut self, src: &Rc<Pixels>) -> Result<()> {
        unsafe {
            let key = Rc::downgrade(src);
            if !self.image.as_ref().is_some_and(|(k, _)| k.ptr_eq(&key)) {
                let (w, h) = src.size();
                let bmp = self.rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    Some(src.bytes().as_ptr().cast()),
                    w * 4,
                    &D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_IGNORE,
                        },
                        dpiX: 96.,
                        dpiY: 96.,
                    },
                )?;
                *self.image = Some((key, bmp));
            }
            self.rt.DrawBitmap(
                &self.image.as_ref().unwrap().1,
                None,
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            Ok(())
        }
    }
    pub fn transform(&self, s: f32, x: f32, y: f32) {
        unsafe {
            self.rt.SetTransform(&Matrix3x2 {
                M11: s,
                M22: s,
                M31: x,
                M32: y,
                ..Default::default()
            })
        }
    }
    fn ink(&self, c: u32) -> &ID2D1SolidColorBrush {
        unsafe { self.b.SetColor(&color(c)) };
        self.b
    }
    pub fn fill(&self, r: Box2, c: u32) {
        unsafe { self.rt.FillRectangle(&r.rect(), self.ink(c)) }
    }
    pub fn round(&self, r: Box2, radius: f32, c: u32) {
        unsafe {
            self.rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: r.rect(),
                    radiusX: radius,
                    radiusY: radius,
                },
                self.ink(c),
            )
        }
    }
    pub fn line(&self, a: Point, b: Point, w: f32, c: u32) {
        unsafe { self.rt.DrawLine(pt(a), pt(b), self.ink(c), w, None) }
    }
    pub fn border(&self, r: Box2, w: f32, c: u32) {
        unsafe { self.rt.DrawRectangle(&r.rect(), self.ink(c), w, None) }
    }
    pub fn dot(&self, p: Point, r: f32, c: u32) {
        unsafe {
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(p),
                    radiusX: r,
                    radiusY: r,
                },
                self.ink(c),
            )
        }
    }
    pub fn clip(&self, r: Box2) {
        unsafe {
            self.rt
                .PushAxisAlignedClip(&r.rect(), D2D1_ANTIALIAS_MODE_ALIASED)
        }
    }
    pub fn unclip(&self) {
        unsafe { self.rt.PopAxisAlignedClip() }
    }
    pub fn text(&mut self, r: Box2, t: &str, size: u16, bold: bool, c: u32) -> Result<()> {
        unsafe {
            let fmt = match self.formats.entry((size, bold)) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let f = self.write.CreateTextFormat(
                        w!("Yu Gothic UI"),
                        None,
                        if bold {
                            DWRITE_FONT_WEIGHT_SEMI_BOLD
                        } else {
                            DWRITE_FONT_WEIGHT_NORMAL
                        },
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size as f32,
                        w!("ja-JP"),
                    )?;
                    f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                    f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                    e.insert(f)
                }
            };
            self.b.SetColor(&color(c));
            self.rt.DrawText(
                &t.encode_utf16().collect::<Vec<_>>(),
                &*fmt,
                &r.rect(),
                self.b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }
}
