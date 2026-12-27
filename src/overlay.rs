use crate::capture::{CroppedImage, RectI, ScreenCapture};
use crate::input::{register_escape, set_capture_active, unregister_escape};
use crate::win_util::{
    create_ui_font, force_foreground_window, show_warning, to_wide, trim_working_set,
    WM_APP_OVERLAY_RESULT,
};
use std::ptr;
use std::sync::Once;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, GetStockObject, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBITMAP, HDC, HFONT, NULL_BRUSH,
    PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, VK_ESCAPE, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, GetWindowLongPtrW,
    LoadCursorW, PostMessageW, RegisterClassW, SetCursor, SetWindowLongPtrW, ShowWindow,
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HCURSOR, IDC_CROSS, SM_CXSCREEN, SW_SHOW,
    WM_DESTROY, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCCREATE, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const OVERLAY_CLASS: &str = "WhathisOverlayWindowClass";
const ESC_HOTKEY_ID: i32 = 9001;
static REGISTER_ONCE: Once = Once::new();

/// 선택 창을 연 순서. 결과에 붙여 보내 지난 선택의 결과를 가려낸다.
pub type CaptureId = usize;

struct OverlayState {
    controller_hwnd: HWND,
    id: CaptureId,
    capture: ScreenCapture,
    hint_text: &'static str,
    lost_text: &'static str,
    orig_dc: HDC,
    orig_bmp: HBITMAP,
    dim_dc: HDC,
    dim_bmp: HBITMAP,
    back_dc: HDC,
    back_bmp: HBITMAP,
    font: HFONT,
    cross_cursor: HCURSOR,
    dragging: bool,
    ignore_initial_rbutton_up: bool,
    cancel_rclick_armed: bool,
    start_x: i32,
    start_y: i32,
    curr_x: i32,
    curr_y: i32,
    result_sent: bool,
    trim_on_drop: bool,
}

impl OverlayState {
    fn new(
        controller_hwnd: HWND,
        id: CaptureId,
        capture: ScreenCapture,
        ui_lang: crate::i18n::UiLang,
    ) -> Result<Box<Self>, String> {
        let w = capture.width as i32;
        let h = capture.height as i32;

        unsafe {
            let screen_dc = windows::Win32::Graphics::Gdi::GetDC(None);
            let (orig_dc, orig_bmp) = create_dib_dc(screen_dc, w, h, &capture.pixels_bgra, false)?;
            let (dim_dc, dim_bmp) = match create_dib_dc(screen_dc, w, h, &capture.pixels_bgra, true)
            {
                Ok(v) => v,
                Err(e) => {
                    let _ = DeleteObject(orig_bmp);
                    let _ = DeleteDC(orig_dc);
                    windows::Win32::Graphics::Gdi::ReleaseDC(None, screen_dc);
                    return Err(e);
                }
            };

            let back_dc = CreateCompatibleDC(screen_dc);
            let back_bmp = CreateCompatibleBitmap(screen_dc, w, h);
            SelectObject(back_dc, back_bmp);
            windows::Win32::Graphics::Gdi::ReleaseDC(None, screen_dc);

            let font = create_ui_font(10, true, 96);
            let cross_cursor = LoadCursorW(None, IDC_CROSS).unwrap_or_default();

            Ok(Box::new(Self {
                controller_hwnd,
                id,
                capture,
                hint_text: crate::i18n::ui_strings(ui_lang).overlay_hint,
                lost_text: crate::i18n::ui_strings(ui_lang).err_selection_lost,
                orig_dc,
                orig_bmp,
                dim_dc,
                dim_bmp,
                back_dc,
                back_bmp,
                font,
                cross_cursor,
                dragging: false,
                ignore_initial_rbutton_up: false,
                cancel_rclick_armed: false,
                start_x: 0,
                start_y: 0,
                curr_x: 0,
                curr_y: 0,
                result_sent: false,
                trim_on_drop: true,
            }))
        }
    }

    fn current_local_rect(&self) -> RectI {
        RectI::from_points(self.start_x, self.start_y, self.curr_x, self.curr_y)
    }

    /// 결과를 주 창에 넘긴다. 큐가 가득 차 넘기지 못한 선택 영역은 버리고 `false`를 돌려준다.
    fn post_result(&self, cropped: Option<CroppedImage>) -> bool {
        let image = cropped.map_or(std::ptr::null_mut(), |image| Box::into_raw(Box::new(image)));
        let lparam = LPARAM(image as isize);
        let id = WPARAM(self.id);
        let posted =
            unsafe { PostMessageW(self.controller_hwnd, WM_APP_OVERLAY_RESULT, id, lparam) };
        if posted.is_err() && !image.is_null() {
            drop(unsafe { Box::from_raw(image) });
            return false;
        }
        true
    }

