//! Pictures: icons, image files read with WIC, screen grabs and the blurred glass baked from them, and PNGs written.

use super::*;

impl Gfx {
    /// Writes opaque premultiplied BGRA pixels (`w`×`h`) to a PNG file.
    pub fn save_png(&self, path: &str, w: u32, h: u32, px: &[u32]) -> Result<()> {
        use windows::Win32::Graphics::Imaging::{GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, WICBitmapEncoderNoCache};
        // SAFETY: a stream, an encoder and one frame, all owned by this call; `px` outlives WritePixels.
        unsafe {
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path), 0x4000_0000)?; // GENERIC_WRITE
            let enc = self.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut props) = (None, None);
            enc.CreateNewFrame(&mut frame, &mut props)?;
            let frame = frame.ok_or_else(windows::core::Error::empty)?;
            frame.Initialize(props.as_ref())?;
            frame.SetSize(w, h)?;
            let mut fmt = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut fmt)?;
            let bytes = std::slice::from_raw_parts(px.as_ptr().cast::<u8>(), px.len() * 4);
            frame.WritePixels(h, w * 4, bytes)?;
            frame.Commit()?;
            enc.Commit()
        }
    }
}

impl Canvas<'_> {
    /// Applies the icons retired since this device last looked.
    fn sync_retired(&mut self) {
        let dev = self.dev();
        let log = RETIRED.lock().unwrap();
        let latest = log.last().map_or(0, |e| e.0);
        if dev.retired == latest {
            return;
        }
        if log.first().is_some_and(|e| e.0 > dev.retired + 1) {
            dev.icons.clear(); // the log was trimmed past what this device saw
            dev.shadows.clear();
        }
        let seen = dev.retired;
        for &(_, h) in log.iter().filter(|e| e.0 > seen) {
            drop_icon(dev, h);
        }
        dev.retired = latest;
    }

    fn bitmap_of(&mut self, icon: HICON) -> Option<ID2D1Bitmap> {
        self.sync_retired();
        let key = icon.0 as usize;
        if let Some(b) = self.dev().icons.get(&key) {
            return Some(b.clone());
        }
        let b = self.icon_bitmap(icon)?;
        self.dev().icons.insert(key, b.clone());
        Some(b)
    }

    /// Draws a Windows icon into `r` with high-quality scaling. Bitmaps are cached per `HICON` until [`Canvas::forget_icon`].
    pub fn hicon(&mut self, icon: HICON, r: Rect, opacity: f32) {
        if icon.is_invalid() {
            return;
        }
        let Some(bmp) = self.bitmap_of(icon) else { return };
        let ctx = self.dev().cur.clone();
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe {
            ctx.DrawBitmap(&bmp, Some(&r.d2d()), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        }
    }

    /// Draw a window snapshot with cover fitting and rounded corners.
    pub fn hicon_cover(&mut self, icon: HICON, r: Rect, radius: f32) {
        use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BRUSH_PROPERTIES};
        if icon.is_invalid() { return; }
        let Some(bmp) = self.bitmap_of(icon) else { return };
        // SAFETY: the bitmap belongs to this render target and is used inside BeginDraw/EndDraw.
        unsafe {
            let size = bmp.GetSize();
            if size.width <= 0.0 || size.height <= 0.0 { return; }
            let k = (r.w / size.width).max(r.h / size.height);
            let props = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
            let brush = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::scale(k, k) * Matrix3x2::translation(r.cx() - size.width * k / 2.0, r.cy() - size.height * k / 2.0) };
            let rt = self.rt();
            if let Ok(b) = rt.CreateBitmapBrush(&bmp, Some(&props), Some(&brush)) {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b);
            }
        }
    }

    /// CSS `filter: drop-shadow(0 <dy>px <blur>px <c>)` of an icon: its own silhouette, blurred. Cached per icon and size.
    pub fn icon_shadow(&mut self, icon: HICON, r: Rect, dy: f32, blur: f32, c: Rgba) {
        if icon.is_invalid() || c.a <= 0.0 || r.w <= 0.0 {
            return;
        }
        self.sync_retired();
        let (sigma, k) = (blur / 2.0, icon.0 as usize);
        let pad = (sigma * 3.0).ceil();
        let key = [k as u32, (k >> 32) as u32, r.w.to_bits(), sigma.to_bits(), c.a.to_bits(), 1];
        let cached = self.dev().shadows.get(&key).cloned();
        let bmp = match cached {
            Some((b, _)) => b,
            None => {
                let Some(src) = self.bitmap_of(icon) else { return };
                let Some(b) = self.shadow_of(r.w, r.h, sigma, pad, c, |t| {
                    let ctx = t.cast::<ID2D1DeviceContext>().ok()?;
                    let dst = Rect::new(pad, pad, r.w, r.h);
                    // SAFETY: drawing into the off-screen target between its BeginDraw and EndDraw.
                    unsafe { ctx.DrawBitmap(&src, Some(&dst.d2d()), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
                    Some(())
                }) else {
                    return;
                };
                super::keep_shadow(self.dev(), key, &b, pad);
                b
            }
        };
        let ctx = self.dev().cur.clone();
        let dst = Rect::new(r.x - pad, r.y - pad + dy, r.w + 2.0 * pad, r.h + 2.0 * pad);
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe { ctx.DrawBitmap(&bmp, Some(&dst.d2d()), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
    }

    /// Drops the cached bitmap and shadow of an icon that is about to be destroyed.
    pub fn forget_icon(&mut self, icon: HICON) {
        drop_icon(self.dev(), icon.0 as usize);
    }

    fn icon_bitmap(&mut self, icon: HICON) -> Option<ID2D1Bitmap> {
        let rt = self.own();
        // SAFETY: WIC reads the icon's pixels; the converter yields premultiplied BGRA for D2D.
        unsafe {
            let src = self.g.wic.CreateBitmapFromHICON(icon).ok()?;
            let conv = self.g.wic.CreateFormatConverter().ok()?;
            conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)
                .ok()?;
            rt.CreateBitmapFromWicBitmap(&conv, None).ok()
        }
    }

    /// Bakes what is on the screen behind a panel: `px` (`w`×`h` device pixels, opaque) blurred with a Gaussian of
    /// `sigma` DIPs (CSS `blur(r)`: `r` is the standard deviation) and saturated by `saturate` (CSS `saturate(k)`).
    pub fn glass(&mut self, px: &[u32], w: i32, h: i32, sigma: f32, saturate: f32) -> Option<Picture> {
        // Light glass over a dark desktop: a light tint at the design's alpha over the blurred picture comes out muddy grey.
        // Like the light acrylic of Windows, the blurred picture is first lifted towards white, so the glass reads frosted
        // and still lets the colours through.
        self.bake_blur(px, w, h, sigma, saturate, if winrust_common::style::light() { 0.5 } else { 0.0 })
    }

    fn bake_blur(&mut self, px: &[u32], w: i32, h: i32, sigma: f32, saturate: f32, lift: f32) -> Option<Picture> {
        if w <= 0 || h <= 0 || px.len() < (w * h) as usize {
            return None;
        }
        let (rt, ctx, s) = (self.own(), self.dev().ctx.clone(), self.g.scale);
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0 * s,
            dpiY: 96.0 * s,
        };
        let size = D2D_SIZE_F { width: w as f32 / s, height: h as f32 / s };
        // SAFETY: the pixels are read once by CreateBitmap; the effects and the baked target live within this call.
        unsafe {
            let src = rt.CreateBitmap(D2D_SIZE_U { width: w as u32, height: h as u32 }, Some(px.as_ptr().cast()), (w * 4) as u32, &props).ok()?;
            let blur = ctx.CreateEffect(&CLSID_D2D1GaussianBlur).ok()?;
            blur.SetInput(0, &src, true);
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes()).ok()?;
            let mut out: ID2D1Image = blur.GetOutput().ok()?;
            if (saturate - 1.0).abs() > 1e-3 {
                // CSS saturate(s); the rows are the input channels (D2D multiplies a row vector)
                let (a, b, c) = (0.213, 0.715, 0.072);
                let m = [
                    a + (1.0 - a) * saturate, a - a * saturate, a - a * saturate, 0.0,
                    b - b * saturate, b + (1.0 - b) * saturate, b - b * saturate, 0.0,
                    c - c * saturate, c - c * saturate, c + (1.0 - c) * saturate, 0.0,
                    0.0, 0.0, 0.0, 1.0,
                    0.0, 0.0, 0.0, 0.0,
                ];
                let bytes: Vec<u8> = m.iter().flat_map(|v: &f32| v.to_le_bytes()).collect();
                let cm = ctx.CreateEffect(&CLSID_D2D1ColorMatrix).ok()?;
                cm.SetInput(0, &out, true);
                cm.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &bytes).ok()?;
                out = cm.GetOutput().ok()?;
            }
            if lift > 0.0 {
                let k = 1.0 - lift;
                let m = [k, 0.0, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, 0.0, 1.0, lift, lift, lift, 0.0];
                let bytes: Vec<u8> = m.iter().flat_map(|v: &f32| v.to_le_bytes()).collect();
                let cm = ctx.CreateEffect(&CLSID_D2D1ColorMatrix).ok()?;
                cm.SetInput(0, &out, true);
                cm.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &bytes).ok()?;
                out = cm.GetOutput().ok()?;
            }
            let baked = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            let bctx = baked.cast::<ID2D1DeviceContext>().ok()?;
            bctx.BeginDraw();
            bctx.Clear(Some(&Rgba::TRANSPARENT.d2d()));
            bctx.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            bctx.EndDraw(None, None).ok()?;
            Some(Picture { bmp: baked.GetBitmap().ok()?, epoch: self.dev().epoch, w: size.width, h: size.height })
        }
    }

    /// A screen grab (`w`×`h` device pixels, opaque) as a picture that [`Canvas::picture`] draws pixel for pixel; no blur.
    pub fn pixels(&mut self, px: &[u32], w: i32, h: i32) -> Option<Picture> {
        if w <= 0 || h <= 0 || px.len() < (w * h) as usize {
            return None;
        }
        let (rt, s) = (self.own(), self.g.scale);
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0 * s,
            dpiY: 96.0 * s,
        };
        // SAFETY: the pixels are read once by CreateBitmap.
        let bmp = unsafe { rt.CreateBitmap(D2D_SIZE_U { width: w as u32, height: h as u32 }, Some(px.as_ptr().cast()), (w * 4) as u32, &props).ok()? };
        Some(Picture { bmp, epoch: self.dev().epoch, w: w as f32 / s, h: h as f32 / s })
    }

    /// A texture that another Direct3D 11 device made (`D3D11_RESOURCE_MISC_SHARED`, premultiplied BGRA, bound as a shader resource)
    /// and shared by its handle, as a picture that [`Canvas::picture_in`] draws: the decoder's frames, without a copy through the CPU.
    /// The other device must be on this one's adapter (`adapter_luid`) and must have flushed what it wrote. The picture shows the
    /// texture itself, so a frame written into it later shows at the next draw; one made per handle is kept and drawn again. `None`
    /// for a handle that does not open, a texture of another size or format, or a software device.
    pub fn shared_picture(&mut self, handle: isize, w: u32, h: u32) -> Option<Picture> {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
        use windows::Win32::Graphics::Dxgi::IDXGISurface;
        if handle == 0 || w == 0 || h == 0 {
            return None;
        }
        let (ctx, s, d3d) = (self.dev().ctx.clone(), self.g.scale, current_dev()?.d3d.clone());
        // SAFETY: the handle is the other device's; a bad one is refused by OpenSharedResource. The bitmap holds the surface.
        unsafe {
            let mut opened: Option<ID3D11Texture2D> = None;
            d3d.OpenSharedResource(HANDLE(handle as *mut _), &mut opened).ok()?;
            let tex = opened?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            if (desc.Width, desc.Height, desc.Format) != (w, h, DXGI_FORMAT_B8G8R8A8_UNORM) {
                return None;
            }
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * s,
                dpiY: 96.0 * s,
                ..Default::default()
            };
            let bmp = ctx.CreateBitmapFromDxgiSurface(&tex.cast::<IDXGISurface>().ok()?, Some(&props)).ok()?;
            Some(Picture { bmp: bmp.cast().ok()?, epoch: self.dev().epoch, w: w as f32 / s, h: h as f32 / s })
        }
    }

    /// Whether `p` was made on the device in use now (after a lost device it draws nothing and must be made again).
    pub fn is_current(&mut self, p: &Picture) -> bool {
        p.epoch == self.dev().epoch
    }

    /// An image file (JPEG, PNG, ...) scaled to cover `w` × `h` DIPs, as a picture to draw with [`Canvas::picture`]; it is
    /// centred, so what sticks out of the box is cut by the caller (`CSS object-fit: cover`). `None` if it cannot be read.
    pub fn image(&mut self, path: &str, w: f32, h: f32) -> Option<Picture> {
        use windows::Win32::Graphics::Imaging::{WICBitmapInterpolationModeFant, WICDecodeMetadataCacheOnDemand};
        let (rt, s) = (self.own(), self.g.scale);
        // SAFETY: WIC decodes and scales into a bitmap that the converter hands to D2D; every object is local to this call.
        unsafe {
            let dec = self.g.wic.CreateDecoderFromFilename(&HSTRING::from(path), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
            let frame = dec.GetFrame(0).ok()?;
            let (mut iw, mut ih) = (0u32, 0u32);
            frame.GetSize(&mut iw, &mut ih).ok()?;
            if iw == 0 || ih == 0 {
                return None;
            }
            let k = ((w * s) / iw as f32).max((h * s) / ih as f32);
            let (pw, ph) = (((iw as f32 * k).ceil() as u32).max(1), ((ih as f32 * k).ceil() as u32).max(1));
            let scaler = self.g.wic.CreateBitmapScaler().ok()?;
            scaler.Initialize(&frame, pw, ph, WICBitmapInterpolationModeFant).ok()?;
            let conv = self.g.wic.CreateFormatConverter().ok()?;
            conv.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
            // its pixels are the screen's: at the file's own 96 DPI a brush would draw it `s` times too big
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * s,
                dpiY: 96.0 * s,
            };
            let bmp = rt.CreateBitmapFromWicBitmap(&conv, Some(&props)).ok()?;
            Some(Picture { bmp, epoch: self.dev().epoch, w: pw as f32 / s, h: ph as f32 / s })
        }
    }

    /// The picture was made on a device that has been lost since: it is not drawn, and must be made again.
    pub fn picture_stale(&mut self, p: &Picture) -> bool {
        p.epoch != self.dev().epoch
    }

    /// Draws a baked picture with its top left corner at `(x, y)`, pixel for pixel.
    pub fn picture(&mut self, p: &Picture, x: f32, y: f32) {
        if p.epoch != self.dev().epoch {
            return;
        }
        let ctx = self.dev().cur.clone();
        let dst = Rect::new(x, y, p.w, p.h);
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe { ctx.DrawBitmap(&p.bmp, Some(&dst.d2d()), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None) };
    }

    /// A picture from [`Canvas::image`] (made for a box of `r`'s size) filling the rounded rectangle `r`, centred and cut to it, at
    /// `opacity`: CSS `object-fit: cover` with a `border-radius`. It goes through a brush, so it follows an enclosing transform.
    pub fn picture_cover(&mut self, p: &Picture, r: Rect, radius: f32, opacity: f32) {
        use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BRUSH_PROPERTIES};
        if p.epoch != self.dev().epoch {
            return;
        }
        let rt = self.rt();
        let props = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
        let brush = D2D1_BRUSH_PROPERTIES { opacity, transform: Matrix3x2::translation(r.cx() - p.w / 2.0, r.cy() - p.h / 2.0) };
        // SAFETY: the brush is made and used inside BeginDraw/EndDraw, on the target the picture was made on.
        unsafe {
            if let Ok(b) = rt.CreateBitmapBrush(&p.bmp, Some(&props), Some(&brush)) {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b);
            }
        }
    }

    /// Like [`Canvas::picture_cover`], with the picture's own place in the box: `v` is the CSS `object-position` y (0 top, 1 bottom).
    pub fn picture_cover_at(&mut self, p: &Picture, r: Rect, radius: f32, opacity: f32, v: f32) {
        use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BRUSH_PROPERTIES};
        if p.epoch != self.dev().epoch {
            return; // made on a device that was lost since, as in `picture_cover`
        }
        let rt = self.rt();
        let props = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
        let brush = D2D1_BRUSH_PROPERTIES { opacity, transform: Matrix3x2::translation(r.cx() - p.w / 2.0, r.y - (p.h - r.h) * v) };
        // SAFETY: the brush is made and used inside BeginDraw/EndDraw, on the target the picture was made on.
        unsafe {
            if let Ok(b) = rt.CreateBitmapBrush(&p.bmp, Some(&props), Some(&brush)) {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b);
            }
        }
    }
}

