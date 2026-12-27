//! Windows 10/11 DWM backdrop & accessibility queries for `winit::window::Window`.

use std::mem::size_of;
use std::ptr;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_USE_HOSTBACKDROPBRUSH,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST,
};
use winit::window::Window;

use super::{BackdropBackend, BackdropState};

#[derive(Default)]
pub struct PlatformBackdrop {
    extended: bool,
    desktop: Option<super::refraction::Desktop>,
    unsupported: bool,
}

impl PlatformBackdrop {
    pub fn shared_framebuffer(&self)->bool{self.desktop.as_ref().is_some_and(|desktop|desktop.shared_framebuffer())}

    pub fn present_lenses(&mut self,client:super::Client<'_>,enabled:bool) -> bool {
        if let Some(desktop) = &mut self.desktop {
            if let Err(error)=desktop.present(client,enabled) {
                self.unsupported=true;
                self.desktop=None;
                tracing::warn!(%error, "Windows compositor lost, retaining client refraction");
                return false;
            }
        }
        true
    }

    pub fn apply(&mut self, window: &Window, dark: bool, solid: bool) -> BackdropState {
        let high_contrast = system_high_contrast();
        let reduce_transparency = system_reduce_transparency();
        let reduce_motion = system_reduce_motion();
        let prefers_dark = system_prefers_dark();

        let effective_solid = solid || high_contrast || reduce_transparency;
        let mut backend = BackdropBackend::None;

        if let Some(hwnd) = hwnd_from_window(window) {
            unsafe {
                let dark_flag: i32 = i32::from(dark);
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    (&dark_flag as *const i32).cast(),
                    size_of::<i32>() as u32,
                );

                // Disable the system material. Acrylic carries a gray tint
                // and may replace the desktop with a flat color when inactive.
                let backdrop_type = DWMSBT_NONE;
                let _ = DwmSetWindowAttribute(
                    hwnd, DWMWA_SYSTEMBACKDROP_TYPE as u32,
                    (&backdrop_type as *const i32).cast(), size_of::<i32>() as u32,
                );
                let host=i32::from(!effective_solid && !self.unsupported);
                let available = DwmSetWindowAttribute(hwnd,DWMWA_USE_HOSTBACKDROPBRUSH as u32,
                    (&host as *const i32).cast(),size_of::<i32>() as u32)>=0 && host!=0;
                if self.extended != available {
                    let margin = if available { -1 } else { 0 };
                    let margins = MARGINS { cxLeftWidth:margin,cxRightWidth:margin,cyTopHeight:margin,cyBottomHeight:margin };
                    self.extended = DwmExtendFrameIntoClientArea(hwnd, &margins)>=0 && available;
                }
                if available && self.extended {
                    if self.desktop.is_none() {
                        match super::refraction::Desktop::new(hwnd as isize) {
                            Ok(desktop)=>self.desktop=Some(desktop),
                            Err(error)=>{
                                self.unsupported=true;
                                tracing::warn!(%error,"Windows host backdrop unavailable, retaining client refraction");
                            }
                        }
                    }
                    if self.desktop.is_some(){backend=BackdropBackend::DwmHost;}
                }
            }
        }

        BackdropState {
            backend,
            high_contrast,
            reduce_transparency,
            reduce_motion,
            prefers_dark,
        }
    }
}

fn hwnd_from_window(window: &Window) -> Option<HWND> {
    let handle = window.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as HWND),
        _ => None,
    }
}

pub fn system_high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        dwFlags: 0,
        lpszDefaultScheme: ptr::null_mut(),
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        )
    };
    ok != 0 && (hc.dwFlags & HCF_HIGHCONTRASTON) != 0
}

pub fn system_reduce_motion() -> bool {
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    ok != 0 && enabled == 0
}

pub fn system_reduce_transparency() -> bool {
    read_personalize_dword("EnableTransparency\0") == Some(0)
}

pub fn system_prefers_dark() -> bool {
    read_personalize_dword("AppsUseLightTheme\0") == Some(0)
}

fn read_personalize_dword(value_ascii_nul: &str) -> Option<u32> {
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let val_name: Vec<u16> = value_ascii_nul.encode_utf16().collect();
    let mut data: u32 = 0;
    let mut data_size: u32 = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            val_name.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut data_size,
        )
    };
    if status == 0 {
        Some(data)
    } else {
        None
    }
}
