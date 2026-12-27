//! Adjust the ink on clear glass in DWM, without accessing desktop pixels.
//! The last source-atop operation preserves client alpha, including every
//! transparent pixel. A coverage mask excludes dense artwork and keycaps.
use windows::{
    core::{implement,Interface,Result,GUID,HSTRING,PCWSTR},
    Foundation::{IPropertyValue,PropertyValue},
    Graphics::Effects::*,
    UI::Composition::{CompositionBrush,CompositionSurfaceBrush,CompositionEffectSourceParameter,Compositor},
    Win32::{
        Foundation::{E_BOUNDS,E_INVALIDARG},
        Graphics::Direct2D::{CLSID_D2D1Composite,CLSID_D2D1ColorMatrix,CLSID_D2D1GaussianBlur,Common::*},
        System::WinRT::Graphics::Direct2D::{IGraphicsEffectD2D1Interop,IGraphicsEffectD2D1Interop_Impl,GRAPHICS_EFFECT_PROPERTY_MAPPING},
    },
};

type Source=IGraphicsEffectSource;
pub(super) fn ink(c:&Compositor,client:&CompositionSurfaceBrush,dark:bool,scale:f32)->Result<CompositionBrush>{
    let light:Source=CompositionEffectSourceParameter::Create(&"Light".into())?.cast()?;
    let content:Source=CompositionEffectSourceParameter::Create(&"Client".into())?.cast()?;
    let gain=if dark {20.0}else{-20.0};
    let base=if dark {0.03}else{0.99};
    // Use local luminance for ink polarity, keeping a narrow transition
    // so an entire glyph can cross a highlight without a sudden jump.
    let ink=matrix(light,[
        0.,0.,0.,gain*0.2126,
        0.,0.,0.,gain*0.7152,
        0.,0.,0.,gain*0.0722,
        0.,0.,0.,0.,
        base,base,base,0.5-gain*0.45
    ])?;
    let coverage=effect(CLSID_D2D1GaussianBlur,vec![content.clone()],vec![
        PropertyValue::CreateSingle(3.5*scale)?.cast()?,
        PropertyValue::CreateUInt32(1)?.cast()?,
        PropertyValue::CreateUInt32(1)?.cast()?,
    ]);
    let clear=matrix(coverage,[
        0.,0.,0.,0.,
        0.,0.,0.,0.,
        0.,0.,0.,0.,
        0.,0.,0.,-3.5,
        0.,0.,0.,2.28,
    ])?;
    let masked=compose(clear,ink,D2D1_COMPOSITE_MODE_SOURCE_IN)?;
    let out=compose(content,masked,D2D1_COMPOSITE_MODE_SOURCE_ATOP)?;
    let brush=c.CreateEffectFactory(&out.cast::<IGraphicsEffect>()?)?.CreateBrush()?;
    brush.SetSourceParameter(&"Light".into(),&c.CreateBackdropBrush()?)?;
    brush.SetSourceParameter(&"Client".into(),client)?;
    brush.cast()
}

fn compose(back:Source,front:Source,mode:D2D1_COMPOSITE_MODE)->Result<Source>{
    Ok(effect(CLSID_D2D1Composite,vec![back,front],vec![PropertyValue::CreateUInt32(mode.0 as u32)?.cast()?]))
}

fn matrix(input:Source,coefficients:[f32;20])->Result<Source>{
    Ok(effect(CLSID_D2D1ColorMatrix,vec![input],vec![
        PropertyValue::CreateSingleArray(&coefficients)?.cast()?,
        PropertyValue::CreateUInt32(D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED.0 as u32)?.cast()?,
        PropertyValue::CreateBoolean(true)?.cast()?,
    ]))
}

fn effect(id:GUID,sources:Vec<Source>,properties:Vec<IPropertyValue>)->Source{
    Effect{id,sources,properties}.into()
}

// Describe a fixed Direct2D graph without a separate Win2D runtime.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Effect {
    id:GUID,
    sources:Vec<Source>,
    properties:Vec<IPropertyValue>,
}
impl IGraphicsEffectSource_Impl for Effect {}
impl IGraphicsEffect_Impl for Effect {
    fn Name(&self) -> Result<HSTRING> {Ok(HSTRING::new())}
    fn SetName(&self,_:&HSTRING)->Result<()>{Err(E_INVALIDARG.into())}
}
impl IGraphicsEffectD2D1Interop_Impl for Effect {
    fn GetEffectId(&self)->Result<GUID>{Ok(self.id)}
    fn GetNamedPropertyMapping(&self,_:&PCWSTR,_:*mut u32,_:*mut GRAPHICS_EFFECT_PROPERTY_MAPPING)->Result<()>{
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self)->Result<u32>{Ok(self.properties.len() as u32)}
    fn GetProperty(&self,i:u32)->Result<IPropertyValue>{self.properties.get(i as usize).cloned().ok_or_else(||E_BOUNDS.into())}
    fn GetSourceCount(&self)->Result<u32>{Ok(self.sources.len() as u32)}
    fn GetSource(&self,i:u32)->Result<IGraphicsEffectSource>{self.sources.get(i as usize).cloned().ok_or_else(||E_BOUNDS.into())}
}
