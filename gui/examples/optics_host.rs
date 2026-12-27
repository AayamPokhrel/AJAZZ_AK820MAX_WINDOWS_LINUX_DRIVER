#![allow(unused)]
use ak820_gui::engine::backdrop::{BackdropController,BackdropBackend};
use ak820_gui::engine::runner::{GlassApp,OffscreenGl};
use ak820_gui::engine::math::{pos2,vec2,Rect,Color32};
use ak820_gui::theme;
use ak820_gui::app::Ak820App;
use ak820_gui::views::shell::AppTab;
use ak820_gui::preferences::Appearance;
use raw_window_handle::{HasWindowHandle,RawWindowHandle};
use windows_sys::Win32::{Foundation::{HWND,POINT,RECT},Graphics::{Dwm::DwmFlush,Gdi::*},UI::WindowsAndMessaging::*};
use std::ptr::null_mut;

struct Chart{front:HWND,hwnd:HWND,origin:POINT,w:i32,h:i32}
impl Chart{
    fn new(front:HWND,w:i32,h:i32)->Self {
        let mut origin=POINT{x:0,y:0};
        let class:Vec<u16>="STATIC\0".encode_utf16().collect();
        let title:Vec<u16>="Glass calibration panel\0".encode_utf16().collect();
        unsafe {
            ShowWindow(front,SW_SHOWNORMAL);
            SetWindowPos(front,HWND_TOPMOST,210,90,0,0,SWP_NOSIZE|SWP_SHOWWINDOW);
            SetForegroundWindow(front);
            ClientToScreen(front,&mut origin);
            let hwnd=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,class.as_ptr(),title.as_ptr(),
                WS_POPUP,origin.x-72,origin.y-72,w+144,h+144,null_mut(),null_mut(),null_mut(),null_mut());
            assert!(!hwnd.is_null());
            SetWindowPos(hwnd,front,origin.x-72,origin.y-72,w+144,h+144,SWP_SHOWWINDOW|SWP_NOACTIVATE);
            UpdateWindow(hwnd);
            Self{hwnd,front,origin,w,h}
        }
    }
    fn paint(&self, pattern:i32) {
        unsafe{
            let dc=GetDC(self.hwnd);
            let mut rect=|x:i32,y:i32,w:i32,h:i32,col:u32|{
                let brush=CreateSolidBrush(col);
                let r=RECT{left:x+72,right:x+w+72,top:y+72,bottom:y+72+h};
                FillRect(dc,&r,brush);
                DeleteObject(brush);
            };
            let w=self.w;let h=self.h;
            let base=match pattern{0=>0x201813,1=>0xeae7e2,2=>0x1c1917,3=>0x080808,_=>0xf9f9f9};
            rect(-72,-72,w+144,h+144,base);
            if pattern<=2 {
                for i in 0..70{
                    rect(-70,h*i/70,w+140,4,if pattern==1{0xcfc9c2}else{0x3a3329});
                }
                for i in 0..5 {
                    let k=w*i/4;
                    for y in (-72..h+72).step_by(4){
                        let x=k+(y-h/2)*2/5;
                        let c=if i%2==0{0x3189e4}else{0xe9aa4c};
                        rect(x,y,18,4,c);
                    }
                }
                if pattern==2{
                    rect(-72,-72,w+144,h/3+72,0xfdfdfd);
                    rect(-72,h/3,w+144,h/3,0x777777);
                    for y in (480..710).step_by(19){
                        rect(-10,y,130,5,0x534843);
                        rect(912,y,310,6,0x644842);
                    }
                }
            }
            ReleaseDC(self.hwnd,dc);
        }
    }
    fn capture(&self,path:&str){
        unsafe{
            DwmFlush();
            let mut current=POINT{x:0,y:0};
            ClientToScreen(self.front,&mut current);
            assert_eq!((current.x,current.y),(self.origin.x,self.origin.y),"probe moved");
            let (w,h)=(self.w,self.h);
            let verify=||{
                assert!(GetWindow(self.front,GW_HWNDNEXT)==self.hwnd);
                for y in (0..h).step_by(15) {
                    for x in (0..w).step_by(15){
                        let p=POINT{x:current.x+x,y:current.y+y};
                        assert_eq!(WindowFromPoint(p),self.front,"test area covered");
                    }
                }
            };
            verify();
            let dc=GetDC(null_mut());
            let mem=CreateCompatibleDC(dc);
            let mut bmi:BITMAPINFO=std::mem::zeroed();
            bmi.bmiHeader.biSize=std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth=w;
            bmi.bmiHeader.biHeight=-h;
            bmi.bmiHeader.biPlanes=1;
            bmi.bmiHeader.biBitCount=32;
            bmi.bmiHeader.biCompression=BI_RGB;
            let mut raw=null_mut();
            let bmp=CreateDIBSection(dc,&bmi,DIB_RGB_COLORS,&mut raw,null_mut(),0);
            let old=SelectObject(mem,bmp);
            assert_ne!(BitBlt(mem,0,0,w,h,dc,current.x,current.y,SRCCOPY),0);
            GdiFlush();
            verify();
            let pixels=std::slice::from_raw_parts(raw as *const u8,(w*h*4) as usize).to_vec();
            SelectObject(mem,old);DeleteObject(bmp);DeleteDC(mem);ReleaseDC(null_mut(),dc);
            let img=image::RgbImage::from_fn(w as u32,h as u32,|x,y|{
                let p=(y*w as u32+x)as usize *4;
                image::Rgb([pixels[p+2],pixels[p+1],pixels[p]])
            });
            img.save(path).unwrap();
        }
    }
}
impl Drop for Chart {fn drop(&mut self){unsafe{DestroyWindow(self.hwnd);}}}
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

