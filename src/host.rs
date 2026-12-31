//! A single UI thread owns the layered windows, the tray icon and the STA.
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
            Controls::WM_MOUSELEAVE,
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                GetCapture, ReleaseCapture, SetCapture, TME_CANCEL, TME_LEAVE, TRACKMOUSEEVENT,
                TrackMouseEvent, VK_ESCAPE,
            },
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

#[derive(Clone, Copy)]
enum LayerKind {
    Pet = 1,
    Panel,
    Effects,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Down(i32, i32),
    Drag(i32, i32),
    Up(i32, i32),
    LostCapture,
    PanelMove(i32, i32),
    PanelDown(i32, i32),
    PanelLeave,
    PanelCancel,
    Panel(i32, i32),
    Wheel(i32),
    Toggle,
    ShowPanel,
    DismissPanel,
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
    static PANEL_PRESSED: Cell<bool> = const { Cell::new(false) };
    static PANEL_TRACKING: Cell<bool> = const { Cell::new(false) };
    static PANEL_HAND: Cell<bool> = const { Cell::new(false) };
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

fn track_panel(hwnd: HWND, enable: bool) {
    if PANEL_TRACKING.get() == enable {
        return;
    }
    let mut request = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: if enable {
            TME_LEAVE
        } else {
            TME_LEAVE | TME_CANCEL
        },
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // WM_MOUSELEAVE ends tracking. Rearm on the next entry, not each move.
    let ok = unsafe { TrackMouseEvent(&mut request) };
    PANEL_TRACKING.set(enable && ok != 0);
}

fn panel_contains(hwnd: HWND, p: POINT) -> bool {
    let mut bounds = RECT::default();
    unsafe { GetClientRect(hwnd, &mut bounds) != 0 && PtInRect(&bounds, p) != 0 }
}

fn panel_release(inside: Option<POINT>) {
    // ReleaseCapture synchronously sends WM_CAPTURECHANGED. Disarm first
    // so a normal release cannot also cancel, or complete a second click.
    if PANEL_PRESSED.replace(false) {
        let event = match inside {
            Some(p) => Event::Panel(p.x, p.y),
            None => {
                PANEL_HAND.set(false);
                Event::PanelCancel
            }
        };
        post(Message::Input(event));
    }
}

fn set_panel_cursor(hand: bool) {
    unsafe {
        let id = if hand { IDC_HAND } else { IDC_ARROW };
        SetCursor(LoadCursorW(null_mut(), id));
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use Message::Input;
    unsafe {
        let kind = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        let panel = kind == LayerKind::Panel as isize;
        if kind == LayerKind::Effects as isize {
            // Even synthetic input, shell broadcasts and WM_CLOSE must never
            // reach the pet, its capture state or its tray callback.
            return match msg {
                WM_NCHITTEST => HTTRANSPARENT as LRESULT,
                WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
                WM_SETCURSOR => 1,
                WM_CLOSE => 0,
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            };
        }
        if !panel && kind != LayerKind::Pet as isize {
            // CreateWindowExW dispatches messages before the role is assigned.
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        match msg {
            WM_SETCURSOR if panel && wp == hwnd as usize && lp as u16 == HTCLIENT as u16 => {
                set_panel_cursor(PANEL_HAND.get());
                return 1;
            }
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
                if GetCapture() != hwnd {
                    return 0;
                }
                let mut p = position(lp);
                if panel {
                    PANEL_PRESSED.set(true);
                    track_panel(hwnd, true);
                    post(Input(Event::PanelDown(p.x, p.y)));
                } else {
                    DRAGGING.set(true);
                    ClientToScreen(hwnd, &mut p);
                    post(Input(Event::Down(p.x, p.y)));
                }
            }
            WM_MOUSEMOVE if panel => {
                let p = position(lp);
                if !PANEL_PRESSED.get() || panel_contains(hwnd, p) {
                    track_panel(hwnd, true);
                }
                // During capture, signed coordinates outside the panel clear
                // the hover hit without discarding the original press.
                post(Input(Event::PanelMove(p.x, p.y)));
            }
            WM_MOUSELEAVE if panel => {
                PANEL_TRACKING.set(false);
                PANEL_HAND.set(false);
                post(Input(Event::PanelLeave));
            }
            WM_MOUSEMOVE if !panel && DRAGGING.get() && GetCapture() == hwnd => {
                let mut p = position(lp);
                ClientToScreen(hwnd, &mut p);
                post(Input(Event::Drag(p.x, p.y)));
            }
            WM_LBUTTONUP if GetCapture() == hwnd => {
                let mut p = position(lp);
                if panel {
                    panel_release(panel_contains(hwnd, p).then_some(p));
                } else {
                    DRAGGING.set(false);
                    ClientToScreen(hwnd, &mut p);
                    post(Input(Event::Up(p.x, p.y)));
                }
                ReleaseCapture();
            }
            WM_CAPTURECHANGED if panel => panel_release(None),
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

    fn write(&mut self, rgba: &[u8], footer: &[u8]) {
        // The 32-bit DIB has no row padding and isn't selected into a DC during this copy.
        let len = self.size.cx as usize * self.size.cy as usize * 4;
        assert_eq!(rgba.len() + footer.len(), len);
        let target = unsafe { std::slice::from_raw_parts_mut(self.data, len) };
        // Convert both spans directly into the reusable top-down DIB.
        let (upper, lower) = target.split_at_mut(rgba.len());
        for (src, dst) in [(rgba, upper), (footer, lower)] {
            for (&[r, g, b, a], out) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0)
            {
                *out = [b, g, r, a];
            }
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
    fn register() -> io::Result<HINSTANCE> {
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
            Ok(instance)
        }
    }

    fn new(instance: HINSTANCE, kind: LayerKind) -> io::Result<Self> {
        let mut style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let title = match kind {
            LayerKind::Pet => PET,
            LayerKind::Panel => w!("桌灵工具面板"),
            LayerKind::Effects => {
                // On a layered window WS_EX_TRANSPARENT passes even nonzero
                // alpha pixels through to windows belonging to other apps.
                style |= WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
                w!("桌灵光效")
            }
        };
        unsafe {
            let hwnd = CreateWindowExW(
                style,
                CLASS,
                title,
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
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, kind as isize);
            if GetWindowLongPtrW(hwnd, GWLP_USERDATA) != kind as isize {
                let error = io::Error::last_os_error();
                DestroyWindow(hwnd);
                return Err(error);
            }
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

    fn show(
        &mut self,
        x: i32,
        y: i32,
        image: &Pixmap,
        footer: Option<&Pixmap>,
        opacity: u8,
    ) -> io::Result<()> {
        if footer.is_some_and(|bar| bar.width() != image.width()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "角色与状态条的像素宽度不一致",
            ));
        }
        let w = image.width() as i32;
        let h = image
            .height()
            .checked_add(footer.map_or(0, Pixmap::height))
            .and_then(|h| i32::try_from(h).ok())
            .ok_or(io::ErrorKind::InvalidInput)?;
        if self
            .bitmap
            .as_ref()
            .is_none_or(|b| (b.size.cx, b.size.cy) != (w, h))
        {
            self.bitmap = Some(Bitmap::new(w, h)?);
        }
        let bitmap = self.bitmap.as_mut().unwrap();
        bitmap.write(image.data(), footer.map_or(&[][..], Pixmap::data));
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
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
    effects: Option<Layer>,
    effects_active: bool,
    icon: HICON,
    quitting: bool,
    error: Option<io::Error>,
}

impl Host {
    fn new() -> io::Result<Self> {
        let instance = Layer::register()?;
        TASKBAR.with(|_| ());
        let host = Self {
            pet: Layer::new(instance, LayerKind::Pet)?,
            panel: Layer::new(instance, LayerKind::Panel)?,
            effects: None,
            effects_active: false,
            icon: null_mut(),
            quitting: false,
            error: None,
        };
        host.notify(NIM_ADD);
        Ok(host)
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
        bitmap.write(rgba, &[]);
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

    pub fn panel_cursor(&self, hand: bool) {
        // WM_SETCURSOR precedes WM_MOUSEMOVE. Refresh on hit changes without
        // ever overriding a cursor that has already entered another window.
        if PANEL_HAND.replace(hand) != hand || PANEL_PRESSED.get() {
            unsafe {
                let owner = GetCapture();
                if (owner.is_null() || owner == self.panel.hwnd)
                    && WindowFromPoint(cursor_pos()) == self.panel.hwnd
                {
                    set_panel_cursor(hand);
                }
            }
        }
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

    pub fn pet(&mut self, x: i32, y: i32, img: &Pixmap, footer: Option<&Pixmap>) {
        if let Err(err) = self.pet.show(x, y, img, footer, 255) {
            self.error = Some(err);
        }
    }

    pub fn panel(&mut self, x: i32, y: i32, img: &Pixmap, opacity: u8) {
        if let Err(err) = self.panel.show(x, y, img, None, opacity) {
            self.error = Some(err);
        }
    }

    pub fn effects(&mut self, visible: Option<(i32, i32, &Pixmap)>) {
        let Some((x, y, img)) = visible else {
            if self.effects_active
                && let Some(layer) = &self.effects
            {
                unsafe { ShowWindow(layer.hwnd, SW_HIDE) };
            }
            self.effects_active = false;
            return;
        };
        // An unavailable decoration must neither terminate the main loop nor
        // trigger repeated allocation attempts during this animation.
        if !self.effects_active && self.effects.is_none() {
            let instance = unsafe { GetModuleHandleW(null()) };
            self.effects = Layer::new(instance, LayerKind::Effects).ok();
        }
        self.effects_active = true;
        if let Some(layer) = &mut self.effects
            && layer.show(x, y, img, None, 255).is_err()
        {
            self.effects = None;
        }
    }

    pub fn hide_panel(&mut self) {
        unsafe {
            track_panel(self.panel.hwnd, false);
            PANEL_HAND.set(false);
            if GetCapture() == self.panel.hwnd {
                ReleaseCapture();
            }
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
                // The layered window remains visible briefly while closing.
                // A second Esc during that interval must not reopen it.
                Message::Dismiss => events.push(Event::DismissPanel),
                Message::Activate => {
                    events.push(Event::ShowPanel);
                    if visible {
                        unsafe {
                            SetForegroundWindow(self.panel.hwnd);
                        }
                    }
                }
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
    fn effects_layer_is_passive_and_isolates_pet_messages() {
        // A hidden window exercises the real window procedure without starting
        // a session, taking capture, creating a tray icon or showing any UI.
        let layer = Layer::new(Layer::register().unwrap(), LayerKind::Effects).unwrap();
        let hwnd = layer.hwnd;
        let expected =
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            assert_eq!(style & expected, expected);
            let send = |msg| SendMessageW(hwnd, msg, 0, 0);
            assert_eq!(send(WM_NCHITTEST), HTTRANSPARENT as LRESULT);
            assert_eq!(send(WM_MOUSEACTIVATE), MA_NOACTIVATE as LRESULT);
            assert_eq!(send(WM_SETCURSOR), 1);
            DRAGGING.set(true);
            send(WM_CAPTURECHANGED);
            assert!(DRAGGING.replace(false));
            SendMessageW(hwnd, TRAY, 1, WM_LBUTTONUP as LPARAM);
            send(ACTIVATE);
            send(TASKBAR.with(|id| *id));
            send(WM_CLOSE);
            assert_ne!(IsWindow(hwnd), 0);
            assert_eq!(IsWindowVisible(hwnd), 0);
        }
        assert!(PENDING.with_borrow(Vec::is_empty));
    }

    #[test]
    fn panel_release_and_capture_loss_finish_each_press_once() {
        let here = Some(POINT { x: 18, y: 45 });
        PANEL_PRESSED.set(true);
        panel_release(here);
        panel_release(None);
        PANEL_PRESSED.set(true);
        panel_release(None);
        panel_release(here);
        let events = PENDING.with_borrow_mut(std::mem::take);
        assert!(matches!(
            events.as_slice(),
            [
                Message::Input(Event::Panel(18, 45)),
                Message::Input(Event::PanelCancel)
            ]
        ));
    }

    #[test]
    fn dragging_outside_the_window_preserves_signed_coordinates() {
        let p = position((0xfff0 << 16) | 0xfffe);
        assert_eq!((p.x, p.y), (-2, -16));
    }

    #[test]
    fn layered_bitmap_keeps_premultiplied_alpha_and_row_order() {
        let mut dib = Bitmap::new(1, 2).unwrap();
        dib.write(&[4, 12, 40, 100, 0, 0, 0, 0], &[]);
        let pixels = unsafe { std::slice::from_raw_parts(dib.data, 8) };
        assert_eq!(pixels, [40, 12, 4, 100, 0, 0, 0, 0]);
    }

    #[test]
    fn footer_starts_after_last_pet_row_and_preserves_alpha() {
        let mut dib = Bitmap::new(2, 3).unwrap();
        let pet = [9, 3, 8, 12, 4, 0, 1, 255];
        let footer = [0, 0, 0, 0, 6, 21, 32, 80, 1, 3, 4, 7, 64, 12, 1, 128];
        dib.write(&pet, &footer);
        let pixels = unsafe { std::slice::from_raw_parts(dib.data, 24) };
        assert_eq!(&pixels[..8], &[8, 3, 9, 12, 1, 0, 4, 255]);
        assert_eq!(&pixels[8..16], &[0, 0, 0, 0, 32, 21, 6, 80]);
        assert_eq!(&pixels[16..], &[4, 3, 1, 7, 1, 12, 64, 128]);
    }
}
