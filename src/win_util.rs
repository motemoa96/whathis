use std::path::Path;
use std::ptr;
use std::sync::Mutex;
#[cfg(not(test))]
use windows::core::w;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HGLOBAL, HWND};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse, FillRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS,
    FW_NORMAL, FW_SEMIBOLD, HFONT, OUT_DEFAULT_PRECIS, PS_SOLID, TRANSPARENT,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_SELECTED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
#[cfg(not(test))]
use windows::Win32::UI::Shell::ShellExecuteW;
#[cfg(not(test))]
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_OK, SW_SHOWNORMAL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowTextLengthW, GetWindowTextW, LoadIconW, LoadImageW, SendMessageW, SetWindowTextW,
    HICON, ICON_BIG, ICON_SMALL, IDI_APPLICATION, IMAGE_FLAGS, IMAGE_ICON, MB_ICONINFORMATION,
    MB_ICONWARNING, MESSAGEBOX_STYLE, SM_CXICON, SM_CXSMICON, SYSTEM_METRICS_INDEX, WM_APP,
    WM_SETICON,
};

/// 자원에서 앱 아이콘의 번호. build.rs가 정한다.
const APP_ICON: usize = 1;

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_START_CAPTURE: u32 = WM_APP + 2;
pub const WM_APP_RBUTTON_DOWN: u32 = WM_APP + 3;
pub const WM_APP_RBUTTON_CANCEL: u32 = WM_APP + 4;
pub const WM_APP_ANALYSIS: u32 = WM_APP + 5;
pub const WM_APP_SAVE_SETTINGS: u32 = WM_APP + 6;
pub const WM_APP_RECAPTURE: u32 = WM_APP + 7;
pub const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 8;
pub const WM_APP_PROVIDER_CHANGED: u32 = WM_APP + 9;
pub const WM_APP_OVERLAY_RESULT: u32 = WM_APP + 10;
pub const WM_APP_LANGUAGE_CHANGED: u32 = WM_APP + 12;
pub const WM_APP_SYNC_STATE: u32 = WM_APP + 13;
pub const WM_APP_CHANGE_CONNECTION: u32 = WM_APP + 14;
pub const WM_APP_SETTLED: u32 = WM_APP + 15;
pub const WM_APP_ASK_TO_SEND: u32 = WM_APP + 16;
pub const WM_APP_READ_CONNECTIONS: u32 = WM_APP + 17;
/// wParam이 1이면 주 창이 하던 갱신이, 2이면 설정 창이 하던 갱신이 끝났다는 알림이다.
pub const WM_APP_REFRESH_MODELS: u32 = WM_APP + 18;

pub const CF_UNICODETEXT_ID: u32 = 13;

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 메뉴는 `&`를 단축 글쇠 표시로 읽는다. 모델 이름에 들어 있어도 그대로 보이게 한다.
pub fn to_menu_wide(label: &str) -> Vec<u16> {
    to_wide(&label.replace('&', "&&"))
}

pub fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

pub fn set_window_text(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

pub fn normalize_crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n")
}

// 클립보드는 모든 데스크톱이 함께 쓴다. 시험이 사용자의 클립보드를 바꾸지 않게 한다.
#[cfg(test)]
thread_local! {
    pub static COPIED: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub fn copy_text_to_clipboard(hwnd: HWND, text: &str) -> Result<(), String> {
    #[cfg(test)]
    if hwnd != HWND::default() {
        COPIED.with_borrow_mut(|all| all.push(text.to_string()));
        return Ok(());
    }
    let wide = to_wide(text);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        OpenClipboard(hwnd).map_err(|e| format!("클립보드 열기 실패: {e}"))?;
        let _ = EmptyClipboard();

        let hmem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| {
                let _ = CloseClipboard();
                format!("클립보드 메모리 할당 실패: {e}")
            })?;

        let ptr_mem = GlobalLock(hmem);
        if ptr_mem.is_null() {
            let _ = CloseClipboard();
            return Err("클립보드 메모리 잠금 실패".to_string());
        }
        ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr_mem as *mut u8, byte_len);
        let _ = GlobalUnlock(hmem);

        let handle = windows::Win32::Foundation::HANDLE(hmem.0);
        if let Err(e) = SetClipboardData(CF_UNICODETEXT_ID, handle) {
            let _ = CloseClipboard();
            return Err(format!("클립보드 데이터 설정 실패: {e}"));
        }
        let _ = CloseClipboard();
    }
    Ok(())
}