fn main(){
    let out=std::env::current_dir().unwrap().join("target/glass-optics-20261227-161448");
    std::env::set_var("APPDATA",&out);
    let (w,h)=(1160,740);
    let mut gl=OffscreenGl::visible(w,h,1.,"Studio material calibration").unwrap();
    let RawWindowHandle::Win32(win)=gl.window.window_handle().unwrap().as_raw() else{unreachable!()};
    let mut backdrop=BackdropController::default();
    let mut bd=backdrop.install(&gl.window,true,false);
    let mut app=Ak820App::new(Some(AppTab::Music),false);
    let chart=Chart::new(win.hwnd.get() as HWND,w as i32,h as i32);
    let args=std::env::args().skip(1).collect::<Vec<_>>();
    for entry in args {
        let dark=!entry.contains("light");
        let pattern=entry.get(..1).unwrap().parse::<i32>().unwrap();
        app.current_tab=if entry.contains("device"){AppTab::Hardware}else{AppTab::Effects};
        app.preferences.appearance=if dark{Appearance::Dark}else{Appearance::Light};
        app.preferences.reduce_transparency=false;
        app.preferences.reduce=true;
        bd=backdrop.sync(&gl.window,dark,false);
        for tick in 0..10 {
            pump();if tick==0||tick==3 {chart.paint(pattern);}
            let win_ptr: *const winit::window::Window = &gl.window;
            gl.render_and_capture(theme::build_palette(dark,false,true),[0.;4],|ui|{app.update_headless(ui,unsafe{&*win_ptr},bd,dark)});
            assert!(backdrop.present_lenses(&gl.gl,&gl.renderer,&gl.ui.draw,1.));use glow::HasContext;unsafe{let err=gl.gl.get_error(); if err!=0{println!("err after swap = {err}");}}
        }
        let file=out.join(format!("{entry}.png"));
        chart.capture(file.to_str().unwrap());
        println!("shared={} saved {file:?}",backdrop.shared_framebuffer());
    }
}
