use crate::config::ConsoleKey;
use anyhow::{bail, Context, Result};
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct WindowRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WindowRect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use base64::Engine;
    use image::{ImageBuffer, Rgba};
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::thread;
    use std::time::Duration;

    pub type Hwnd = *mut c_void;
    type Hdc = *mut c_void;
    type Hbitmap = *mut c_void;
    type Hgdiobj = *mut c_void;
    type Bool = i32;
    type Dword = u32;
    type Lparam = isize;

    const SW_RESTORE: i32 = 9;
    const INPUT_MOUSE: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const KEYEVENTF_UNICODE: u32 = 0x0004;
    const KEYEVENTF_SCANCODE: u32 = 0x0008;
    const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
    const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
    const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    const SRCCOPY: u32 = 0x00CC_0020;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Rect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MouseInput {
        dx: i32,
        dy: i32,
        mouse_data: u32,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeybdInput {
        w_vk: u16,
        w_scan: u16,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HardwareInput {
        u_msg: u32,
        w_param_l: u16,
        w_param_h: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union InputUnion {
        mi: MouseInput,
        ki: KeybdInput,
        hi: HardwareInput,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Input {
        type_: u32,
        u: InputUnion,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        bmi_header: BitmapInfoHeader,
        bmi_colors: [u32; 1],
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            lp_enum_func: extern "system" fn(Hwnd, Lparam) -> Bool,
            l_param: Lparam,
        ) -> Bool;
        fn IsWindowVisible(h_wnd: Hwnd) -> Bool;
        fn IsIconic(h_wnd: Hwnd) -> Bool;
        fn GetWindowTextW(h_wnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn GetWindowRect(h_wnd: Hwnd, lp_rect: *mut Rect) -> Bool;
        fn SetForegroundWindow(h_wnd: Hwnd) -> Bool;
        fn ShowWindow(h_wnd: Hwnd, n_cmd_show: i32) -> Bool;
        fn SetCursorPos(x: i32, y: i32) -> Bool;
        fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
        fn GetDC(h_wnd: Hwnd) -> Hdc;
        fn ReleaseDC(h_wnd: Hwnd, h_dc: Hdc) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
        fn CreateCompatibleBitmap(hdc: Hdc, cx: i32, cy: i32) -> Hbitmap;
        fn SelectObject(hdc: Hdc, h: Hgdiobj) -> Hgdiobj;
        fn BitBlt(
            hdc: Hdc,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: Hdc,
            x1: i32,
            y1: i32,
            rop: Dword,
        ) -> Bool;
        fn GetDIBits(
            hdc: Hdc,
            hbm: Hbitmap,
            start: u32,
            c_lines: u32,
            lpv_bits: *mut c_void,
            lpbmi: *mut BitmapInfo,
            usage: u32,
        ) -> i32;
        fn DeleteObject(ho: Hgdiobj) -> Bool;
        fn DeleteDC(hdc: Hdc) -> Bool;
    }

    struct EnumState {
        found: Option<(Hwnd, String)>,
    }

    extern "system" fn enum_cb(hwnd: Hwnd, lparam: Lparam) -> Bool {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len > 0 {
                let title = String::from_utf16_lossy(&buf[..len as usize]);
                let lower = title.to_ascii_lowercase();
                if lower.contains("crusader kings iii") || lower.contains("crusader kings 3") {
                    let st = &mut *(lparam as *mut EnumState);
                    st.found = Some((hwnd, title));
                    return 0;
                }
            }
            1
        }
    }

    pub fn find_ck3_window() -> Option<(usize, String)> {
        let mut st = EnumState { found: None };
        unsafe {
            EnumWindows(enum_cb, (&mut st as *mut EnumState) as Lparam);
        }
        st.found.map(|(h, t)| (h as usize, t))
    }

    pub fn get_window_rect(hwnd_val: usize) -> Result<WindowRect> {
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let ok = unsafe { GetWindowRect(hwnd_val as Hwnd, &mut rect) };
        if ok == 0 {
            bail!("Impossible de lire les dimensions de la fenêtre CK3");
        }
        Ok(WindowRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        })
    }

    pub fn focus_window(hwnd_val: usize) -> Result<()> {
        let hwnd = hwnd_val as Hwnd;
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
                thread::sleep(Duration::from_millis(120));
            }
            let _ = SetForegroundWindow(hwnd);
        }
        thread::sleep(Duration::from_millis(150));
        Ok(())
    }

    fn send_inputs(inputs: &[Input]) -> Result<()> {
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<Input>() as i32,
            )
        };
        if sent != inputs.len() as u32 {
            bail!("SendInput n'a envoyé que {sent}/{} événements", inputs.len());
        }
        Ok(())
    }

    pub fn tap_vk(vk: u16) -> Result<()> {
        let down = Input {
            type_: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    w_vk: vk,
                    w_scan: 0,
                    dw_flags: 0,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        };
        let up = Input {
            type_: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    w_vk: vk,
                    w_scan: 0,
                    dw_flags: KEYEVENTF_KEYUP,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        };
        send_inputs(&[down])?;
        thread::sleep(Duration::from_millis(35));
        send_inputs(&[up])?;
        Ok(())
    }

    pub fn tap_scancode(scan: u16) -> Result<()> {
        let down = Input {
            type_: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    w_vk: 0,
                    w_scan: scan,
                    dw_flags: KEYEVENTF_SCANCODE,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        };
        let up = Input {
            type_: INPUT_KEYBOARD,
            u: InputUnion {
                ki: KeybdInput {
                    w_vk: 0,
                    w_scan: scan,
                    dw_flags: KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        };
        send_inputs(&[down])?;
        thread::sleep(Duration::from_millis(35));
        send_inputs(&[up])?;
        Ok(())
    }

    pub fn tap_console_key(key: ConsoleKey) -> Result<()> {
        match key {
            ConsoleKey::Oem3 | ConsoleKey::AzertySquare => tap_scancode(0x29),
            ConsoleKey::Oem5 => tap_vk(0xDC),
            ConsoleKey::F12 => tap_vk(0x7B),
        }
    }

    /// Tape une chaîne exacte via KEYEVENTF_UNICODE (indépendant AZERTY / QWERTY).
    pub fn type_unicode_text(text: &str) -> Result<()> {
        let mut batch = Vec::with_capacity(text.len() * 2);
        for ch in text.encode_utf16() {
            batch.push(Input {
                type_: INPUT_KEYBOARD,
                u: InputUnion {
                    ki: KeybdInput {
                        w_vk: 0,
                        w_scan: ch,
                        dw_flags: KEYEVENTF_UNICODE,
                        time: 0,
                        dw_extra_info: 0,
                    },
                },
            });
            batch.push(Input {
                type_: INPUT_KEYBOARD,
                u: InputUnion {
                    ki: KeybdInput {
                        w_vk: 0,
                        w_scan: ch,
                        dw_flags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dw_extra_info: 0,
                    },
                },
            });
        }
        send_inputs(&batch)
    }

    pub fn tap_named_key(name: &str) -> Result<()> {
        let key = name.trim().to_ascii_lowercase();
        let vk = match key.as_str() {
            "space" | "espace" => 0x20,
            "enter" | "return" | "entree" => 0x0D,
            "escape" | "esc" | "echap" => 0x1B,
            "tab" => 0x09,
            "plus" | "+" | "add" => 0x6B,
            "minus" | "-" | "subtract" => 0x6D,
            "up" => 0x26,
            "down" => 0x28,
            "left" => 0x25,
            "right" => 0x27,
            "f1" => 0x70,
            "f2" => 0x71,
            "f3" => 0x72,
            "f4" => 0x73,
            "f5" => 0x74,
            "f6" => 0x75,
            "f7" => 0x76,
            "f8" => 0x77,
            "f9" => 0x78,
            "f10" => 0x79,
            "f11" => 0x7A,
            "f12" => 0x7B,
            s if s.len() == 1 => {
                let ch = s.as_bytes()[0];
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_uppercase() as u16
                } else {
                    bail!("Touche non supportée: {name}");
                }
            }
            _ => bail!("Touche non reconnue: {name}"),
        };
        tap_vk(vk)
    }

    pub fn click_normalized(hwnd_val: usize, nx: f64, ny: f64, right: bool) -> Result<(i32, i32)> {
        let nx = nx.clamp(0.0, 1.0);
        let ny = ny.clamp(0.0, 1.0);
        let rect = get_window_rect(hwnd_val)?;
        let x = rect.left + (rect.width() as f64 * nx).round() as i32;
        let y = rect.top + (rect.height() as f64 * ny).round() as i32;

        focus_window(hwnd_val)?;
        unsafe {
            SetCursorPos(x, y);
        }
        thread::sleep(Duration::from_millis(60));

        let (down_flag, up_flag) = if right {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
        } else {
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
        };
        let down = Input {
            type_: INPUT_MOUSE,
            u: InputUnion {
                mi: MouseInput {
                    dx: 0,
                    dy: 0,
                    mouse_data: 0,
                    dw_flags: down_flag,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        };
        let up = Input {
            type_: INPUT_MOUSE,
            u: InputUnion {
                mi: MouseInput {
                    dx: 0,
                    dy: 0,
                    mouse_data: 0,
                    dw_flags: up_flag,
                    time: 0,
                    dw_extra_info: 0,
                },
            },
        };
        send_inputs(&[down])?;
        thread::sleep(Duration::from_millis(45));
        send_inputs(&[up])?;
        Ok((x, y))
    }

    /// Capture la fenêtre CK3 en PNG et retourne `(dimensions, base64_png)`.
    pub fn capture_window_png(hwnd_val: usize, save_path: &Path) -> Result<(u32, u32, String)> {
        let rect = get_window_rect(hwnd_val)?;
        let w = rect.width();
        let h = rect.height();
        if w <= 0 || h <= 0 {
            bail!("Dimensions de fenêtre CK3 invalides ({w}x{h})");
        }

        let mut bgra = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let screen_dc = GetDC(std::ptr::null_mut());
            if screen_dc.is_null() {
                bail!("GetDC a échoué");
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, w, h);
            let old = SelectObject(mem_dc, bmp as Hgdiobj);

            let blt_ok = BitBlt(mem_dc, 0, 0, w, h, screen_dc, rect.left, rect.top, SRCCOPY);
            if blt_ok != 0 {
                let mut bi: BitmapInfo = zeroed();
                bi.bmi_header.bi_size = size_of::<BitmapInfoHeader>() as u32;
                bi.bmi_header.bi_width = w;
                bi.bmi_header.bi_height = -h; // top-down
                bi.bmi_header.bi_planes = 1;
                bi.bmi_header.bi_bit_count = 32;
                bi.bmi_header.bi_compression = BI_RGB;

                GetDIBits(
                    mem_dc,
                    bmp,
                    0,
                    h as u32,
                    bgra.as_mut_ptr() as *mut c_void,
                    &mut bi,
                    DIB_RGB_COLORS,
                );
            }

            SelectObject(mem_dc, old);
            DeleteObject(bmp as Hgdiobj);
            DeleteDC(mem_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);

            if blt_ok == 0 {
                bail!("BitBlt a échoué lors de la capture d'écran CK3");
            }
        }

        // Conversion BGRA -> RGBA
        for px in bgra.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_raw(w as u32, h as u32, bgra)
                .context("Impossible de créer le buffer image")?;

        // Réduire si > 1280px de large pour garder la vision Ollama rapide hors ligne.
        let resized = if img.width() > 1280 {
            let new_h = (img.height() as f64 * 1280.0 / img.width() as f64).round() as u32;
            image::imageops::resize(&img, 1280, new_h, image::imageops::FilterType::Triangle)
        } else {
            img
        };

        if let Some(parent) = save_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        resized
            .save(save_path)
            .with_context(|| format!("Impossible d'enregistrer {}", save_path.display()))?;

        let png_bytes = std::fs::read(save_path)?;
        Ok((resized.width(), resized.height(), BASE64.encode(png_bytes)))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn test_input_struct_size_win64() {
            assert_eq!(size_of::<Input>(), 40);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn find_ck3_window() -> Option<(usize, String)> {
        None
    }
    pub fn focus_window(_hwnd: usize) -> Result<()> {
        bail!("Le contrôle direct de la fenêtre CK3 nécessite Windows.")
    }
    pub fn tap_console_key(_key: ConsoleKey) -> Result<()> {
        bail!("Le contrôle direct de la fenêtre CK3 nécessite Windows.")
    }
    pub fn type_unicode_text(_text: &str) -> Result<()> {
        bail!("Le contrôle direct de la fenêtre CK3 nécessite Windows.")
    }
    pub fn tap_named_key(_name: &str) -> Result<()> {
        bail!("Le contrôle direct de la fenêtre CK3 nécessite Windows.")
    }
    pub fn click_normalized(_hwnd: usize, _nx: f64, _ny: f64, _right: bool) -> Result<(i32, i32)> {
        bail!("Le contrôle direct de la fenêtre CK3 nécessite Windows.")
    }
    pub fn capture_window_png(_hwnd: usize, _save_path: &Path) -> Result<(u32, u32, String)> {
        bail!("La capture d'écran CK3 nécessite Windows.")
    }
}

pub use imp::{
    capture_window_png, click_normalized, find_ck3_window, focus_window, tap_console_key,
    tap_named_key, type_unicode_text,
};