/// How [`Canvas::picture_in`] samples the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    /// Pixels stay square (a picture shown at 300 %).
    Nearest,
    Linear,
    /// Direct2D's high-quality cubic: filters properly when the picture is drawn smaller than it is (a 24 MP photo at fit size).
    Smooth,
}

impl Canvas<'_> {
    /// Draws the whole picture into `dst` (DIPs), turned by `turn` degrees about the middle of `dst`, at `opacity`.
    pub fn picture_in(&mut self, p: &Picture, dst: Rect, turn: f32, opacity: f32, how: Sample) {
        use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR};
        if p.epoch != self.dev().epoch || dst.w <= 0.0 || dst.h <= 0.0 {
            return;
        }
        let mode = match how {
            Sample::Nearest => D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            Sample::Linear => D2D1_INTERPOLATION_MODE_LINEAR,
            Sample::Smooth => D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        };
        let ctx = self.dev().cur.clone();
        let cur = self.world();
        // SAFETY: drawing inside BeginDraw/EndDraw; the transform is restored.
        unsafe {
            if turn != 0.0 {
                ctx.SetTransform(&(Matrix3x2::translation(-dst.cx(), -dst.cy()) * Matrix3x2::rotation(turn) * Matrix3x2::translation(dst.cx(), dst.cy()) * cur));
            }
            ctx.DrawBitmap(&p.bmp, Some(&dst.d2d()), opacity, mode, None, None);
            if turn != 0.0 {
                ctx.SetTransform(&cur);
            }
        }
    }

    /// Like [`Canvas::glass`], without the lift towards white in light mode: a small picture (`w`×`h` device pixels) blurred with a
    /// Gaussian of `sigma` DIPs of the picture and saturated by `saturate`: the ambient light behind a photo.
    pub fn blurred(&mut self, px: &[u32], w: i32, h: i32, sigma: f32, saturate: f32) -> Option<Picture> {
        self.bake_blur(px, w, h, sigma, saturate, 0.0)
    }
}
