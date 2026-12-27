//! Present Studio's premultiplied framebuffer *above* the native glass.
//! A WGL window surface would sit below every composition visual. A DXGI
//! composition swap chain gives the foreground its own independent layer.
use std::{ffi::c_void, rc::Rc};

use glow::HasContext;
use windows::{
    core::{Interface, Result, PCSTR},
    UI::Composition::{Compositor, SpriteVisual, CompositionStretch},
    Win32::{
        Foundation::{E_FAIL, HMODULE},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE,D3D_DRIVER_TYPE_UNKNOWN},
            Direct3D11::*,
            Dxgi::{Common::*,*},
            OpenGL::wglGetProcAddress,
        },
        System::WinRT::Composition::ICompositorInterop,
    },
};

use crate::engine::gpu::GpuRenderer;

pub(super) struct Frame {
    // Unregister GL resources before their underlying D3D device.
    shared:Option<SharedBuffer>,
    base:windows::UI::Composition::CompositionSurfaceBrush,
    style:Option<(bool,f32)>,
    chain: IDXGISwapChain1,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    size:(u32,u32),
    staging:Vec<u8>,
    allow_sharing:bool,
}

const FORMAT: DXGI_FORMAT=DXGI_FORMAT_R8G8B8A8_UNORM;

impl Frame {
    pub fn new(compositor:&Compositor, visual:&SpriteVisual, gl:&Rc<glow::Context>, size:(u32,u32))->Result<Self>{
        // SAFETY: All objects are created and used on the GL window thread.
        unsafe {
            let factory:IDXGIFactory2=CreateDXGIFactory1()?;
            // Match the GL device on hybrid laptops. WGL cannot share a
            // resource with a DXGI device on a different physical GPU.
            let vendor=gl.get_parameter_string(glow::VENDOR).to_ascii_lowercase();
            let wanted=if vendor.contains("nvidia"){0x10de}else if vendor.contains("amd")||vendor.contains("ati "){0x1002}else if vendor.contains("intel"){0x8086}else{0};
            let mut adapter=None;
            let mut i=0;
            while let Ok(candidate)=factory.EnumAdapters1(i){
                let mut desc=DXGI_ADAPTER_DESC1::default();
                candidate.GetDesc1(&mut desc)?;
                if desc.VendorId==wanted {
                    adapter=Some(candidate.cast::<IDXGIAdapter>()?);
                    break;
                }
                i+=1;
            }
            let mut device=None;
            let mut context=None;
            let driver=if adapter.is_some(){D3D_DRIVER_TYPE_UNKNOWN}else{D3D_DRIVER_TYPE_HARDWARE};
            D3D11CreateDevice(adapter.as_ref(),driver,HMODULE::default(),D3D11_CREATE_DEVICE_BGRA_SUPPORT,None,D3D11_SDK_VERSION,
                Some(&mut device),None,Some(&mut context))?;
            let device=device.ok_or(E_FAIL)?;
            let context=context.ok_or(E_FAIL)?;
            let desc=DXGI_SWAP_CHAIN_DESC1{
                Width:size.0,Height:size.1,Format:FORMAT,
                SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},
                BufferUsage:DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount:2,Scaling:DXGI_SCALING_STRETCH,
                SwapEffect:DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode:DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let chain=factory.CreateSwapChainForComposition(&device,&desc,None)?;
            let interop:ICompositorInterop=compositor.cast()?;
            let surface=interop.CreateCompositionSurfaceForSwapChain(&chain)?;
            let brush=compositor.CreateSurfaceBrushWithSurface(&surface)?;
            brush.SetStretch(CompositionStretch::Fill)?;
            visual.SetBrush(&brush)?;
            Ok(Self{base:brush,style:None,chain,device,context,size,shared:None,staging:Vec::new(),allow_sharing:std::env::var_os("AK820_TEST_CPU").is_none()})
        }
    }

    pub fn set_contrast(&mut self,c:&Compositor,visual:&SpriteVisual,dark:bool,scale:f32)->Result<()>{
        if self.style==Some((dark,scale)){return Ok(());}
        self.style=Some((dark,scale));
        match super::contrast::ink(c,&self.base,dark,scale) {
            Ok(brush)=>visual.SetBrush(&brush)?,
            Err(err)=>{ eprintln!("contrast error {err:?}");visual.SetBrush(&self.base)?; }
        }
        Ok(())
    }

    pub fn present(&mut self,gl:&Rc<glow::Context>,renderer:&GpuRenderer,size:(u32,u32))->Result<()> {
        let (w,h)=size;
        // SAFETY: never register a rotating DXGI back buffer with WGL.
        // GL writes a persistent interop texture and releases it before
        // D3D11 copies it to the current flip buffer.
        unsafe {
            if self.size!=size {
                self.shared=None;
                self.chain.ResizeBuffers(0,w,h,FORMAT,0)?;
                self.size=size;
            }
            let target:ID3D11Texture2D=self.chain.GetBuffer(0)?;
            if self.allow_sharing && self.shared.is_none(){
                self.shared=SharedBuffer::new(gl,&self.device,w,h);
                self.allow_sharing=self.shared.is_some();
                if self.allow_sharing {
                    tracing::debug!("Sharing Studio's GL framebuffer directly with DXGI");
                }else{
                    tracing::debug!("WGL sharing unavailable, uploading the client framebuffer");
                }
            }
            let src=renderer.scene_framebuffer().ok_or(E_FAIL)?;
            let copied=if let Some(shared)=&self.shared {
                let ready=shared.blit(src,w as i32,h as i32)?;
                if ready {self.context.CopyResource(&target,&shared.texture);}
                ready
            }else{false};
            if !copied {
                self.shared=None;
                self.allow_sharing=false;
                // Portable fallback for drivers without WGL_NV_DX_interop2.
                // Only our own GL scene is read. The desktop stays in DWM.
                let stride=w as usize*4;
                self.staging.resize(stride*h as usize,0);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER,Some(src));
                gl.read_pixels(0,0,w as i32,h as i32,glow::RGBA,glow::UNSIGNED_BYTE,glow::PixelPackData::Slice(&mut self.staging));
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER,None);
                let (top,bottom)=self.staging.split_at_mut((h/2) as usize*stride);
                for (a,b) in top.chunks_exact_mut(stride).zip(bottom.rchunks_exact_mut(stride)){
                    a.swap_with_slice(b);
                }
                self.context.UpdateSubresource(&target,0,None,self.staging.as_ptr().cast(),stride as u32,0);
            }
            self.chain.Present(1,0).ok()
        }
    }

    pub fn is_shared(&self)->bool {self.shared.is_some()}
}

