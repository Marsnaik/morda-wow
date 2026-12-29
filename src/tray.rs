//! Значок в системном трее и его меню.
//!
//! Живёт в отдельном потоке: скрытое окно принимает сообщения оболочки, меню
//! собирается заново при каждом открытии — по актуальному состоянию.

use std::sync::{Arc, Mutex, OnceLock};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, HICON, HMENU, ICONINFO, MENU_ITEM_FLAGS, MF_ENABLED,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP, WM_COMMAND,
    WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
    WS_POPUP,
};

use crate::UserEvent;

/// Что можно выбрать в меню трея.
#[derive(Clone, Copy, Debug)]
pub enum Command {
    OpenSettings,
    Collapse,
    Expand,
    Quit,
}

/// Всё, что нужно, чтобы подписать пункт меню.
#[derive(Clone, Copy, Default)]
pub struct State {
    pub collapsed: bool,
}

const TRAY_ID: u32 = 1;
const WM_TRAY: u32 = WM_APP + 1;
/// Отдельный код для меню, открытого по правому клику на мордашке.
const WM_CTX_MASCOT: u32 = WM_APP + 2;

const MENU_SETTINGS: u32 = 1;
const MENU_COLLAPSE: u32 = 2;
const MENU_EXPAND: u32 = 3;
const MENU_QUIT: u32 = 4;

struct Context {
    state: Arc<Mutex<State>>,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
}

/// Идентификатор сообщения «проводник перезапустился».
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

static CONTEXT: OnceLock<Mutex<Option<Context>>> = OnceLock::new();

fn context() -> &'static Mutex<Option<Context>> {
    CONTEXT.get_or_init(|| Mutex::new(None))
}

pub struct Tray {
    state: Arc<Mutex<State>>,
    hwnd: Arc<std::sync::atomic::AtomicIsize>,
    _thread: std::thread::JoinHandle<()>,
}

impl Tray {
    pub fn start(proxy: winit::event_loop::EventLoopProxy<UserEvent>, state: State) -> Tray {
        let shared = Arc::new(Mutex::new(state));
        let hwnd = Arc::new(std::sync::atomic::AtomicIsize::new(0));
        let thread_state = shared.clone();
        let thread_hwnd = hwnd.clone();
        let thread = std::thread::spawn(move || run(proxy, thread_state, thread_hwnd));
        Tray {
            state: shared,
            hwnd,
            _thread: thread,
        }
    }

    /// Состояние общее с потоком трея: меню всегда читает актуальное.
    pub fn update(&self, state: State) {
        if let Ok(mut shared) = self.state.lock() {
            *shared = state;
        }
    }

    /// Меню по правому клику на мордашке: она на экране, «Развернуть» не нужно.
    pub fn show_mascot_menu(&self) {
        self.post_menu(true);
    }

    fn post_menu(&self, from_mascot: bool) {
        let hwnd = self.hwnd.load(std::sync::atomic::Ordering::Relaxed);
        if hwnd == 0 {
            return;
        }
        let message = if from_mascot {
            WM_CTX_MASCOT
        } else {
            WM_CONTEXTMENU
        };
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut _)),
                WM_TRAY,
                WPARAM(0),
                LPARAM(message as isize),
            );
        }
    }
}

fn run(
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
    state: Arc<Mutex<State>>,
    hwnd_slot: Arc<std::sync::atomic::AtomicIsize>,
) {
    if let Ok(mut slot) = context().lock() {
        *slot = Some(Context {
            state: state.clone(),
            proxy,
        });
    }
    unsafe {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;

        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let class = w!("MordaWowTrayWindow");
        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&window_class) == 0 {
            return;
        }
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("morda-wow-tray"),
            WS_POPUP | WS_OVERLAPPED,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        hwnd_slot.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);

        let (data, _added) = add_icon(hwnd);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            std::sync::atomic::Ordering::Relaxed,
        );

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        if !data.hIcon.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(data.hIcon.0));
        }
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TRAY => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_CTX_MASCOT % 0x10000 {
                show_menu(hwnd, true);
            } else if matches!(
                event,
                WM_RBUTTONUP | WM_CONTEXTMENU | WM_LBUTTONUP | NIN_SELECT
            ) {
                show_menu(hwnd, false);
            }
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u32;
            handle_menu(id);
        }
        WM_DESTROY => PostQuitMessage(0),
        other
            if other != 0
                && other == TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed) =>
        {
            if context()
                .lock()
                .map(|guard| guard.is_some())
                .unwrap_or(false)
            {
                let _ = add_icon(hwnd);
            }
        }
        _ => return DefWindowProcW(hwnd, message, wparam, lparam),
    }
    LRESULT(0)
}

fn handle_menu(id: u32) {
    let Ok(guard) = context().lock() else { return };
    let Some(context) = guard.as_ref() else {
        return;
    };
    let Some(command) = command_for(id) else {
        return;
    };
    let _ = context.proxy.send_event(UserEvent::Tray(command));
}

fn command_for(id: u32) -> Option<Command> {
    match id {
        MENU_SETTINGS => Some(Command::OpenSettings),
        MENU_COLLAPSE => Some(Command::Collapse),
        MENU_EXPAND => Some(Command::Expand),
        MENU_QUIT => Some(Command::Quit),
        _ => None,
    }
}

