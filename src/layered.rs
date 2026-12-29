//! Слоистое окно: кадр отдаётся Windows как 32-битное изображение с альфой.
//!
//! `UpdateLayeredWindow` — единственный способ получить настоящую
//! попиксельную прозрачность в обычном (не DComp) окне.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, UpdateLayeredWindow, GWL_EXSTYLE, ULW_ALPHA,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

pub struct Layered {
    hwnd: HWND,
    mem: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
    activating: bool,
    buffer: Vec<u8>,
}

impl Layered {
    pub fn new(window: &Window, width: i32, height: i32, activating: bool) -> Self {
        let hwnd = hwnd_of(window);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let mut style = ex | WS_EX_LAYERED.0 as isize | WS_EX_TOOLWINDOW.0 as isize;
            if !activating {
                style |= WS_EX_NOACTIVATE.0 as isize;
            }
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);

            let screen = windows::Win32::Graphics::Gdi::GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("DIB-секция");
            let old = SelectObject(mem, HGDIOBJ(bitmap.0));
            windows::Win32::Graphics::Gdi::ReleaseDC(None, screen);

            Self {
                hwnd,
                mem,
                bitmap,
                old,
                width,
                height,
                activating,
                buffer: vec![0u8; (width * height * 4) as usize],
            }
        }
    }

    /// winit может вернуть окну исходные стили при показе, поэтому проверяем
    /// флаг слоистого окна перед каждой отдачей кадра.
    fn ensure_layered(&self) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED.0 as isize == 0 {
                let mut style = ex | WS_EX_LAYERED.0 as isize | WS_EX_TOOLWINDOW.0 as isize;
                if !self.activating {
                    style |= WS_EX_NOACTIVATE.0 as isize;
                }
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style);
            }
        }
    }

    /// Принимает кадр в формате RGBA (снизу вверх, как отдаёт OpenGL)
    /// и показывает его в окне.
    /// Помечает окно обновлённым, чтобы Windows не слала WM_PAINT без конца.
    pub fn validate(&self) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ValidateRect(Some(self.hwnd), None);
        }
    }

    pub fn present_rgba(&mut self, pixels: &[u8]) {
        self.ensure_layered();
        let w = self.width as usize;
        let h = self.height as usize;
        if pixels.len() < w * h * 4 {
            return;
        }
        // OpenGL отдаёт строки снизу вверх и порядок RGBA,
        // Windows ждёт BGRA и строки сверху вниз.
        for y in 0..h {
            let src = (h - 1 - y) * w * 4;
            let dst = y * w * 4;
            for x in 0..w {
                let s = src + x * 4;
                let d = dst + x * 4;
                self.buffer[d] = pixels[s + 2];
                self.buffer[d + 1] = pixels[s + 1];
                self.buffer[d + 2] = pixels[s];
                self.buffer[d + 3] = pixels[s + 3];
            }
        }
        unsafe {
            let pointer = self.buffer.as_ptr();
            let bits = dib_bits(self.bitmap);
            if bits.is_null() {
                return;
            }
            std::ptr::copy_nonoverlapping(pointer, bits, self.buffer.len());
            let size = SIZE {
                cx: self.width,
                cy: self.height,
            };
            let src_point = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: 1, // AC_SRC_ALPHA
            };
            // окно не рисуется через WM_PAINT: помечаем его как обновлённое,
            // иначе Windows заваливает нас сообщениями о перерисовке
            let _ = windows::Win32::Graphics::Gdi::ValidateRect(Some(self.hwnd), None);
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                None,
                Some(&size),
                Some(self.mem),
                Some(&src_point),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for Layered {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.mem);
        }
    }
}

fn hwnd_of(window: &Window) -> HWND {
    match window.window_handle().expect("handle").as_raw() {
        RawWindowHandle::Win32(handle) => HWND(handle.hwnd.get() as *mut _),
        _ => panic!("ожидалось окно Win32"),
    }
}

fn dib_bits(bitmap: HBITMAP) -> *mut u8 {
    use windows::Win32::Graphics::Gdi::{GetObjectW, DIBSECTION};
    unsafe {
        let mut section: DIBSECTION = std::mem::zeroed();
        let size = std::mem::size_of::<DIBSECTION>() as i32;
        let got = GetObjectW(
            HGDIOBJ(bitmap.0),
            size,
            Some(&mut section as *mut _ as *mut _),
        );
        if got == 0 {
            return std::ptr::null_mut();
        }
        section.dsBm.bmBits as *mut u8
    }
}