// WGL_NV_DX_interop2 uses opaque driver handles, not Win32 kernel handles.
type Handle=*mut c_void;
type Open=unsafe extern "system" fn(Handle)->Handle;
type Close=unsafe extern "system" fn(Handle)->i32;
type Register=unsafe extern "system" fn(Handle,Handle,u32,u32,u32)->Handle;
type Unregister=unsafe extern "system" fn(Handle,Handle)->i32;
type Transfer=unsafe extern "system" fn(Handle,i32,*const Handle)->i32;

struct SharedBuffer {
    gl:Rc<glow::Context>,
    device:Handle,
    texture:ID3D11Texture2D,
    object:Handle,
    fbo:glow::Framebuffer,
    buffer:glow::Renderbuffer,
    unregister:Unregister,
    close:Close,
    lock:Transfer,
    unlock:Transfer,
}

impl SharedBuffer{
    unsafe fn new(gl:&Rc<glow::Context>,device:&ID3D11Device,w:u32,h:u32)->Option<Self>{
        // SAFETY: these are the exact extension signatures. Resolve all six
        // before creating handles so missing functions need no cleanup.
        macro_rules! proc {
            ($name:literal,$ty:ty)=>{{
                let addr=wglGetProcAddress(PCSTR(concat!($name,"\0").as_ptr()))?;
                if (addr as usize)<=3 || (addr as usize)==usize::MAX {return None;}
                std::mem::transmute::<unsafe extern "system" fn()->isize,$ty>(addr)
            }};
        }
        let open=proc!("wglDXOpenDeviceNV",Open);
        let close=proc!("wglDXCloseDeviceNV",Close);
        let register=proc!("wglDXRegisterObjectNV",Register);
        let unregister=proc!("wglDXUnregisterObjectNV",Unregister);
        let lock=proc!("wglDXLockObjectsNV",Transfer);
        let unlock=proc!("wglDXUnlockObjectsNV",Transfer);
        let desc=D3D11_TEXTURE2D_DESC{
            Width:w,Height:h,MipLevels:1,ArraySize:1,Format:FORMAT,
            SampleDesc:DXGI_SAMPLE_DESC{Count:1,Quality:0},
            Usage:D3D11_USAGE_DEFAULT,
            BindFlags:(D3D11_BIND_RENDER_TARGET.0|D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let mut texture=None;
        device.CreateTexture2D(&desc,None,Some(&mut texture)).ok()?;
        let texture=texture?;
        let fbo=gl.create_framebuffer().ok()?;
        let Ok(buffer)=gl.create_renderbuffer() else {gl.delete_framebuffer(fbo);return None;};
        let mut shared=Self{texture,gl:Rc::clone(gl),device:open(device.as_raw()),object:std::ptr::null_mut(),
            fbo,buffer,close,unregister,lock,unlock};
        if shared.device.is_null(){return None;}
        const WRITE_DISCARD:u32=2;
        shared.object=register(shared.device,shared.texture.as_raw(),buffer.0.get(),glow::RENDERBUFFER,WRITE_DISCARD);
        if shared.object.is_null(){return None;}
        Some(shared)
    }

    unsafe fn blit(&self,src:glow::Framebuffer,w:i32,h:i32)->Result<bool>{
        if (self.lock)(self.device,1,&self.object)==0{return Ok(false);}
        let gl=&self.gl;
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER,Some(self.fbo));
        gl.framebuffer_renderbuffer(glow::DRAW_FRAMEBUFFER,glow::COLOR_ATTACHMENT0,glow::RENDERBUFFER,Some(self.buffer));
        let complete=gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER)==glow::FRAMEBUFFER_COMPLETE;
        if complete {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER,Some(src));
            // GL and DXGI put the first scan line at opposite ends.
            gl.blit_framebuffer(0,0,w,h,0,h,w,0,glow::COLOR_BUFFER_BIT,glow::NEAREST);
        }
        gl.bind_framebuffer(glow::FRAMEBUFFER,None);
        if (self.unlock)(self.device,1,&self.object)==0{return Err(E_FAIL.into());}
        Ok(complete)
    }
}

impl Drop for SharedBuffer {
    fn drop(&mut self){
        // SAFETY: the runner drops the compositor before the window context.
        unsafe {
            self.gl.delete_framebuffer(self.fbo);
            if !self.object.is_null() {(self.unregister)(self.device,self.object);}
            if !self.device.is_null() {(self.close)(self.device);}
            self.gl.delete_renderbuffer(self.buffer);
        }
    }
}
