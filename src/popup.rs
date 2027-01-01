use crate::capture::CroppedImage;
use crate::config::LANGUAGE_OPTIONS;
use crate::conversation::{Change, Conversation, Question};
use crate::foundation::error::AppError;
use crate::foundation::state::StateDir;
use crate::history::{open_history_folder, save_conversation, show_save_markdown_dialog};
use crate::i18n::{ui_strings, UiLang};
use crate::llm::{
    ask_to_send, change_connection, ConnectionChange, Link, Outgoing, Place, SyncState,
};
use crate::notice::{open_notice, Notice};
use crate::win_util::{
    copy_text_to_clipboard, create_ui_font, draw_labeled_button, draw_modern_button,
    enable_dark_titlebar_and_rounded_corners, force_foreground_window, get_window_text,
    normalize_crlf, set_dwm_border_color, set_edit_cue_banner, set_window_icons,
    set_window_text, to_menu_wide, to_wide,
    trim_working_set, window_dpi, ModernBtnStyle, ENGINE_PILL_PADDING, WM_APP_ANALYSIS,
    WM_APP_LANGUAGE_CHANGED,
    WM_APP_OPEN_SETTINGS, WM_APP_PROVIDER_CHANGED, WM_APP_RECAPTURE, WM_APP_SETTLED,
    WM_APP_SYNC_STATE,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once, OnceLock};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, DrawFocusRect, DrawTextW, EndPaint,
    FillRect,
    InflateRect,
    GetDC, GetMonitorInfoW, GetTextExtentPoint32W, GetTextMetricsW, InvalidateRect,
    MonitorFromPoint, MonitorFromWindow, RedrawWindow,
    ReleaseDC, MoveToEx, LineTo, RoundRect, SelectObject,
    SetBkColor, SetBkMode, SetStretchBltMode, SetTextColor, StretchDIBits, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_LEFT, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    HALFTONE, HBRUSH, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, PS_SOLID,
    RDW_FRAME, RDW_INVALIDATE,
    SRCCOPY, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Controls::{
    ShowScrollBar, DRAWITEMSTRUCT, EM_GETLINECOUNT, EM_GETRECT, EM_LINEFROMCHAR, ODS_FOCUS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SPACE,
    VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallWindowProcW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, GetClientRect, GetMessageTime, GetQueueStatus, InSendMessage,
    GetWindowLongPtrW, GetWindowRect, IsWindow, KillTimer, LoadCursorW,
    MoveWindow, PostMessageW, RegisterClassW, SendMessageW, SetForegroundWindow, SetTimer, SetWindowPos,
    SetWindowLongPtrW,
    ShowWindow, TrackPopupMenu, BM_CLICK, BN_CLICKED, BS_OWNERDRAW, CREATESTRUCTW, CS_DROPSHADOW,
    CS_HREDRAW, CS_VREDRAW,
    EN_CHANGE, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, GWL_STYLE,
    GWLP_WNDPROC, HMENU, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, MF_CHECKED, MF_STRING,
    MF_UNCHECKED, QS_KEY, QS_MOUSEBUTTON, QS_POSTMESSAGE, SB_VERT, SW_HIDE, SW_SHOW, SW_SHOWNA,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    WM_CHAR, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_DPICHANGED, WM_DRAWITEM,
    WM_GETFONT, WM_GETMINMAXINFO, WM_GETTEXTLENGTH, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_EXITSIZEMOVE, WM_LBUTTONUP, WM_SYSKEYDOWN,
    WM_NCCREATE, WM_NCHITTEST, WM_PAINT,
    WM_SETFONT, WM_SETREDRAW, WM_SIZE, WM_TIMER, WNDCLASSW, WNDPROC, WS_CHILD, WS_EX_TOPMOST, WS_POPUP,
    SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOZORDER, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};

const POPUP_CLASS: &str = "WhathisSpotlightPopupClass";
static REGISTER_ONCE: Once = Once::new();
/// 잠기지 않은 창의 최소 크기
const MIN_SIZE: (i32, i32) = (580, 288);
/// 잠금 안내에서 주소가 시작하는 높이. 그 위에 안내 문구와 [이 연결로 계속]이 있다.
const LOCK_ROW: i32 = 40;

const IDC_CLOSE_BTN: isize = 3001;
const IDC_QUESTION_EDIT: isize = 3002;
const IDC_SUBMIT_BTN: isize = 3003;
const IDC_RESULT_EDIT: isize = 3004;
const IDC_ENGINE_BTN: isize = 3005;
const IDC_LANG_BTN: isize = 3006;
const IDC_STATUS_LABEL: isize = 3007;
const IDC_SAVE_BTN: isize = 3008;
const IDC_FOLDER_BTN: isize = 3009;
const IDC_COPY_BTN: isize = 3010;
const IDC_RECAPTURE_BTN: isize = 3011;
const IDC_SETTINGS_BTN: isize = 3012;
const IDC_LOCK_NOTICE: isize = 3015;
const IDC_LOCK_TARGET: isize = 3016;
const IDC_CONTINUE_BTN: isize = 3017;
const IDC_TARGET_LABEL: isize = 3013;
const IDC_NEW_CHAT_BTN: isize = 3014;

/// 요청 중에만 켠다. 늦어질 때의 안내를 띄우고, 놓친 신호가 있어도 결과를 거둔다.
const TIMER_PROGRESS: usize = 1;
/// 큐에 남은 입력을 모두 처리한 뒤에 온다. 잠금의 단계는 이때만 넘어간다.
const TIMER_DRAINED: usize = 2;
/// 큐가 가득 차 `WM_APP_SETTLED`를 넣지 못했을 때만 쓴다.
const TIMER_SETTLED: usize = 3;

// Spotlight Dark Palette (COLORREF = 0x00BBGGRR)
const COLOR_CARD_BG: COLORREF = COLORREF(0x001D_1716); // #16171D
const COLOR_PREVIEW_BG: COLORREF = COLORREF(0x0013_0E0D); // #0D0E13
const COLOR_FOOTER_BG: COLORREF = COLORREF(0x0017_1211); // #111217
const COLOR_DIVIDER: COLORREF = COLORREF(0x0033_2927); // #272933
const COLOR_PREVIEW_BORDER: COLORREF = COLORREF(0x003A_2E2B); // #2B2E3A
const COLOR_TEXT: COLORREF = COLORREF(0x00F5_F4F4); // #F4F4F5
const COLOR_MUTED: COLORREF = COLORREF(0x0092_8B88); // #888B92
const COLOR_ACCENT: COLORREF = COLORREF(0x00F8_8C81); // #818CF8

struct EncodedImage {
    png_bytes: Vec<u8>,
    base64_png: String,
}

/// 답이 끝난 시각. 기다리는 동안 누르기 시작한 제출은 예약으로 보지 않고 버린다. 연결이 바뀐
/// 것은 시각으로 가리지 않고 `Lock`으로 막는다.
pub struct Barrier {
    /// `GetTickCount`. 메시지 시각과 같은 시계다.
    tick: u32,
    set: Instant,
}

impl Barrier {
    pub fn at(tick: u32) -> Self {
        Self {
            tick,
            set: Instant::now(),
        }
    }

    /// 두 시각이 같으면 막는다. 시계는 49.7일마다 0으로 돌아가므로 차이의 부호로 비교한다. 이
    /// 비교는 24.8일까지만 맞아서 하루가 지난 선은 쓰지 않는다.
    pub fn stops(&self, pressed: u32) -> bool {
        let after = pressed.wrapping_sub(self.tick) as i32 > 0;
        !after && self.set.elapsed() < Duration::from_secs(24 * 60 * 60)
    }
}

/// 연결이 바뀐 팝업. 있는 동안에는 아무것도 보내지 않는다.
#[derive(Default)]
struct Lock {
    /// [이 연결로 계속] 옆에 보인 연결. 단추가 아직 나타나지 않았으면 없다.
    shown: Option<Link>,
    /// 연결이 마지막으로 바뀌기 전에 들어온 입력을 모두 처리했는지. 그 전의 누름은 확인이 아니다.
    settled: bool,
    /// 그 단추를 눌렀는지
    agreed: bool,
    /// 취소돼 입력칸에 돌려놓을 질문
    give_back: Option<String>,
}

/// 단추 알림이 무엇에서 왔는지
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Click {
    /// 누름 없이 알림만 왔다. 접근성 도구가 이렇게 누른다.
    #[default]
    Told,
    /// 뗐다. 누르기 시작한 시각이다.
    Released(u32),
    /// 초점이 옮겨지거나 창이 닫혀 눌림이 풀렸다. 누른 것이 아니다.
    Cancelled,
}

/// 단추 하나의 눌림. 키보드와 마우스를 함께 쓸 수 있어 따로 적는다.
#[derive(Default)]
struct Press {
    key: Option<u32>,
    mouse: Option<u32>,
    /// `BM_CLICK`이 마우스 신호를 흉내 내는 중인지
    tool: bool,
    /// 지금 처리 중인 메시지가 알림을 보내면 무엇으로 볼지
    click: Click,
}

impl Press {
    fn release(&mut self) {
        (self.key, self.mouse) = (None, None);
    }
}

