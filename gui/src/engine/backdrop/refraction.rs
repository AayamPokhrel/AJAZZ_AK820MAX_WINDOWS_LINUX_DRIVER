//! Refract light from the live Windows host backdrop at glass boundaries.
//! Curved clips constrain each redirected view to a depth interval in the
//! bevel. No desktop image is read back into the process.
use crate::engine::{
    math::{pos2, vec2, Rect},
    paint::{DrawCmd, DrawList, Lens},
};
use windows::{
    core::{implement, Interface, Result},
    Foundation::Numerics::{Vector2, Vector3},
    Graphics::{IGeometrySource2D, IGeometrySource2D_Impl},
    System::{DispatcherQueue, DispatcherQueueController},
    UI::Composition::{Desktop::DesktopWindowTarget, *},
    Win32::{
        Foundation::HWND,
        Graphics::Direct2D::{
            Common::{D2D1_FILL_MODE_ALTERNATE, D2D_RECT_F},
            D2D1CreateFactory, ID2D1Factory, ID2D1Geometry, D2D1_FACTORY_TYPE_SINGLE_THREADED,
            D2D1_ROUNDED_RECT,
        },
        System::WinRT::{
            Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
            DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
            Graphics::Direct2D::{IGeometrySource2DInterop, IGeometrySource2DInterop_Impl},
        },
    },
};

// Sample the continuous ray profile at four depths in the bevel. DWM
// supplies band-limited light. The client shader evaluates it per pixel.
const BANDS: [(f32, f32, f32);4] = [
    (0.04, 0.17, 0.38),
    (0.17, 0.32, 0.27),
    (0.32, 0.50, 0.16),
    (0.50, 0.72, 0.07),
];

#[derive(Clone, Copy, PartialEq)]
struct Control {
    rect: Rect,
    clip: Rect,
    radius: f32,
    lens: Lens,
}

fn collect(list: &DrawList, scale: f32, window: Rect, out: &mut Vec<Control>) {
    out.clear();
    let physical = |r: Rect| Rect::from_min_max(
        pos2(r.min.x*scale, r.min.y*scale), pos2(r.max.x*scale, r.max.y*scale)
    );
    let mut clip = window;
    for cmd in &list.cmds {
        match cmd {
            DrawCmd::Clip(r) => clip = r.map(physical).unwrap_or(window).intersect(window),
            DrawCmd::Glass(g) => {
                let rect = physical(g.rect);
                let visible = rect.intersect(clip);
                let min_side = rect.width().min(rect.height());
                if !visible.is_positive() || min_side < 8. { continue; }
                if !g.kind.is_control() {
                    // Do not project a covered control onto a later sheet.
                    // A nested card, however, does not obscure its parent rim.
                    out.retain(|prev| {
                        let inner=prev.rect.shrink(prev.lens.bevel);
                        !prev.clip.intersects(visible) ||
                            (inner.contains(visible.min) && inner.contains(visible.max))
                    });
                }
                let lens = Lens::new(g.kind, min_side / scale);
                out.push(Control {
                    rect, clip: visible, radius: (g.radius*scale).min(min_side*0.5),
                    lens: Lens {bevel: lens.bevel*scale, thickness:lens.thickness*scale},
                });
            }
            _ => {}
        }
    }
}

pub(super) struct Desktop {
    target: DesktopWindowTarget,
    compositor: Compositor,
    root: ContainerVisual,
    foreground: SpriteVisual,
    frame:Option<super::frame::Frame>,
    source: SpriteVisual,
    overlay: ContainerVisual,
    factory: ID2D1Factory,
    size: Vector2,
    visible: bool,
    layers: Vec<Layer>,
    controls: Vec<Control>,
    _queue: Option<DispatcherQueueController>,
}

struct Layer {
    group: ContainerVisual,
    bands: Vec<(ContainerVisual,RedirectVisual)>,
    last: Option<Control>,
}

