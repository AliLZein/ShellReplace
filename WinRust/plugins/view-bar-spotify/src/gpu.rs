//! Placa de video: imagens prontas viram retangulos e pecas 3D. O Direct2D pinta as imagens so quando algo nelas muda.
use crate::{cover::Pic, gfx::Gfx};
use windows::{Win32::{Foundation::*, Graphics::{Direct2D::{Common::*, *}, Direct3D::*, Direct3D11::*, DirectComposition::*, Dxgi::{Common::*, *}}}, core::*};

/// Um canto: lugar ja projetado, ponto da imagem e um valor livre.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct V { pub p: [f32; 4], pub uv: [f32; 2], pub e: f32 }

/// O que os efeitos recebem; mesma ordem do fundo.hlsl.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Const { pub cold: [f32; 4], pub hot: [f32; 4], pub mid: [f32; 4], pub t: [f32; 4], pub k: [f32; 4] }

#[derive(Clone, Copy)]
pub enum Fx { Neon, Flame, Chrome, Smoke, Liquid, Fog, Image, Flat, Veil, Wave, Face }
macro_rules! cso { ($($n:literal),*) => { [$(include_bytes!(concat!("../fx/", $n, ".cso")) as &[u8]),*] } }
static CODE: [&[u8]; 11] = cso!["neon", "flame", "chrome", "smoke", "liquid", "fog", "image", "flat", "veil", "wave", "face"];

pub struct Tex { tex: ID3D11Texture2D, pub srv: ID3D11ShaderResourceView, pub w: u32, pub h: u32 }
/// Alvo de desenho que depois vira imagem; com msaa, as bordas saem lisas.
pub struct Target { pub tex: Tex, rtv: ID3D11RenderTargetView, ms: Option<ID3D11Texture2D> }
/// Imagem pintada pelo Direct2D, com medidas proprias.
pub struct Sprite { pub tex: Tex, bmp: ID2D1Bitmap1, scale: f64, mips: bool }

const MAX: usize = 1200;
const BGRA: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

pub struct Gpu {
    pub dev: ID3D11Device, ctx: ID3D11DeviceContext, pub g: Gfx, d2: ID2D1DeviceContext,
    swap: IDXGISwapChain1, back: ID3D11RenderTargetView, comp: IDCompositionDevice, visual: IDCompositionVisual,
    vs: ID3D11VertexShader, ps: Vec<ID3D11PixelShader>, layout: ID3D11InputLayout, vb: ID3D11Buffer, cb: ID3D11Buffer, blend: ID3D11BlendState, solid: ID3D11BlendState, smp: ID3D11SamplerState, rast: ID3D11RasterizerState,
    pub w: u32, pub h: u32,
}

fn made<T>(f: impl FnOnce(Option<*mut Option<T>>) -> Result<()>) -> Result<T> { let mut o = None; f(Some(&mut o))?; o.ok_or_else(Error::empty) }

impl Gpu {
    pub fn new(w: u32, h: u32) -> Result<Gpu> {
        unsafe {
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            let open = |kind, flags| { let (mut d, mut c) = (None, None); D3D11CreateDevice(None, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c)).map(|_| (d.unwrap(), c.unwrap())) };
            // sem placa de video (maquina virtual, por exemplo), o Windows desenha pelo processador
            let (dev, ctx) = open(D3D_DRIVER_TYPE_HARDWARE, flags | D3D11_CREATE_DEVICE_VIDEO_SUPPORT).or_else(|_| open(D3D_DRIVER_TYPE_HARDWARE, flags)).or_else(|_| open(D3D_DRIVER_TYPE_WARP, flags))?;
            let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true); // o video decodifica em outra tarefa
            let dxgi: IDXGIDevice1 = dev.cast()?;
            let _ = dxgi.SetMaximumFrameLatency(1);
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let d2 = d2d.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let g = Gfx::over(d2.cast()?, None, d2d.cast()?)?;

            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 { Width: w, Height: h, Format: BGRA, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default() };
            let swap = factory.CreateSwapChainForComposition(&dev, &desc, None)?;
            let buf: ID3D11Texture2D = swap.GetBuffer(0)?;
            let back = made(|o| dev.CreateRenderTargetView(&buf, None, o))?;
            let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let visual = comp.CreateVisual()?;
            visual.SetContent(&swap)?;