// 제출할 때의 잠금 검사와 요청을 시작할 때의 잠금 검사는 서로를 가린다. 시험이 하나씩 보게 한다.
#[cfg(test)]
thread_local! {
    pub static STARTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// 연결 단추에 마지막으로 그린 글
    pub static ENGINE_DRAWN: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

#[cfg(test)]
#[allow(dead_code)]
pub fn start_directly(hwnd: HWND) {
    let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PopupState;
    unsafe { (*state).start_analysis(hwnd) };
}

struct PopupState {
    controller_hwnd: HWND,
    state_dir: Arc<StateDir>,
    history_dir: PathBuf,
    image: Arc<CroppedImage>,
    encoded_image: Arc<OnceLock<Result<EncodedImage, String>>>,
    sync: SyncState,
    conversation: Conversation,
    /// 마지막으로 보낸 질문. 연결이 바뀌어 취소되면 입력칸에 돌려놓는다.
    asked: String,
    lock: Option<Lock>,
    /// 가장 좁은 창에서 잠금 안내가 차지하는 높이
    lock_bar: i32,
    barrier: Option<Barrier>,
    /// 답이 끝날 때 큐에 있던 누름 알림이 아직 남아 있는지. `WM_APP_SETTLED`가 돌아오면 없다.
    unsettled: bool,
    submit_press: Press,
    continue_press: Press,
    ui_lang: UiLang,
    dpi: u32,
    font_regular: HFONT,
    font_bold: HFONT,
    font_answer: HFONT,
    font_small: HFONT,
    card_brush: HBRUSH,
    footer_brush: HBRUSH,
    hwnd_close_btn: HWND,
    hwnd_question: HWND,
    hwnd_submit_btn: HWND,
    hwnd_result: HWND,
    hwnd_engine_btn: HWND,
    hwnd_lang_btn: HWND,
    hwnd_status: HWND,
    hwnd_save_btn: HWND,
    hwnd_folder_btn: HWND,
    hwnd_copy_btn: HWND,
    hwnd_recapture_btn: HWND,
    hwnd_settings_btn: HWND,
    hwnd_target: HWND,
    hwnd_new_chat_btn: HWND,
    hwnd_lock_notice: HWND,
    hwnd_lock_target: HWND,
    hwnd_continue_btn: HWND,
    orig_edit_proc: WNDPROC,
    orig_button_proc: WNDPROC,
    preview_frame_rect: RECT,
    prompt_y: i32,
    target_y: i32,
    answer_y: i32,
    footer_y: i32,
    /// 하단 오른쪽 단추들이 시작하는 곳
    save_x: i32,
}

impl PopupState {
    fn scale(&self, px: i32) -> i32 {
        (px * self.dpi as i32) / 96
    }

    fn update_submit_button_text(&self) {
        let s = ui_strings(self.ui_lang);
        if self.conversation.busy() {
            set_window_text(self.hwnd_submit_btn, s.btn_busy);
            return;
        }
        let q = get_window_text(self.hwnd_question);
        if q.trim().is_empty() {
            set_window_text(self.hwnd_submit_btn, s.btn_translate);
        } else {
            set_window_text(self.hwnd_submit_btn, s.btn_send);
        }
    }

    fn engine_pill_text(&self) -> String {
        format!("{} ▾", self.sync.label(self.ui_lang))
    }

    fn update_engine_pill_text(&self) {
        set_window_text(self.hwnd_engine_btn, &self.engine_pill_text());
        self.place_engine_btn();
    }

    /// 이 너비의 연결 단추에 그릴 글. 좁으면 연결 종류를 빼고 모델 이름부터 보인다.
    fn engine_label(&self, width: i32) -> String {
        let full = self.engine_pill_text();
        let named = matches!(self.sync.connection, Ok(_) | Err(AppError::NotApproved));
        if !named || text_width(self.font_bold, &full) + ENGINE_PILL_PADDING <= width {
            return full;
        }
        format!("{} ▾", self.sync.shown_model())
    }

    /// 연결 단추를 상태 글이 쓰고 남은 곳까지 넓히고, 언어 단추와 상태 글을 그 옆에 놓는다. 답을
    /// 기다리는 동안에는 상태 글이 자주 바뀌므로 좁히기만 한다.
    fn place_engine_btn(&self) {
        let (x, height) = (self.scale(14), self.scale(28));
        let y = self.footer_y + (self.scale(44) - height) / 2;
        let lang_w = self.scale(72);
        // 연결, 언어, 상태, 저장 사이의 간격
        let gaps = [6, 8, 6].map(|gap| self.scale(gap));
        let space = self.save_x - x - lang_w - gaps.iter().sum::<i32>();
        let status = get_window_text(self.hwnd_status);
        let free = space - text_width(self.font_small, &status) - self.scale(4);
        let wanted = |label: &str| text_width(self.font_bold, label) + ENGINE_PILL_PADDING;
        let label = self.engine_label(free);
        let mut width = wanted(&label).min(free).max(self.scale(130));
        if self.conversation.busy() {
            let mut now = RECT::default();
            let _ = unsafe { GetClientRect(self.hwnd_engine_btn, &mut now) };
            width = width.min(now.right);
        }
        let lang_x = x + width + gaps[0];
        let status_x = lang_x + lang_w + gaps[1];
        let status_w = (self.save_x - status_x - gaps[2]).max(40);
        let (status_y, status_h) = (y + self.scale(5), self.scale(20));
        // 하나씩 옮기면 먼저 옮긴 단추가 아직 옮기지 않은 상태 글을 덮고, 그 그림이 상태 글과 함께
        // 복사된다. 그려진 것을 복사하지 않고 옮긴 자리에 새로 그린다.
        let how = SWP_NOCOPYBITS | SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe {
            for (control, x, y, width, height) in [
                (self.hwnd_engine_btn, x, y, width, height),
                (self.hwnd_lang_btn, lang_x, y, lang_w, height),
                (self.hwnd_status, status_x, status_y, status_w, status_h),
            ] {
                let _ = SetWindowPos(control, None, x, y, width, height, how);
            }
            let _ = InvalidateRect(self.hwnd_engine_btn, None, false);
        }
    }

    /// 하단의 상태 글을 바꾼다.
    fn say(&self, text: &str) {
        set_window_text(self.hwnd_status, text);
        self.place_engine_btn();
    }

    /// 보내기 전에 받을 곳, 모델, 함께 가는 이전 문답 수를 보인다.
    fn update_target_text(&self) {
        let text = match &self.sync.connection {
            Ok(target) => {
                let asks = !get_window_text(self.hwnd_question).trim().is_empty();
                let earlier = self.conversation.earlier(asks, &target.destination()).len();
                let text = ui_strings(self.ui_lang)
                    .popup_target
                    .replace("{to}", &target.shown_address())
                    .replace("{n}", &earlier.to_string())
                    .replace("{model}", self.sync.shown_model());
                self.sync.mark_external(text, self.ui_lang)
            }
            Err(_) => self.sync.status(self.ui_lang),
        };
        // 질문을 적는 동안 글자마다 불리므로 바뀔 때만 다시 그린다.
        if get_window_text(self.hwnd_target) != text {
            set_window_text(self.hwnd_target, &text);
        }
    }

    fn update_lang_pill_text(&self) {
        set_window_text(
            self.hwnd_lang_btn,
            &format!("{} ▾", self.ui_lang.short_label()),
        );
    }

    fn apply_ui_language(&self, hwnd: HWND) {
        let s = ui_strings(self.ui_lang);
        set_edit_cue_banner(self.hwnd_question, s.prompt_placeholder);
        self.update_submit_button_text();
        self.update_engine_pill_text();
        self.update_lang_pill_text();
        set_window_text(self.hwnd_save_btn, s.btn_save);
        set_window_text(self.hwnd_folder_btn, s.btn_folder);
        set_window_text(self.hwnd_copy_btn, s.btn_copy);
        set_window_text(self.hwnd_recapture_btn, s.btn_recapture);
        set_window_text(self.hwnd_continue_btn, s.btn_continue);
        self.update_lock_text();
        set_window_text(self.hwnd_new_chat_btn, s.btn_new_chat);
        self.update_target_text();
        if self.conversation.is_blank() {
            set_window_text(self.hwnd_result, s.popup_idle_hint);
            fit_scroll_bar(self.hwnd_result);
            self.say(s.popup_status_idle);
        }
        unsafe {
            for &btn in &[
                self.hwnd_submit_btn,
                self.hwnd_engine_btn,
                self.hwnd_lang_btn,
                self.hwnd_save_btn,
                self.hwnd_folder_btn,
                self.hwnd_copy_btn,
                self.hwnd_recapture_btn,
                self.hwnd_new_chat_btn,
                self.hwnd_continue_btn,
            ] {
                let _ = InvalidateRect(btn, None, false);
            }
            let _ = InvalidateRect(hwnd, None, true);
        }
    }

    /// 결과 칸 전체를 다시 쓴다.
    fn show_conversation(&self) {
        set_window_text(
            self.hwnd_result,
            &normalize_crlf(&self.conversation.view(self.ui_lang)),
        );
        fit_scroll_bar(self.hwnd_result);
        if !self.conversation.turns().is_empty() && !self.conversation.shows_one_answer() {
            scroll_edit_to_bottom(self.hwnd_result);
        }
    }

    /// 요청 중에는 보내기와 연결 선택을 막는다. 잠긴 동안에도 보낼 수 없다.
    fn show_busy(&mut self, hwnd: HWND) {
        let busy = self.conversation.busy();
        self.update_submit_button_text();
        self.update_target_text();
        unsafe {
            let _ = EnableWindow(self.hwnd_submit_btn, !busy && self.lock.is_none());
            let _ = EnableWindow(self.hwnd_engine_btn, !busy);
            let _ = InvalidateRect(self.hwnd_submit_btn, None, false);
            if busy {
                SetTimer(hwnd, TIMER_PROGRESS, 250, None);
            } else {
                let _ = KillTimer(hwnd, TIMER_PROGRESS);
            }
        }
    }

    /// 제출은 모두 여기를 지난다. 잠긴 동안에는 언제 어떻게 눌렀든 버린다.
    fn submit(&mut self, hwnd: HWND, click: Click) {
        if self.lock.is_some() || click == Click::Cancelled {
            return;
        }
        // 누른 시각이 없는 알림은 큐에서 꺼낸 것과 접근성 도구가 직접 부른 것을 나눈다. 답이 끝나기
        // 전에 큐에 넣은 것은 버린다. 메시지 시각은 같은 스레드가 직접 부르면 이전 것이라 쓰지 않는다.
        if click == Click::Told && self.unsettled && !unsafe { InSendMessage() }.as_bool() {
            return;
        }
        if let (Click::Released(at), Some(barrier)) = (click, &self.barrier) {
            if barrier.stops(at) {
                return;
            }
        }
        self.start_analysis(hwnd);
    }

    /// 연결이 바뀌었다. 진행 중이던 요청은 이미 취소됐다.
    fn lock(&mut self, hwnd: HWND, cancelled: bool) {
        let lock = self.lock.get_or_insert_with(Lock::default);
        if cancelled {
            lock.give_back = Some(std::mem::take(&mut self.asked));
        }
        // 연결이 바뀔 때마다 하던 확인을 무효로 한다. 보인 연결로 되돌아와도 다시 눌러야 한다.
        (lock.settled, lock.agreed) = (false, false);
        self.continue_press.release();
        self.submit_press.release();
        unsafe {
            // 누르고 있던 단추도 이때 풀린다.
            let _ = EnableWindow(self.hwnd_submit_btn, false);
            let _ = InvalidateRect(self.hwnd_submit_btn, None, false);
            SetTimer(hwnd, TIMER_DRAINED, 10, None);
        }
    }

    /// [이 연결로 계속]. 먼저 누른 다른 입력이 큐에 남아 있을 수 있어 바로 풀지 않는다.
    fn agree(&mut self, hwnd: HWND, click: Click) {
        let Some(lock) = &mut self.lock else {
            return;
        };
        let seen = lock.shown.as_ref() == Some(&self.sync.link());
        if lock.settled && seen && click != Click::Cancelled {
            lock.agreed = true;
            unsafe { SetTimer(hwnd, TIMER_DRAINED, 10, None) };
        }
    }

    /// 앞서 들어온 입력을 모두 처리했다. 취소된 질문을 돌려놓고, 지금 연결을 보인 뒤에 누른
    /// 것이면 잠금을 푼다.
    fn drained(&mut self, hwnd: HWND) {
        if !queue_is_empty() {
            return;
        }
        let _ = unsafe { KillTimer(hwnd, TIMER_DRAINED) };
        let Some(lock) = &mut self.lock else {
            return;
        };
        let question = lock.give_back.take();
        lock.settled = true;
        let now = self.sync.link();
        if lock.shown.as_ref() != Some(&now) {
            lock.shown = Some(now);
            lock.agreed = false;
            self.show_lock(hwnd);
        } else if lock.agreed {
            self.unlock(hwnd);
        }
        // 그사이 새로 쓴 글이 없을 때만 돌려놓는다.
        if let Some(question) = question {
            if get_window_text(self.hwnd_question).is_empty() {
                set_window_text(self.hwnd_question, &question);
            }
        }
    }

    /// 잠긴 팝업에서 Tab을 누르면 어디서든 [이 연결로 계속]으로 간다.
    fn focus_continue(&self) -> bool {
        let shown = self.lock_shown();
        if shown {
            let _ = unsafe { SetFocus(self.hwnd_continue_btn) };
        }
        shown
    }

    /// 글쇠를 따로 처리하지 않는 자식 창과 원래 처리
    fn plain_controls(&self) -> [(HWND, WNDPROC); 11] {
        let buttons = [
            self.hwnd_close_btn,
            self.hwnd_new_chat_btn,
            self.hwnd_engine_btn,
            self.hwnd_lang_btn,
            self.hwnd_save_btn,
            self.hwnd_folder_btn,
            self.hwnd_copy_btn,
            self.hwnd_recapture_btn,
            self.hwnd_settings_btn,
        ];
        let edits = [self.hwnd_result, self.hwnd_lock_target];
        let mut all = [(HWND::default(), None); 11];
        let buttons = buttons.map(|button| (button, self.orig_button_proc));
        let edits = edits.map(|edit| (edit, self.orig_edit_proc));
        for (slot, control) in all.iter_mut().zip(buttons.into_iter().chain(edits)) {
            *slot = control;
        }
        all
    }

    fn update_lock_text(&self) {
        let shown = self.lock.as_ref().and_then(|lock| lock.shown.as_ref());
        // 연결이 다시 바뀌었으면 단추와 함께 새로 보인다.
        if shown != Some(&self.sync.link()) {
            return;
        }
        set_window_text(self.hwnd_lock_notice, ui_strings(self.ui_lang).lock_notice);
        set_window_text(self.hwnd_lock_target, &lock_target(&self.sync, self.ui_lang));
    }

    /// 바뀐 연결과 단추를 보인다. 다른 연결을 보고 누르던 것은 여기서 풀린다.
    fn show_lock(&mut self, hwnd: HWND) {
        self.update_lock_text();
        self.continue_press.release();
        unsafe {
            let _ = EnableWindow(self.hwnd_continue_btn, false);
            let _ = EnableWindow(self.hwnd_continue_btn, true);
        }
        self.show_lock_bar(hwnd, true);
    }

    fn show_lock_bar(&mut self, hwnd: HWND, show: bool) {
        let how = if show { SW_SHOWNA } else { SW_HIDE };
        for control in [
            self.hwnd_lock_notice,
            self.hwnd_lock_target,
            self.hwnd_continue_btn,
        ] {
            let _ = unsafe { ShowWindow(control, how) };
        }
        self.lock_bar = self.place_lock_address(self.scale(MIN_SIZE.0));
        self.grow_to_fit(hwnd);
        self.layout_controls(hwnd);
        let _ = unsafe { InvalidateRect(hwnd, None, true) };
    }

    fn lock_shown(&self) -> bool {
        self.lock.as_ref().is_some_and(|lock| lock.shown.is_some())
    }

    /// 바뀐 주소를 이 너비의 창에 놓고 안내가 차지하는 높이를 돌려준다. 호스트와 포트는 줄 수에
    /// 상관없이 모두 보이고, 나머지가 넘치면 스크롤 막대가 생긴다. 줄이 어디서 바뀌는지는 칸만
    /// 알므로 실제로 놓고 센다.
    fn place_lock_address(&self, w: i32) -> i32 {
        if !self.lock_shown() {
            return 0;
        }
        const ROWS: i32 = 3;
        let edit = self.hwnd_lock_target;
        let origin = origin_of(&get_window_text(edit)).encode_utf16().count();
        let line = line_height(self.font_small);
        let place = |rows: i32| {
            let (x, y) = (self.scale(18), self.answer_y + self.scale(LOCK_ROW));
            // 마지막 줄의 아래가 잘리지 않게 조금 남긴다.
            let height = rows * line + 2;
            let _ = unsafe { MoveWindow(edit, x, y, w - self.scale(36), height, true) };
            self.scale(LOCK_ROW + 4) + height
        };
        let scrolls = |show: bool| unsafe { ShowScrollBar(edit, SB_VERT, show) };
        let ask = |msg, at| unsafe { SendMessageW(edit, msg, WPARAM(at), LPARAM(0)) }.0 as i32;
        let _ = scrolls(false);
        place(ROWS);
        let mut rows = ask(EM_GETLINECOUNT, 0);
        if rows > ROWS {
            let _ = scrolls(true);
            let needed = ask(EM_LINEFROMCHAR, origin.saturating_sub(1)) + 1;
            let most = needed.max(ROWS);
            if ask(EM_GETLINECOUNT, 0) <= most {
                let _ = scrolls(false);
            }
            rows = most.min(ask(EM_GETLINECOUNT, 0));
        }
        place(rows)
    }

    /// 하단 단추와 답변이 모두 들어가는 높이. 잠긴 동안에는 가장 좁은 창에서 안내에 드는 만큼 는다.
    fn min_height(&self) -> i32 {
        let bar = if self.lock_shown() { self.lock_bar } else { 0 };
        self.scale(MIN_SIZE.1) + bar
    }

    /// 최소 높이보다 작으면 늘린다. 화면 아래로 나가면 그만큼 위로 옮긴다.
    fn grow_to_fit(&self, hwnd: HWND) {
        let mut rc = RECT::default();
        let mut screen = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let height = self.min_height();
        unsafe {
            if GetWindowRect(hwnd, &mut rc).is_err() || rc.bottom - rc.top >= height {
                return;
            }
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut y = rc.top;
            if GetMonitorInfoW(monitor, &mut screen).as_bool() {
                y = y.min(screen.rcWork.bottom - height).max(screen.rcWork.top);
            }
            let _ = MoveWindow(hwnd, rc.left, y, rc.right - rc.left, height, true);
        }
    }

    /// 새 대화로 시작한다. 보내지는 않는다.
    fn unlock(&mut self, hwnd: HWND) {
        self.lock = None;
        self.conversation = Conversation::default();
        unsafe {
            if GetFocus() == self.hwnd_continue_btn {
                let _ = SetFocus(self.hwnd_question);
            }
        }
        self.show_lock_bar(hwnd, false);
        self.show_busy(hwnd);
        self.apply_ui_language(hwnd);
        if let Some(place) = self.sync.unapproved() {
            self.ask_consent(hwnd, place, false);
        }
    }

    fn refuse(&mut self, error: AppError) {
        self.conversation.refuse(error);
        self.show_conversation();
        self.say(ui_strings(self.ui_lang).popup_failed);
    }

    /// 처음 보내는 서버이면 보낼 곳과 범위를 보이고 동의를 받는다. 답은 `consented`가 처리한다.
    /// `send`이면 동의한 뒤 바로 보낸다.
    fn ask_consent(&mut self, hwnd: HWND, place: Place, send: bool) {
        let s = ui_strings(self.ui_lang);
        let body = consent_text(&place, s.consent_send, self.ui_lang);
        let commands = place.commands(self.ui_lang);
        let yes = match (&place, send) {
            (Place::Program(_), _) => s.btn_agree_run,
            (_, true) => s.btn_agree_send,
            (_, false) => s.btn_agree,
        };
        let notice = Notice {
            title: s.consent_title,
            body: &body,
            details: commands.as_deref(),
            yes,
            no: Some(s.btn_decline),
        };
        let opened = open_notice(hwnd, &notice, move |agreed| unsafe {
            // 팝업이 닫히면서 함께 닫혔으면 할 일이 없다.
            if let Some(state) = popup_state(hwnd) {
                PopupState::consented(state, hwnd, place, agreed, send);
            }
        });
        if opened.is_err() {
            self.refuse(AppError::NotApproved);
        }
    }

    /// 동의를 저장하는 동안 이 창도 `sync`를 받으므로 상태를 빌린 채로 부르지 않는다.
    unsafe fn consented(
        this: *mut Self,
        hwnd: HWND,
        place: Place,
        agreed: bool,
        send: bool,
    ) {
        // 묻는 동안 연결이 바뀌었으면 지금 연결을 확인한 뒤 다시 묻는다.
        if (*this).lock.is_some() {
            return;
        }
        if !agreed {
            return (*this).refuse(AppError::NotApproved);
        }
        let controller = (*this).controller_hwnd;
        if let Err(e) = change_connection(controller, ConnectionChange::Approve(place)).0 {
            return (*this).refuse(e);
        }
        if send {
            (*this).start_analysis(hwnd);
        }
    }

    fn start_analysis(&mut self, hwnd: HWND) {
        #[cfg(test)]
        STARTED.set(STARTED.get() + 1);
        if self.lock.is_some() || self.conversation.busy() {
            return;
        }
        let s = ui_strings(self.ui_lang);
        if let Some(place) = self.sync.unapproved() {
            return self.ask_consent(hwnd, place, true);
        }
        let target = match &self.sync.connection {
            Ok(target) => target.clone(),
            Err(e) => {
                let e = e.clone();
                return self.refuse(e);
            }
        };

        let outgoing = Outgoing::Question(target.clone());
        let permit = match ask_to_send(self.controller_hwnd, hwnd, outgoing) {
            Ok(permit) => permit,
            Err(_) => return self.refuse(AppError::Superseded),
        };

        let text = get_window_text(self.hwnd_question).trim().to_string();
        let shown = if text.is_empty() {
            s.user_auto_translate.to_string()
        } else {
            set_window_text(self.hwnd_question, "");
            text.clone()
        };
        self.asked = text.clone();
        let status = format!("{} {}", target.label(), s.popup_analyzing);

        let encoded = Arc::clone(&self.encoded_image);
        let image = Arc::clone(&self.image);
        let hwnd_raw = hwnd.0 as usize;
        self.conversation.ask(
            Question { text, shown },
            &self.sync.settings,
            (target, permit),
            Arc::clone(&self.state_dir),
            move || {
                let encoded = encoded.get_or_init(|| encode_image(&image));
                encoded.as_ref().ok().map(|e| e.base64_png.clone())
            },
            move || unsafe {
                // 알림일 뿐이다. 결과는 채널에 있으므로 실패해도 잃거나 새는 것이 없다.
                let target = HWND(hwnd_raw as *mut std::ffi::c_void);
                let _ = PostMessageW(target, WM_APP_ANALYSIS, WPARAM(0), LPARAM(0));
            },
        );
        self.show_busy(hwnd);
        self.show_conversation();
        self.say(&status);
    }

    /// 작업 스레드에서 도착한 만큼 화면에 반영한다.
    fn show_progress(&mut self, hwnd: HWND) {
        let s = ui_strings(self.ui_lang);
        let was_busy = self.conversation.busy();
        let changes = self.conversation.poll();
        if was_busy && !self.conversation.busy() {
            // 답을 기다리는 동안 누른 것은 예약하지 않는다.
            self.barrier = Some(Barrier::at(unsafe { GetTickCount() }));
            // 큐는 넣은 순서대로 나오므로 이 알림이 돌아오면 그 앞의 것은 모두 처리됐다.
            self.unsettled = true;
            unsafe {
                if PostMessageW(hwnd, WM_APP_SETTLED, WPARAM(0), LPARAM(0)).is_err() {
                    SetTimer(hwnd, TIMER_SETTLED, 10, None);
                }
            }
        }
        for change in changes {
            match change {
                Change::Waiting => self.show_conversation(),
                Change::Text { delta, first_after } => {
                    match first_after {
                        // Fast zero-flicker incremental append on the 1st turn.
                        None if self.conversation.turns().is_empty() => {
                            append_edit_text(self.hwnd_result, &delta)
                        }
                        _ => self.show_conversation(),
                    }
                    if let Some(after) = first_after {
                        self.say(&format!("{} {:.2}s", s.popup_streaming, after.as_secs_f64()));
                    }
                }
                Change::Answered {
                    first_token_ms,
                    elapsed_ms,
                } => {
                    self.show_busy(hwnd);
                    self.show_conversation();
                    let total = elapsed_ms as f64 / 1000.0;
                    let timing = match first_token_ms {
                        Some(first) => format!("{:.2}s / {total:.2}s", first as f64 / 1000.0),
                        None => format!("{total:.2}s"),
                    };
                    let status = if self.sync.settings.auto_save_history {
                        match self.auto_save() {
                            Ok(()) => format!("{timing} · {}", s.popup_autosaved_suffix),
                            Err(_) => format!("{timing} · {}", s.err_history),
                        }
                    } else {
                        timing
                    };
                    self.say(&status);
                }
                Change::Failed => {
                    self.show_busy(hwnd);
                    self.show_conversation();
                    self.say(s.popup_failed);
                }
            }
        }
    }

    fn sync(&mut self, hwnd: HWND, sync: &SyncState) {
        let moved = self.sync.link() != sync.link();
        self.sync = sync.clone();
        self.ui_lang = UiLang::from_setting(&self.sync.settings.target_language);
        let cancelled = self.conversation.connection_changed(&self.sync.connection);
        if moved || cancelled {
            self.lock(hwnd, cancelled);
        }
        self.apply_ui_language(hwnd);
        // 언어가 바뀌면 안내의 줄 수도 달라질 수 있다.
        if self.lock_shown() {
            self.show_lock_bar(hwnd, true);
        }
        if cancelled {
            self.show_busy(hwnd);
            self.show_conversation();
            self.say(&AppError::Superseded.text(self.ui_lang));
        }
    }

    /// 같은 이미지로 처음부터 묻는다. 진행 중인 요청은 취소하고 이전 문답은 보내지 않는다.
    fn new_chat(&mut self, hwnd: HWND) {
        self.conversation = Conversation::default();
        self.show_busy(hwnd);
        self.apply_ui_language(hwnd);
        unsafe {
            let _ = SetFocus(self.hwnd_question);
        }
    }

    fn auto_save(&mut self) -> io::Result<()> {
        let Some(stem) = self.conversation.started_at().map(|t| t.filename_stem()) else {
            return Ok(());
        };
        let first = self.history_dir.join(format!("{stem}.md"));
        let path = self.conversation.files.auto.clone().unwrap_or(first);
        let saved = self.write_conversation(&path)?;
        self.conversation.files.auto = Some(saved);
        Ok(())
    }

    fn write_conversation(&mut self, path: &Path) -> io::Result<PathBuf> {
        let image = self.encoded_image.get_or_init(|| encode_image(&self.image));
        // 그림을 만들지 못했으면 짝이 맞지 않는 기록을 남기지 않는다.
        let image = image.as_ref().map_err(|_| io::ErrorKind::InvalidData)?;
        let started_at = self.conversation.started_at().map(|t| t.display_string());
        let mut files = std::mem::take(&mut self.conversation.files);
        let result = save_conversation(
            &mut files,
            path,
            Some(&image.png_bytes),
            &started_at.unwrap_or_default(),
            &self.sync.settings.target_language,
            self.conversation.turns(),
        );
        self.conversation.files = files;
        result
    }

    /// 저장 창이 떠 있는 동안에도 다른 메시지가 처리되므로 상태를 빌린 채로 부르지 않는다.
    unsafe fn save_as(hwnd: HWND) {
        let Some(state) = popup_state(hwnd) else {
            return;
        };
        let s = ui_strings((*state).ui_lang);
        let stem = match (*state).conversation.started_at() {
            Some(started) if !(*state).conversation.turns().is_empty() => started.filename_stem(),
            _ => return (*state).say(s.popup_no_history),
        };
        let folder = (*state).history_dir.clone();
        let chosen = show_save_markdown_dialog(hwnd, &folder, &stem, (*state).ui_lang);
        let (Some(chosen), Some(state)) = (chosen, popup_state(hwnd)) else {
            return;
        };
        // 그사이 대화가 비워졌으면 저장할 것이 없다.
        if (*state).conversation.turns().is_empty() {
            return (*state).say(s.popup_no_history);
        }
        let status = match (*state).write_conversation(&chosen) {
            Ok(saved) => {
                let name = saved.file_name().unwrap_or_default().to_string_lossy();
                format!("{} {name}", s.popup_saved_prefix)
            }
            Err(_) => s.err_history.to_string(),
        };
        (*state).say(&status);
    }

    unsafe fn open_engine_menu(&mut self, hwnd: HWND) {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };
        for item in &self.sync.items {
            let flag = if item.selected {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let label = to_menu_wide(&item.label);
            let _ = AppendMenuW(
                hmenu,
                flag,
                100 + item.slot,
                PCWSTR(label.as_ptr()),
            );
        }

        let mut btn_rc = RECT::default();
        let _ = GetWindowRect(self.hwnd_engine_btn, &mut btn_rc);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            btn_rc.left,
            btn_rc.top - 4,
            0,
            hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(hmenu);

        // 선택은 주 창이 저장한 뒤 `sync`로 돌려준다.
        if let Some(slot) = chosen.checked_sub(100) {
            let _ = PostMessageW(
                self.controller_hwnd,
                WM_APP_PROVIDER_CHANGED,
                WPARAM(slot),
                LPARAM(0),
            );
        }
    }

    unsafe fn open_language_menu(&mut self, hwnd: HWND) {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };
        for (idx, &(canonical, _)) in LANGUAGE_OPTIONS.iter().enumerate() {
            let flag = if canonical == self.sync.settings.target_language {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let w = to_wide(UiLang::ALL[idx].short_label());
            let _ = AppendMenuW(hmenu, flag, 200 + idx, PCWSTR(w.as_ptr()));
        }

        let mut btn_rc = RECT::default();
        let _ = GetWindowRect(self.hwnd_lang_btn, &mut btn_rc);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            btn_rc.left,
            btn_rc.top - 4,
            0,
            hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(hmenu);

        if chosen >= 200 && chosen < 200 + LANGUAGE_OPTIONS.len() {
            let idx = chosen - 200;
            let _ = PostMessageW(
                self.controller_hwnd,
                WM_APP_LANGUAGE_CHANGED,
                WPARAM(idx),
                LPARAM(0),
            );
        }
    }

    fn layout_controls(&mut self, hwnd: HWND) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut rc);
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        let pad_x = self.scale(14);
        let pad_top = self.scale(12);
        let gap = self.scale(8);

        // 1) Top screenshot preview card
        let preview_h = self.scale(82);
        self.preview_frame_rect = RECT {
            left: pad_x,
            top: pad_top,
            right: w - pad_x,
            bottom: pad_top + preview_h,
        };
        let close_sz = self.scale(24);

        // 2) Separated prompt input row directly below screenshot
        self.prompt_y = self.preview_frame_rect.bottom + self.scale(10);
        let prompt_row_h = self.scale(44);
        let submit_w = self.scale(76);
        let submit_h = self.scale(28);
        let icon_pad = self.scale(34);

        // 보낼 곳과 [새 대화]
        let target_row_h = self.scale(28);
        self.target_y = self.prompt_y + prompt_row_h;

        // 3) Answer area
        self.answer_y = self.target_y + target_row_h;

        // 4) Minimal footer bar
        let footer_h = self.scale(44);
        self.footer_y = (h - footer_h).max(self.answer_y + self.scale(64));

        unsafe {
            // Top-right close icon inside preview section
            let _ = MoveWindow(
                self.hwnd_close_btn,
                self.preview_frame_rect.right - close_sz - self.scale(6),
                self.preview_frame_rect.top + self.scale(6),
                close_sz,
                close_sz,
                true,
            );

            // Prompt input + indigo send pill
            let q_h = self.scale(24);
            let q_y = self.prompt_y + (prompt_row_h - q_h) / 2;
            let q_w = (w - icon_pad - pad_x - submit_w - gap).max(120);
            let _ = MoveWindow(self.hwnd_question, icon_pad, q_y, q_w, q_h, true);
            let _ = MoveWindow(
                self.hwnd_submit_btn,
                w - pad_x - submit_w,
                self.prompt_y + (prompt_row_h - submit_h) / 2,
                submit_w,
                submit_h,
                true,
            );

            let new_w = self.scale(84);
            let _ = MoveWindow(
                self.hwnd_target,
                self.scale(18),
                self.target_y + self.scale(6),
                (w - self.scale(18) - pad_x - new_w - gap).max(120),
                self.scale(18),
                true,
            );
            let _ = MoveWindow(
                self.hwnd_new_chat_btn,
                w - pad_x - new_w,
                self.target_y + self.scale(2),
                new_w,
                self.scale(23),
                true,
            );

            // 연결이 바뀌면 답변 위에 바뀐 연결과 단추를 보인다.
            let bar_h = self.place_lock_address(w);
            let button_w = self.scale(212);
            let text_w = (w - self.scale(36) - button_w - gap).max(120);
            let (x, y) = (self.scale(18), self.answer_y + self.scale(14));
            let _ = MoveWindow(self.hwnd_lock_notice, x, y, text_w, self.scale(17), true);
            let _ = MoveWindow(
                self.hwnd_continue_btn,
                w - pad_x - button_w,
                self.answer_y + self.scale(8),
                button_w,
                self.scale(28),
                true,
            );

            // Answer edit fills middle cleanly
            let res_pad_y = self.scale(10);
            let res_y = self.answer_y + bar_h + res_pad_y;
            // 하단 단추를 덮지 않게 남은 높이만 쓴다. 너무 작아지지 않게 하는 것은 창의 최소 높이다.
            let res_h = (self.footer_y - res_y - res_pad_y).max(0);
            let _ = MoveWindow(
                self.hwnd_result,
                self.scale(18),
                res_y,
                (w - self.scale(36)).max(120),
                res_h,
                true,
            );
            fit_scroll_bar(self.hwnd_result);

            // Footer controls
            let btn_h = self.scale(28);
            let fy = self.footer_y + (footer_h - btn_h) / 2;

            let set_w = self.scale(30);
            let recap_w = self.scale(74);
            let copy_w = self.scale(48);
            let folder_w = self.scale(64);
            let save_w = self.scale(48);

            let set_x = w - pad_x - set_w;
            let recap_x = set_x - self.scale(4) - recap_w;
            let copy_x = recap_x - self.scale(4) - copy_w;
            let folder_x = copy_x - self.scale(4) - folder_w;
            let save_x = folder_x - self.scale(4) - save_w;

            self.save_x = save_x;
            self.place_engine_btn();
            let _ = MoveWindow(self.hwnd_save_btn, save_x, fy, save_w, btn_h, true);
            let _ = MoveWindow(self.hwnd_folder_btn, folder_x, fy, folder_w, btn_h, true);
            let _ = MoveWindow(self.hwnd_copy_btn, copy_x, fy, copy_w, btn_h, true);
            let _ = MoveWindow(self.hwnd_recapture_btn, recap_x, fy, recap_w, btn_h, true);
            let _ = MoveWindow(self.hwnd_settings_btn, set_x, fy, set_w, btn_h, true);
        }
    }
}

