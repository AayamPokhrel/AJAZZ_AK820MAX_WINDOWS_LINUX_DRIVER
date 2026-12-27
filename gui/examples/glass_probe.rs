//! Test the production optical path with two windows owned by this process.
//! `-- foreground` briefly displays a chart and samples only its test points.
#[cfg(windows)]
mod win_probe {
    use ak820_gui::engine::{
        backdrop::{BackdropBackend,BackdropController},
        math::{pos2, vec2, Rect, Color32},
        paint::{DrawList, SurfaceKind},
        runner::OffscreenGl,
    };
    use ak820_gui::theme;
    use raw_window_handle::{HasWindowHandle,RawWindowHandle};
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::{HWND,POINT,RECT},
        Graphics::{Dwm::DwmFlush, Gdi::{ClientToScreen, CreateSolidBrush, DeleteObject, FillRect, GetDC, GetPixel, ReleaseDC,UpdateWindow}},
        UI::WindowsAndMessaging::*,
    };

    struct Chart { hwnd:HWND, front:HWND, origin:POINT }
    impl Chart {
        fn create(front:HWND)->Self {
            let mut origin=POINT{x:0,y:0};
            let class:Vec<u16>="STATIC\0".encode_utf16().collect();
            let title:Vec<u16>="Glass calibration\0".encode_utf16().collect();
            unsafe {
                ShowWindow(front,SW_SHOWNORMAL);
                SetWindowPos(front,HWND_TOPMOST,0,0,0,0,SWP_NOSIZE|SWP_NOMOVE|SWP_SHOWWINDOW);
                SetForegroundWindow(front);
                ClientToScreen(front,&mut origin);
                let hwnd=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,class.as_ptr(),title.as_ptr(),
                    WS_POPUP,origin.x,origin.y,640,480,null_mut(),null_mut(),null_mut(),null_mut());
                assert!(!hwnd.is_null());
                SetWindowPos(hwnd,front,origin.x,origin.y,640,480,SWP_SHOWWINDOW|SWP_NOACTIVATE);
                UpdateWindow(hwnd);
                Self{hwnd,front,origin}
            }
        }

        fn paint(&self, reverse:bool) {
            unsafe{
                let dc=GetDC(self.hwnd);
                for i in 0..2 {
                    let r=RECT{left:i*320,top:0,right:(i+1)*320,bottom:480};
                    let brush=CreateSolidBrush(if (i==1)^reverse {0xffff00} else {0x0000ff});
                    FillRect(dc,&r,brush);
                    DeleteObject(brush);
                }
                ReleaseDC(self.hwnd,dc);
            }
        }

        fn samples(&self)->[u32;8] {
            unsafe {
                DwmFlush();
                let mut current=POINT{x:0,y:0};
                ClientToScreen(self.front,&mut current);
                assert_eq!((current.x,current.y),(self.origin.x,self.origin.y),"probe moved");
                let points=[(320,160),(320,320),(440,160),(202,320),(100,40),(540,40),(320,40),(110,90)]
                    .map(|(x,y)|POINT{x:x+current.x,y:y+current.y});
                assert!(GetWindow(self.front,GW_HWNDNEXT)==self.hwnd &&
                    points.iter().all(|&p|WindowFromPoint(p)==self.front),"test chart is occluded");
                let dc=GetDC(null_mut());
                let samples=points.map(|p| GetPixel(dc,p.x,p.y));
                ReleaseDC(null_mut(),dc);
                assert!(!samples.contains(&u32::MAX));
                samples
            }
        }
    }
    impl Drop for Chart {
        fn drop(&mut self) { unsafe { DestroyWindow(self.hwnd); } }
    }
    fn pump(){
        unsafe{
            let mut m=std::mem::zeroed();
            for _ in 0..24 {
                if PeekMessageW(&mut m,null_mut(),0,0,PM_REMOVE)==0 {break;}
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    pub fn run(foreground:bool){
        let mut gl=if foreground {OffscreenGl::visible(640,480,1.,"Studio lens test")}else{OffscreenGl::new(640,480,1.)}.expect("create test GL window");
        let mut backdrop=BackdropController::default();
        let state=backdrop.install(&gl.window,false,false);
        println!("Backdrop {state:?}");
        if state.backend==BackdropBackend::None {println!("No live backdrop with current OS settings");return;}
        let draw=|gl:&mut OffscreenGl|{
            gl.render_and_capture(theme::build_palette(false,false,true),[0.;4],|ui|{
                ui.draw.rect_filled(Rect::from_min_size(pos2(100.,80.),vec2(20.,20.)), 0., Color32::from_rgb(25,240,52));
                // Both rim samples use x=320, one looks right and one left.
                for (x,y,kind) in [(319.,142.,SurfaceKind::Selection),(82.,302.,SurfaceKind::Button)] {
                    ui.glass_surface(Rect::from_min_size(pos2(x,y),vec2(240.,36.)),10.,kind,0.,None);
                }
            });
        };
        draw(&mut gl);
        backdrop.present_lenses(&gl.gl,&gl.renderer,&gl.ui.draw,1.);
        println!("Native foreground shared={}",backdrop.shared_framebuffer());
        assert_eq!(backdrop.state().backend,BackdropBackend::DwmHost);
        if !foreground {return;}
        let RawWindowHandle::Win32(win)=gl.window.window_handle().unwrap().as_raw() else{unreachable!()};
        let chart=Chart::create(win.hwnd.get() as HWND);
        let blank=DrawList::new();
        let chroma=|p:u32| ((p>>16)&255) as i32-(p&255) as i32;
        let mut response=[0;2];
        for (index,reverse) in [false,true].into_iter().enumerate(){
            let mut pass=[[0;8];2];
            for (on,samples) in pass.iter_mut().enumerate(){
                for tick in 0..9 {
                    pump();
                    if tick==0 || tick==4 {chart.paint(reverse);}
                    draw(&mut gl);
                    backdrop.present_lenses(&gl.gl,&gl.renderer,if on==0{&blank}else{&gl.ui.draw},1.);
                }
                *samples=chart.samples();
                println!("reverse={reverse} native={on} BGR {samples:06x?}");
            }
            let [off,on]=pass;
            let difference=|i:usize| chroma(on[i])-chroma(off[i]);
            response[index]=difference(0)-difference(1);
            for i in 2..=3 {
                assert!(difference(i).abs()<=5,"label area changed");
            }
            assert!((chroma(on[4])-chroma(on[5])).abs()>400,"desktop light missing or tinted");
            assert!(chroma(on[6]).abs()<40,"unfiltered desktop detail through the base");
            for image in [off,on] {
                assert_eq!(image[7],0x34f019,"foreground marker missing, inverted or recolored");
            }
        }
        println!("Opposing rim shifts {response:?}");
        assert!(response[0]>6 && response[1]< -6,"desktop light did not bend toward the controls");
    }
}
fn main() {
    let fg = std::env::args().any(|a| a == "foreground");
    #[cfg(windows)]
    win_probe::run(fg);
    #[cfg(not(windows))]
    {
        let _ = fg;
        println!("glass_probe Win32 probe skipped on non-Windows platform.");
    }
}
