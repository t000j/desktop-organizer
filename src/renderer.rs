use crate::{
    assets::{dib_info, Assets, Pixels}, file_ops::{name, Row},
    layout::{monitor, px, visible_h, HEADER, SHADOW}, model::{Appearance, PanelConfig, ViewMode, Workspace},
    view::{Frame, Hit, Rect, Ui}, widgets::{self, Widgets},
};
use std::{cell::RefCell, collections::{HashMap, VecDeque}, ptr};
use windows::{
    core::{w, Error, HSTRING, Result},
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT, SIZE},
        Graphics::{Direct2D::{Common::*, *}, DirectWrite::*, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Gdi::*},
        UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
    },
};
use windows_numerics::{Matrix3x2, Vector2};
use crate::gadgets::{controls::Control, gallery};

#[path = "gadgets/draw.rs"]
mod draw;
#[path = "glyphs.rs"]
mod glyphs;

const PIXEL: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

// DIB 只作为 Direct2D 和分层窗口之间的 BGRA 缓冲，图形和字形均由 Direct2D / DirectWrite 生成。
struct Surface { dc: HDC, bitmap: HBITMAP, old: HGDIOBJ, size: SIZE }

impl Surface {
    fn new(width: i32, height: i32) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() { return Err(Error::from_thread()); }
            let mut bits = ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &dib_info(width, height), DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(value) => value,
                Err(e) => { let _ = DeleteDC(dc); return Err(e); }
            };
            let old = SelectObject(dc, bitmap.into());
            if old.is_invalid() {
                let error = Error::from_thread();
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(dc);
                return Err(error);
            }
            Ok(Self { dc, bitmap, old, size: SIZE { cx: width, cy: height } })
        }
    }

    fn present(&self, hwnd: HWND, x: i32, y: i32) -> Result<()> {
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        unsafe {
            UpdateLayeredWindow(hwnd, None, Some(&POINT { x, y }), Some(&self.size), Some(self.dc), Some(&POINT::default()),
                COLORREF(0), Some(&blend), ULW_ALPHA)
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn point(x: i32, y: i32) -> Vector2 { Vector2 { X: (x + SHADOW) as f32, Y: (y + SHADOW) as f32 } }

fn bounds(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: (r.x + SHADOW) as f32, top: (r.y + SHADOW) as f32, right: (r.x + r.w + SHADOW) as f32, bottom: (r.y + r.h + SHADOW) as f32 }
}

fn rounded(r: Rect, radius: i32) -> D2D1_ROUNDED_RECT {
    let a = radius.min(r.w / 2).min(r.h / 2).max(0) as f32;
    D2D1_ROUNDED_RECT { rect: bounds(r), radiusX: a, radiusY: a }
}

fn mix(a: u32, b: u32) -> u32 { (a & b) + (((a ^ b) & 0xFEFEFE) >> 1) }

fn rgba(rgb: u32, a: f32) -> D2D1_COLOR_F {
    let unit = |v: u32| (v & 255) as f32 / 255.;
    D2D1_COLOR_F { r: unit(rgb >> 16), g: unit(rgb >> 8), b: unit(rgb), a: a.clamp(0., 1.) }
}

#[derive(Clone, Copy)]
struct Palette { ink: u32, accent: u32, light: bool, minimal: bool, opacity: f32 }

impl Palette {
    fn accent_ink(self) -> u32 {
        Self::on_color(self.accent)
    }

    fn on_color(a: u32) -> u32 {
        let brightness = (a >> 16 & 255) * 299 + (a >> 8 & 255) * 587 + (a & 255) * 114;
        if brightness >= 144_000 { 0x112138 } else { 0xFFFFFF }
    }

    fn new(look: &Appearance, p: &PanelConfig, sample: Option<f32>) -> Self {
        let auto = look.auto_contrast || look.theme == "clear";
        let light = if auto && sample.is_some() { sample.unwrap_or_default() > 0.56 } else { look.theme == "light-glass" };
        let accent = if p.color == 0 { look.accent } else { p.color };
        Self {
            ink: if light { 0x172440 } else { 0xF5F8FF }, accent, light, minimal: look.theme == "minimal",
            opacity: p.opacity_override.unwrap_or(look.opacity) as f32 / 255.,
        }
    }
}

type Fonts = HashMap<(String, i32, bool, bool, bool), IDWriteTextFormat>;

// 位图和渲染目标同寿命。用像素数据编号区分内容，避免歌曲换封面后复用旧地址。
#[derive(Default)]
struct DrawingCache {
    bitmaps: HashMap<u64, (ID2D1Bitmap, usize, bool)>,
    order: VecDeque<u64>,
    bytes: usize,
    surfaces: VecDeque<Surface>,
}

impl DrawingCache {
    fn take_surface(&mut self, w: i32, h: i32) -> Result<Surface> {
        let found = self.surfaces.iter().position(|s| s.size.cx == w && s.size.cy == h);
        match found.and_then(|i| self.surfaces.remove(i)) {
            Some(surface) => Ok(surface),
            None => Surface::new(w, h),
        }
    }

    fn recycle(&mut self, surface: Surface) {
        let bytes = |s: &Surface| s.size.cx as usize * s.size.cy as usize * 4;
        let limit = 12 * 1024 * 1024;
        if bytes(&surface) > limit { return; }
        self.surfaces.push_back(surface);
        while self.surfaces.len() > 6 || self.surfaces.iter().map(bytes).sum::<usize>() > limit {
            self.surfaces.pop_front();
        }
    }
}

pub struct Renderer {
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    dw: IDWriteFactory,
    fonts: RefCell<Fonts>,
    cache: RefCell<DrawingCache>,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let rt = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, pixelFormat: PIXEL, dpiX: 96., dpiY: 96.,
                usage: D2D1_RENDER_TARGET_USAGE_NONE, minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            })?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&rgba(0, 0.), None)?;
            let dw = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self { rt, brush, dw, fonts: RefCell::new(HashMap::new()), cache: RefCell::default() })
        }
    }

    fn begin(&self, surface: &Surface, dpi: u32, clear: D2D1_COLOR_F) -> Result<()> {
        unsafe {
            self.rt.BindDC(surface.dc, &RECT { left: 0, top: 0, right: surface.size.cx, bottom: surface.size.cy })?;
            self.rt.SetDpi(dpi as f32, dpi as f32);
            self.rt.BeginDraw();
            self.rt.Clear(Some(&clear));
        }
        Ok(())
    }

    pub fn guide(&self, window: HWND, rect: Rect, color: u32) -> Result<()> {
        let surface = self.cache.borrow_mut().take_surface(rect.w, rect.h)?;
        self.begin(&surface, 96, rgba(color, 0.9))?;
        unsafe { self.rt.EndDraw(None, None)?; }
        surface.present(window, rect.x, rect.y)?;
        self.cache.borrow_mut().recycle(surface);
        Ok(())
    }

    pub fn drop_hint(&self, hwnd: HWND, panel: RECT, dpi: u32, label: &str) -> Result<()> {
        let (w, h) = (196, 36);
        let width = px(w + 2 * SHADOW, dpi);
        let height = px(h + 2 * SHADOW, dpi);
        let surface = Surface::new(width, height)?;
        self.begin(&surface, dpi, rgba(0, 0.))?;
        let pill = Rect::new(0, 0, w, h);
        for i in 1..9 { self.outline(pill.inset(-i), 18 + i, 0x0C1638, (9 - i) as f32 * 0.013, 1.5); }
        self.fill(pill, 18, 0x192948, 0.98);
        self.outline(pill, 18, 0xD5E6FF, 0.48, 1.);
        self.line((22, 10), (22, 20), 0x91DAFF, 1., 1.7);
        self.line((17, 15), (22, 20), 0x91DAFF, 1., 1.7);
        self.line((22, 20), (27, 15), 0x91DAFF, 1., 1.7);
        self.line((14, 25), (30, 25), 0x91DAFF, 1., 1.7);
        self.text("Microsoft YaHei UI", label, Rect::new(35, 0, w - 46, h), 13, true, true, 0xF5F8FF, 1.);
        unsafe { self.rt.EndDraw(None, None)?; }
        surface.present(hwnd, panel.left + (panel.right - panel.left - width) / 2, panel.top + (panel.bottom - panel.top - height) / 2)
    }

    fn fill(&self, r: Rect, radius: i32, color: u32, alpha: f32) {
        if r.w < 1 || r.h < 1 { return; }
        unsafe {
            self.brush.SetColor(&rgba(color, alpha));
            self.rt.FillRoundedRectangle(&rounded(r, radius), &self.brush);
        }
    }

    fn outline(&self, r: Rect, radius: i32, color: u32, alpha: f32, width: f32) {
        if r.w < 1 || r.h < 1 || width <= 0. { return; }
        unsafe {
            self.brush.SetColor(&rgba(color, alpha));
            self.rt.DrawRoundedRectangle(&rounded(r, radius), &self.brush, width, None::<&ID2D1StrokeStyle>);
        }
    }

    fn line(&self, a: (i32, i32), b: (i32, i32), color: u32, alpha: f32, width: f32) {
        unsafe {
            self.brush.SetColor(&rgba(color, alpha));
            self.rt.DrawLine(point(a.0, a.1), point(b.0, b.1), &self.brush, width, None::<&ID2D1StrokeStyle>);
        }
    }

    fn font(&self, family: &str, size: i32, bold: bool, center: bool, wrap: bool) -> Result<IDWriteTextFormat> {
        let key = (family.to_owned(), size, bold, center, wrap);
        let mut fonts = self.fonts.borrow_mut();
        if let Some(font) = fonts.get(&key) { return Ok(font.clone()); }
        let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        unsafe {
            let font = self.dw.CreateTextFormat(&HSTRING::from(family), None::<&IDWriteFontCollection>, weight,
                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size as f32, w!("zh-cn"))?;
            font.SetParagraphAlignment(if wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER })?;
            font.SetTextAlignment(if center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING })?;
            font.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let ellipsis = self.dw.CreateEllipsisTrimmingSign(&font)?;
            font.SetTrimming(&trim, &ellipsis)?;
            if fonts.len() > 96 { fonts.clear(); }
            fonts.insert(key, font.clone());
            Ok(font)
        }
    }

    fn text(&self, font: &str, text: &str, r: Rect, size: i32, bold: bool, center: bool, color: u32, alpha: f32) {
        if r.w <= 0 || r.h <= 0 || text.is_empty() { return; }
        let wrap = !center && r.h > 64;
        let Ok(face) = self.font(font, size, bold, center, wrap) else { return };
        let chars: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            self.brush.SetColor(&rgba(color, alpha));
            self.rt.DrawText(&chars, &face, &bounds(r), &self.brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn clear_images(&self) { *self.cache.borrow_mut() = DrawingCache::default(); }

    fn bitmap(&self, image: &Pixels) -> Result<ID2D1Bitmap> {
        let mut cache = self.cache.borrow_mut();
        if let Some((bitmap, _, used)) = cache.bitmaps.get_mut(&image.id) {
            *used = true;
            return Ok(bitmap.clone());
        }
        let bitmap = unsafe {
            self.rt.CreateBitmap(D2D_SIZE_U { width: image.width, height: image.height }, Some(image.bytes.as_ptr().cast()),
                image.width * 4, &D2D1_BITMAP_PROPERTIES { pixelFormat: PIXEL, dpiX: 96., dpiY: 96. })?
        };
        let size = image.bytes.len();
        let limit = 24 * 1024 * 1024;
        if size <= limit {
            // 二次机会置换。命中只标记一次，避免每张小图都在线性队列里查找和移动。
            while cache.bitmaps.len() >= 4096 || cache.bytes + size > limit {
                let Some(id) = cache.order.pop_front() else { break };
                if let Some((_, _, used)) = cache.bitmaps.get_mut(&id) {
                    if std::mem::take(used) { cache.order.push_back(id); continue; }
                }
                if let Some((_, old, _)) = cache.bitmaps.remove(&id) { cache.bytes -= old; }
            }
            cache.order.push_back(image.id);
            cache.bitmaps.insert(image.id, (bitmap.clone(), size, false));
            cache.bytes += size;
        }
        Ok(bitmap)
    }

    fn image(&self, r: Rect, image: &Pixels) -> Result<()> {
        let scale = (r.w as f32 / image.width as f32).min(r.h as f32 / image.height as f32);
        let (w, h) = ((scale * image.width as f32).round() as i32, (scale * image.height as f32).round() as i32);
        let dst = Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h);
        unsafe {
            let bitmap = self.bitmap(image)?;
            self.rt.DrawBitmap(&bitmap, Some(&bounds(dst)), 1., D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
        Ok(())
    }

    // 圆角裁剪使用 Direct2D 位图画刷。mapping 可覆盖整块显示器，让各面板取得同一壁纸的不同位置。
    fn photo(&self, rect: Rect, mapping: Rect, image: &Pixels, radius: i32, opacity: f32, angle: f32) -> Result<()> {
        if rect.w < 1 || rect.h < 1 || image.width == 0 || image.height == 0 { return Ok(()); }
        let scale = (mapping.w as f32 / image.width as f32).max(mapping.h as f32 / image.height as f32);
        let center = point(mapping.x + mapping.w / 2, mapping.y + mapping.h / 2);
        let x = center.X - image.width as f32 * scale / 2.;
        let y = center.Y - image.height as f32 * scale / 2.;
        let mut transform = Matrix3x2::scale(scale, scale) * Matrix3x2::translation(x, y);
        if angle != 0. { transform = transform * Matrix3x2::rotation_around(angle, center); }
        unsafe {
            let bitmap = self.bitmap(image)?;
            let brush = self.rt.CreateBitmapBrush(&bitmap, None, Some(&D2D1_BRUSH_PROPERTIES { opacity, transform }))?;
            self.rt.FillRoundedRectangle(&rounded(rect, radius), &brush);
        }
        Ok(())
    }

    fn glass(&self, f: &Frame, look: &Appearance, c: Palette, p: &PanelConfig, drag: bool,
        background: Option<(&Pixels, Rect, f32)>, tint: Option<(u32, u32)>) -> Result<()> {
        let body = Rect::new(0, 0, f.w, f.h);
        let radius = look.radius as i32;
        if look.theme == "clear" {
            // 保留最小命中透明度，避免鼠标穿过标题栏和空白拖动区域。
            self.fill(body, radius, c.ink, 1. / 255.);
            if drag { self.outline(body.inset(2), radius, c.accent, 0.95, 2.); }
            return Ok(());
        }
        if p.stacked {
            for layer in [2, 1] {
                self.fill(Rect::new(6 * layer, f.h - 28 + layer * 5, f.w - layer * 12, 28), radius, c.ink, 0.11);
            }
        }
        let shadow = look.shadow as i32;
        let shade = if c.light { 0x152C56 } else { 0x02060E };
        for i in 1..=shadow.min(SHADOW - 4) {
            let mut rect = body.inset(-i);
            rect.y += 3;
            let strength = (1. - i as f32 / (shadow + 1) as f32).powi(2);
            self.outline(rect, radius + i, shade, strength * if c.light { 0.10 } else { 0.23 }, 1.55);
        }
        if let Some((image, rect, opacity)) = background { let _ = self.photo(body, rect, image, radius, opacity, 0.); }
        let (start, end) = tint.unwrap_or_else(|| match (look.theme.as_str(), c.light) {
            ("aurora", false) => (0x484376, 0x123E46), ("aurora", true) => (0xE3D9FF, 0xC1F1EC),
            ("anime", false) => (0x592E53, 0x1C2548), ("anime", true) => (0xFFE4F0, 0xDDE3FF),
            (_, true) => (0xFFFFFF, 0xE7EEFD), _ => (0x253043, 0x0C121E),
        });
        if c.minimal {
            self.fill(body, radius, if c.light { 0xF3F5F8 } else { 0x20252E }, c.opacity);
        } else {
            let frost = if background.is_some() { 0.86 } else { 0.95 };
            let colors = [
                D2D1_GRADIENT_STOP { position: 0., color: rgba(start, c.opacity + 0.045) },
                D2D1_GRADIENT_STOP { position: 0.38, color: rgba(if look.theme == "aurora" && tint.is_none() {
                    if c.light { 0xD1E8FF } else { 0x24375D }
                } else { mix(start, mix(start, end)) }, c.opacity * frost) },
                D2D1_GRADIENT_STOP { position: 0.72, color: rgba(mix(start, end), c.opacity * (frost + 0.03)) },
                D2D1_GRADIENT_STOP { position: 1., color: rgba(end, c.opacity) },
            ];
            unsafe {
                let stops = self.rt.CreateGradientStopCollection(&colors, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: point(0, 0), endPoint: point(f.w / 2, f.h) };
                let gradient = self.rt.CreateLinearGradientBrush(&props, None, &stops)?;
                self.rt.FillRoundedRectangle(&rounded(body, radius), &gradient);
                if look.border > 0 {
                    let edge = [
                        D2D1_GRADIENT_STOP { position: 0., color: rgba(0xFFFFFF, if c.light { 0.97 } else { 0.44 }) },
                        D2D1_GRADIENT_STOP { position: 0.46, color: rgba(0xFFFFFF, if c.light { 0.30 } else { 0.07 }) },
                        D2D1_GRADIENT_STOP { position: 1., color: rgba(0xD5E8FF, if c.light { 0.76 } else { 0.20 }) },
                    ];
                    let stops = self.rt.CreateGradientStopCollection(&edge, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                    let rim = self.rt.CreateLinearGradientBrush(&props, None, &stops)?;
                    self.rt.DrawRoundedRectangle(&rounded(body.inset(1), (radius - 1).max(0)), &rim, look.border as f32, None::<&ID2D1StrokeStyle>);
                }
            }
        }
        if look.theme == "anime" {
            for (x, y, n) in [(f.w - 41, f.h - 34, 12), (f.w - 23, f.h - 49, 5), (26, 68, 6)] {
                self.line((x - n, y), (x + n, y), c.accent, 0.35, 1.6);
                self.line((x, y - n), (x, y + n), c.accent, 0.35, 1.6);
            }
        }
        if look.border > 0 { self.outline(body, radius, shade, if c.light { 0.13 } else { 0.26 }, 1.); }
        if drag {
            self.fill(body, radius, c.accent, 0.12);
            self.outline(body.inset(2), radius, c.accent, 0.96, 2.);
        }
        Ok(())
    }

    fn header(&self, f: &Frame, p: &PanelConfig, ui: &Ui, look: &Appearance, c: Palette, locked: bool) {
        if let Some(label) = &ui.placement {
            self.fill(Rect::new(8, 7, f.w - 16, 34), 11, if c.light { 0xF9FBFF } else { 0x101C33 }, 0.96);
            for x in [22, 28] { for y in [18, 24, 30] { self.fill(Rect::new(x - 1, y - 1, 3, 3), 1, c.accent, 0.88); } }
            self.text("Segoe UI", label, Rect::new(42, 7, 135, 34), 14, true, false, c.ink, 1.);
            let hint = if f.w >= 386 { "Shift 暂停吸附    ·    Esc 取消" } else if f.w >= 265 { "Esc 取消" } else { "Esc" };
            self.text(&look.font, hint, Rect::new(169, 7, f.w - 187, 34), 12, false, true, c.ink, 0.66);
            return;
        }
        let width = f.actions.iter().filter(|(hit, r)| r.y < HEADER && *hit != Hit::Fold).map(|(_, r)| r.x).min().unwrap_or(f.w);
        let count = if p.widget.as_deref() == Some("todo") { Some(p.tasks.iter().filter(|t| !t.done).count()) }
            else if p.widget.is_none() && (p.collapsed || !ui.filter.is_empty()) { Some(f.order.len()) } else { None };
        let badge = count.filter(|_| width >= 188).map(|n| if n > 999 { "999+".to_owned() } else { n.to_string() });
        let title_x = if width < 144 { 38 }
            else if p.virtual_files() && !locked {
                self.fill(Rect::new(39, 20, 8, 8), 4, c.accent, 0.92);
                55
            } else {
                self.panel_mark(p, c, locked, ui.emphasis(&Hit::Header));
                71
            };
        let title_w = (width - title_x - if badge.is_some() { 39 } else { 4 }).max(1);
        self.text(&look.font, &p.title, Rect::new(title_x, 3, title_w, 41), look.title_size as i32, true, false, c.ink, 1.);
        if let Some(badge) = badge {
            let r = Rect::new(width - 36, 14, 32, 20);
            self.fill(r, 10, c.accent, if c.light { 0.12 } else { 0.14 });
            self.text("Segoe UI", &badge, r, 12, true, true, if c.light { mix(c.ink, c.accent) } else { c.ink }, 0.96);
        }
        for (hit, r) in &f.actions {
            let hover = ui.emphasis(hit);
            if hover > 0. {
                self.fill(*r, 9, c.accent, 0.13 * hover);
                self.outline(r.inset(1), 8, c.accent, 0.19 * hover, 1.);
            }
            let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
            let line = |a, b| self.line(a, b, c.ink, 0.76 + 0.24 * hover, 1.5 + 0.25 * hover);
            match hit {
                Hit::Fold if p.collapsed => {
                    line((x - 2, y - 5), (x + 3, y));
                    line((x + 3, y), (x - 2, y + 5));
                }
                Hit::Fold => {
                    line((x - 5, y - 2), (x, y + 3));
                    line((x, y + 3), (x + 5, y - 2));
                }
                Hit::Search => {
                    self.outline(Rect::new(x - 7, y - 7, 11, 11), 6, c.ink, 0.82, 1.5);
                    line((x + 2, y + 2), (x + 7, y + 7));
                }
                Hit::Add | Hit::Button(Control::Edit) => { line((x - 7, y), (x + 7, y)); line((x, y - 7), (x, y + 7)); }
                Hit::Button(Control::Clear) => self.text(&look.font, "清空", *r, 11, false, true, c.ink, 0.8),
                Hit::Button(Control::Pin) => {
                    self.text("Segoe UI Symbol", if p.options.pinned { "◆" } else { "◇" }, *r, 17, true, true, c.accent, 1.);
                }
                Hit::Menu => for delta in [-6, 0, 6] { self.fill(Rect::new(x + delta - 1, y - 1, 3, 3), 2, c.ink, 0.86); },
                Hit::Next => {
                    self.outline(Rect::new(x - 7, y - 5, 12, 10), 2, c.ink, 0.82, 1.3);
                    line((x - 4, y + 8), (x + 8, y + 8));
                    line((x + 8, y + 8), (x + 8, y - 2));
                }
                Hit::Up => {
                    let label = if let Some(folder) = &ui.folder { format!("↑   上一级   /   {}", name(folder)) }
                        else { format!("真实目录   /   {}", name(p.real_folder.as_deref().unwrap_or_default())) };
                    self.fill(*r, 7, c.accent, 0.12);
                    self.text(&look.font, &label, Rect::new(r.x + 9, r.y, r.w - 18, r.h), 12, true, false, c.ink, 0.88);
                }
                Hit::Filter => {
                    self.fill(*r, 7, c.accent, 0.13);
                    self.text(&look.font, &format!("筛选   {}", ui.filter), Rect::new(r.x + 9, r.y, r.w - 40, r.h), 12, false, false, c.ink, 0.9);
                    self.text(&look.font, "×", Rect::new(r.x + r.w - 30, r.y, 28, r.h), 17, false, true, c.ink, 0.9);
                }
                _ => {}
            }
        }
        for (id, title, r) in &f.tabs {
            let active = *id == p.id;
            if active {
                self.fill(*r, 7, c.accent, 0.16);
                self.fill(Rect::new(r.x + r.w / 2 - 9, r.y + r.h - 2, 18, 2), 1, c.accent, 1.);
            }
            self.text(&look.font, title, r.inset(2), 12, active, true, c.ink, if active { 1. } else { 0.68 });
        }
        if !p.collapsed && f.tabs.is_empty() && p.real_folder.is_none() && ui.filter.is_empty() {
            self.line((16, HEADER - 1), (f.w - 16, HEADER - 1), c.ink, 0.085, 1.);
        }
    }

    fn files(&self, f: &Frame, p: &PanelConfig, ui: &Ui, rows: &[Row], look: &Appearance, c: Palette, assets: &mut Assets) {
        if f.order.is_empty() {
            let r = f.content;
            let y = r.y + r.h / 2;
            let (title, hint) = if ui.error.is_some() { ("目录暂时不可用", ui.error.as_deref().unwrap_or_default()) }
                else if !ui.filter.is_empty() { ("没有匹配的文件", "点击筛选栏清除条件") }
                else if p.real_folder.is_some() { ("文件夹为空", "拖入文件可预览移动位置") }
                else { ("拖入文件或快捷方式", "") };
            if r.h >= 118 {
                self.fill(Rect::new(f.w / 2 - 24, y - 52, 48, 40), 13, c.accent, 0.10);
                self.outline(Rect::new(f.w / 2 - 15, y - 43, 30, 22), 6, c.accent, 0.85, 1.3);
                self.line((f.w / 2 - 7, y - 32), (f.w / 2 + 7, y - 32), c.accent, 0.88, 1.3);
                self.line((f.w / 2, y - 39), (f.w / 2, y - 25), c.accent, 0.88, 1.3);
            }
            let top = if r.h >= 118 { y - 7 } else if hint.is_empty() { y - 12 } else { y - 25 };
            self.text(&look.font, title, Rect::new(14, top, f.w - 28, 24), 14, true, true, c.ink, 0.87);
            if !hint.is_empty() { self.text(&look.font, hint, Rect::new(16, top + 26, f.w - 32, 20), 12, false, true, c.ink, 0.62); }
        }
        // 以一屏最多能看到的图标数估算像素预算。滚到最后一行也沿用相同的缓存尺寸。
        let slots = ((f.content.h / f.cell_h + 2) as usize * f.cols).min(f.order.len()).max(1);
        let side = ((16 * 1024 * 1024 / 4 / slots) as f64).sqrt() as i32;
        let icon_px = px(f.icon, f.dpi).min((side / 16 * 16).max(16));
        for pos in f.visible(f.order.len()) {
            let row = &rows[f.order[pos]];
            let r = f.cell(pos);
            let selected = ui.selected.contains(&row.path);
            let hover = ui.emphasis(&Hit::Item(pos));
            if selected {
                self.fill(r, 10, c.accent, if c.light { 0.16 } else { 0.20 });
                self.outline(r.inset(1), 9, c.accent, 0.55, 1.);
            } else {
                if hover > 0. {
                    self.fill(r, 10, if c.light { 0xFFFFFF } else { c.ink }, if c.light { 0.54 * hover } else { 0.08 * hover });
                    self.outline(r.inset(1), 9, c.accent, 0.24 * hover, 1.);
                }
            }
            let grid = p.view == ViewMode::Grid;
            let lift = if look.motion && grid { (hover * 2.).round() as i32 } else { 0 };
            let icon = if grid { Rect::new(r.x + (r.w - f.icon) / 2, r.y + 5 - lift, f.icon, f.icon) }
                else { Rect::new(r.x + 9, r.y + (r.h - f.icon) / 2, f.icon, f.icon) };
            let bad = row.missing || row.inaccessible;
            let danger = if c.light { 0xAA2529 } else { 0xFFAFAD };
            if let Some(image) = assets.get(row, icon_px, p.thumbnails) {
                let _ = self.image(icon, image);
            } else if bad {
                self.fill(icon.inset(2), 7, danger, 0.15);
                self.text("Segoe UI", "!", icon.inset(3), 14, true, true, danger, 0.95);
            } else { self.file_fallback(icon, row, c.ink, c.accent); }
            if row.pinned || row.tag.is_some() || row.cloud {
                let mark = if row.pinned { "★" } else if row.cloud { "☁" } else { "●" };
                let b = Rect::new(icon.x + icon.w - 12, icon.y - 1, 16, 16);
                self.fill(b, 8, c.accent, 1.);
                self.text("Segoe UI Symbol", mark, b, 11, false, true, c.accent_ink(), 1.);
            }
            let name = row.display_name();
            let title = if row.missing { format!("失效 · {name}") }
                else if row.inaccessible { format!("离线 · {name}") } else { name.to_owned() };
            let color = if bad { danger } else { c.ink };
            if grid {
                self.text(&look.font, &title, Rect::new(r.x + 2, r.y + f.icon + 8, r.w - 4, 24), 12, false, true, color, 0.96);
            } else {
                let x = icon.x + icon.w + 12;
                let w = r.x + r.w - x - 8;
                if p.view == ViewMode::Details {
                    self.text(&look.font, &title, Rect::new(x, r.y + 3, w, 23), 13, true, false, color, 0.96);
                    let tag = row.tag.as_ref().map(|t| format!("  ·  {t}")).unwrap_or_default();
                    let info = format!("{}  ·  {}{tag}", row.size_text(), widgets::modified(row.modified));
                    self.text(&look.font, &info, Rect::new(x, r.y + 26, w, 20), 11, false, false, c.ink, 0.68);
                } else {
                    self.text(&look.font, &title, Rect::new(x, r.y, w, r.h), 13, false, false, color, 0.96);
                }
            }
        }
        if let Some(selection) = ui.marquee {
            self.fill(selection, 3, c.accent, 0.15);
            self.outline(selection, 3, c.accent, 0.8, 1.);
        }
    }

    fn panel_background(&self, f: &Frame, p: &PanelConfig, look: &Appearance, screen: &crate::model::Monitor,
        assets: &Assets, widgets: &Widgets, drag: bool) -> Result<Palette> {
        let mut c = Palette::new(look, p, assets.light(screen, p));
        let mut tint = None;
        let whole = Rect::new(0, 0, f.w, f.h);
        let dip = |px| crate::layout::dip(px, f.dpi);
        let mut bg = None;
        if let Some(wall) = assets.wallpaper(screen) {
            if look.auto_accent && p.color == 0 { c.accent = gallery::accent(wall); }
            let region = Rect::new(dip(screen.x - p.x), dip(screen.y - p.y), dip(screen.w), dip(screen.h));
            if !c.minimal { bg = Some((wall, region, 0.65)); }
        }
        if look.theme == "anime" {
            if let Some(image) = &widgets.background.picture {
                bg = Some((&image.image, whole, 0.9));
                if p.color == 0 && look.auto_accent { c.accent = image.accent; }
            }
        }
        if !p.collapsed && !c.minimal {
            match p.widget.as_deref() {
                Some("note") if p.color != 0 => {
                    tint = Some(if c.light { (mix(p.color, 0xFFFFFF), 0xFCFCF9) }
                        else { (mix(mix(p.color, 0x202431), 0x202431), 0x121822) });
                }
                Some("music") => if let Some(cover) = &widgets.player.song.cover {
                    if p.color == 0 { c.accent = cover.accent; }
                    bg = Some((&cover.frost, whole, 0.95));
                    tint = Some(if c.light { (mix(cover.accent, 0xFFFFFF), 0xF3F7FF) }
                        else { (mix(cover.accent, 0x0A101B), 0x0A101B) });
                }
                Some("weather") => if let Some(data) = p.options.city.as_ref().and_then(|v| widgets.weather.get(v)).and_then(|s| s.data.as_ref()) {
                    let (a, b) = match (data.day, data.code) {
                        (false, _) => (0x293265, 0x101526),
                        (_, 0 | 1) => (0x257EB5, 0x284068),
                        (_, 71..=77 | 85 | 86) => (0x6082A2, 0x2E506B),
                        (_, 51..=99) => (0x495676, 0x172134),
                        _ => (0x49748D, 0x27344C),
                    };
                    tint = Some(if c.light { (mix(a, 0xFFFFFF), 0xF2F6FF) } else { (a, b) });
                }
                _ => {}
            }
        }
        self.glass(f, look, c, p, drag, bg, tint)?;
        Ok(c)
    }

    pub fn tooltip(&self, hwnd: HWND, x: i32, y: i32, dpi: u32, look: &Appearance, row: &Row, width: i32) -> Result<()> {
        let pad = px(SHADOW, dpi);
        let surface = Surface::new(px(width, dpi) + pad * 2, px(112, dpi) + pad * 2)?;
        let body = Rect::new(0, 0, width, 112);
        self.begin(&surface, dpi, rgba(0, 0.))?;
        let light = look.theme == "light-glass";
        for n in 1..10 { self.outline(body.inset(-n), 12 + n, 0, (10 - n) as f32 * if light { 0.009 } else { 0.016 }, 1.4); }
        self.fill(body, 12, if light { 0xFCFDFF } else { 0x172130 }, 0.98);
        self.outline(body, 12, if light { 0x5F7396 } else { 0xCBDCF5 }, 0.22, 1.);
        let status = if row.missing { "引用失效 · 右键重新定位".to_owned() }
            else if row.inaccessible { "当前位置不可访问".to_owned() }
            else { format!("{}  ·  {}", row.size_text(), widgets::modified(row.modified)) };
        let tag = row.tag.as_deref().map(|s| format!("  ·  {s}")).unwrap_or_default();
        self.text(&look.font, &row.path, Rect::new(14, 11, width - 28, 66), 13, false, false, if light { 0x172440 } else { 0xF0F5FC }, 1.);
        self.text(&look.font, &format!("{status}{tag}"), Rect::new(14, 78, width - 28, 22), 12, false, false, if light { 0x40577D } else { 0xB0D4FF }, 1.);
        unsafe { self.rt.EndDraw(None, None)?; }
        surface.present(hwnd, x - pad, y - pad)
    }

    pub fn paint(&self, hwnd: HWND, space: &Workspace, look: &Appearance, p: &PanelConfig, ui: &Ui, rows: &[Row],
        assets: &mut Assets, widgets: &Widgets) -> Result<()> {
        let frame = Frame::new(space, look, p, ui);
        let pad = px(SHADOW, frame.dpi);
        let height = if ui.compact_music { px(frame.h, frame.dpi) } else { visible_h(p, frame.dpi) };
        let surface = self.cache.borrow_mut().take_surface(p.width + pad * 2, height + pad * 2)?;
        self.begin(&surface, frame.dpi, rgba(0, 0.))?;
        let colors = match self.panel_background(&frame, p, look, monitor(&space.monitors, p), assets, widgets, ui.drop_over) {
            Ok(c) => c,
            Err(e) => { unsafe { let _ = self.rt.EndDraw(None, None); } return Err(e); }
        };
        self.header(&frame, p, ui, look, colors, space.position_locked(p));
        if !p.collapsed {
            unsafe { self.rt.PushAxisAlignedClip(&bounds(frame.content), D2D1_ANTIALIAS_MODE_ALIASED); }
            if p.widget.is_some() { self.widget(&frame, p, ui, look, colors, widgets, assets); }
            else { self.files(&frame, p, ui, rows, look, colors, assets); }
            unsafe { self.rt.PopAxisAlignedClip(); }
            if frame.max_scroll > 0 {
                let mut thumb = frame.thumb();
                let hot = ui.emphasis(&Hit::Scroll);
                let grow = (hot * 2.).round() as i32;
                thumb.x -= grow;
                thumb.w += grow;
                self.fill(thumb, 3, colors.ink, 0.32 + hot * 0.31);
            }
        }
        if ui.placement.is_some() || matches!(ui.hover, Hit::Resize(..)) {
            self.outline(Rect::new(2, 2, frame.w - 4, frame.h - 4), (look.radius as i32 - 2).max(0), colors.accent, 0.65, 1.6);
            if !p.collapsed {
                for d in [10, 15] { self.line((frame.w - d, frame.h - 6), (frame.w - 6, frame.h - d), colors.accent, 0.9, 1.6); }
            }
        }
        unsafe { self.rt.EndDraw(None, None)?; }
        surface.present(hwnd, p.x - pad, p.y - pad)?;
        if p.widget.as_deref() != Some("clipboard") { self.cache.borrow_mut().recycle(surface); }
        Ok(())
    }
}