impl Drop for PopupState {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font_regular);
            let _ = DeleteObject(self.font_bold);
            let _ = DeleteObject(self.font_answer);
            let _ = DeleteObject(self.font_small);
            let _ = DeleteObject(self.card_brush);
            let _ = DeleteObject(self.footer_brush);
        }
        trim_working_set();
    }
}

/// 주소가 든 글에서 호스트와 포트까지. 주소가 없으면 비어 있다.
fn origin_of(text: &str) -> &str {
    let Some(host) = text.find("://").map(|at| at + 3) else {
        return "";
    };
    let end = text[host..].find(['/', ' ']);
    &text[..end.map_or(text.len(), |at| host + at)]
}

fn line_height(font: HFONT) -> i32 {
    let mut metrics = TEXTMETRICW::default();
    unsafe {
        let hdc = GetDC(None);
        let old = SelectObject(hdc, font);
        let _ = GetTextMetricsW(hdc, &mut metrics);
        SelectObject(hdc, old);
        ReleaseDC(None, hdc);
    }
    metrics.tmHeight
}

fn text_width(font: HFONT, text: &str) -> i32 {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    unsafe {
        let hdc = GetDC(None);
        let old = SelectObject(hdc, font);
        let _ = GetTextExtentPoint32W(hdc, &text, &mut size);
        SelectObject(hdc, old);
        ReleaseDC(None, hdc);
    }
    size.cx
}