unsafe fn show_menu(hwnd: HWND, from_mascot: bool) {
    let collapsed = context()
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .and_then(|context| context.state.lock().ok().map(|state| state.collapsed))
        })
        .unwrap_or(false);

    let Ok(menu) = CreatePopupMenu() else { return };
    append(menu, MF_STRING, MENU_SETTINGS, "Настройки");
    if from_mascot {
        // мордашка на экране: «Свернуть» нужно, «Развернуть» — нет
        append(menu, MF_STRING, MENU_COLLAPSE, "Свернуть");
    } else {
        // значок в трее: обе кнопки видны всегда, недоступная — серая
        append(
            menu,
            MF_STRING | if collapsed { MF_GRAYED } else { MF_ENABLED },
            MENU_COLLAPSE,
            "Свернуть",
        );
        append(
            menu,
            MF_STRING | if collapsed { MF_ENABLED } else { MF_GRAYED },
            MENU_EXPAND,
            "Развернуть",
        );
    }
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    append(menu, MF_STRING, MENU_QUIT, "Выход");

    let mut point = POINT::default();
    let _ = GetCursorPos(&mut point);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, point.x, point.y, Some(0), hwnd, None);
    let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
}

unsafe fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, id: u32, text: &str) {
    let wide = HSTRING::from(text);
    let _ = AppendMenuW(menu, flags, id as usize, &wide);
}

/// Добавляет значок в трей и возвращает его данные для дальнейших вызовов.
unsafe fn add_icon(hwnd: HWND) -> (NOTIFYICONDATAW, bool) {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: make_icon().unwrap_or_default(),
        ..Default::default()
    };
    copy_wide(&mut data.szTip, "Мордашка — новости noob-club.ru");
    let added = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    (data, added)
}

fn copy_wide(target: &mut [u16], text: &str) {
    let encoded: Vec<u16> = text
        .encode_utf16()
        .take(target.len().saturating_sub(1))
        .collect();
    target[..encoded.len()].copy_from_slice(&encoded);
    target[encoded.len()] = 0;
}

/// Значок 32×32: зелёный смайлик без подложки, сглаженный суперсэмплингом.
unsafe fn make_icon() -> Option<HICON> {
    const SIZE: i32 = 32;
    /// Во сколько раз рисуем крупнее при расчёте пикселей.
    const SS: i32 = 4;
    let screen = GetDC(None);
    let memory = CreateCompatibleDC(Some(screen));
    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = SIZE;
    info.bmiHeader.biHeight = -SIZE;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB.0;
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let color = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
    SelectObject(memory, HGDIOBJ(color.0));
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u8, (SIZE * SIZE * 4) as usize);

    // суперсэмплинг: считаем попадание в фигуры на сетке SS×SS пикселей
    let size = SIZE as f32 * SS as f32;
    let center = size * 0.5;
    let face_radius = size * 0.47;
    let eye_radius = face_radius * 0.15;
    let eye_offset = face_radius * 0.38;
    let eye_y = center - face_radius * 0.10;
    let mouth_y = center + face_radius * 0.30;
    let mouth_half = face_radius * 0.34;
    let mouth_depth = face_radius * 0.20;
    let mouth_width = (face_radius * 0.11).max(1.0);

    let inside_circle = |x: f32, y: f32, cx: f32, cy: f32, radius: f32| {
        let dx = x - cx;
        let dy = y - cy;
        dx * dx + dy * dy <= radius * radius
    };
    // точка на дуге улыбки: парабола от -half до +half
    let on_mouth = |x: f32, y: f32| {
        let dx = x - center;
        if dx.abs() > mouth_half {
            return false;
        }
        let t = dx / mouth_half;
        let curve = mouth_y + mouth_depth * (1.0 - t * t);
        (y - curve).abs() <= mouth_width * 0.5 && y >= mouth_y - mouth_width
    };

    for y in 0..SIZE {
        for x in 0..SIZE {
            let index = ((y * SIZE + x) * 4) as usize;
            let mut face_hits = 0u32;
            let mut ink_hits = 0u32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f32 * SS as f32 + sx as f32 + 0.5;
                    let py = y as f32 * SS as f32 + sy as f32 + 0.5;
                    if !inside_circle(px, py, center, center, face_radius) {
                        continue;
                    }
                    face_hits += 1;
                    let eye = inside_circle(px, py, center - eye_offset, eye_y, eye_radius)
                        || inside_circle(px, py, center + eye_offset, eye_y, eye_radius);
                    if eye || on_mouth(px, py) {
                        ink_hits += 1;
                    }
                }
            }
            let samples = (SS * SS) as u32;
            if face_hits == 0 {
                pixels[index] = 0;
                pixels[index + 1] = 0;
                pixels[index + 2] = 0;
                pixels[index + 3] = 0;
                continue;
            }
            // цвет — смесь зелёного лица и тёмных черт по доле попавших сэмплов
            let ink = ink_hits as f32 / face_hits as f32;
            let green = (150.0, 205.0, 160.0);
            let dark = (26.0, 32.0, 26.0);
            let r = green.0 * (1.0 - ink) + dark.0 * ink;
            let g = green.1 * (1.0 - ink) + dark.1 * ink;
            let b = green.2 * (1.0 - ink) + dark.2 * ink;
            pixels[index] = b as u8;
            pixels[index + 1] = g as u8;
            pixels[index + 2] = r as u8;
            pixels[index + 3] = ((face_hits as f32 / samples as f32) * 255.0) as u8;
        }
    }

    let mask = CreateBitmap(SIZE, SIZE, 1, 1, None);
    let icon_info = ICONINFO {
        fIcon: true.into(),
        hbmMask: mask,
        hbmColor: color,
        ..Default::default()
    };
    let icon = CreateIconIndirect(&icon_info).ok();

    let _ = DeleteObject(HGDIOBJ(color.0));
    let _ = DeleteObject(HGDIOBJ(mask.0));
    let _ = DeleteDC(memory);
    let _ = ReleaseDC(None, screen);
    icon
}