/// 메모장으로 연다. 파일 형식에 연결된 프로그램이 아니라 정해진 편집기에 경로만 넘긴다.
pub fn open_in_editor(file: &Path) -> bool {
    launch(GetSystemDirectoryW, "notepad.exe", file)
}

pub fn open_in_explorer(folder: &Path) -> bool {
    launch(GetWindowsDirectoryW, "explorer.exe", folder)
}

/// Windows 폴더의 고정된 프로그램에 경로 하나를 인자로 넘긴다.
fn launch(
    folder: unsafe fn(Option<&mut [u16]>) -> u32,
    program: &str,
    argument: &Path,
) -> bool {
    let mut buffer = [0u16; 512];
    let length = unsafe { folder(Some(&mut buffer)) } as usize;
    if length == 0 || length >= buffer.len() {
        return false;
    }
    let program = Path::new(&String::from_utf16_lossy(&buffer[..length])).join(program);
    // Windows 경로에는 큰따옴표가 들어갈 수 없다.
    execute(&program, &format!("\"{}\"", argument.display()))
}

#[cfg(not(test))]
fn execute(program: &Path, parameters: &str) -> bool {
    let program = to_wide(&program.to_string_lossy());
    let parameters = to_wide(parameters);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(program.as_ptr()),
            PCWSTR(parameters.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // 32 이하는 오류 번호다.
    result.0 as usize > 32
}

// 시험에서는 프로그램을 띄우지 않고 무엇을 열려고 했는지만 남긴다.
#[cfg(test)]
thread_local! {
    pub static LAUNCHED: std::cell::RefCell<Vec<(String, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn execute(program: &Path, parameters: &str) -> bool {
    let launched = (program.display().to_string(), parameters.to_string());
    LAUNCHED.with_borrow_mut(|all| all.push(launched));
    true
}

/// 창이 놓인 화면의 배율
pub fn window_dpi(hwnd: HWND) -> u32 {
    #[cfg(test)]
    if let Some(dpi) = TEST_DPI.get() {
        return dpi;
    }
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        dpi => dpi,
    }
}

// 시험에서 화면 배율을 바꾸지 않고 다른 배율의 배치를 확인한다.
#[cfg(test)]
thread_local! {
    pub static TEST_DPI: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

pub fn show_warning(owner: HWND, title: &str, body: &str) {
    show_message(owner, title, body, MB_ICONWARNING);
}

pub fn show_info(owner: HWND, title: &str, body: &str) {
    show_message(owner, title, body, MB_ICONINFORMATION);
}

#[cfg(not(test))]
fn show_message(owner: HWND, title: &str, body: &str, icon: MESSAGEBOX_STYLE) {
    let title = to_wide(title);
    let body = to_wide(body);
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | icon,
        );
    }
}

// 시험에서는 닫을 사람이 없으므로 내용만 남긴다.
#[cfg(test)]
thread_local! {
    pub static MESSAGES: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn show_message(_: HWND, title: &str, body: &str, _: MESSAGEBOX_STYLE) {
    MESSAGES.with_borrow_mut(|all| all.push(format!("{title}: {body}")));
}

pub fn create_ui_font(point_size: i32, bold: bool, dpi: u32) -> HFONT {
    let face = to_wide("Malgun Gothic");
    let height = -((point_size * dpi as i32) / 72);
    let weight = if bold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 } as i32;
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            FF_SWISS.0 as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

pub fn enable_dark_titlebar_and_rounded_corners(hwnd: HWND) {
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
    }
}

pub fn set_dwm_border_color(hwnd: HWND, color: COLORREF) {
    unsafe {
        let val: u32 = color.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &val as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModernBtnStyle {
    /// Indigo primary pill/button (e.g. 번역 ↵, 저장)
    Primary,
    /// Indigo-tinted engine selector pill with optional green status dot
    EnginePill { live_dot: bool },
    /// Subtle dark ghost button (e.g. 복사, 재캡처, 설정)
    Ghost,
    /// Quiet borderless icon/close button (e.g. ✕)
    SubtleIcon,
    /// Secondary dark surface button (settings file open/reload, 기본 값)
    Secondary,
}

/// Renders a crisp rounded dark-theme owner-drawn button cleanly in pure GDI.
pub unsafe fn draw_modern_button(
    dis: &DRAWITEMSTRUCT,
    parent_bg: COLORREF,
    style: ModernBtnStyle,
    font: HFONT,
) {
    draw_labeled_button(dis, parent_bg, style, font, &get_window_text(dis.hwndItem));
}

/// 연결 단추에서 글 왼쪽의 점과 양쪽 여백이 차지하는 너비
pub const ENGINE_PILL_PADDING: i32 = 28;

/// 단추의 글 대신 `label`을 그린다.
pub unsafe fn draw_labeled_button(
    dis: &DRAWITEMSTRUCT,
    parent_bg: COLORREF,
    style: ModernBtnStyle,
    font: HFONT,
    label: &str,
) {
    let hdc = dis.hDC;
    let rc = dis.rcItem;
    let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
    let disabled = (dis.itemState.0 & ODS_DISABLED.0) != 0;

    // Paint parent background behind rounded corners
    let parent_brush = CreateSolidBrush(parent_bg);
    let _ = FillRect(hdc, &rc, parent_brush);
    let _ = DeleteObject(parent_brush);

    // Colors in Win32 COLORREF (0x00BBGGRR)
    let (fill_col, border_col, text_col, radius, live_dot) = match style {
        ModernBtnStyle::Primary => {
            if disabled {
                (COLORREF(0x0058_3B39), COLORREF(0x006A_4745), COLORREF(0x00A8_A3A0), 10, false)
            } else if pressed {
                (COLORREF(0x00CA_4A46), COLORREF(0x00E5_5C58), COLORREF(0x00FF_FFFF), 10, false)
            } else {
                // #6366F1 -> BGR 0x00F16663
                (COLORREF(0x00F1_6663), COLORREF(0x00F8_8C81), COLORREF(0x00FF_FFFF), 10, false)
            }
        }
        ModernBtnStyle::EnginePill { live_dot } => {
            if pressed {
                (COLORREF(0x004A_2B29), COLORREF(0x00A5_6A65), COLORREF(0x00FF_F4EE), 18, live_dot)
            } else {
                // Subtle indigo tinted pill (#22243A -> BGR 0x003A2422)
                (COLORREF(0x003B_2423), COLORREF(0x008A_5550), COLORREF(0x00FE_D2C7), 18, live_dot)
            }
        }
        ModernBtnStyle::Ghost => {
            if pressed {
                (COLORREF(0x0036_2F2D), COLORREF(0x0048_403D), COLORREF(0x00FF_FFFF), 8, false)
            } else {
                (COLORREF(0x0024_1F1E), COLORREF(0x0034_2E2C), COLORREF(0x00E0_DCD8), 8, false)
            }
        }
        ModernBtnStyle::Secondary => {
            if disabled {
                (COLORREF(0x0022_1D1B), COLORREF(0x0030_2A28), COLORREF(0x0078_716E), 8, false)
            } else if pressed {
                (COLORREF(0x003C_3431), COLORREF(0x0054_4B47), COLORREF(0x00FF_FFFF), 8, false)
            } else {
                (COLORREF(0x002B_2523), COLORREF(0x0042_3A37), COLORREF(0x00EC_E8E4), 8, false)
            }
        }
        ModernBtnStyle::SubtleIcon => {
            if pressed {
                (COLORREF(0x0038_2E2C), COLORREF(0x004A_3F3D), COLORREF(0x00FF_FFFF), 8, false)
            } else {
                (parent_bg, parent_bg, COLORREF(0x009E_9792), 8, false)
            }
        }
    };

    let bg_brush = CreateSolidBrush(fill_col);
    let pen = CreatePen(PS_SOLID, 1, border_col);
    let old_brush = SelectObject(hdc, bg_brush);
    let old_pen = SelectObject(hdc, pen);
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(hdc, old_pen);
    SelectObject(hdc, old_brush);
    let _ = DeleteObject(pen);
    let _ = DeleteObject(bg_brush);

    let mut text_rc = rc;
    if live_dot {
        let dot_d = 6;
        let dot_x = rc.left + 10;
        let dot_y = rc.top + ((rc.bottom - rc.top) - dot_d) / 2;
        let dot_brush = CreateSolidBrush(COLORREF(0x005E_C522)); // #22C55E green
        let dot_pen = CreatePen(PS_SOLID, 1, COLORREF(0x005E_C522));
        let ob = SelectObject(hdc, dot_brush);
        let op = SelectObject(hdc, dot_pen);
        let _ = Ellipse(hdc, dot_x, dot_y, dot_x + dot_d, dot_y + dot_d);
        SelectObject(hdc, op);
        SelectObject(hdc, ob);
        let _ = DeleteObject(dot_pen);
        let _ = DeleteObject(dot_brush);
        text_rc.left += 12;
    }
    if matches!(style, ModernBtnStyle::EnginePill { .. }) {
        // 긴 연결 이름은 둥근 모서리 안쪽에서 뒤를 줄인다.
        text_rc.left += 8;
        text_rc.right -= 8;
    }

    let mut wide = to_wide(label);
    let len = wide.len().saturating_sub(1);
    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, text_col);
    let _ = DrawTextW(
        hdc,
        &mut wide[..len],
        &mut text_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(hdc, old_font);
}

/// Renders a crisp dark-mode owner-drawn checkbox with pure white label text
/// (avoids Win32 Common Controls v6 forcing black text on standard BS_AUTOCHECKBOX).
pub unsafe fn draw_modern_checkbox(
    dis: &DRAWITEMSTRUCT,
    parent_bg: COLORREF,
    checked: bool,
    font: HFONT,
    dpi: u32,
) {
    use windows::Win32::Graphics::Gdi::DT_LEFT;

    let hdc = dis.hDC;
    let rc = dis.rcItem;

    let bg_brush = CreateSolidBrush(parent_bg);
    let _ = FillRect(hdc, &rc, bg_brush);
    let _ = DeleteObject(bg_brush);

    let box_sz = ((16 * dpi as i32) / 96).max(14);
    let box_x = rc.left + 1;
    let box_y = rc.top + ((rc.bottom - rc.top) - box_sz) / 2;

    let (fill_col, border_col) = if checked {
        (COLORREF(0x00F1_6663), COLORREF(0x00F8_8C81)) // #6366F1 indigo
    } else {
        (COLORREF(0x0017_1211), COLORREF(0x005C_524E)) // dark surface + crisp gray border
    };

    let b_brush = CreateSolidBrush(fill_col);
    let b_pen = CreatePen(PS_SOLID, 1, border_col);
    let ob = SelectObject(hdc, b_brush);
    let op = SelectObject(hdc, b_pen);
    let _ = RoundRect(hdc, box_x, box_y, box_x + box_sz, box_y + box_sz, 5, 5);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    let _ = DeleteObject(b_pen);
    let _ = DeleteObject(b_brush);

    if checked {
        let mut check = to_wide("✓");
        let clen = check.len().saturating_sub(1);
        let old_f = SelectObject(hdc, font);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(0x00FF_FFFF));
        let mut chk_rc = windows::Win32::Foundation::RECT {
            left: box_x,
            top: box_y,
            right: box_x + box_sz,
            bottom: box_y + box_sz,
        };
        let _ = DrawTextW(
            hdc,
            &mut check[..clen],
            &mut chk_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(hdc, old_f);
    }

    let label = get_window_text(dis.hwndItem);
    let mut wide = to_wide(&label);
    let len = wide.len().saturating_sub(1);
    let old_font = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00F5_F4F4)); // pure crisp white
    let mut text_rc = windows::Win32::Foundation::RECT {
        left: box_x + box_sz + ((8 * dpi as i32) / 96).max(6),
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    };
    let _ = DrawTextW(
        hdc,
        &mut wide[..len],
        &mut text_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(hdc, old_font);
}

/// Activates `hwnd` without using `AttachThreadInput` (which can deadlock when called from
/// a thread that owns a `WH_MOUSE_LL` hook), and asynchronously sends `WM_CANCELMODE` to the
/// previously active window so any pending mouse capture/drag is released cleanly.
pub fn force_foreground_window(hwnd: HWND) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, PostMessageW, SetForegroundWindow, SetWindowPos,
        HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, WM_CANCELMODE,
    };

    unsafe {
        let prev_fg = GetForegroundWindow();
        if !prev_fg.is_invalid() && prev_fg != hwnd {
            let _ = PostMessageW(prev_fg, WM_CANCELMODE, WPARAM(0), LPARAM(0));
        }

        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
    }
}