/// 글이 칸을 넘칠 때만 스크롤 막대를 보인다. 막대가 있으면 줄이 짧아지므로 없는 채로 먼저 센다.
fn fit_scroll_bar(edit: HWND) {
    unsafe {
        SendMessageW(edit, WM_SETREDRAW, WPARAM(0), LPARAM(0));
        let _ = ShowScrollBar(edit, SB_VERT, false);
        if overflows(edit) {
            let _ = ShowScrollBar(edit, SB_VERT, true);
        }
        SendMessageW(edit, WM_SETREDRAW, WPARAM(1), LPARAM(0));
        let _ = RedrawWindow(edit, None, None, RDW_INVALIDATE | RDW_FRAME);
    }
}

/// 여러 줄 칸의 글이 보이는 줄 수보다 많은지
fn overflows(edit: HWND) -> bool {
    let mut area = RECT::default();
    unsafe {
        let font = SendMessageW(edit, WM_GETFONT, WPARAM(0), LPARAM(0)).0;
        let count = SendMessageW(edit, EM_GETLINECOUNT, WPARAM(0), LPARAM(0)).0 as i32;
        let area_at = LPARAM(&mut area as *mut RECT as isize);
        SendMessageW(edit, EM_GETRECT, WPARAM(0), area_at);
        count * line_height(HFONT(font as *mut _)) > area.bottom - area.top
    }
}

