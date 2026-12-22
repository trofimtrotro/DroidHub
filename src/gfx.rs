use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Win32::Graphics::Gdi::HDC;

#[repr(C)]
struct GdiplusStartupInput {
    version: u32,
    debug_event_callback: *mut c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

#[link(name = "gdiplus")]
unsafe extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: *mut c_void) -> i32;
    fn GdipCreateFromHDC(hdc: HDC, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipCreatePath(fill_mode: i32, path: *mut *mut c_void) -> i32;
    fn GdipDeletePath(path: *mut c_void) -> i32;
    fn GdipAddPathArc(path: *mut c_void, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipAddPathLine(path: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipClosePathFigure(path: *mut c_void) -> i32;
    fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> i32;
    fn GdipDrawPath(graphics: *mut c_void, pen: *mut c_void, path: *mut c_void) -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;
    fn GdipFillEllipse(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipFillRectangle(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipFillPolygon(graphics: *mut c_void, brush: *mut c_void, points: *const PointF, count: i32, fill_mode: i32) -> i32;
    fn GdipDrawLine(graphics: *mut c_void, pen: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
}

static STARTUP_TOKEN: OnceLock<usize> = OnceLock::new();

pub fn init() {
    let _ = STARTUP_TOKEN.get_or_init(|| unsafe {
        let input = GdiplusStartupInput {
            version: 1,
            debug_event_callback: null_mut(),
            suppress_background_thread: 0,
            suppress_external_codecs: 0,
        };
        let mut token = 0usize;
        if GdiplusStartup(&mut token, &input, null_mut()) == 0 {
            token
        } else {
            0
        }
    });
}

fn argb(color: u32) -> u32 {
    // Windows COLORREF is 0x00BBGGRR; GDI+ ARGB is 0xAARRGGBB.
    let red = color & 0xFF;
    let green = (color >> 8) & 0xFF;
    let blue = (color >> 16) & 0xFF;
    0xFF00_0000 | (red << 16) | (green << 8) | blue
}

pub struct Canvas {
    graphics: *mut c_void,
}

impl Canvas {
    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        unsafe {
            let mut brush = null_mut();
            if GdipCreateSolidFill(argb(color), &mut brush) == 0 {
                GdipFillRectangle(self.graphics, brush, x, y, w, h);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn fill_round_rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: u32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.min(w / 2.0).min(h / 2.0);
        if r <= 0.5 {
            self.fill_rect(x, y, w, h, color);
            return;
        }
        unsafe {
            let path = match round_rect_path(x, y, w, h, r) {
                Some(path) => path,
                None => return,
            };
            let mut brush = null_mut();
            if GdipCreateSolidFill(argb(color), &mut brush) == 0 {
                GdipFillPath(self.graphics, brush, path);
                GdipDeleteBrush(brush);
            }
            GdipDeletePath(path);
        }
    }

    pub fn stroke_round_rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, width: f32, color: u32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = radius.min(w / 2.0).min(h / 2.0);
        unsafe {
            let path = if r <= 0.5 {
                let mut path = null_mut();
                if GdipCreatePath(0, &mut path) != 0 {
                    return;
                }
                GdipAddPathLine(path, x, y, x + w, y);
                GdipAddPathLine(path, x + w, y, x + w, y + h);
                GdipAddPathLine(path, x + w, y + h, x, y + h);
                GdipAddPathLine(path, x, y + h, x, y);
                GdipClosePathFigure(path);
                path
            } else {
                match round_rect_path(x, y, w, h, r) {
                    Some(path) => path,
                    None => return,
                }
            };
            let mut pen = null_mut();
            if GdipCreatePen1(argb(color), width, 2, &mut pen) == 0 {
                GdipDrawPath(self.graphics, pen, path);
                GdipDeletePen(pen);
            }
            GdipDeletePath(path);
        }
    }

    pub fn fill_ellipse(&self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        unsafe {
            let mut brush = null_mut();
            if GdipCreateSolidFill(argb(color), &mut brush) == 0 {
                GdipFillEllipse(self.graphics, brush, x, y, w, h);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, color: u32) {
        self.fill_ellipse(cx - radius, cy - radius, radius * 2.0, radius * 2.0, color);
    }

    pub fn fill_polygon(&self, points: &[PointF], color: u32) {
        if points.len() < 3 {
            return;
        }
        unsafe {
            let mut brush = null_mut();
            if GdipCreateSolidFill(argb(color), &mut brush) == 0 {
                GdipFillPolygon(self.graphics, brush, points.as_ptr(), points.len() as i32, 0);
                GdipDeleteBrush(brush);
            }
        }
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: u32) {
        unsafe {
            let mut pen = null_mut();
            if GdipCreatePen1(argb(color), width, 2, &mut pen) == 0 {
                GdipDrawLine(self.graphics, pen, x1, y1, x2, y2);
                GdipDeletePen(pen);
            }
        }
    }
}

unsafe fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<*mut c_void> {
    unsafe {
        let mut path = null_mut();
        if GdipCreatePath(0, &mut path) != 0 {
            return None;
        }
        let d = r * 2.0;
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathLine(path, x + r, y, x + w - r, y);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathLine(path, x + w, y + r, x + w, y + h - r);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathLine(path, x + w - r, y + h, x + r, y + h);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipAddPathLine(path, x, y + h - r, x, y + r);
        GdipClosePathFigure(path);
        Some(path)
    }
}

pub fn paint<F: FnOnce(&Canvas)>(hdc: HDC, draw: F) {
    unsafe {
        let mut graphics = null_mut();
        if GdipCreateFromHDC(hdc, &mut graphics) != 0 {
            return;
        }
        GdipSetSmoothingMode(graphics, 4);
        GdipSetPixelOffsetMode(graphics, 2);
        draw(&Canvas { graphics });
        GdipDeleteGraphics(graphics);
    }
}
