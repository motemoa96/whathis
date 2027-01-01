//! 첫 실행의 맨 처음에 언어를 고르는 창. 한국어도 영어도 모르는 사람이 고를 수 있어야 하므로 문장을
//! 쓰지 않고, 언어 이름은 그 언어 자신의 말로 적는다.

use crate::i18n::UiLang;
use crate::notice::{place, scale, COLOR_BG};
use crate::win_util::{
    create_ui_font, draw_modern_button, enable_dark_titlebar_and_rounded_corners, set_window_icons,
    to_wide, window_dpi, ModernBtnStyle,
};
use std::cell::Cell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, InvalidateRect, SetBkColor, SetTextColor, HBRUSH,
    HDC, HFONT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("WhathisLanguageWindowClass");
pub const HEADING: i32 = 5101;
/// 단추의 번호는 여기에 `UiLang::index`를 더한 값이다.
pub const FIRST: i32 = 5110;

const COLOR_HEADING: COLORREF = COLORREF(0x00F5_F4F4); // #F4F4F5

struct State {
    /// 강조한 단추. 초점을 따라 움직이고 창이 다시 앞으로 오면 초점을 돌려받는다.
    marked: Cell<usize>,
    chosen: Cell<Option<UiLang>>,
    closed: Cell<bool>,
    font: HFONT,
    font_heading: HFONT,
    bg: HBRUSH,
}

impl Drop for State {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font);
            let _ = DeleteObject(self.font_heading);
            let _ = DeleteObject(self.bg);
        }
    }
}

/// 언어를 고를 때까지 기다린다. `suggested`를 미리 골라 둔다. 고르지 않고 닫으면 `None`이다.
pub fn choose(suggested: UiLang) -> windows::core::Result<Option<UiLang>> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        // 이미 등록했으면 실패하고, 창은 그대로 만들 수 있다.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(language_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_TOPMOST,
            CLASS,
            w!("Language"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            None,
        )?;
        set_window_icons(window);
        let dpi = window_dpi(window);
        let state = State {
            marked: Cell::new(suggested.index()),
            chosen: Cell::new(None),
            closed: Cell::new(false),
            font: create_ui_font(12, true, dpi),
            font_heading: create_ui_font(10, false, dpi),
            bg: CreateSolidBrush(COLOR_BG),
        };
        let height = add_children(window, &state, dpi);
        SetWindowLongPtrW(window, GWLP_USERDATA, &state as *const State as isize);
        place(window, HWND::default(), scale(dpi, 340), height);
        enable_dark_titlebar_and_rounded_corners(window);
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        focus_marked(window, &state);

        while !state.closed.get() {
            let mut msg = MSG::default();
            // 앱을 끝내라는 신호나 오류이면 고르지 않은 것이다.
            if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                state.chosen.set(None);
                let _ = DestroyWindow(window);
                break;
            }
            if !IsDialogMessageW(window, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        Ok(state.chosen.get())
    }
}

/// 제목과 단추 네 개를 세로로 놓고 안쪽 높이를 돌려준다.
unsafe fn add_children(window: HWND, state: &State, dpi: u32) -> i32 {
    let s = |value| scale(dpi, value);
    let (margin, width) = (s(24), s(340 - 48));
    let add = |class: PCWSTR, text: &str, style: u32, id: i32, y: i32, height: i32, font: HFONT| {
        let text = to_wide(text);
        let control = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            margin,
            y,
            width,
            height,
            window,
            HMENU(id as *mut _),
            None,
            None,
        )
        .unwrap_or_default();
        SendMessageW(control, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    };
    const SS_CENTER: u32 = 1;
    const SS_NOPREFIX: u32 = 0x80;
    let heading = "Language · 언어 · 言語 · 语言";
    let font = state.font_heading;
    add(
        w!("STATIC"),
        heading,
        SS_CENTER | SS_NOPREFIX,
        HEADING,
        s(20),
        s(24),
        font,
    );
    let mut y = s(20 + 24 + 14);
    for lang in UiLang::ALL {
        let id = FIRST + lang.index() as i32;
        let style = (BS_OWNERDRAW | BS_NOTIFY) as u32 | WS_TABSTOP.0;
        let name = lang.short_label();
        add(w!("BUTTON"), name, style, id, y, s(44), state.font);
        y += s(44 + 10);
    }
    y + s(12)
}

unsafe fn focus_marked(window: HWND, state: &State) {
    let button = GetDlgItem(window, FIRST + state.marked.get() as i32);
    let _ = SetFocus(button.unwrap_or_default());
}

unsafe extern "system" fn language_proc(
    window: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const State;
    if state.is_null() {
        return DefWindowProcW(window, msg, wparam, lparam);
    }
    let state = &*state;
    match msg {
        WM_DPICHANGED => {
            set_window_icons(window);
            DefWindowProcW(window, msg, wparam, lparam)
        }
        WM_SETFOCUS => {
            focus_marked(window, state);
            LRESULT(0)
        }
        // Enter는 강조한 단추를 누른다.
        DM_GETDEFID => {
            let id = FIRST as u32 + state.marked.get() as u32;
            LRESULT(((DC_HASDEFID << 16) | id) as isize)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let event = (wparam.0 >> 16) as u32 & 0xFFFF;
            let index = usize::try_from(id - FIRST).ok();
            match index.and_then(|index| Some((index, *UiLang::ALL.get(index)?))) {
                Some((index, _)) if event == BN_SETFOCUS => {
                    state.marked.set(index);
                    for lang in UiLang::ALL {
                        let button = GetDlgItem(window, FIRST + lang.index() as i32);
                        let _ = InvalidateRect(button.unwrap_or_default(), None, false);
                    }
                }
                Some((_, lang)) if event == BN_CLICKED => {
                    state.chosen.set(Some(lang));
                    let _ = DestroyWindow(window);
                }
                None if id == IDCANCEL.0 => {
                    let _ = DestroyWindow(window);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            let mut inside = Default::default();
            let _ = GetClientRect(window, &mut inside);
            FillRect(HDC(wparam.0 as *mut _), &inside, state.bg);
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC => {
            let dc = HDC(wparam.0 as *mut _);
            SetTextColor(dc, COLOR_HEADING);
            SetBkColor(dc, COLOR_BG);
            LRESULT(state.bg.0 as isize)
        }
        WM_DRAWITEM => {
            let item = &*(lparam.0 as *const DRAWITEMSTRUCT);
            let style = if item.CtlID == FIRST as u32 + state.marked.get() as u32 {
                ModernBtnStyle::Primary
            } else {
                ModernBtnStyle::Secondary
            };
            draw_modern_button(item, COLOR_BG, style, state.font);
            LRESULT(1)
        }
        WM_DESTROY => {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            state.closed.set(true);
            LRESULT(0)
        }
        _ => DefWindowProcW(window, msg, wparam, lparam),
    }
}