    fn finish_with(&mut self, hwnd: HWND, cropped: Option<CroppedImage>) {
        let mut handed_over = true;
        if !self.result_sent {
            self.result_sent = true;
            // Only trim working set when returning to idle (cancelled); avoid page faults
            // right as the analysis popup is opening and encoding the image.
            self.trim_on_drop = cropped.is_none();
            set_capture_active(false);
            handed_over = self.post_result(cropped);
        }
        let (controller, lost_text) = (self.controller_hwnd, self.lost_text);
        // 이 뒤로는 상태가 없다.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        if !handed_over {
            show_warning(controller, "Whathis", lost_text);
        }
    }
}

impl Drop for OverlayState {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.orig_bmp);
            let _ = DeleteDC(self.orig_dc);
            let _ = DeleteObject(self.dim_bmp);
            let _ = DeleteDC(self.dim_dc);
            let _ = DeleteObject(self.back_bmp);
            let _ = DeleteDC(self.back_dc);
            let _ = DeleteObject(self.font);
        }
        // Release the full-screen pixel buffer and trim pages when returning to idle.
        self.capture.pixels_bgra = Vec::new();
        if self.trim_on_drop {
            trim_working_set();
        }
    }
}

unsafe fn create_dib_dc(
    ref_dc: HDC,
    w: i32,
    h: i32,
    pixels: &[u8],
    dim: bool,
) -> Result<(HDC, HBITMAP), String> {
    let dc = CreateCompatibleDC(ref_dc);
    if dc.is_invalid() {
        return Err("오버레이 메모리 DC 생성 실패".to_string());
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        .map_err(|e| format!("오버레이 비트맵 생성 실패: {e}"))?;
    if !bits.is_null() {
        if dim {
            // Dim directly into the DIB buffer in one pass without allocating an extra copy.
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, pixels.len());
            for (d, s) in dst.chunks_exact_mut(4).zip(pixels.chunks_exact(4)) {
                d[0] = ((s[0] as u16 * 120) >> 8) as u8;
                d[1] = ((s[1] as u16 * 120) >> 8) as u8;
                d[2] = ((s[2] as u16 * 120) >> 8) as u8;
                d[3] = 255;
            }
        } else {
            ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        }
    }
    SelectObject(dc, bmp);
    Ok((dc, bmp))
}

pub fn open_overlay(
    controller_hwnd: HWND,
    id: CaptureId,
    capture: ScreenCapture,
    triggered_by_rclick: bool,
    ui_lang: crate::i18n::UiLang,
) -> Result<HWND, String> {
    let origin_x = capture.origin_x;
    let origin_y = capture.origin_y;
    let width = capture.width as i32;
    let height = capture.height as i32;

    let state = OverlayState::new(controller_hwnd, id, capture, ui_lang)?;
    let state_ptr = Box::into_raw(state);

    let class_name = to_wide(OVERLAY_CLASS);
    let title = to_wide("Whathis 영역 선택");

    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        REGISTER_ONCE.call_once(|| {
            let cursor = LoadCursorW(None, IDC_CROSS).unwrap_or_default();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });

        set_capture_active(true);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            origin_x,
            origin_y,
            width,
            height,
            None,
            None,
            hinstance,
            Some(state_ptr as *const _),
        );

        match hwnd {
            Ok(h) if !h.is_invalid() => {
                let _ = ShowWindow(h, SW_SHOW);
                force_foreground_window(h);
                SetCursor((*state_ptr).cross_cursor);
                // Register temporary ESC hotkey so ESC cancels immediately even if Windows
                // foreground lock prevented keyboard focus from transferring on a timer.
                register_escape(h, ESC_HOTKEY_ID);

                // If triggered via right-click hold and the button is still physically down,
                // ignore only that initial release when it lands on the overlay.
                let rbutton_down =
                    ((GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16) & 0x8000) != 0;
                if triggered_by_rclick && rbutton_down {
                    (*state_ptr).ignore_initial_rbutton_up = true;
                }
                Ok(h)
            }
            Ok(_) | Err(_) => {
                set_capture_active(false);
                drop(Box::from_raw(state_ptr));
                Err("영역 선택 오버레이 창 생성 실패".to_string())
            }
        }
    }
}

fn loword_i16(v: isize) -> i32 {
    ((v as u32) & 0xFFFF) as i16 as i32
}

