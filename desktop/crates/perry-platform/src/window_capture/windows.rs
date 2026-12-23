use std::thread::sleep;
use std::time::{Duration, Instant};

use ::windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind, GraphicsCaptureItem,
    GraphicsCaptureSession,
};
use ::windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use ::windows::Graphics::DirectX::DirectXPixelFormat;
use ::windows::Win32::Foundation::HMODULE;
use ::windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use ::windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Texture2D,
};
use ::windows::Win32::Graphics::Dxgi::IDXGIDevice;
use ::windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use ::windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use ::windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use ::windows::core::{Interface, factory};
use futures::channel::oneshot;
use futures::future::BoxFuture;

use super::{CapturedImage, WindowCapture, bgra_to_rgba, refuse_own};
use crate::displays::windows::PhysicalPixels;
use crate::service::{ServiceError, ServiceResult};
use crate::workspace::windows::{native_window, window_handle};
use crate::workspace::{ProtectedCheck, guard};

const FRAME_TIMEOUT: Duration = Duration::from_secs(2);

fn failed(error: ::windows::core::Error) -> ServiceError {
    ServiceError::Failed(error.message())
}

fn device() -> ServiceResult<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    // SAFETY: creates a hardware device with BGRA support into the two locals.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(failed)?;
    }
    match (device, context) {
        (Some(device), Some(context)) => Ok((device, context)),
        _ => Err(ServiceError::NotAvailable("no Direct3D device".into())),
    }
}

fn read_texture(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    width: u32,
    height: u32,
) -> ServiceResult<CapturedImage> {
    let mut description = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: reads the description of a live texture into a local, creates a CPU-readable copy of it, and maps that
    // copy only while its rows are converted; the mapped pointer is not kept past Unmap.
    unsafe {
        texture.GetDesc(&mut description);
        description.Usage = D3D11_USAGE_STAGING;
        description.BindFlags = 0;
        description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        description.MiscFlags = 0;
        let mut staging = None;
        device.CreateTexture2D(&description, None, Some(&mut staging)).map_err(failed)?;
        let staging = staging.ok_or_else(|| ServiceError::Failed("no staging texture".into()))?;
        context.CopyResource(&staging, texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).map_err(failed)?;
        let width = width.min(description.Width);
        let height = height.min(description.Height);
        let pitch = mapped.RowPitch as usize;
        let bytes = std::slice::from_raw_parts(mapped.pData as *const u8, pitch * height as usize);
        let image = bgra_to_rgba(bytes, pitch, width, height, true);
        context.Unmap(&staging, 0);
        image.ok_or_else(|| ServiceError::Failed("the captured frame was empty".into()))
    }
}

fn capture_window(window_id: u64) -> ServiceResult<CapturedImage> {
    let _physical = PhysicalPixels::enter();
    // SAFETY: joins this capture thread to the multithreaded apartment; WinRT objects below live on it.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(failed)?;
    // SAFETY: the handle was validated by `native_window` just before; a window closed since makes this fail.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(window_handle(window_id)) }.map_err(failed)?;
    let (device, context) = device()?;
    let dxgi: IDXGIDevice = device.cast().map_err(failed)?;
    // SAFETY: wraps a live DXGI device for WinRT.
    let direct3d: IDirect3DDevice =
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }.map_err(failed)?.cast().map_err(failed)?;
    let size = item.Size().map_err(failed)?;
    let pool =
        Direct3D11CaptureFramePool::CreateFreeThreaded(&direct3d, DirectXPixelFormat::B8G8R8A8UIntNormalized, 1, size)
            .map_err(failed)?;
    let session = pool.CreateCaptureSession(&item).map_err(failed)?;
    let _ = session.SetIsCursorCaptureEnabled(false);
    let _ = session.SetIsBorderRequired(false);
    session.StartCapture().map_err(failed)?;
    let deadline = Instant::now() + FRAME_TIMEOUT;
    let frame = loop {
        if let Ok(frame) = pool.TryGetNextFrame() {
            break Ok(frame);
        }
        if Instant::now() >= deadline {
            break Err(ServiceError::Failed("the window gave no frame; it may be minimized".into()));
        }
        sleep(Duration::from_millis(15));
    };
    let image = frame.and_then(|frame| {
        let content = frame.ContentSize().map_err(failed)?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface().map_err(failed)?.cast().map_err(failed)?;
        // SAFETY: asks a live surface for its Direct3D texture.
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }.map_err(failed)?;
        let image =
            read_texture(&device, &context, &texture, content.Width.max(0) as u32, content.Height.max(0) as u32);
        let _ = frame.Close();
        image
    });
    let _ = session.Close();
    let _ = pool.Close();
    image
}

/// Windows.Graphics.Capture of one window, occluded or not, without the yellow
/// border where Windows allows it and without the cursor. Refuses protected
/// apps' windows and Perry's own.
pub struct SystemWindowCapture {
    protected: ProtectedCheck,
}

impl SystemWindowCapture {
    pub fn new(protected: ProtectedCheck) -> Self {
        if let Ok(request) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) {
            let _ = request.join();
        }
        Self { protected }
    }
}

impl WindowCapture for SystemWindowCapture {
    fn can_capture(&self) -> bool {
        GraphicsCaptureSession::IsSupported().unwrap_or(false)
    }

    fn capture(&self, window_id: u64) -> BoxFuture<'_, ServiceResult<CapturedImage>> {
        let checked = {
            let _physical = PhysicalPixels::enter();
            match native_window(window_handle(window_id)) {
                None => Err(ServiceError::Failed(format!("no window {window_id}"))),
                Some(window) => refuse_own(window.process_id).and_then(|()| guard(&window.identity(), &self.protected)),
            }
        };
        let (reply, answer) = oneshot::channel();
        if checked.is_ok() {
            let spawned = std::thread::Builder::new().name("perry-window-capture".into()).spawn(move || {
                let _ = reply.send(capture_window(window_id));
            });
            if let Err(error) = spawned {
                return Box::pin(async move { Err(ServiceError::Failed(error.to_string())) });
            }
        }
        Box::pin(async move {
            checked?;
            answer.await.map_err(|_| ServiceError::Failed("the capture thread ended".into()))?
        })
    }
}
