//! 사용자의 확인을 받는 창. 첫 실행 안내, 전송 동의, 초안 버리기에 함께 쓴다.
//! 답할 때까지 주인 창만 잠근다. 메시지 처리를 멈추지 않으므로 그사이 앱을 끝내도 안전하다.

use crate::win_util::{
    create_ui_font, draw_modern_button, enable_dark_titlebar_and_rounded_corners, normalize_crlf,
    set_window_icons, set_window_text, to_wide, window_dpi, ModernBtnStyle,
};
use crate::wrapped_text::{wrap_edit, wrap_label, wrapped_height};
use std::cell::RefCell;
use std::sync::Once;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, DrawFocusRect, GetDC, GetMonitorInfoW, InflateRect,
    MonitorFromWindow, ReleaseDC, SelectObject, SetBkColor, SetTextColor, HBRUSH, HDC, HFONT,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const YES: i32 = IDOK.0;
pub const NO: i32 = IDCANCEL.0;
pub const BODY: i32 = 5001;
pub const DETAILS: i32 = 5002;

pub const COLOR_BG: COLORREF = COLORREF(0x001D_1716); // #16171D
const COLOR_DETAILS: COLORREF = COLORREF(0x0017_1211); // #111217
const COLOR_TEXT: COLORREF = COLORREF(0x00F5_F4F4); // #F4F4F5

pub struct Notice<'a> {
    pub title: &'a str,
    pub body: &'a str,
    /// 스크롤해서 읽는 긴 글
    pub details: Option<&'a str>,
    pub yes: &'a str,
    pub no: Option<&'a str>,
}

struct State {
    owner: HWND,
    on_answer: Option<Box<dyn FnOnce(bool)>>,
    accepted: bool,
    dpi: u32,
    font: HFONT,
    font_bold: HFONT,
    bg: HBRUSH,
    details_bg: HBRUSH,
}

impl Drop for State {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font);
            let _ = DeleteObject(self.font_bold);
            let _ = DeleteObject(self.bg);
            let _ = DeleteObject(self.details_bg);
        }
    }
}

thread_local! {
    static OPEN: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

/// 열려 있는 확인 창의 Tab, Esc, 스페이스를 처리한다. 처리했으면 `true`다.
pub fn handle_key(msg: &MSG) -> bool {
    let open = OPEN.with_borrow(Clone::clone);
    open.iter()
        .any(|window| unsafe { IsDialogMessageW(*window, msg) }.as_bool())
}

#[cfg(test)]
#[allow(dead_code)]
pub fn open_windows() -> Vec<HWND> {
    OPEN.with_borrow(Clone::clone)
}

/// `on_answer`는 어떻게 닫히든 한 번만 불린다. 단추를 누르지 않고 닫으면 `false`다.
pub fn open_notice(
    owner: HWND,
    notice: &Notice<'_>,
    on_answer: impl FnOnce(bool) + 'static,
) -> windows::core::Result<HWND> {
    static REGISTER: Once = Once::new();
    let class = w!("WhathisNoticeWindowClass");
    unsafe {
        let instance = GetModuleHandleW(None)?;
        REGISTER.call_once(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(notice_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: CreateSolidBrush(COLOR_BG),
                lpszClassName: class,
                ..Default::default()
            });
        });
        // 항상 위에 있는 팝업이 주인이면 그 뒤로 숨지 않게 한다.
        let above = owner.is_invalid()
            || GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let title = to_wide(notice.title);
        let window = CreateWindowExW(
            if above {
                WS_EX_TOPMOST
            } else {
                WINDOW_EX_STYLE(0)
            },
            class,
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            0,
            0,
            0,
            0,
            owner,
            None,
            instance,
            None,
        )?;
        set_window_icons(window);
        let dpi = window_dpi(if owner.is_invalid() { window } else { owner });
        let state = Box::new(State {
            owner,
            on_answer: Some(Box::new(on_answer)),
            accepted: false,
            dpi,
            font: create_ui_font(10, false, dpi),
            font_bold: create_ui_font(9, true, dpi),
            bg: CreateSolidBrush(COLOR_BG),
            details_bg: CreateSolidBrush(COLOR_DETAILS),
        });
        let height = add_children(window, &state, notice);
        SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(state) as isize);
        OPEN.with_borrow_mut(|open| open.push(window));
        place(window, owner, scale(dpi, 560), height);
        enable_dark_titlebar_and_rounded_corners(window);
        if !owner.is_invalid() {
            let _ = EnableWindow(owner, false);
        }
        let _ = ShowWindow(window, SW_SHOW);
        // 창을 보이기 전에 넣으면 스크롤하기 전까지 스크롤 막대가 그려지지 않는다.
        for (id, text) in [(BODY, Some(notice.body)), (DETAILS, notice.details)] {
            let edit = GetDlgItem(window, id).unwrap_or_default();
            let scrolls = GetWindowLongPtrW(edit, GWL_STYLE) as u32 & WS_VSCROLL.0 != 0;
            if let (Some(text), true) = (text, scrolls) {
                set_window_text(edit, &normalize_crlf(text));
            }
        }
        let _ = SetForegroundWindow(window);
        // 단추에 초점을 두지 않는다. 이어서 누른 Enter가 동의로 처리되면 안 된다.
        let _ = SetFocus(window);
        Ok(window)
    }
}

pub fn scale(dpi: u32, value: i32) -> i32 {
    value * dpi as i32 / 96
}