impl Desktop {
    pub fn new(hwnd: isize) -> Result<Self> {
        // SAFETY: we run on the window's UI thread. Keep the queue and
        // composition target alive for the lifetime of this window.
        let queue = if DispatcherQueue::GetForCurrentThread().is_err() {
            Some(unsafe{ CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT, apartmentType:DQTAT_COM_STA,
            })? })
        } else { None };
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        let target = unsafe {interop.CreateDesktopWindowTarget(HWND(hwnd),false)?};
        let factory: ID2D1Factory = unsafe{D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED,None)?};
        let root = compositor.CreateContainerVisual()?;
        let source = compositor.CreateSpriteVisual()?;
        let host=compositor.CreateHostBackdropBrush()?;
        source.SetBrush(&host)?;
        let foreground=compositor.CreateSpriteVisual()?;
        let overlay = compositor.CreateContainerVisual()?;
        root.Children()?.InsertAtBottom(&source)?;
        root.Children()?.InsertAtTop(&overlay)?;
        root.Children()?.InsertAtTop(&foreground)?;
        target.SetRoot(&root)?;
        Ok(Self {
            target, compositor, root, source, foreground, overlay, factory, frame:None, size:Vector2::default(), visible:true,
            layers:Vec::new(), controls:Vec::new(), _queue:queue,
        })
    }

    pub fn shared_framebuffer(&self)->bool {self.frame.as_ref().is_some_and(super::frame::Frame::is_shared)}

    pub fn present(&mut self,client: super::Client<'_>,active:bool)->Result<()> {
        let super::Client{gl,renderer,list,scale,dark,size:(w,h)}=client;
        let size=Vector2{X:w as f32,Y:h as f32};
        if active != self.visible {
            self.root.SetIsVisible(active)?;
            self.visible=active;
        }
        if !active {return Ok(());}
        if self.frame.is_none(){
            self.frame=Some(super::frame::Frame::new(&self.compositor,&self.foreground,gl,(w,h))?);
        }
        if let Some(frame)=&mut self.frame{
            frame.set_contrast(&self.compositor,&self.foreground,dark,scale)?;
            frame.present(gl,renderer,(w,h))?;
        }
        collect(list, scale, Rect::from_min_size(pos2(0.,0.),vec2(size.X,size.Y)), &mut self.controls);
        if self.size!=size {
            self.size=size;
            self.root.SetSize(size)?;
            self.foreground.SetSize(size)?;
            self.source.SetSize(size)?;
            self.overlay.SetSize(size)?;
            for layer in &mut self.layers {layer.last=None;}
        }
        while self.layers.len()>self.controls.len(){
            if let Some(layer)=self.layers.pop() {
                self.overlay.Children()?.Remove(&layer.group)?;
            }
        }
        for (i, &control) in self.controls.iter().enumerate() {
            if i==self.layers.len(){
                let group=self.compositor.CreateContainerVisual()?;
                let mut bands=Vec::with_capacity(BANDS.len());
                for &(_,_,opacity) in &BANDS {
                    let mask=self.compositor.CreateContainerVisual()?;
                    let ray=self.compositor.CreateRedirectVisualWithSourceVisual(&self.source)?;
                    ray.SetOpacity(opacity)?;
                    mask.Children()?.InsertAtTop(&ray)?;
                    group.Children()?.InsertAtTop(&mask)?;
                    bands.push((mask,ray));
                }
                self.overlay.Children()?.InsertAtTop(&group)?;
                self.layers.push(Layer{group,bands,last:None});
            }
            self.layers[i].update(&self.compositor,&self.factory,size,control)?;
        }
        Ok(())
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.frame=None;
        let _ = self.target.Close();
        let _ = self.compositor.Close();
    }
}

impl Layer {
    fn update(&mut self,c:&Compositor,f:&ID2D1Factory,size:Vector2,control:Control)->Result<()> {
        if self.last == Some(control) { return Ok(()); }
        let Control{rect,clip,radius,lens}=control;
        let geometry_changed = self.last.is_none_or(|prev|
            prev.rect.size() != rect.size() || prev.radius!=radius || prev.lens!=lens);
        let (w,h)=(rect.width(),rect.height());
        let local=Vector2{X:w,Y:h};
        self.group.SetOffset(Vector3{X:rect.min.x,Y:rect.min.y,Z:0.})?;
        self.group.SetSize(local)?;
        self.group.SetClip(&c.CreateInsetClipWithInsets(
            clip.left()-rect.left(),clip.top()-rect.top(),rect.right()-clip.right(),rect.bottom()-clip.bottom(),
        )?)?;
        for ((mask,ray),(near,far,_)) in self.bands.iter().zip(BANDS) {
            let start=lens.bevel*near;
            let end=lens.bevel*far;
            if geometry_changed {
                mask.SetSize(local)?;
                mask.SetClip(&ring(c,f,local,radius,start,end)?)?;
                ray.SetSize(size)?;
            }
            // Inverse-map the two axes about the control's center. At this
            // depth the edge receives light from 'travel' pixels inward.
            let depth=(start+end)*0.5;
            let travel=lens.offset(depth);
            let zoom=|length:f32|1./(1.-(travel/(0.5*length-depth)).min(0.65));
            let (sx,sy)=(zoom(w),zoom(h));
            ray.SetScale(Vector3{X:sx,Y:sy,Z:1.})?;
            ray.SetOffset(Vector3{
                X:0.5*w-rect.center().x*sx,
                Y:0.5*h-rect.center().y*sy,
                Z:0.,
            })?;
        }
        self.last=Some(control);
        Ok(())
    }
}

// A geometric clip with an even-odd hole leaves the foreground label,
// its antialiasing and the flat portion of the lens completely untouched.
fn ring(c:&Compositor,factory:&ID2D1Factory,size:Vector2,r:f32,start:f32,end:f32)->Result<CompositionGeometricClip>{
    let path = |d:f32| -> Result<ID2D1Geometry>{
        let radius=(r-d).max(0.);
        let rounded = D2D1_ROUNDED_RECT{
            rect:D2D_RECT_F{left:d,top:d,right:size.X-d,bottom:size.Y-d},
            radiusX:radius,radiusY:radius
        };
        // SAFETY: nonempty local coordinates and an initialized D2D factory.
        unsafe{factory.CreateRoundedRectangleGeometry(&rounded)?.cast()}
    };
    let paths=[Some(path(start)?),Some(path(end)?)];
    // SAFETY: the two live geometries were created by this same factory.
    let group=unsafe{factory.CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE,&paths)?};
    let source:IGeometrySource2D=PathSource(group.cast()?).into();
    let path=CompositionPath::Create(&source)?;
    c.CreateGeometricClipWithGeometry(&c.CreatePathGeometryWithPath(&path)?)
}

#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct PathSource(ID2D1Geometry);
impl IGeometrySource2D_Impl for PathSource {}
impl IGeometrySource2DInterop_Impl for PathSource {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> { Ok(self.0.clone()) }
    fn TryGetGeometryUsingFactory(&self,_:Option<&ID2D1Factory>) -> Result<ID2D1Geometry> { self.GetGeometry() }
}
