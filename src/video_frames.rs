// SPDX-License-Identifier: MPL-2.0
//! Windows delivers decoded video to a bounded D3D surface. Only the player
//! thread touches the immediate context. The UI consumes the newest frame.
use windows::{
    core::{Interface, Result},
    Graphics::DirectX::Direct3D11::IDirect3DSurface,
    Media::Playback::MediaPlayer,
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGISurface},
        },
        System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface,
    },
};
pub(super) struct Frames {
    ctx: ID3D11DeviceContext,
    target: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    surface: IDirect3DSurface,
    width: usize,
    height: usize,
}
impl Frames {
    pub fn new(w: u32, h: u32) -> Result<Self> {
        let scale = (960. / w as f64).min(540. / h as f64).min(1.);
        let width = (w as f64 * scale).round().max(1.) as u32;
        let height = (h as f64 * scale).round().max(1.) as u32;
        unsafe {
            let (mut device, mut context) = (None, None);
            let mut make = |driver| {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            make(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| make(D3D_DRIVER_TYPE_WARP))?;
            let dev = device.unwrap();
            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                ..Default::default()
            };
            let mut tex = None;
            dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let target = tex.unwrap();
            let surface =
                CreateDirect3D11SurfaceFromDXGISurface(&target.cast::<IDXGISurface>()?)?.cast()?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut staging = None;
            dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
            Ok(Self {
                ctx: context.unwrap(),
                target,
                staging: staging.unwrap(),
                surface,
                width: width as usize,
                height: height as usize,
            })
        }
    }
    pub fn read(&self, player: &MediaPlayer) -> Result<egui::ColorImage> {
        player.CopyFrameToVideoSurface(&self.surface)?;
        let mut pixels = Vec::with_capacity(self.width * self.height);
        unsafe {
            self.ctx.CopyResource(&self.staging, &self.target);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            // The mapped rows include driver padding. Only access visible BGRA bytes before Unmap.
            for y in 0..self.height {
                let ptr = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                let row = std::slice::from_raw_parts(ptr, self.width * 4);
                pixels.extend(
                    row.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| egui::Color32::from_rgb(p[2], p[1], p[0])),
                );
            }
            self.ctx.Unmap(&self.staging, 0);
        }
        Ok(egui::ColorImage {
            size: [self.width, self.height],
            pixels,
        })
    }
}
use eframe::egui;