            let code = include_bytes!("../fx/vs.cso");
            let vs = made(|o| dev.CreateVertexShader(code, None, o))?;
            let ps = CODE.iter().map(|c| made(|o| dev.CreatePixelShader(c, None, o))).collect::<Result<Vec<_>>>()?;
            let el = |name: PCSTR, i, f, at| D3D11_INPUT_ELEMENT_DESC { SemanticName: name, SemanticIndex: i, Format: f, InputSlot: 0, AlignedByteOffset: at, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 };
            let layout = made(|o| dev.CreateInputLayout(&[el(s!("POSITION"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0), el(s!("TEXCOORD"), 0, DXGI_FORMAT_R32G32_FLOAT, 16), el(s!("TEXCOORD"), 1, DXGI_FORMAT_R32_FLOAT, 24)], code, o))?;
            let buffer = |size: usize, bind: D3D11_BIND_FLAG| made(|o| dev.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: bind.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() }, None, o));
            let (vb, cb) = (buffer(MAX * size_of::<V>(), D3D11_BIND_VERTEX_BUFFER)?, buffer(size_of::<Const>(), D3D11_BIND_CONSTANT_BUFFER)?);
            let mix = |on: bool| {
                let mut b = D3D11_BLEND_DESC::default();
                b.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: on.into(), SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_INV_SRC_ALPHA, BlendOp: D3D11_BLEND_OP_ADD, SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: 15 };
                made(|o| dev.CreateBlendState(&b, o))
            };
            let (blend, solid) = (mix(true)?, mix(false)?);
            let smp = made(|o| dev.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() }, o))?;
            let rast = made(|o| dev.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), MultisampleEnable: true.into(), ..Default::default() }, o))?;
            Ok(Gpu { dev, ctx, g, d2, swap, back, comp, visual, vs, ps, layout, vb, cb, blend, solid, smp, rast, w, h })
        }
    }

    // ---------- imagens ----------

    fn texture(&self, w: u32, h: u32, bind: D3D11_BIND_FLAG, mips: bool, samples: u32, px: Option<&[u8]>) -> Result<ID3D11Texture2D> {
        let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: if mips { 0 } else { 1 }, ArraySize: 1, Format: BGRA, SampleDesc: DXGI_SAMPLE_DESC { Count: samples, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind.0 as u32, CPUAccessFlags: 0, MiscFlags: if mips { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 } };
        let data = px.map(|p| D3D11_SUBRESOURCE_DATA { pSysMem: p.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 });
        unsafe { made(|o| self.dev.CreateTexture2D(&d, data.as_ref().map(|d| d as _), o)) }
    }
    fn view(&self, tex: ID3D11Texture2D, w: u32, h: u32) -> Result<Tex> { Ok(Tex { srv: unsafe { made(|o| self.dev.CreateShaderResourceView(&tex, None, o))? }, tex, w, h }) }

    pub fn picture(&self, p: &Pic) -> Result<Tex> {
        let (w, h) = (p.w as u32, p.h as u32);
        self.view(self.texture(w, h, D3D11_BIND_SHADER_RESOURCE, false, 1, Some(&p.px))?, w, h)
    }

    pub fn target(&self, w: u32, h: u32, smooth: bool) -> Result<Target> {
        let tex = self.view(self.texture(w, h, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET, false, 1, None)?, w, h)?;
        let ms = if smooth { Some(self.texture(w, h, D3D11_BIND_RENDER_TARGET, false, 4, None)?) } else { None };
        let rtv = unsafe { made(|o| self.dev.CreateRenderTargetView(ms.as_ref().unwrap_or(&tex.tex), None, o))? };
        Ok(Target { tex, rtv, ms })
    }
    pub fn surface(t: &Target) -> Option<IUnknown> { t.tex.tex.cast().ok() }

    pub fn sprite(&self, w: f64, h: f64, scale: f64, mips: bool) -> Result<Sprite> {
        let (pw, ph) = ((w * scale).ceil().max(1.0) as u32, (h * scale).ceil().max(1.0) as u32);
        let tex = self.view(self.texture(pw, ph, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET, mips, 1, None)?, pw, ph)?;
        let bmp = unsafe {
            let s: IDXGISurface = if mips {
                // o Direct2D so aceita uma imagem de um nivel: pinta em outra e copia
                self.texture(pw, ph, D3D11_BIND_RENDER_TARGET, false, 1, None)?.cast()?
            } else { tex.tex.cast()? };
            let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: BGRA, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() };
            self.d2.CreateBitmapFromDxgiSurface(&s, Some(&p))?
        };
        Ok(Sprite { tex, bmp, scale, mips })
    }

    pub fn paint(&self, s: &Sprite, draw: impl FnOnce(&Gfx)) {
        unsafe {
            self.d2.SetTarget(&s.bmp);
            self.d2.SetDpi(96.0 * s.scale as f32, 96.0 * s.scale as f32);
            self.d2.BeginDraw();
            self.d2.SetTransform(&windows_numerics::Matrix3x2::identity());
            self.d2.Clear(Some(&D2D1_COLOR_F::default()));
            draw(&self.g);
            let _ = self.d2.EndDraw(None, None);
            self.d2.SetTarget(None);
            if s.mips && let Ok(from) = s.bmp.GetSurface().and_then(|s| s.cast::<ID3D11Texture2D>()) {
                self.ctx.CopySubresourceRegion(&s.tex.tex, 0, 0, 0, 0, &from, 0, None);
                self.ctx.GenerateMips(&s.tex.srv);
            }
        }
    }

    // ---------- quadro ----------

    /// Comeca a desenhar na tela (None) ou em um alvo, limpando com a cor dada. part = so um pedaco do alvo.
    pub fn begin(&self, to: Option<&Target>, clear: Option<[f32; 4]>, part: Option<(u32, u32)>) {
        let (rtv, w, h) = to.map_or((&self.back, self.w, self.h), |t| (&t.rtv, t.tex.w, t.tex.h));
        let (w, h) = part.unwrap_or((w, h));
        unsafe {
            let c = &self.ctx;
            c.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            if let Some(k) = clear { c.ClearRenderTargetView(rtv, &k) }
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.RSSetState(&self.rast);
            c.IASetInputLayout(&self.layout);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.IASetVertexBuffers(0, 1, Some(&Some(self.vb.clone())), Some(&(size_of::<V>() as u32)), Some(&0));
            c.VSSetShader(&self.vs, None);
            c.PSSetSamplers(0, Some(&[Some(self.smp.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
        }
    }

    /// Termina um alvo com bordas lisas.
    pub fn end(&self, t: &Target) { if let Some(ms) = &t.ms { unsafe { self.ctx.ResolveSubresource(&t.tex.tex, 0, ms, 0, BGRA) } } }

    /// Triangulos com um efeito. over = mistura com o que ja esta la.
    pub fn draw(&self, fx: Fx, img: Option<&ID3D11ShaderResourceView>, v: &[V], c: &Const, over: bool) {
        if v.is_empty() || v.len() > MAX { return }
        unsafe {
            let x = &self.ctx;
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if x.Map(&self.vb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_err() { return }
            std::ptr::copy_nonoverlapping(v.as_ptr(), m.pData as *mut V, v.len());
            x.Unmap(&self.vb, 0);
            if x.Map(&self.cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_err() { return }
            *(m.pData as *mut Const) = *c;
            x.Unmap(&self.cb, 0);
            x.OMSetBlendState(if over { &self.blend } else { &self.solid }, None, u32::MAX);
            x.PSSetShader(&self.ps[fx as usize], None);
            x.PSSetShaderResources(0, Some(&[img.cloned()]));
            x.Draw(v.len() as u32, 0);
            x.PSSetShaderResources(0, Some(&[None]));
        }
    }

    /// Mostra o quadro. Erro = a placa de video reiniciou.
    pub fn show(&self) -> Result<()> { unsafe { self.swap.Present(0, DXGI_PRESENT::default()).ok() } }

    /// Lugar onde a cena pode aparecer em uma janela.
    pub fn place(&self, h: HWND) -> Result<IDCompositionTarget> { unsafe { self.comp.CreateTargetForHwnd(h, true) } }
    /// Tira a cena de uma janela e poe em outra.
    pub fn move_to(&self, from: Option<&IDCompositionTarget>, to: &IDCompositionTarget) -> Result<()> {
        unsafe { if let Some(f) = from { f.SetRoot(None)? } to.SetRoot(&self.visual)?; self.comp.Commit() }
    }

    /// Copia do ultimo quadro, so para os testes.
    pub fn photo(&self) -> Result<Pic> {
        unsafe {
            let from: ID3D11Texture2D = self.back.GetResource()?.cast()?;
            let d = D3D11_TEXTURE2D_DESC { Width: self.w, Height: self.h, MipLevels: 1, ArraySize: 1, Format: BGRA, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
            let copy = made(|o| self.dev.CreateTexture2D(&d, None, o))?;
            self.ctx.CopyResource(&copy, &from);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let px = (0..self.h).flat_map(|y| std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), self.w as usize * 4).to_vec()).collect();
            self.ctx.Unmap(&copy, 0);
            Ok(Pic { w: self.w as usize, h: self.h as usize, px })
        }
    }
}

/// Dois triangulos: cantos na ordem cima-esquerda, cima-direita, baixo-direita, baixo-esquerda.
pub fn quad(p: [[f32; 4]; 4], uv: [f32; 2]) -> [V; 6] {
    let t = [[0.0, 0.0], [uv[0], 0.0], uv, [0.0, uv[1]]];
    [0, 1, 2, 0, 2, 3].map(|i| V { p: p[i], uv: t[i], e: 0.0 })
}
pub fn full(uv: [f32; 2]) -> [V; 6] { quad([[-1.0, 1.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0], [1.0, -1.0, 0.0, 1.0], [-1.0, -1.0, 0.0, 1.0]], uv) }
