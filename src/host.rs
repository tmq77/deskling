//! A single UI thread owns both layered windows, the tray icon and the STA.
//! All coordinates crossing this boundary are physical pixels.
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use tiny_skia::Pixmap;
use windows::Win32::{
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    },
    UI::Shell::{
        FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST,
        FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    },
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE},
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CLASS: *const u16 = w!("Deskling.LayeredWindow");
const PET: *const u16 = w!("桌灵 · Deskling");
const TRAY: u32 = WM_APP + 1;
const ACTIVATE: u32 = WM_APP + 2;

#[derive(Debug, PartialEq)]
pub enum Event {
    Down(i32, i32),
    Drag(i32, i32),
    Up(i32, i32),
    LostCapture,
    Panel(i32, i32),
    Wheel(i32),
    Toggle,
    Switch,
    Home,
    Quit,
}

enum Message {
    Input(Event),
    Menu,
    Activate,
    Dismiss,
    RestoreTray,
}

// DefWindowProc, TrackPopupMenu and modal dialogs can pump messages recursively.
// Never hold this borrow, or invoke application code, across a Win32 call.
thread_local! {
    static PENDING: RefCell<Vec<Message>> = const { RefCell::new(Vec::new()) };
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    static WHEEL: Cell<i32> = const { Cell::new(0) };
    static TASKBAR: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

fn post(message: Message) {
    PENDING.with_borrow_mut(|q| q.push(message));
}

fn position(l: LPARAM) -> POINT {
    POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    }
}

fn cursor_pos() -> POINT {
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point);
    }
    point
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use Message::Input;
    unsafe {
        let panel = GetWindowLongPtrW(hwnd, GWLP_USERDATA) != 0;
        match msg {
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
                if !panel {
                    DRAGGING.set(true);
                    let mut p = position(lp);
                    ClientToScreen(hwnd, &mut p);
                    post(Input(Event::Down(p.x, p.y)));
                }
            }
            WM_MOUSEMOVE if !panel && DRAGGING.get() && GetCapture() == hwnd => {
                let mut p = position(lp);
                ClientToScreen(hwnd, &mut p);
                post(Input(Event::Drag(p.x, p.y)));
            }
            WM_LBUTTONUP if GetCapture() == hwnd => {
                let mut p = position(lp);
                if panel {
                    post(Input(Event::Panel(p.x, p.y)));
                } else {
                    DRAGGING.set(false);
                    ClientToScreen(hwnd, &mut p);
                    post(Input(Event::Up(p.x, p.y)));
                }
                ReleaseCapture();
            }
            WM_CAPTURECHANGED if !panel && DRAGGING.replace(false) => {
                // Another window took the pointer. Finish at the last drag
                // position without turning loss of capture into a click.
                post(Input(Event::LostCapture));
            }
            WM_MOUSEWHEEL if panel => {
                let delta = WHEEL.get() + ((wp >> 16) as i16 as i32);
                WHEEL.set(delta % 120);
                if delta.abs() >= 120 {
                    post(Input(Event::Wheel(delta / 120)));
                }
            }
            WM_RBUTTONUP if !panel => post(Message::Menu),
            WM_KEYDOWN if wp == VK_ESCAPE as usize && lp & (1 << 30) == 0 => post(Message::Dismiss),
            WM_CLOSE if panel => post(Message::Dismiss),
            WM_CLOSE => post(Input(Event::Quit)),
            TRAY => match lp as u32 {
                WM_LBUTTONUP => post(Input(Event::Toggle)),
                WM_RBUTTONUP => post(Message::Menu),
                _ => {}
            },
            ACTIVATE => post(Message::Activate),
            id if !panel && id >= 0xc000 && TASKBAR.with(|m| id == *m) => {
                post(Message::RestoreTray)
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}

// A top-down, premultiplied BGRA DIB. Only the colour channels differ from tiny-skia.
struct Bitmap {
    handle: HBITMAP,
    data: *mut u8,
    size: SIZE,
}

impl Bitmap {
    fn new(width: i32, height: i32) -> io::Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = null_mut();
        let handle = unsafe {
            CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut data, null_mut(), 0)
        };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            handle,
            data: data.cast(),
            size: SIZE {
                cx: width,
                cy: height,
            },
        })
    }

    fn write(&mut self, rgba: &[u8]) {
        // The 32-bit DIB has no row padding and isn't selected into a DC during this copy.
        let len = self.size.cx as usize * self.size.cy as usize * 4;
        assert_eq!(rgba.len(), len);
        let target = unsafe { std::slice::from_raw_parts_mut(self.data, len) };
        for (&[r, g, b, a], dst) in rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(target.as_chunks_mut::<4>().0)
        {
            *dst = [b, g, r, a];
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.handle);
        }
    }
}