/// 글의 실제 높이에 맞춰 배치하고 안쪽 높이를 돌려준다.
unsafe fn add_children(window: HWND, state: &State, notice: &Notice<'_>) -> i32 {
    let s = |value| scale(state.dpi, value);
    let (margin, width) = (s(20), s(560) - s(40));
    let add = |class: PCWSTR, text: &str, style: u32, id: i32, rect: [i32; 4], font: HFONT| {
        let text = to_wide(text);
        let control = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            rect[0],
            rect[1],
            rect[2],
            rect[3],
            window,
            HMENU(id as *mut _),
            None,
            None,
        )
        .unwrap_or_default();
        SendMessageW(control, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        control
    };

    let body = normalize_crlf(notice.body);
    let dc = GetDC(window);
    let old = SelectObject(dc, state.font);
    let body_height = wrapped_height(dc, &body, width) + s(2);
    SelectObject(dc, old);
    ReleaseDC(window, dc);
    const SS_NOPREFIX: u32 = 0x80;
    let edit = (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0 | WS_TABSTOP.0;
    // 주소가 아주 길면 단추가 화면 밖으로 나가지 않게 본문을 스크롤한다.
    let work = work_area(state.owner);
    let room = work.bottom - work.top - s(18 + 14 + 34 + 18 + 60);
    let scrolls = notice.details.is_none() && body_height > room;
    let body_height = if scrolls { room } else { body_height };
    let rect = [margin, s(18), width, body_height];
    if scrolls {
        wrap_edit(add(w!("EDIT"), "", edit, BODY, rect, state.font));
    } else {
        wrap_label(add(
            w!("STATIC"),
            &body,
            SS_NOPREFIX,
            BODY,
            rect,
            state.font,
        ));
    }
    let mut y = s(18) + body_height + s(14);

    if notice.details.is_some() {
        let rect = [margin, y, width, s(230)];
        wrap_edit(add(w!("EDIT"), "", edit, DETAILS, rect, state.font));
        y += s(230) + s(14);
    }

    let button = BS_OWNERDRAW as u32 | WS_TABSTOP.0;
    let (button_width, button_height) = (s(150), s(34));
    let mut x = margin + width - button_width;
    if let Some(no) = notice.no {
        let rect = [x, y, button_width, button_height];
        add(w!("BUTTON"), no, button, NO, rect, state.font_bold);
        x -= button_width + s(10);
    }
    let rect = [x, y, button_width, button_height];
    add(w!("BUTTON"), notice.yes, button, YES, rect, state.font_bold);
    y + button_height + s(18)
}

/// 주인 창이 있는 화면에서 작업 표시줄을 뺀 곳
unsafe fn work_area(owner: HWND) -> RECT {
    let mut screen = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTOPRIMARY);
    let _ = GetMonitorInfoW(monitor, &mut screen);
    screen.rcWork
}

/// 주인 창이 있는 화면의 가운데에 놓는다.
pub unsafe fn place(window: HWND, owner: HWND, width: i32, height: i32) {
    let mut frame = RECT {
        right: width,
        bottom: height,
        ..Default::default()
    };
    let _ = AdjustWindowRectEx(
        &mut frame,
        WS_POPUP | WS_CAPTION | WS_SYSMENU,
        false,
        WINDOW_EX_STYLE(0),
    );
    let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
    let work = work_area(owner);
    let x = (work.left + work.right - width) / 2;
    let y = (work.top + work.bottom - height) / 2;
    let _ = MoveWindow(
        window,
        x.max(work.left),
        y.max(work.top),
        width,
        height,
        false,
    );
}

unsafe extern "system" fn notice_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut State;
    if state.is_null() {
        return DefWindowProcW(window, msg, wparam, lparam);
    }
    match msg {
        WM_DPICHANGED => {
            set_window_icons(window);
            DefWindowProcW(window, msg, wparam, lparam)
        }
        // Enter는 초점이 있는 단추만 누른다. 초점이 없으면 아무 일도 하지 않는다.
        DM_GETDEFID => {
            let id = GetDlgCtrlID(GetFocus()) as u32 & 0xFFFF;
            LRESULT(((DC_HASDEFID << 16) | id) as isize)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            if id == YES || id == NO {
                (*state).accepted = id == YES;
                close(window, (*state).owner);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            close(window, (*state).owner);
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            let dc = HDC(wparam.0 as *mut _);
            let details = GetDlgCtrlID(HWND(lparam.0 as *mut _)) == DETAILS;
            let (color, brush) = if details {
                (COLOR_DETAILS, (*state).details_bg)
            } else {
                (COLOR_BG, (*state).bg)
            };
            SetTextColor(dc, COLOR_TEXT);
            SetBkColor(dc, color);
            LRESULT(brush.0 as isize)
        }
        WM_DRAWITEM => {
            let item = &*(lparam.0 as *const DRAWITEMSTRUCT);
            let style = if item.CtlID == YES as u32 {
                ModernBtnStyle::Primary
            } else {
                ModernBtnStyle::Secondary
            };
            draw_modern_button(item, COLOR_BG, style, (*state).font_bold);
            if item.itemState.0 & ODS_FOCUS.0 != 0 {
                let mut inside = item.rcItem;
                let _ = InflateRect(&mut inside, -4, -4);
                let _ = DrawFocusRect(item.hDC, &inside);
            }
            LRESULT(1)
        }
        WM_DESTROY => {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            OPEN.with_borrow_mut(|open| open.retain(|w| *w != window));
            let mut state = Box::from_raw(state);
            if !state.owner.is_invalid() {
                let _ = EnableWindow(state.owner, true);
            }
            if let Some(on_answer) = state.on_answer.take() {
                on_answer(state.accepted);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(window, msg, wparam, lparam),
    }
}

/// 주인 창을 먼저 풀어야 닫힌 뒤 다른 프로그램이 앞으로 나오지 않는다.
unsafe fn close(window: HWND, owner: HWND) {
    if !owner.is_invalid() {
        let _ = EnableWindow(owner, true);
    }
    let _ = DestroyWindow(window);
}