/// 주소를 먼저 보인다. 길면 뒤가 줄어든다.
fn lock_target(sync: &SyncState, lang: UiLang) -> String {
    let shown = match (&sync.connection, sync.unapproved()) {
        (Ok(target), _) => target.shown_address(),
        (_, Some(place)) => place.shown(),
        _ => return sync.status(lang),
    };
    sync.mark_external(format!("{shown}  ·  {}", sync.label(lang)), lang)
}

fn encode_image(img: &CroppedImage) -> Result<EncodedImage, String> {
    use base64::Engine as _;
    let png_bytes = img.to_png_bytes()?;
    let base64_png = base64::engine::general_purpose::STANDARD.encode(&png_bytes);
    Ok(EncodedImage {
        png_bytes,
        base64_png,
    })
}

/// 창이 이미 닫혔으면 없다.
unsafe fn popup_state(hwnd: HWND) -> Option<*mut PopupState> {
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
    (IsWindow(hwnd).as_bool() && !state.is_null()).then_some(state)
}

/// 전송 동의 창의 본문. `scope`는 지금 보내려는 것에 맞는 범위 안내다.
pub fn consent_text(place: &Place, scope: &str, lang: UiLang) -> String {
    let s = ui_strings(lang);
    let endpoint = match place {
        Place::Server(endpoint) => endpoint,
        Place::Program(_) => return s.consent_run.replace("{to}", &place.shown()),
    };
    let mut parts = vec![s.consent_target.replace("{to}", &endpoint.base())];
    if endpoint.is_loopback() {
        parts.push(s.consent_local.to_string());
    }
    parts.push(scope.to_string());
    parts.push(s.consent_relay.to_string());
    parts.join("\n\n")
}