struct Layer {
    hwnd: HWND,
    dc: HDC,
    bitmap: Option<Bitmap>,
}

impl Layer {
    fn new(instance: HINSTANCE, panel: bool) -> io::Result<Self> {
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                if panel { w!("桌灵工具面板") } else { PET },
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, panel as isize);
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                let error = io::Error::last_os_error();
                DestroyWindow(hwnd);
                return Err(error);
            }
            Ok(Self {
                hwnd,
                dc,
                bitmap: None,
            })
        }
    }

    fn show(&mut self, x: i32, y: i32, image: &Pixmap) -> io::Result<()> {
        let (w, h) = (image.width() as i32, image.height() as i32);
        if self
            .bitmap
            .as_ref()
            .is_none_or(|b| (b.size.cx, b.size.cy) != (w, h))
        {
            self.bitmap = Some(Bitmap::new(w, h)?);
        }
        let bitmap = self.bitmap.as_mut().unwrap();
        bitmap.write(image.data());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let old = SelectObject(self.dc, bitmap.handle);
            if old.is_null() {
                return Err(io::Error::last_os_error());
            }
            let ok = UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &POINT { x, y },
                &bitmap.size,
                self.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            );
            let result = if ok != 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            };
            SelectObject(self.dc, old);
            result?;
            if IsWindowVisible(self.hwnd) == 0 {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Ok(())
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DestroyWindow(self.hwnd);
        }
    }
}

pub struct Host {
    pet: Layer,
    panel: Layer,
    icon: HICON,
    quitting: bool,
    error: Option<io::Error>,
}

impl Host {
    fn new() -> io::Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_HAND),
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(io::Error::last_os_error());
            }
            TASKBAR.with(|_| ());
            let host = Self {
                pet: Layer::new(instance, false)?,
                panel: Layer::new(instance, true)?,
                icon: null_mut(),
                quitting: false,
                error: None,
            };
            host.notify(NIM_ADD);
            Ok(host)
        }
    }

    fn notify(&self, action: u32) -> bool {
        let mut info = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.pet.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: if self.icon.is_null() {
                unsafe { LoadIconW(null_mut(), IDI_APPLICATION) }
            } else {
                self.icon
            },
            ..Default::default()
        };
        for (out, ch) in info.szTip.iter_mut().zip("桌灵 · Deskling".encode_utf16()) {
            *out = ch;
        }
        unsafe { Shell_NotifyIconW(action, &info) != 0 }
    }

    pub fn set_icon(&mut self, side: u32, rgba: &[u8]) {
        if !(1..=256).contains(&side) || rgba.len() != (side * side * 4) as usize {
            return;
        }
        let n = side as i32;
        let Ok(mut bitmap) = Bitmap::new(n, n) else {
            return;
        };
        bitmap.write(rgba);
        unsafe {
            let mask = CreateBitmap(n, n, 1, 1, null());
            if mask.is_null() {
                return;
            }
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                hbmColor: bitmap.handle,
                hbmMask: mask,
                ..Default::default()
            });
            DeleteObject(mask);
            if !icon.is_null() {
                let old = std::mem::replace(&mut self.icon, icon);
                if !self.notify(NIM_MODIFY) {
                    self.notify(NIM_ADD);
                }
                if !old.is_null() {
                    DestroyIcon(old);
                }
            }
        }
    }

    pub fn cursor(&self) -> (i32, i32) {
        let p = cursor_pos();
        (p.x, p.y)
    }

    pub fn work_area(&self, x: i32, y: i32) -> [i32; 4] {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return [
                    0,
                    0,
                    GetSystemMetrics(SM_CXSCREEN),
                    GetSystemMetrics(SM_CYSCREEN),
                ];
            }
        }
        let r = info.rcWork;
        [r.left, r.top, r.right, r.bottom]
    }

    pub fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.pet.hwnd).max(96) as f32 / 96.0 }
    }

    pub fn pet(&mut self, x: i32, y: i32, img: &Pixmap) {
        if let Err(err) = self.pet.show(x, y, img) {
            self.error = Some(err);
        }
    }

    pub fn panel(&mut self, x: i32, y: i32, img: &Pixmap) {
        if let Err(err) = self.panel.show(x, y, img) {
            self.error = Some(err);
        }
    }

    pub fn hide_panel(&mut self) {
        unsafe {
            ShowWindow(self.panel.hwnd, SW_HIDE);
        }
    }

    pub fn quit(&mut self) {
        self.quitting = true;
    }

    pub fn folder(&self) -> Option<PathBuf> {
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let options = dialog.GetOptions().ok()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT;
            dialog.SetOptions(options).ok()?;
            dialog
                .SetTitle(windows::core::w!("选择需要检查缓存的开发项目"))
                .ok()?;
            dialog
                .Show(Some(windows::Win32::Foundation::HWND(self.panel.hwnd)))
                .ok()?;
            let item = dialog.GetResult().ok()?;
            let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let result = OsString::from_wide(path.as_wide());
            CoTaskMemFree(Some(path.0.cast()));
            Some(result.into())
        }
    }

    pub fn confirm(&self, msg: &str) -> bool {
        let text = msg.encode_utf16().chain([0]).collect::<Vec<_>>();
        unsafe {
            MessageBoxW(
                self.panel.hwnd,
                text.as_ptr(),
                w!("桌灵 · 确认移入回收站"),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
            ) == IDYES
        }
    }

    fn menu(&self, visible: bool) -> Option<Event> {
        let (x, y) = self.cursor();
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return None;
            }
            let toggle = if visible {
                w!("收起面板")
            } else {
                w!("显示面板")
            };
            AppendMenuW(menu, MF_STRING, 1, toggle);
            AppendMenuW(menu, MF_STRING, 2, w!("切换形象"));
            AppendMenuW(menu, MF_STRING, 3, w!("回到右下角"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, 4, w!("退出桌灵"));
            let hwnd = self.pet.hwnd;
            SetForegroundWindow(hwnd);
            let command =
                TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, null());
            DestroyMenu(menu);
            PostMessageW(hwnd, WM_NULL, 0, 0);
            match command {
                1 => Some(Event::Toggle),
                2 => Some(Event::Switch),
                3 => Some(Event::Home),
                4 => Some(Event::Quit),
                _ => None,
            }
        }
    }

    fn collect_events(&self) -> Vec<Event> {
        let messages = PENDING.with_borrow_mut(std::mem::take);
        let mut events = Vec::new();
        for message in messages {
            let visible = unsafe { IsWindowVisible(self.panel.hwnd) != 0 };
            match message {
                Message::Input(event) => events.push(event),
                Message::Menu => events.extend(self.menu(visible)),
                Message::Dismiss if visible => events.push(Event::Toggle),
                Message::Dismiss => (),
                Message::Activate if !visible => events.push(Event::Toggle),
                Message::Activate => unsafe {
                    SetForegroundWindow(self.panel.hwnd);
                },
                Message::RestoreTray => {
                    self.notify(NIM_ADD);
                }
            }
        }
        events
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.notify(NIM_DELETE);
        if !self.icon.is_null() {
            unsafe {
                DestroyIcon(self.icon);
            }
        }
    }
}

