use crate::{log, record_frames, Mon};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;
use windows::core::{w, Interface, Result};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::WaitForSingleObjectEx;
use windows::Win32::UI::WindowsAndMessaging::*;

pub static PINNED: std::sync::Mutex<Option<[f32; 4]>> = std::sync::Mutex::new(None);

pub struct Handle {
    stop: Arc<AtomicBool>,
    join: JoinHandle<()>,
}

impl Handle {
    pub fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.join.join();
    }
}

pub fn start(m: Mon, idx: usize) -> Handle {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let join = std::thread::spawn(move || {
        if let Err(e) = run(&m, idx, &s) {
            log(&format!("native overlay {idx} error {e:?}"));
        }
    });
    Handle { stop, join }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_NCHITTEST {
        return LRESULT(-1);
    }
    DefWindowProcW(h, m, w, l)
}

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

pub struct Targets {
    seed: u64,
    w: f32,
    h: f32,
}

impl Targets {
    pub fn new(idx: usize, w: f32, h: f32) -> Self {
        Targets { seed: 12345 + idx as u64, w, h }
    }
    fn rnd(&mut self) -> f32 {
        self.seed = (self.seed.wrapping_mul(1103515245).wrapping_add(12345)) % 2147483648;
        self.seed as f32 / 2147483648.0
    }
    pub fn next(&mut self, scale: f32) -> [f32; 4] {
        let rw = (140.0 + 180.0 * self.rnd()) * scale;
        let rh = (48.0 + 72.0 * self.rnd()) * scale;
        let x = self.w * (0.1 + 0.7 * self.rnd());
        let y = self.h * (0.15 + 0.65 * self.rnd());
        [x, y, rw, rh]
    }
}

fn pointer_geometry(f: &ID2D1Factory1, size: f32) -> Result<ID2D1PathGeometry1> {
    let (tx, ty) = (-0.30f32, -0.40f32);
    let (cx, cy, r) = (0.101f32, 0.124f32, 0.30f32);
    let d = ((cx - tx).powi(2) + (cy - ty).powi(2)).sqrt();
    let phi = (ty - cy).atan2(tx - cx);
    let beta = (r / d).acos();
    let p1 = (cx + r * (phi + beta).cos(), cy + r * (phi + beta).sin());
    let p2 = (cx + r * (phi - beta).cos(), cy + r * (phi - beta).sin());
    unsafe {
        let g = f.CreatePathGeometry()?;
        let s = g.Open()?;
        s.BeginFigure(pt(tx * size, ty * size), D2D1_FIGURE_BEGIN_FILLED);
        s.AddLine(pt(p1.0 * size, p1.1 * size));
        s.AddArc(&D2D1_ARC_SEGMENT {
            point: pt(p2.0 * size, p2.1 * size),
            size: D2D_SIZE_F { width: r * size, height: r * size },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_LARGE,
        });
        s.EndFigure(D2D1_FIGURE_END_CLOSED);
        s.Close()?;
        Ok(g)
    }
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}