fn scroll_edit_to_bottom(hwnd_edit: HWND) {
    unsafe {
        let len = SendMessageW(hwnd_edit, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)).0 as usize;
        // EM_SETSEL = 0x00B1, EM_SCROLLCARET = 0x00B7
        SendMessageW(hwnd_edit, 0x00B1, WPARAM(len), LPARAM(len as isize));
        SendMessageW(hwnd_edit, 0x00B7, WPARAM(0), LPARAM(0));
    }
}

fn append_edit_text(hwnd_edit: HWND, text: &str) {
    let text = to_wide(&normalize_crlf(text));
    unsafe {
        let len = SendMessageW(hwnd_edit, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0)).0;
        // EM_SETSEL = 0x00B1, EM_REPLACESEL = 0x00C2
        SendMessageW(hwnd_edit, 0x00B1, WPARAM(len as usize), LPARAM(len));
        SendMessageW(hwnd_edit, 0x00C2, WPARAM(0), LPARAM(text.as_ptr() as isize));
        // 글은 늘기만 하므로 이미 있는 막대는 그대로 둔다.
        let bar = GetWindowLongPtrW(hwnd_edit, GWL_STYLE) as u32 & WS_VSCROLL.0 != 0;
        if !bar && overflows(hwnd_edit) {
            let _ = ShowScrollBar(hwnd_edit, SB_VERT, true);
            SendMessageW(hwnd_edit, 0x00B7, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn open_analysis_popup(
    controller_hwnd: HWND,
    state_dir: Arc<StateDir>,
    image: CroppedImage,
    sync: SyncState,
) -> windows::core::Result<HWND> {
    let class_name = to_wide(POPUP_CLASS);
    let title = to_wide("Whathis");

    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        REGISTER_ONCE.call_once(|| {
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
                lpfnWndProc: Some(popup_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                hbrBackground: CreateSolidBrush(COLOR_CARD_BG),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });

        let popup_w = 700;
        let popup_h = 346;
        let (x, y) = compute_popup_position(&image, popup_w, popup_h);

        let image = Arc::new(image);
        let encoded_image = Arc::new(OnceLock::new());
        {
            let slot = Arc::clone(&encoded_image);
            let img_ref = Arc::clone(&image);
            std::thread::spawn(move || {
                let _ = slot.set(encode_image(&img_ref));
            });
        }

        let initial_ui_lang = UiLang::from_setting(&sync.settings.target_language);
        let state = Box::new(PopupState {
            controller_hwnd,
            history_dir: state_dir.history_dir(),
            state_dir,
            image,
            encoded_image,
            sync,
            conversation: Conversation::default(),
            asked: String::new(),
            lock: None,
            lock_bar: 0,
            barrier: None,
            unsettled: false,
            submit_press: Press::default(),
            continue_press: Press::default(),
            ui_lang: initial_ui_lang,
            dpi: 96,
            font_regular: HFONT::default(),
            font_bold: HFONT::default(),
            font_answer: HFONT::default(),
            font_small: HFONT::default(),
            card_brush: CreateSolidBrush(COLOR_CARD_BG),
            footer_brush: CreateSolidBrush(COLOR_FOOTER_BG),
            hwnd_close_btn: HWND::default(),
            hwnd_question: HWND::default(),
            hwnd_submit_btn: HWND::default(),
            hwnd_result: HWND::default(),
            hwnd_engine_btn: HWND::default(),
            hwnd_lang_btn: HWND::default(),
            hwnd_status: HWND::default(),
            hwnd_save_btn: HWND::default(),
            hwnd_folder_btn: HWND::default(),
            hwnd_copy_btn: HWND::default(),
            hwnd_recapture_btn: HWND::default(),
            hwnd_settings_btn: HWND::default(),
            hwnd_target: HWND::default(),
            hwnd_new_chat_btn: HWND::default(),
            orig_edit_proc: None,
            orig_button_proc: None,
            hwnd_lock_notice: HWND::default(),
            hwnd_lock_target: HWND::default(),
            hwnd_continue_btn: HWND::default(),
            preview_frame_rect: RECT::default(),
            prompt_y: 0,
            target_y: 0,
            answer_y: 0,
            footer_y: 0,
            save_x: 0,
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            popup_w,
            popup_h,
            None,
            None,
            hinstance,
            Some(state_ptr as *const _),
        );

        match hwnd {
            Ok(h) => {
                enable_dark_titlebar_and_rounded_corners(h);
                set_dwm_border_color(h, COLORREF(0x0046_3C39));
                let _ = ShowWindow(h, SW_SHOW);
                force_foreground_window(h);
                let st = &*state_ptr;
                let _ = SetFocus(st.hwnd_question);
                Ok(h)
            }
            Err(e) => {
                drop(Box::from_raw(state_ptr));
                Err(e)
            }
        }
    }
}

unsafe fn compute_popup_position(image: &CroppedImage, w: i32, h: i32) -> (i32, i32) {
    let center = POINT {
        x: (image.screen_rect.left + image.screen_rect.right) / 2,
        y: (image.screen_rect.top + image.screen_rect.bottom) / 2,
    };
    let hmon = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    };

    let mut x = image.screen_rect.left;
    let mut y = image.screen_rect.bottom + 12;
    if y + h > work.bottom {
        y = image.screen_rect.top - h - 12;
    }
    if y < work.top {
        y = work.top + 24;
    }
    if x + w > work.right {
        x = work.right - w - 16;
    }
    if x < work.left {
        x = work.left + 16;
    }
    (x, y)
}

unsafe fn create_popup_children(hwnd: HWND, state: &mut PopupState) {
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    state.dpi = window_dpi(hwnd);
    if state.dpi != 96 {
        let scaled_w = state.scale(700);
        let scaled_h = state.scale(346);
        let (x, y) = compute_popup_position(&state.image, scaled_w, scaled_h);
        let _ = MoveWindow(hwnd, x, y, scaled_w, scaled_h, false);
    }

    state.font_regular = create_ui_font(10, false, state.dpi);
    state.font_bold = create_ui_font(9, true, state.dpi);
    state.font_answer = create_ui_font(11, false, state.dpi);
    state.font_small = create_ui_font(9, false, state.dpi);

    let s = ui_strings(state.ui_lang);
    let cls_static = to_wide("STATIC");
    let cls_edit = to_wide("EDIT");
    let cls_btn = to_wide("BUTTON");

    let make_owner_btn = |label: &str, id: isize| -> HWND {
        let w = to_wide(label);
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls_btn.as_ptr()),
            PCWSTR(w.as_ptr()),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW as u32),
            0,
            0,
            10,
            10,
            hwnd,
            HMENU(id as *mut _),
            hinstance,
            None,
        )
        .unwrap_or_default()
    };

    state.hwnd_close_btn = make_owner_btn("✕", IDC_CLOSE_BTN);

    state.hwnd_question = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_edit.as_ptr()),
        PCWSTR::null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        0,
        0,
        10,
        10,
        hwnd,
        HMENU(IDC_QUESTION_EDIT as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();
    set_edit_cue_banner(state.hwnd_question, s.prompt_placeholder);

    let prev = SetWindowLongPtrW(
        state.hwnd_question,
        GWLP_WNDPROC,
        question_edit_subclass_proc as *const () as usize as isize,
    );
    state.orig_edit_proc = std::mem::transmute::<isize, WNDPROC>(prev);
    SetWindowLongPtrW(
        state.hwnd_question,
        GWLP_USERDATA,
        (state as *mut PopupState) as isize,
    );

    state.hwnd_submit_btn = make_owner_btn(s.btn_translate, IDC_SUBMIT_BTN);
    state.hwnd_continue_btn = make_owner_btn(s.btn_continue, IDC_CONTINUE_BTN);
    let _ = ShowWindow(state.hwnd_continue_btn, SW_HIDE);
    for button in [state.hwnd_submit_btn, state.hwnd_continue_btn] {
        let proc = press_button_subclass_proc as *const () as usize as isize;
        let prev = SetWindowLongPtrW(button, GWLP_WNDPROC, proc);
        state.orig_button_proc = std::mem::transmute::<isize, WNDPROC>(prev);
        SetWindowLongPtrW(button, GWLP_USERDATA, (state as *mut PopupState) as isize);
    }
    let make_lock_text = |class: &[u16], style: u32, id: isize| -> HWND {
        let style = windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style);
        let label = CreateWindowExW(
            Default::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            WS_CHILD | style,
            0,
            0,
            10,
            10,
            hwnd,
            HMENU(id as *mut _),
            hinstance,
            None,
        )
        .unwrap_or_default();
        SendMessageW(label, WM_SETFONT, WPARAM(state.font_small.0 as usize), LPARAM(1));
        label
    };
    // SS_NOPREFIX | SS_ENDELLIPSIS
    let notice = make_lock_text(&cls_static, 0x4080, IDC_LOCK_NOTICE);
    // 긴 주소는 줄을 바꾸고, 그래도 넘치면 스크롤해서 끝까지 볼 수 있다.
    let address = (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0;
    let address = make_lock_text(&cls_edit, address, IDC_LOCK_TARGET);
    (state.hwnd_lock_notice, state.hwnd_lock_target) = (notice, address);

    let idle_wide = to_wide(s.popup_idle_hint);
    state.hwnd_result = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_edit.as_ptr()),
        PCWSTR(idle_wide.as_ptr()),
        WS_CHILD
            | WS_VISIBLE
            | WS_VSCROLL
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
            ),
        0,
        0,
        10,
        10,
        hwnd,
        HMENU(IDC_RESULT_EDIT as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();

    state.hwnd_engine_btn = make_owner_btn(&state.engine_pill_text(), IDC_ENGINE_BTN);
    state.hwnd_lang_btn = make_owner_btn(
        &format!("{} ▾", state.ui_lang.short_label()),
        IDC_LANG_BTN,
    );

    let status_init = to_wide(s.popup_status_idle);
    state.hwnd_status = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_static.as_ptr()),
        PCWSTR(status_init.as_ptr()),
        WS_CHILD
            | WS_VISIBLE
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0x4080),
        0,
        0,
        10,
        10,
        hwnd,
        HMENU(IDC_STATUS_LABEL as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();

    state.hwnd_save_btn = make_owner_btn(s.btn_save, IDC_SAVE_BTN);
    state.hwnd_folder_btn = make_owner_btn(s.btn_folder, IDC_FOLDER_BTN);
    state.hwnd_copy_btn = make_owner_btn(s.btn_copy, IDC_COPY_BTN);
    state.hwnd_recapture_btn = make_owner_btn(s.btn_recapture, IDC_RECAPTURE_BTN);
    state.hwnd_settings_btn = make_owner_btn("⚙", IDC_SETTINGS_BTN);
    state.hwnd_new_chat_btn = make_owner_btn(s.btn_new_chat, IDC_NEW_CHAT_BTN);
    for (control, _) in state.plain_controls() {
        let proc = plain_subclass_proc as *const () as usize as isize;
        SetWindowLongPtrW(control, GWLP_WNDPROC, proc);
        SetWindowLongPtrW(control, GWLP_USERDATA, (state as *mut PopupState) as isize);
    }

    // SS_NOPREFIX | SS_ENDELLIPSIS. 길면 뒤를 줄이고 주소가 먼저 보인다.
    state.hwnd_target = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_static.as_ptr()),
        PCWSTR::null(),
        WS_CHILD
            | WS_VISIBLE
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0x4080),
        0,
        0,
        10,
        10,
        hwnd,
        HMENU(IDC_TARGET_LABEL as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();
    SendMessageW(
        state.hwnd_target,
        WM_SETFONT,
        WPARAM(state.font_small.0 as usize),
        LPARAM(1),
    );
    state.update_target_text();

    SendMessageW(
        state.hwnd_question,
        WM_SETFONT,
        WPARAM(state.font_regular.0 as usize),
        LPARAM(1),
    );
    SendMessageW(
        state.hwnd_result,
        WM_SETFONT,
        WPARAM(state.font_answer.0 as usize),
        LPARAM(1),
    );
    SendMessageW(
        state.hwnd_status,
        WM_SETFONT,
        WPARAM(state.font_small.0 as usize),
        LPARAM(1),
    );

    state.layout_controls(hwnd);
}

