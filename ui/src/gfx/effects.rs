//! Effects on what is drawn: shadows, erasing, clips, group opacity, masks and transforms.

use super::*;

/// CSS `transform: translate(dx, dy) scale(k)` around `(cx, cy)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xf {
    pub cx: f32,
    pub cy: f32,
    pub k: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Xf {
    pub const NONE: Xf = Xf { cx: 0.0, cy: 0.0, k: 1.0, dx: 0.0, dy: 0.0 };

    fn matrix(self) -> Matrix3x2 {
        Matrix3x2::translation(-self.cx, -self.cy) * Matrix3x2::scale(self.k, self.k) * Matrix3x2::translation(self.cx + self.dx, self.cy + self.dy)
    }
}

impl Canvas<'_> {
    /// CSS `box-shadow: 0 <dy>px <blur>px <c>` under a rounded rectangle. The blurred shape is cached per size.
    pub fn shadow(&mut self, r: Rect, radius: f32, dy: f32, blur: f32, c: Rgba) {
        let c = c.themed(); // the cache below is keyed by the colour that is drawn
        if c.a <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let sigma = blur / 2.0; // CSS: the blur radius is twice the Gaussian's standard deviation
        let pad = (sigma * 3.0).ceil();
        // A box big enough has the same shadow at any size: four corners as they are, edges and middle stretched. So one small
        // shadow per look, cut in nine, serves every size an animation passes through: no new bitmap and no new blur each
        // frame (those piled up in the device's memory while a panel's height moved).
        let k = pad + radius + pad; // a corner: the blur outside the edge, the rounding, the blur inside
        let dst = Rect::new(r.x - pad, r.y - pad + dy, r.w + 2.0 * pad, r.h + 2.0 * pad);
        if dst.w >= 2.0 * k + 2.0 && dst.h >= 2.0 * k + 2.0 {
            let t = 2.0 * (radius + pad) + 2.0; // the small box: its middle two DIPs are edge only
            let key = [t.to_bits(), t.to_bits(), radius.to_bits(), sigma.to_bits(), c.a.to_bits(), (c.r + c.g * 2.0 + c.b * 4.0).to_bits()];
            let bmp = match self.dev().shadows.get(&key).cloned() {
                Some((b, _)) => b,
                None => {
                    let Some(b) = self.shadow_bitmap(t, t, radius, sigma, pad, c) else { return };
                    super::keep_shadow(self.dev(), key, &b, pad);
                    b
                }
            };
            let s = self.g.scale;
            let snap = |v: f32| (v * s).round() / s; // the pieces meet on whole pixels: no seam
            let side = 2.0 * k + 2.0;
            let src = [0.0, k, k + 2.0, side];
            let xs = [snap(dst.x), snap(dst.x + k), snap(dst.x + dst.w - k), snap(dst.x + dst.w)];
            let ys = [snap(dst.y), snap(dst.y + k), snap(dst.y + dst.h - k), snap(dst.y + dst.h)];
            let ctx = self.dev().cur.clone();
            for j in 0..3 {
                for i in 0..3 {
                    let to = D2D_RECT_F { left: xs[i], top: ys[j], right: xs[i + 1], bottom: ys[j + 1] };
                    let from = D2D_RECT_F { left: src[i], top: src[j], right: src[i + 1], bottom: src[j + 1] };
                    if to.right > to.left && to.bottom > to.top {
                        // SAFETY: drawing inside BeginDraw/EndDraw.
                        unsafe { ctx.DrawBitmap(&bmp, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, Some(&from), None) };
                    }
                }
            }
            return;
        }
        self.shadow_of_size(r, (r.w, r.h, radius), dy, blur, c, 1.0);
    }

    /// The shadow a box of the size and radius `like` has, stretched under `r`, at `opacity`. A small box whose size moves is given
    /// the sizes it moves between and so keeps to their two shadows, instead of a new bitmap and a new blur each frame.
    pub fn shadow_of_size(&mut self, r: Rect, like: (f32, f32, f32), dy: f32, blur: f32, c: Rgba, opacity: f32) {
        let c = c.themed();
        let (w, h, radius) = like;
        if c.a <= 0.0 || opacity <= 0.0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let sigma = blur / 2.0;
        let pad = (sigma * 3.0).ceil();
        let dst = Rect::new(r.x - pad, r.y - pad + dy, r.w + 2.0 * pad, r.h + 2.0 * pad);
        let key = [w.to_bits(), h.to_bits(), radius.to_bits(), sigma.to_bits(), c.a.to_bits(), (c.r + c.g * 2.0 + c.b * 4.0).to_bits()];
        let cached = self.dev().shadows.get(&key).cloned();
        let bmp = match cached {
            Some((b, _)) => b,
            None => {
                let Some(b) = self.shadow_bitmap(w, h, radius, sigma, pad, c) else { return };
                super::keep_shadow(self.dev(), key, &b, pad);
                b
            }
        };
        let ctx = self.dev().cur.clone();
        // SAFETY: drawing inside BeginDraw/EndDraw.
        unsafe {
            ctx.DrawBitmap(&bmp, Some(&dst.d2d()), opacity, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    }

    fn shadow_bitmap(&mut self, w: f32, h: f32, radius: f32, sigma: f32, pad: f32, c: Rgba) -> Option<ID2D1Bitmap> {
        self.shadow_of(w, h, sigma, pad, c, |shape| {
            // SAFETY: drawing into the off-screen target between its BeginDraw and EndDraw.
            unsafe {
                let black = shape.CreateSolidColorBrush(&Rgba::new(0.0, 0.0, 0.0, 1.0).d2d(), None).ok()?;
                let rr = D2D_RECT_F { left: pad, top: pad, right: pad + w, bottom: pad + h };
                shape.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rr, radiusX: radius, radiusY: radius }, &black);
            }
            Some(())
        })
    }

    /// Blurs whatever `shape` draws (in a `w`x`h` box at `(pad, pad)` of a transparent target) into a tinted shadow bitmap.
    pub(super) fn shadow_of(
        &mut self,
        w: f32,
        h: f32,
        sigma: f32,
        pad: f32,
        c: Rgba,
        shape: impl FnOnce(&ID2D1BitmapRenderTarget) -> Option<()>,
    ) -> Option<ID2D1Bitmap> {
        let (rt, ctx) = (self.own(), self.dev().ctx.clone());
        let size = D2D_SIZE_F { width: w + 2.0 * pad, height: h + 2.0 * pad };
        // SAFETY: an off-screen target is drawn and read back within this frame's device.
        unsafe {
            let target = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            target.BeginDraw();
            target.Clear(Some(&Rgba::TRANSPARENT.d2d()));
            if shape(&target).is_none() {
                let _ = target.EndDraw(None, None); // a target is not left in the middle of a draw
                return None;
            }
            target.EndDraw(None, None).ok()?;
            let input = target.GetBitmap().ok()?;

            let fx = ctx.CreateEffect(&CLSID_D2D1Shadow).ok()?;
            fx.SetInput(0, &input, true);
            fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes()).ok()?;
            let col: Vec<u8> = [c.r, c.g, c.b, c.a].iter().flat_map(|v| v.to_le_bytes()).collect();
            fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &col).ok()?;
            let out = fx.GetOutput().ok()?;

            let baked = rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            let bctx = baked.cast::<ID2D1DeviceContext>().ok()?;
            bctx.BeginDraw();
            bctx.Clear(Some(&Rgba::TRANSPARENT.d2d()));
            bctx.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            bctx.EndDraw(None, None).ok()?;
            baked.GetBitmap().ok()
        }
    }

    /// Cuts a rounded rectangle out of what is drawn so far (a CSS outer `box-shadow` is not painted under its own box).
    pub fn erase(&mut self, r: Rect, radius: f32) {
        let ctx = self.dev().cur.clone();
        let b = self.brush(Rgba::TRANSPARENT);
        // SAFETY: drawing inside BeginDraw/EndDraw; the blend mode is restored.
        unsafe {
            ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &b);
            ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    /// Sets the pixels of the rounded rectangle `r` that lie inside the rounded rectangle `within` to `to` (a hole cut in a box
    /// with round corners: transparent, or a hair of alpha that keeps the pointer on the window).
    pub fn erase_within(&mut self, r: Rect, radius: f32, within: Rect, within_radius: f32, to: Rgba) {
        let rr = |r: Rect, k: f32| D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: k, radiusY: k };
        let f_ = &self.g.factory;
        // SAFETY: plain geometry work on the factory.
        let shape = unsafe {
            (|| -> Result<ID2D1Geometry> {
                let a = f_.CreateRoundedRectangleGeometry(&rr(r, radius))?;
                let b = f_.CreateRoundedRectangleGeometry(&rr(within, within_radius))?;
                let path = f_.CreatePathGeometry()?;
                let sink = path.Open()?;
                a.CombineWithGeometry(&b, D2D1_COMBINE_MODE_INTERSECT, None, 0.1, &sink)?;
                sink.Close()?;
                path.cast()
            })()
            .ok()
        };
        let Some(shape) = shape else { return };
        let ctx = self.dev().cur.clone();
        let b = self.brush(to);
        // SAFETY: drawing inside BeginDraw/EndDraw; the blend mode is restored.
        unsafe {
            ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            ctx.FillGeometry(&shape, &b, None);
            ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    /// Runs `f` with everything it draws clipped to `r`.
    pub fn clipped(&mut self, r: Rect, f: impl FnOnce(&mut Self)) {
        let rt = self.rt();
        // SAFETY: the clip is popped right after `f`.
        unsafe { rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        f(self);
        // SAFETY: matches the PushAxisAlignedClip above.
        unsafe { rt.PopAxisAlignedClip() };
    }

    /// Runs `f` with everything it draws faded to `opacity` (CSS `opacity` on a group).
    pub fn faded(&mut self, opacity: f32, f: impl FnOnce(&mut Self)) {
        if opacity >= 0.999 {
            return f(self);
        }
        if opacity <= 0.001 {
            return;
        }
        let ctx = self.dev().cur.clone();
        let params = windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
            contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
            maskTransform: Matrix3x2::identity(),
            opacity,
            ..Default::default()
        };
        // SAFETY: the layer is popped right after `f`.
        unsafe { ctx.PushLayer(&params, None) };
        f(self);
        // SAFETY: matches the PushLayer above.
        unsafe { ctx.PopLayer() };
    }

    /// Runs `f` with everything it draws inside `r` blurred by a Gaussian of `sigma` DIPs (CSS `filter: blur()` on a group). What is
    /// drawn already stays sharp. With nothing to blur, or no room for the picture, it just runs `f`.
    pub fn softened(&mut self, r: Rect, sigma: f32, f: impl FnOnce(&mut Self)) {
        if sigma < 0.2 || r.w <= 0.0 || r.h <= 0.0 {
            return f(self);
        }
        let (rt, was) = (self.own(), self.dev().cur.clone());
        let size = D2D_SIZE_F { width: r.w, height: r.h };
        // SAFETY: an off-screen target of this device; it is begun here and ended below, and nothing else draws into it.
        let pane = unsafe {
            rt.CreateCompatibleRenderTarget(Some(&size), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok().and_then(|t| {
                let ctx = t.cast::<ID2D1DeviceContext>().ok()?;
                ctx.BeginDraw();
                ctx.Clear(Some(&Rgba::TRANSPARENT.d2d()));
                ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                ctx.SetTransform(&Matrix3x2::translation(-r.x, -r.y));
                Some((t, ctx))
            })
        };
        let Some((target, ctx)) = pane else { return f(self) };
        self.dev().cur = ctx.clone();
        f(self);
        self.dev().cur = was.clone();
        // SAFETY: ends the draw begun above; the effect and its input live within this call.
        let _ = unsafe {
            (|| -> Result<()> {
                ctx.EndDraw(None, None)?;
                let blur = self.dev().ctx.CreateEffect(&CLSID_D2D1GaussianBlur)?;
                blur.SetInput(0, &target.GetBitmap()?, true);
                blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes())?;
                was.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                was.DrawImage(&blur.GetOutput()?, Some(&Vector2 { X: r.x, Y: r.y }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                was.PopAxisAlignedClip();
                Ok(())
            })()
        };
    }

    /// The transform in force (what enclosing [`Canvas::transformed`] calls built up).
    pub(super) fn world(&mut self) -> Matrix3x2 {
        let rt = self.rt();
        let mut m = Matrix3x2::identity();
        // SAFETY: reading the target's transform into a local.
        unsafe { rt.GetTransform(&mut m) };
        m
    }

    /// Draws `f` scaled by `k` around `(cx, cy)` and moved by `(dx, dy)` — CSS `transform: translate() scale()`. It composes
    /// with an enclosing call, so a panel's pose and an item's own motion add up.
    pub fn transformed(&mut self, cx: f32, cy: f32, k: f32, dx: f32, dy: f32, f: impl FnOnce(&mut Self)) {
        let m = Xf { cx, cy, k, dx, dy }.matrix();
        let (rt, cur) = (self.rt(), self.world());
        // SAFETY: the enclosing transform is restored after `f`.
        unsafe { rt.SetTransform(&(m * cur)) };
        f(self);
        // SAFETY: restoring the enclosing transform.
        unsafe { rt.SetTransform(&cur) };
    }

    /// Runs `f` with everything it draws clipped to the rounded rectangle `r` as `xf` moves it (CSS `clip-path: inset(..
    /// round ..)` on an element with a transform). Call it with no transform in force: the shape is in window coordinates.
    pub fn masked(&mut self, r: Rect, radius: f32, xf: Xf, f: impl FnOnce(&mut Self)) {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius.max(0.0), radiusY: radius.max(0.0) };
        // SAFETY: plain geometry creation on the factory.
        let mask = unsafe {
            self.g
                .factory
                .CreateRoundedRectangleGeometry(&rr)
                .and_then(|geo| self.g.factory.CreateTransformedGeometry(&geo, &xf.matrix()))
                .and_then(|t| t.cast::<ID2D1Geometry>())
                .ok()
        };
        let Some(mask) = mask else { return f(self) };
        self.under_mask(mask, f);
    }

    /// Runs `f` with everything it draws kept out of the rounded rectangle `r`: a CSS outer `box-shadow` is not painted under
    /// its own box. [`Canvas::erase`] does that by cutting a hole, which in a window with a see-through backdrop (a panel's
    /// glass) shows the desktop; this leaves whatever is already under the box alone.
    pub fn outside(&mut self, r: Rect, radius: f32, f: impl FnOnce(&mut Self)) {
        let rr = |r: Rect, k: f32| D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: k, radiusY: k };
        let f_ = &self.g.factory;
        // SAFETY: plain geometry work on the factory.
        let mask = unsafe {
            (|| -> Result<ID2D1Geometry> {
                let all = f_.CreateRoundedRectangleGeometry(&rr(Rect::new(-1e5, -1e5, 2e5, 2e5), 0.0))?;
                let hole = f_.CreateRoundedRectangleGeometry(&rr(r, radius))?;
                let path = f_.CreatePathGeometry()?;
                let sink = path.Open()?;
                all.CombineWithGeometry(&hole, D2D1_COMBINE_MODE_EXCLUDE, None, 0.1, &sink)?;
                sink.Close()?;
                path.cast()
            })()
            .ok()
        };
        match mask {
            Some(mask) => self.under_mask(mask, f),
            None => f(self),
        }
    }

    /// Runs `f` with everything it draws kept to `r` and fading out towards its upper and lower edge over `top` and `bottom`
    /// DIPs: CSS `mask-image: linear-gradient(to bottom, transparent, #000 <top>, #000 calc(100% - <bottom>), transparent)` on
    /// a scrolling list, which says there is more beyond the edge without a hard cut. With neither it is a plain clip.
    pub fn faded_edges(&mut self, r: Rect, top: f32, bottom: f32, f: impl FnOnce(&mut Self)) {
        self.faded_along(r, true, top, bottom, f);
    }

    /// [`Canvas::faded_edges`] sideways: fading out towards the left and right edge (a line of text too long for its box).
    pub fn faded_sides(&mut self, r: Rect, left: f32, right: f32, f: impl FnOnce(&mut Self)) {
        self.faded_along(r, false, left, right, f);
    }

    fn faded_along(&mut self, r: Rect, down: bool, top: f32, bottom: f32, f: impl FnOnce(&mut Self)) {
        let len = if down { r.h } else { r.w };
        if (top <= 0.0 && bottom <= 0.0) || len <= 0.0 {
            return self.clipped(r, f);
        }
        let (a, b) = ((top / len).clamp(0.0, 0.5), 1.0 - (bottom / len).clamp(0.0, 0.5));
        let ink = |alpha: f32| Rgba::new(0.0, 0.0, 0.0, alpha).d2d();
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: ink(if top > 0.0 { 0.0 } else { 1.0 }) },
            D2D1_GRADIENT_STOP { position: a, color: ink(1.0) },
            D2D1_GRADIENT_STOP { position: b, color: ink(1.0) },
            D2D1_GRADIENT_STOP { position: 1.0, color: ink(if bottom > 0.0 { 0.0 } else { 1.0 }) },
        ];
        let (rt, ctx) = (self.rt(), self.dev().cur.clone());
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: r.x, Y: r.y }, endPoint: if down { Vector2 { X: r.x, Y: r.y + r.h } } else { Vector2 { X: r.x + r.w, Y: r.y } } };
        // SAFETY: plain brush creation on the target.
        let brush = unsafe { self.stops(&stops).and_then(|coll| rt.CreateLinearGradientBrush(&props, None, &coll).ok()).and_then(|b| b.cast::<windows::Win32::Graphics::Direct2D::ID2D1Brush>().ok()) };
        let Some(brush) = brush else { return self.clipped(r, f) };
        let mut params = D2D1_LAYER_PARAMETERS1 {
            contentBounds: r.d2d(),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(Some(brush)),
            ..Default::default()
        };
        // SAFETY: the layer is popped right after `f`; the brush reference we hold is released once it is gone.
        unsafe { ctx.PushLayer(&params, None) };
        f(self);
        // SAFETY: matches the PushLayer above; the brush reference is dropped exactly once.
        unsafe {
            ctx.PopLayer();
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
    }

    /// Runs `f` with everything it draws clipped to the geometry `mask` (a layer; the shape is in window coordinates).
    fn under_mask(&mut self, mask: ID2D1Geometry, f: impl FnOnce(&mut Self)) {
        let ctx = self.dev().cur.clone();
        let mut params = D2D1_LAYER_PARAMETERS1 {
            contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
            geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            ..Default::default()
        };
        // SAFETY: the layer is popped right after `f`; the mask reference we hold is released once it is gone.
        unsafe { ctx.PushLayer(&params, None) };
        f(self);
        // SAFETY: matches the PushLayer above; the geometry reference is dropped exactly once.
        unsafe {
            ctx.PopLayer();
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
        }
    }

    /// Runs `f` turned by `deg` degrees about `(cx, cy)` (CSS `transform: rotate()`); it composes with an enclosing transform.
    pub fn rotated(&mut self, cx: f32, cy: f32, deg: f32, f: impl FnOnce(&mut Self)) {
        let (rt, cur) = (self.rt(), self.world());
        // SAFETY: the enclosing transform is restored after `f`.
        unsafe { rt.SetTransform(&(Matrix3x2::translation(-cx, -cy) * Matrix3x2::rotation(deg) * Matrix3x2::translation(cx, cy) * cur)) };
        f(self);
        // SAFETY: restoring the enclosing transform.
        unsafe { rt.SetTransform(&cur) };
    }
}