struct Session(HANDLE);

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
            CloseHandle(self.0);
        }
    }
}

fn enter() -> Result<Option<Session>, String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex = CreateMutexW(null(), 0, w!("Local\\Deskling.Native"));
        if mutex.is_null() {
            return Err(io::Error::last_os_error().to_string());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let hwnd = FindWindowW(CLASS, PET);
            if !hwnd.is_null() {
                PostMessageW(hwnd, ACTIVATE, 0, 0);
            }
            CloseHandle(mutex);
            return Ok(None);
        }
        if let Err(err) = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() {
            CloseHandle(mutex);
            return Err(err.to_string());
        }
        Ok(Some(Session(mutex)))
    }
}

pub fn run(mut tick: impl FnMut(&mut Host, Vec<Event>)) -> Result<(), String> {
    let Some(_session) = enter()? else {
        return Ok(());
    };
    let mut host = Host::new().map_err(|e| e.to_string())?;
    let mut next = Instant::now();
    while !host.quitting {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let events = host.collect_events();
        let now = Instant::now();
        if now >= next || !events.is_empty() {
            next = now + Duration::from_millis(33);
            tick(&mut host, events);
            if let Some(err) = host.error.take() {
                return Err(err.to_string());
            }
        }
        // Sleep until the next frame, waking immediately for input, even while dragging.
        let wait = next.saturating_duration_since(Instant::now());
        if !host.quitting && !wait.is_zero() && PENDING.with_borrow(Vec::is_empty) {
            let ms = wait.as_micros().div_ceil(1000) as u32;
            if unsafe {
                MsgWaitForMultipleObjectsEx(0, null(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            } == WAIT_FAILED
            {
                return Err(io::Error::last_os_error().to_string());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_outside_the_window_preserves_signed_coordinates() {
        let p = position((0xfff0 << 16) | 0xfffe);
        assert_eq!((p.x, p.y), (-2, -16));
    }

    #[test]
    fn layered_bitmap_keeps_premultiplied_alpha_and_row_order() {
        let mut dib = Bitmap::new(1, 2).unwrap();
        dib.write(&[4, 12, 40, 100, 0, 0, 0, 0]);
        let pixels = unsafe { std::slice::from_raw_parts(dib.data, 8) };
        assert_eq!(pixels, [40, 12, 4, 100, 0, 0, 0, 0]);
    }
}