/// Hints Windows to trim freed pages (e.g. full-screen capture buffers) back to the OS
/// so idle tray memory stays minimal (~2-4 MB).
pub fn trim_working_set() {
    use windows::Win32::System::Memory::{SetProcessWorkingSetSizeEx, SETPROCESSWORKINGSETSIZEEX_FLAGS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

pub fn set_edit_cue_banner(hwnd_edit: HWND, placeholder: &str) {
    // EM_SETCUEBANNER = 0x1501, wParam = TRUE (show even when focused)
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    let wide = to_wide(placeholder);
    unsafe {
        SendMessageW(
            hwnd_edit,
            0x1501,
            WPARAM(1),
            LPARAM(wide.as_ptr() as isize),
        );
    }
}

/// 자원에 든 앱 아이콘을 이 크기로 읽는다. 크기마다 한 번만 읽어 앱이 끝날 때까지 함께 쓰므로 받은 쪽은
/// 지우지 않는다. Windows 문서는 여러 크기를 읽을 때 `LR_SHARED`를 쓰지 말라고 한다.
pub fn app_icon(size: i32) -> HICON {
    static LOADED: Mutex<Vec<(i32, isize)>> = Mutex::new(Vec::new());
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, icon)) = loaded.iter().find(|(known, _)| *known == size) {
        return HICON(*icon as *mut _);
    }
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        let name = PCWSTR(APP_ICON as *const u16);
        match LoadImageW(module, name, IMAGE_ICON, size, size, IMAGE_FLAGS(0)) {
            Ok(icon) => {
                loaded.push((size, icon.0 as isize));
                HICON(icon.0)
            }
            Err(_) => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
        }
    }
}

/// 트레이와 제목 표시줄은 `SM_CXSMICON`, 작업 표시줄과 Alt+Tab은 `SM_CXICON`이다.
pub fn app_icon_for(metric: SYSTEM_METRICS_INDEX, dpi: u32) -> HICON {
    app_icon(unsafe { GetSystemMetricsForDpi(metric, dpi) })
}

/// 창의 아이콘을 창이 놓인 화면의 배율에 맞춘다. 창을 만들었을 때와 배율이 바뀌었을 때 부른다.
pub fn set_window_icons(hwnd: HWND) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    let dpi = window_dpi(hwnd);
    for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
        let icon = LPARAM(app_icon_for(metric, dpi).0 as isize);
        unsafe { SendMessageW(hwnd, WM_SETICON, WPARAM(kind as usize), icon) };
    }
}

pub fn write_wide_fixed<const N: usize>(dst: &mut [u16; N], text: &str) {
    dst.fill(0);
    for (i, ch) in text.encode_utf16().take(N.saturating_sub(1)).enumerate() {
        dst[i] = ch;
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Shell::NOTIFYICONDATAW;

    #[test]
    fn nid_size() {
        assert_eq!(std::mem::size_of::<NOTIFYICONDATAW>(), 976);
    }
}