unsafe extern "system" fn question_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
    if !state_ptr.is_null() {
        let state = &mut *state_ptr;
        if msg == WM_KEYDOWN {
            let vk = wparam.0 as u16;
            if vk == VK_RETURN.0 {
                // 비트 30은 누르고 있어서 되풀이된 신호다. 처음 누른 것만 받는다.
                if lparam.0 & (1 << 30) != 0 {
                    return LRESULT(0);
                }
                if let Ok(parent) = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) {
                    state.submit(parent, Click::Released(GetMessageTime() as u32));
                }
                return LRESULT(0);
            }
            if vk == VK_ESCAPE.0 {
                if let Ok(parent) = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) {
                    let _ = DestroyWindow(parent);
                }
                return LRESULT(0);
            }
            if vk == VK_TAB.0 && state.focus_continue() {
                return LRESULT(0);
            }
            // Ctrl+S -> quick save
            if vk == b'S' as u16 && ((GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000) != 0 {
                if let Ok(parent) = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) {
                    let _ = PostMessageW(
                        parent,
                        WM_COMMAND,
                        WPARAM(IDC_SAVE_BTN as usize),
                        LPARAM(0),
                    );
                }
                return LRESULT(0);
            }
        }
        if msg == WM_CHAR && wparam.0 as u32 == 9 && state.lock.is_some() {
            return LRESULT(0);
        }
        if msg == WM_CHAR && (wparam.0 as u32 == 13 || wparam.0 as u32 == 27 || wparam.0 as u32 == 19)
        {
            return LRESULT(0);
        }
        return CallWindowProcW(state.orig_edit_proc, hwnd, msg, wparam, lparam);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// 넣어 둔 누름과 알림이 이 스레드의 큐에 남아 있지 않은지
fn queue_is_empty() -> bool {
    unsafe { GetQueueStatus(QS_KEY | QS_MOUSEBUTTON | QS_POSTMESSAGE) >> 16 == 0 }
}

/// 결과 칸과 나머지 단추. 잠긴 동안의 Tab과 창을 닫는 Esc만 받는다.
unsafe extern "system" fn plain_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &*state_ptr;
    let key = wparam.0 as u16;
    if msg == WM_KEYDOWN && key == VK_TAB.0 && state.focus_continue() {
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN && key == VK_ESCAPE.0 {
        if let Ok(parent) = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) {
            let _ = DestroyWindow(parent);
        }
        return LRESULT(0);
    }
    let edit = hwnd == state.hwnd_result || hwnd == state.hwnd_lock_target;
    let original = if edit {
        state.orig_edit_proc
    } else {
        state.orig_button_proc
    };
    CallWindowProcW(original, hwnd, msg, wparam, lparam)
}