fn run(m: &Mon, idx: usize, stop: &AtomicBool) -> Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = w!("PerryNativeOverlay");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            class,
            w!("Perry native overlay"),
            WS_POPUP,
            m.x,
            m.y,
            m.w,
            m.h,
            None,
            None,
            hinst,
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;

        let mut dev: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            None,
        )?;
        let dev = dev.unwrap();
        let dxgi: IDXGIDevice = dev.cast()?;
        let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: m.w as u32,
            Height: m.h as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            ..Default::default()
        };
        let sc: IDXGISwapChain1 = factory.CreateSwapChainForComposition(&dxgi, &desc, None)?;
        let sc2: IDXGISwapChain2 = sc.cast()?;
        sc2.SetMaximumFrameLatency(1)?;
        let waitable = sc2.GetFrameLatencyWaitableObject();

        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
        let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
        let visual = dcomp.CreateVisual()?;
        visual.SetContent(&sc)?;
        target.SetRoot(&visual)?;
        dcomp.Commit()?;

        let d2f: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let d2dev = d2f.CreateDevice(&dxgi)?;
        let dc = d2dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let surf: IDXGISurface = sc.GetBuffer(0)?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        let bmp = dc.CreateBitmapFromDxgiSurface(&surf, Some(&props))?;
        dc.SetTarget(&bmp);
        dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let sage = dc.CreateSolidColorBrush(&color(0.612, 0.796, 0.714, 1.0), None)?;
        let carbon = dc.CreateSolidColorBrush(&color(0.047, 0.051, 0.055, 1.0), None)?;
        let white = dc.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 1.0), None)?;
        let black = dc.CreateSolidColorBrush(&color(0.0, 0.0, 0.0, 1.0), None)?;
        let round = d2f.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
                transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
            },
            None,
        )?;

        let scale = m.dpi as f32 / 96.0;
        let size = 30.0 * scale;
        let geo = pointer_geometry(&d2f, size)?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        log(&format!("native overlay {idx} up {}x{} dpi={} hz={}", m.w, m.h, m.dpi, m.hz));

        let mut targets = Targets::new(idx, m.w as f32, m.h as f32);
        let k = (2.0 * std::f32::consts::PI / 0.16).powi(2);
        let c = 4.0 * std::f32::consts::PI * 0.72 / 0.16;
        let mut pos = (m.w as f32 / 2.0, m.h as f32 / 2.0);
        let mut vel = (0.0f32, 0.0f32);
        let mut rect = targets.next(scale);
        let mut cycle_start = Instant::now();
        let mut last = Instant::now();
        let mut deltas: Vec<f64> = Vec::with_capacity(256);
        let mut msg = MSG::default();
        let label = format!("b-{idx}");

        while !stop.load(Ordering::SeqCst) {
            WaitForSingleObjectEx(waitable, 1000, true);
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let now = Instant::now();
            let dt_ms = (now - last).as_secs_f64() * 1000.0;
            last = now;
            deltas.push(dt_ms);
            if deltas.len() >= 120 {
                record_frames(&label, &deltas[1..]);
                deltas.clear();
                deltas.push(0.0);
            }
            let pinned = *PINNED.lock().unwrap();
            if let Some(p) = pinned {
                if p != rect {
                    rect = p;
                    cycle_start = now;
                }
            } else if (now - cycle_start).as_secs_f32() > 2.0 {
                rect = targets.next(scale);
                cycle_start = now;
            }
            let goal = (rect[0] + rect[2] * 0.62, rect[1] + rect[3] * 0.7);
            let mut rem = (dt_ms as f32 / 1000.0).min(0.1);
            while rem > 0.0 {
                let h = rem.min(1.0 / 240.0);
                vel.0 += (-k * (pos.0 - goal.0) - c * vel.0) * h;
                vel.1 += (-k * (pos.1 - goal.1) - c * vel.1) * h;
                pos.0 += vel.0 * h;
                pos.1 += vel.1 * h;
                rem -= h;
            }
            let t = (now - cycle_start).as_secs_f32();
            let appear = (t / 0.18).min(1.0);
            let ph = (t / 0.82) % 2.0;
            let pulse = 0.68 + 0.24 * ease_in_out(if ph < 1.0 { ph } else { 2.0 - ph });

            dc.BeginDraw();
            dc.SetTransform(&Matrix3x2::identity());
            dc.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));

            let pad = 6.0 * scale;
            let (rx, ry, rw, rh) = (rect[0] - pad, rect[1] - pad, rect[2] + 2.0 * pad, rect[3] + 2.0 * pad);
            let s = 0.98 + 0.02 * appear;
            let (ccx, ccy) = (rx + rw / 2.0, ry + rh / 2.0);
            let (rx, ry, rw, rh) = (ccx - rw * s / 2.0, ccy - rh * s / 2.0, rw * s, rh * s);
            let radius = (rw.min(rh) * 0.05).clamp(10.0 * scale, 30.0 * scale);
            let mut inset = 0.0;
            let alphas = [0.10, 0.16, 0.24, 0.34, 0.50];
            for i in 0..5 {
                let wdt = (5 - i) as f32 * scale;
                let o = inset + wdt / 2.0;
                inset += wdt;
                sage.SetOpacity(alphas[4 - i] * 0.55 * pulse * appear);
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: rx + o, top: ry + o, right: rx + rw - o, bottom: ry + rh - o },
                    radiusX: (radius - o).max(1.0),
                    radiusY: (radius - o).max(1.0),
                };
                dc.DrawRoundedRectangle(&rr, &sage, wdt, None);
            }
            for i in 1..4 {
                let o = -(i as f32) * 1.6 * scale;
                sage.SetOpacity(0.12 / i as f32 * pulse * appear);
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: rx + o, top: ry + o, right: rx + rw - o, bottom: ry + rh - o },
                    radiusX: radius - o,
                    radiusY: radius - o,
                };
                dc.DrawRoundedRectangle(&rr, &sage, 1.6 * scale, None);
            }
            sage.SetOpacity(0.78 * appear);
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: rx, top: ry, right: rx + rw, bottom: ry + rh },
                radiusX: radius,
                radiusY: radius,
            };
            dc.DrawRoundedRectangle(&rr, &sage, 1.4 * scale, None);

            let (ox, oy) = (pos.0 + 0.30 * size, pos.1 + 0.40 * size);
            let (gx, gy) = (ox + 0.101 * size, oy + 0.124 * size);
            for (i, a) in [0.10f32, 0.07, 0.04].iter().enumerate() {
                sage.SetOpacity(*a);
                let rad = 0.30 * size + (i as f32 + 1.0) * 3.3 * scale;
                dc.FillEllipse(&D2D1_ELLIPSE { point: pt(gx, gy), radiusX: rad, radiusY: rad }, &sage);
            }
            black.SetOpacity(0.3);
            dc.SetTransform(&Matrix3x2::translation(ox, oy + 1.0 * scale));
            dc.DrawGeometry(&geo, &black, 0.14 * size, &round);
            dc.SetTransform(&Matrix3x2::translation(ox, oy));
            dc.DrawGeometry(&geo, &white, 0.14 * size, &round);
            sage.SetOpacity(1.0);
            dc.FillGeometry(&geo, &sage, None);
            dc.DrawGeometry(&geo, &carbon, 0.055 * size, &round);
            let (fx, fy) = (0.096 * size, 0.104 * size);
            let (gzx, gzy) = (-0.5 * 0.035 * size, -0.4 * 0.03 * size);
            let len = 0.085 * 1.15 * size;
            for sx in [-1.0f32, 1.0] {
                let ex = fx + sx * 0.085 * size + gzx;
                let ey = fy - 0.03 * size + gzy;
                dc.DrawLine(pt(ex, ey - len / 2.0), pt(ex, ey + len / 2.0), &carbon, 0.072 * 1.15 * size, &round);
            }
            dc.EndDraw(None, None)?;
            sc.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        if !deltas.is_empty() {
            record_frames(&label, &deltas[1..]);
        }
        let _ = DestroyWindow(hwnd);
        log(&format!("native overlay {idx} down"));
        Ok(())
    }
}