fn hiword_i16(v: isize) -> i32 {
    (((v as u32) >> 16) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverlayState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            SetCursor(state.cross_cursor);
            LRESULT(1)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == ESC_HOTKEY_ID {
                if state.dragging || state.cancel_rclick_armed {
                    let _ = ReleaseCapture();
                }
                state.finish_with(hwnd, None);
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            state.ignore_initial_rbutton_up = false;
            state.cancel_rclick_armed = false;
            state.dragging = true;
            state.start_x = loword_i16(lparam.0);
            state.start_y = hiword_i16(lparam.0);
            state.curr_x = state.start_x;
            state.curr_y = state.start_y;
            SetCapture(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if state.dragging {
                state.curr_x = loword_i16(lparam.0);
                state.curr_y = hiword_i16(lparam.0);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if state.dragging {
                state.dragging = false;
                let _ = ReleaseCapture();
                state.curr_x = loword_i16(lparam.0);
                state.curr_y = hiword_i16(lparam.0);
                let local = state.current_local_rect();
                if local.width() >= 8 && local.height() >= 8 {
                    let virtual_rect = RectI {
                        left: local.left + state.capture.origin_x,
                        top: local.top + state.capture.origin_y,
                        right: local.right + state.capture.origin_x,
                        bottom: local.bottom + state.capture.origin_y,
                    };
                    let cropped = state.capture.crop_virtual_rect(virtual_rect).ok();
                    state.finish_with(hwnd, cropped);
                } else {
                    // Accidental tiny click: reset selection so user can try again.
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            // A fresh right-click press while the overlay is open arms cancellation;
            // we finish closing on WM_RBUTTONUP so the release never leaks to the app underneath.
            state.ignore_initial_rbutton_up = false;
            if state.dragging {
                state.dragging = false;
            }
            state.cancel_rclick_armed = true;
            SetCapture(hwnd);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if state.ignore_initial_rbutton_up {
                state.ignore_initial_rbutton_up = false;
                if !state.dragging {
                    let _ = ReleaseCapture();
                }
                return LRESULT(0);
            }
            if state.cancel_rclick_armed {
                state.cancel_rclick_armed = false;
                let _ = ReleaseCapture();
                state.finish_with(hwnd, None);
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                if state.dragging {
                    let _ = ReleaseCapture();
                }
                state.finish_with(hwnd, None);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_overlay(state, hdc);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            unregister_escape(hwnd, ESC_HOTKEY_ID);
            if !state.result_sent {
                state.result_sent = true;
                set_capture_active(false);
                state.post_result(None);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(state_ptr));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_overlay(state: &OverlayState, paint_dc: HDC) {
    let w = state.capture.width as i32;
    let h = state.capture.height as i32;
    let back = state.back_dc;

    // 1. Base dimmed screenshot
    let _ = BitBlt(back, 0, 0, w, h, state.dim_dc, 0, 0, SRCCOPY);

    // 2. Active bright selection rectangle
    if state.dragging {
        let sel = state.current_local_rect();
        let sw = sel.width();
        let sh = sel.height();
        if sw > 0 && sh > 0 {
            let _ = BitBlt(
                back,
                sel.left,
                sel.top,
                sw,
                sh,
                state.orig_dc,
                sel.left,
                sel.top,
                SRCCOPY,
            );

            let pen = CreatePen(PS_SOLID, 2, COLORREF(0x00F9_9C4F)); // #4F9CF9 in BGR
            let old_pen = SelectObject(back, pen);
            let old_brush = SelectObject(back, GetStockObject(NULL_BRUSH));
            let _ = windows::Win32::Graphics::Gdi::Rectangle(
                back,
                sel.left,
                sel.top,
                sel.right,
                sel.bottom,
            );
            SelectObject(back, old_brush);
            SelectObject(back, old_pen);
            let _ = DeleteObject(pen);

            // Dimension badge
            let dim_text = format!("{sw} × {sh}");
            let badge_w = 96;
            let badge_h = 24;
            let badge_x = sel.left.clamp(8, (w - badge_w - 8).max(8));
            let badge_y = if sel.top >= badge_h + 8 {
                sel.top - badge_h - 6
            } else {
                sel.top + 6
            };
            draw_pill(back, state.font, badge_x, badge_y, badge_w, badge_h, &dim_text);
        }
    }

    // 3. Top instruction banner centered on primary monitor
    let primary_w = GetSystemMetrics(SM_CXSCREEN);
    let primary_center_x = (-state.capture.origin_x) + primary_w / 2;
    let primary_top_y = (-state.capture.origin_y) + 20;
    let banner_w = 370;
    let banner_h = 34;
    draw_pill(
        back,
        state.font,
        primary_center_x - banner_w / 2,
        primary_top_y,
        banner_w,
        banner_h,
        state.hint_text,
    );

    // 4. Present backbuffer in a single BitBlt
    let _ = BitBlt(paint_dc, 0, 0, w, h, back, 0, 0, SRCCOPY);
}

unsafe fn draw_pill(hdc: HDC, font: HFONT, x: i32, y: i32, w: i32, h: i32, text: &str) {
    let bg_brush = CreateSolidBrush(COLORREF(0x0026_1E1B)); // sleek dark slate
    let border_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0066_5548));
    let old_brush = SelectObject(hdc, bg_brush);
    let old_pen = SelectObject(hdc, border_pen);
    let _ = RoundRect(hdc, x, y, x + w, y + h, 10, 10);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    let _ = DeleteObject(bg_brush);
    let _ = DeleteObject(border_pen);

    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00F8_F4F0));
    let mut wide = to_wide(text);
    let text_len = wide.len().saturating_sub(1);
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let _ = DrawTextW(
        hdc,
        &mut wide[..text_len],
        &mut rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(hdc, old_font);
}