/// 보내기와 [이 연결로 계속]. 단추는 뗄 때 알리므로 무엇을 언제 누르기 시작했는지 적어 두고,
/// 알림이 오면 `Press::click`으로 넘긴다.
unsafe extern "system" fn press_button_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;
    let continues = hwnd == state.hwnd_continue_btn;
    let space = wparam.0 as u16 == VK_SPACE.0;
    let begins = msg == WM_LBUTTONDOWN || msg == BM_CLICK || msg == WM_KEYDOWN && space;
    let ready = match &state.lock {
        Some(lock) => continues && lock.settled,
        None => !continues,
    };
    if begins && !ready {
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN && space && lparam.0 & (1 << 30) != 0 {
        // 누르고 있어서 되풀이됐거나 다른 곳에서 누르기 시작한 글쇠다.
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN && continues && wparam.0 as u16 == VK_TAB.0 {
        let _ = SetFocus(state.hwnd_question);
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN && wparam.0 as u16 == VK_ESCAPE.0 {
        if let Ok(parent) = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) {
            let _ = DestroyWindow(parent);
        }
        return LRESULT(0);
    }
    let original = state.orig_button_proc;
    let press = if continues {
        &mut state.continue_press
    } else {
        &mut state.submit_press
    };
    let now = GetMessageTime() as u32;
    let click = match msg {
        BM_CLICK => Click::Told,
        WM_LBUTTONDOWN | WM_LBUTTONUP if press.tool => Click::Told,
        WM_LBUTTONUP => press.mouse.take().map_or(Click::Cancelled, Click::Released),
        WM_KEYUP if space => press.key.take().map_or(Click::Cancelled, Click::Released),
        _ => Click::Cancelled,
    };
    match msg {
        WM_LBUTTONDOWN if !press.tool => press.mouse = Some(now),
        WM_KEYDOWN if space => press.key = Some(now),
        WM_KILLFOCUS => press.release(),
        _ => {}
    }
    let before = std::mem::replace(&mut press.click, click);
    let tool = press.tool;
    press.tool |= msg == BM_CLICK;
    let result = CallWindowProcW(original, hwnd, msg, wparam, lparam);
    // 처리하는 동안 창이 닫혔으면 상태도 없다.
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
    if !state_ptr.is_null() {
        let press = if continues {
            &mut (*state_ptr).continue_press
        } else {
            &mut (*state_ptr).submit_press
        };
        (press.click, press.tool) = (before, tool);
    }
    result
}

unsafe extern "system" fn popup_wnd_proc(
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

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_CREATE => {
            set_window_icons(hwnd);
            create_popup_children(hwnd, state);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            set_window_icons(hwnd);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            state.layout_controls(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let mmi =
                &mut *(lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::MINMAXINFO);
            mmi.ptMinTrackSize.x = state.scale(MIN_SIZE.0);
            mmi.ptMinTrackSize.y = state.min_height();
            LRESULT(0)
        }
        // 크기를 바꾸는 동안 잠겼으면 최소 높이가 그때 늘었다.
        WM_EXITSIZEMOVE => {
            state.grow_to_fit(hwnd);
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let x = ((lparam.0 as u32) & 0xFFFF) as i16 as i32;
            let y = (((lparam.0 as u32) >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let border = state.scale(6);

            let on_left = x < wr.left + border;
            let on_right = x >= wr.right - border;
            let on_top = y < wr.top + border;
            let on_bottom = y >= wr.bottom - border;

            let hit = match (on_left, on_right, on_top, on_bottom) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, _, _, _) => HTLEFT,
                (_, true, _, _) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => {
                    // Top preview area acts as drag handle so the borderless card moves smoothly.
                    let local_y = y - wr.top;
                    if local_y < state.prompt_y {
                        HTCAPTION
                    } else {
                        HTCLIENT
                    }
                }
            };
            LRESULT(hit as isize)
        }
        // 초점이 어디에도 없으면 글쇠는 WM_SYSKEYDOWN으로 이 창에 온다. 비트 29는 Alt다.
        WM_KEYDOWN | WM_SYSKEYDOWN if msg == WM_KEYDOWN || lparam.0 & (1 << 29) == 0 => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            if vk == VK_TAB.0 && state.focus_continue() {
                return LRESULT(0);
            }
            if vk == b'S' as u16 && ((GetKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000) != 0 {
                PopupState::save_as(hwnd);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut _);
            let ctrl = HWND(lparam.0 as *mut _);
            if ctrl == state.hwnd_result {
                let text_col = if state.conversation.is_blank() {
                    COLOR_MUTED
                } else {
                    COLOR_TEXT
                };
                SetTextColor(hdc, text_col);
                SetBkColor(hdc, COLOR_CARD_BG);
                return LRESULT(state.card_brush.0 as isize);
            }
            if ctrl == state.hwnd_lock_target {
                SetTextColor(hdc, COLOR_ACCENT);
                SetBkColor(hdc, COLOR_CARD_BG);
                return LRESULT(state.card_brush.0 as isize);
            }
            if ctrl == state.hwnd_status {
                SetTextColor(hdc, COLOR_MUTED);
                SetBkColor(hdc, COLOR_FOOTER_BG);
                return LRESULT(state.footer_brush.0 as isize);
            }
            // 남은 것은 보낼 곳 안내뿐이다.
            SetTextColor(hdc, COLOR_MUTED);
            SetBkColor(hdc, COLOR_CARD_BG);
            LRESULT(state.card_brush.0 as isize)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(hdc, COLOR_TEXT);
            SetBkColor(hdc, COLOR_CARD_BG);
            LRESULT(state.card_brush.0 as isize)
        }
        WM_DRAWITEM => {
            let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
            let id = dis.CtlID as isize;
            match id {
                IDC_SUBMIT_BTN => {
                    draw_modern_button(dis, COLOR_CARD_BG, ModernBtnStyle::Primary, state.font_bold);
                }
                IDC_ENGINE_BTN => {
                    let ready = state.sync.connection.is_ok();
                    let label = state.engine_label(dis.rcItem.right - dis.rcItem.left);
                    #[cfg(test)]
                    ENGINE_DRAWN.set(label.clone());
                    draw_labeled_button(
                        dis,
                        COLOR_FOOTER_BG,
                        ModernBtnStyle::EnginePill { live_dot: ready },
                        state.font_bold,
                        &label,
                    );
                }
                IDC_CONTINUE_BTN => {
                    draw_modern_button(dis, COLOR_CARD_BG, ModernBtnStyle::Secondary, state.font_bold);
                    if dis.itemState.0 & ODS_FOCUS.0 != 0 {
                        let mut inside = dis.rcItem;
                        let _ = InflateRect(&mut inside, -4, -4);
                        let _ = DrawFocusRect(dis.hDC, &inside);
                    }
                }
                IDC_LANG_BTN => {
                    draw_modern_button(
                        dis,
                        COLOR_FOOTER_BG,
                        ModernBtnStyle::Ghost,
                        state.font_small,
                    );
                }
                IDC_SAVE_BTN | IDC_FOLDER_BTN | IDC_COPY_BTN | IDC_RECAPTURE_BTN | IDC_SETTINGS_BTN => {
                    draw_modern_button(
                        dis,
                        COLOR_FOOTER_BG,
                        ModernBtnStyle::Ghost,
                        state.font_small,
                    );
                }
                IDC_NEW_CHAT_BTN => {
                    draw_modern_button(
                        dis,
                        COLOR_CARD_BG,
                        ModernBtnStyle::Ghost,
                        state.font_small,
                    );
                }
                IDC_CLOSE_BTN => {
                    draw_modern_button(
                        dis,
                        COLOR_PREVIEW_BG,
                        ModernBtnStyle::SubtleIcon,
                        state.font_small,
                    );
                }
                _ => {}
            }
            LRESULT(1)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_spotlight_card(hwnd, hdc, state);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_APP_SYNC_STATE => {
            state.sync(hwnd, &*(lparam.0 as *const SyncState));
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as isize;
            let notif = ((wparam.0 >> 16) & 0xFFFF) as u32;
            match id {
                IDC_QUESTION_EDIT if notif == EN_CHANGE => {
                    state.update_submit_button_text();
                    state.update_target_text();
                    let _ = InvalidateRect(state.hwnd_submit_btn, None, false);
                }
                // 두 번 클릭의 두 번째 신호(BN_DOUBLECLICKED)는 제출이 아니다.
                IDC_SUBMIT_BTN if notif == BN_CLICKED => {
                    state.submit(hwnd, state.submit_press.click);
                }
                IDC_CONTINUE_BTN if notif == BN_CLICKED => {
                    state.agree(hwnd, state.continue_press.click);
                }
                IDC_ENGINE_BTN => {
                    state.open_engine_menu(hwnd);
                }
                IDC_LANG_BTN => {
                    state.open_language_menu(hwnd);
                }
                IDC_SAVE_BTN => {
                    PopupState::save_as(hwnd);
                }
                IDC_NEW_CHAT_BTN => {
                    state.new_chat(hwnd);
                }
                IDC_FOLDER_BTN => {
                    if !open_history_folder(&state.history_dir) {
                        state.say(ui_strings(state.ui_lang).err_open);
                    }
                }
                IDC_COPY_BTN => {
                    let s = ui_strings(state.ui_lang);
                    let text = if let Some(last) = state.conversation.turns().last() {
                        last.assistant_text.clone()
                    } else {
                        get_window_text(state.hwnd_result)
                    };
                    if !text.trim().is_empty() && copy_text_to_clipboard(hwnd, &text).is_ok() {
                        state.say(s.popup_copied);
                    }
                }
                IDC_RECAPTURE_BTN => {
                    let controller = state.controller_hwnd;
                    let _ = DestroyWindow(hwnd);
                    let _ = PostMessageW(controller, WM_APP_RECAPTURE, WPARAM(0), LPARAM(0));
                }
                IDC_SETTINGS_BTN => {
                    let _ = PostMessageW(
                        state.controller_hwnd,
                        WM_APP_OPEN_SETTINGS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
                IDC_CLOSE_BTN => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_SETTLED => {
            state.unsettled = false;
            LRESULT(0)
        }
        WM_APP_ANALYSIS => {
            state.show_progress(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_SETTLED => {
            if queue_is_empty() {
                let _ = KillTimer(hwnd, TIMER_SETTLED);
                state.unsettled = false;
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_DRAINED => {
            state.drained(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_PROGRESS => {
            state.show_progress(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            // 자식 창은 이 뒤에도 메시지를 받는다. 해제한 상태를 읽지 않게 원래 처리로 되돌린다.
            for (control, original) in [
                (state.hwnd_question, state.orig_edit_proc),
                (state.hwnd_submit_btn, state.orig_button_proc),
                (state.hwnd_continue_btn, state.orig_button_proc),
            ]
            .into_iter()
            .chain(state.plain_controls())
            {
                let original = std::mem::transmute::<WNDPROC, isize>(original);
                SetWindowLongPtrW(control, GWLP_WNDPROC, original);
                SetWindowLongPtrW(control, GWLP_USERDATA, 0);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(state_ptr));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_spotlight_card(hwnd: HWND, hdc: HDC, state: &PopupState) {
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);

    // 1) Main card background & dark footer strip
    let _ = FillRect(hdc, &client, state.card_brush);
    let footer_rc = RECT {
        left: 0,
        top: state.footer_y,
        right: client.right,
        bottom: client.bottom,
    };
    let _ = FillRect(hdc, &footer_rc, state.footer_brush);

    // 2) Rounded dark screenshot preview frame
    let rc = state.preview_frame_rect;
    let frame_w = rc.right - rc.left;
    let frame_h = rc.bottom - rc.top;
    if frame_w > 8 && frame_h > 8 {
        let preview_brush = CreateSolidBrush(COLOR_PREVIEW_BG);
        let preview_pen = CreatePen(PS_SOLID, 1, COLOR_PREVIEW_BORDER);
        let ob = SelectObject(hdc, preview_brush);
        let op = SelectObject(hdc, preview_pen);
        let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, 12, 12);
        SelectObject(hdc, op);
        SelectObject(hdc, ob);
        let _ = DeleteObject(preview_pen);
        let _ = DeleteObject(preview_brush);

        // Draw crisp centered capture thumbnail
        let img_w = state.image.width as f64;
        let img_h = state.image.height as f64;
        if img_w > 0.0 && img_h > 0.0 {
            let inner_w = (frame_w - state.scale(48)) as f64;
            let inner_h = (frame_h - state.scale(14)) as f64;
            if inner_w > 8.0 && inner_h > 8.0 {
                let scale = (inner_w / img_w).min(inner_h / img_h).min(1.0);
                let draw_w = (img_w * scale).round().max(1.0) as i32;
                let draw_h = (img_h * scale).round().max(1.0) as i32;
                let draw_x = rc.left + (frame_w - draw_w) / 2;
                let draw_y = rc.top + (frame_h - draw_h) / 2;

                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: state.image.width as i32,
                        biHeight: -(state.image.height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };

                let _ = SetStretchBltMode(hdc, HALFTONE);
                StretchDIBits(
                    hdc,
                    draw_x,
                    draw_y,
                    draw_w,
                    draw_h,
                    0,
                    0,
                    state.image.width as i32,
                    state.image.height as i32,
                    Some(state.image.pixels_bgra.as_ptr() as *const _),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
        }

        // Subtle pixel size label at bottom-right of preview frame
        let dim_str = format!("{}×{}", state.image.width, state.image.height);
        let mut dim_w = to_wide(&dim_str);
        let dim_len = dim_w.len().saturating_sub(1);
        let old_font = SelectObject(hdc, state.font_small);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLOR_MUTED);
        let mut dim_rc = RECT {
            left: rc.right - state.scale(90),
            top: rc.bottom - state.scale(20),
            right: rc.right - state.scale(8),
            bottom: rc.bottom - state.scale(4),
        };
        let _ = DrawTextW(
            hdc,
            &mut dim_w[..dim_len],
            &mut dim_rc,
            DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(hdc, old_font);
    }

    // 3) Hairline dividers (between preview / prompt / answer / footer)
    let div_pen = CreatePen(PS_SOLID, 1, COLOR_DIVIDER);
    let old_pen = SelectObject(hdc, div_pen);
    for &line_y in &[state.prompt_y, state.answer_y, state.footer_y] {
        let _ = MoveToEx(hdc, 0, line_y, None);
        let _ = LineTo(hdc, client.right, line_y);
    }
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(div_pen);

    // 4) Indigo sparkle glyph (✦) on the left of the prompt row
    let mut glyph = to_wide("✦");
    let g_len = glyph.len().saturating_sub(1);
    let old_font = SelectObject(hdc, state.font_bold);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLOR_ACCENT);
    let mut g_rc = RECT {
        left: state.scale(14),
        top: state.prompt_y,
        right: state.scale(32),
        bottom: state.target_y,
    };
    let _ = DrawTextW(
        hdc,
        &mut glyph[..g_len],
        &mut g_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(hdc, old_font);
}
