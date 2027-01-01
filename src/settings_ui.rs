use crate::config::{
    is_custom_prompt, vk_display_name, HotkeyConfig, DEFAULT_QA_SYSTEM_PROMPT,
    DEFAULT_TRANSLATE_SYSTEM_PROMPT, HOTKEY_KEY_OPTIONS, LANGUAGE_OPTIONS,
};
use crate::connection_ui::{self, ConnectionCard, Fonts};
use crate::foundation::config::{LoadError, Settings};
use crate::foundation::state::StateDir;
use crate::history::open_history_folder;
use crate::i18n::{ui_strings, UiLang};
use crate::llm::SyncState;
use crate::notice::{open_notice, Notice};
use crate::win_util::{
    create_ui_font, draw_modern_button, draw_modern_checkbox,
    enable_dark_titlebar_and_rounded_corners, get_window_text, normalize_crlf, set_window_icons,
    set_window_text, show_warning, to_wide, window_dpi, ModernBtnStyle, WM_APP_SAVE_SETTINGS,
    WM_APP_SYNC_STATE,
};
use crate::wrapped_text::wrap_label;
use std::path::PathBuf;
use std::sync::{Arc, Once};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetMonitorInfoW,
    InvalidateRect, MonitorFromWindow, RoundRect, SelectObject, SetBkColor, SetTextColor, HBRUSH, HDC,
    HFONT, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT, PS_SOLID,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, TBM_SETPOS, TBM_SETRANGE, TBM_SETTICFREQ,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetDlgCtrlID,
    GetWindowLongPtrW, IsWindow, LoadCursorW, MoveWindow,
    RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, BS_OWNERDRAW,
    CBN_SELCHANGE, CB_ADDSTRING, CB_DELETESTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CREATESTRUCTW,
    CS_HREDRAW, CS_VREDRAW, ES_AUTOVSCROLL, ES_MULTILINE, GWLP_USERDATA, HMENU, IDC_ARROW,
    WINDOW_STYLE, WM_TIMER,
    SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CREATE,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM, WM_HSCROLL,
    WM_NCCREATE,
    WM_PAINT, WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const SETTINGS_CLASS: &str = "WhathisDarkSettingsWindowClass";
static REGISTER_ONCE: Once = Once::new();

const IDC_LANG_COMBO: isize = 4001;
const IDC_HK_CTRL: isize = 4004;
const IDC_HK_ALT: isize = 4005;
const IDC_HK_SHIFT: isize = 4006;
const IDC_HK_WIN: isize = 4007;
const IDC_HK_KEY_COMBO: isize = 4008;
const IDC_HK_PREVIEW: isize = 4009;
const IDC_RCLICK_ENABLE: isize = 4010;
const IDC_RCLICK_SLIDER: isize = 4011;
const IDC_RCLICK_VALUE: isize = 4012;
const IDC_AUTO_SAVE_HISTORY: isize = 4014;
const IDC_OPEN_HISTORY_BTN: isize = 4015;
const IDC_PROMPT_MODE_COMBO: isize = 4016;
const IDC_PROMPT_BADGE: isize = 4017;
const IDC_PROMPT_EDIT: isize = 4018;
const IDC_PROMPT_TIP: isize = 4019;
const IDC_PROMPT_APPLY_BTN: isize = 4020;
const IDC_PROMPT_RESET_BTN: isize = 4021;
const IDC_SAVE_BTN: isize = 4025;
const IDC_CANCEL_BTN: isize = 4026;
const IDC_SAVE_NOTE: isize = 4027;
const RELOAD: isize = connection_ui::RELOAD as isize;
const PRIVACY: isize = connection_ui::PRIVACY as isize;
const TBM_GETPOS_MSG: u32 = 0x0400; // WM_USER

/// 배율을 곱하기 전의 안쪽 크기
const CLIENT_SIZE: (i32, i32) = (1034, 606);
const WINDOW_STYLE_BITS: WINDOW_STYLE =
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0);

// Spotlight Dark Palette (COLORREF = 0x00BBGGRR)
const COLOR_BG: COLORREF = COLORREF(0x001D_1716); // #16171D
const COLOR_CARD: COLORREF = COLORREF(0x0026_1E1C); // #1C1E26
const COLOR_CARD_BORDER: COLORREF = COLORREF(0x0039_2E2B); // #2B2E39
const COLOR_INPUT_BG: COLORREF = COLORREF(0x0017_1211); // #111217
const COLOR_TEXT: COLORREF = COLORREF(0x00F5_F4F4); // #F4F4F5
const COLOR_MUTED: COLORREF = COLORREF(0x009C_938E); // #8E939C
const COLOR_CUSTOM_BADGE: COLORREF = COLORREF(0x0056_C2F5); // warm amber #F5C256

/// 설정 창이 주 창에 저장을 맡길 때 쓴다. 실패하면 이유를 채워 돌려준다.
pub struct SaveSettings {
    pub settings: Settings,
    pub error: Option<LoadError>,
}

struct SettingsState {
    controller_hwnd: HWND,
    history_dir: PathBuf,
    settings: Settings,
    card: ConnectionCard,
    ui_lang: UiLang,
    dpi: u32,
    font_regular: HFONT,
    font_bold: HFONT,
    font_small: HFONT,
    bg_brush: HBRUSH,
    card_brush: HBRUSH,
    input_brush: HBRUSH,
    // Labels we refresh on language switch
    hwnd_lbl_lang: HWND,
    hwnd_lbl_hk_sec: HWND,
    hwnd_lbl_hold: HWND,
    hwnd_lbl_conv_sec: HWND,
    hwnd_lbl_prompt_sec: HWND,
    hwnd_prompt_tip: HWND,
    // Interactive controls
    hwnd_lang: HWND,
    hwnd_hk_ctrl: HWND,
    hwnd_hk_alt: HWND,
    hwnd_hk_shift: HWND,
    hwnd_hk_win: HWND,
    hwnd_hk_key: HWND,
    hwnd_hk_preview: HWND,
    hwnd_rclick_enable: HWND,
    hwnd_rclick_slider: HWND,
    hwnd_rclick_value: HWND,
    hwnd_auto_save: HWND,
    hwnd_open_history: HWND,
    hwnd_prompt_mode: HWND,
    hwnd_prompt_badge: HWND,
    hwnd_prompt_edit: HWND,
    hwnd_prompt_apply: HWND,
    hwnd_prompt_reset: HWND,
    hwnd_save_note: HWND,
    hwnd_cancel: HWND,
    hwnd_save: HWND,
    // Owner-drawn checkbox states
    chk_ctrl: bool,
    chk_alt: bool,
    chk_shift: bool,
    chk_win: bool,
    chk_rclick: bool,
    chk_auto_save: bool,
    // Prompt editor state
    prompt_mode_idx: usize,
    draft_custom_translate: Option<String>,
    draft_custom_qa: Option<String>,
    /// 콤보 목록에 없는 단축키. 맨 뒤에 붙여 보인다.
    unlisted_vk: u32,
    /// 눈금 사이의 원래 유지 시간
    hold_ms: u32,
}

impl SettingsState {
    fn scale(&self, px: i32) -> i32 {
        (px * self.dpi as i32) / 96
    }

    fn is_current_prompt_custom(&self) -> bool {
        if self.prompt_mode_idx == 0 {
            self.draft_custom_translate.is_some()
        } else {
            self.draft_custom_qa.is_some()
        }
    }

    unsafe fn apply_ui_language(&mut self, hwnd: HWND) {
        let s = ui_strings(self.ui_lang);
        set_window_text(hwnd, s.settings_title);
        set_window_text(self.hwnd_lbl_lang, s.sec_lang);
        set_window_text(self.hwnd_lbl_hk_sec, s.sec_hotkey_rclick);
        set_window_text(self.hwnd_rclick_enable, s.chk_rclick);
        set_window_text(self.hwnd_lbl_hold, s.lbl_hold_time);
        set_window_text(self.hwnd_lbl_conv_sec, s.sec_conv_save);
        set_window_text(self.hwnd_auto_save, s.chk_auto_save);
        set_window_text(self.hwnd_open_history, s.btn_history_folder);
        set_window_text(self.hwnd_lbl_prompt_sec, s.sec_sys_prompt);
        set_window_text(self.hwnd_prompt_tip, s.prompt_tip);
        set_window_text(self.hwnd_prompt_apply, s.btn_apply_prompt);
        set_window_text(self.hwnd_prompt_reset, s.btn_reset_prompt);
        set_window_text(self.hwnd_save_note, s.save_note);
        set_window_text(self.hwnd_cancel, s.btn_cancel);
        set_window_text(self.hwnd_save, s.btn_save_settings);
        self.card.translate(self.ui_lang);

        SendMessageW(self.hwnd_lang, CB_SETCURSEL, WPARAM(self.ui_lang.index()), LPARAM(0));

        // Rebuild prompt mode dropdown
        SendMessageW(self.hwnd_prompt_mode, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
        let m0 = to_wide(s.prompt_mode_translate);
        let m1 = to_wide(s.prompt_mode_qa);
        SendMessageW(self.hwnd_prompt_mode, CB_ADDSTRING, WPARAM(0), LPARAM(m0.as_ptr() as isize));
        SendMessageW(self.hwnd_prompt_mode, CB_ADDSTRING, WPARAM(0), LPARAM(m1.as_ptr() as isize));
        SendMessageW(
            self.hwnd_prompt_mode,
            CB_SETCURSEL,
            WPARAM(self.prompt_mode_idx),
            LPARAM(0),
        );

        self.update_hotkey_preview();
        self.update_hold_label();
        self.refresh_prompt_badge_only();
        let _ = InvalidateRect(hwnd, None, true);
    }

    unsafe fn refresh_prompt_badge_only(&self) {
        let s = ui_strings(self.ui_lang);
        if self.is_current_prompt_custom() {
            set_window_text(self.hwnd_prompt_badge, s.badge_custom);
        } else {
            set_window_text(self.hwnd_prompt_badge, s.badge_default);
        }
        let _ = InvalidateRect(self.hwnd_prompt_badge, None, true);
    }

    unsafe fn refresh_prompt_editor(&self) {
        let text = if self.prompt_mode_idx == 0 {
            self.draft_custom_translate
                .as_deref()
                .unwrap_or(DEFAULT_TRANSLATE_SYSTEM_PROMPT)
        } else {
            self.draft_custom_qa
                .as_deref()
                .unwrap_or(DEFAULT_QA_SYSTEM_PROMPT)
        };
        set_window_text(self.hwnd_prompt_edit, &normalize_crlf(text));
        self.refresh_prompt_badge_only();
    }

    unsafe fn apply_prompt_edit(&mut self) {
        let raw = get_window_text(self.hwnd_prompt_edit)
            .replace("\r\n", "\n")
            .trim()
            .to_string();
        if self.prompt_mode_idx == 0 {
            let custom = is_custom_prompt(&raw, DEFAULT_TRANSLATE_SYSTEM_PROMPT);
            self.draft_custom_translate = custom.then_some(raw);
        } else {
            let custom = is_custom_prompt(&raw, DEFAULT_QA_SYSTEM_PROMPT);
            self.draft_custom_qa = custom.then_some(raw);
        }
        self.refresh_prompt_editor();
    }

    unsafe fn reset_prompt_to_default(&mut self) {
        if self.prompt_mode_idx == 0 {
            self.draft_custom_translate = None;
        } else {
            self.draft_custom_qa = None;
        }
        self.refresh_prompt_editor();
    }

    /// 다른 곳에서 바뀐 값만 반영한다. 저장하지 않은 초안은 그대로 둔다.
    unsafe fn sync(&mut self, hwnd: HWND, sync: &SyncState) {
        let language_changed = self.settings.target_language != sync.settings.target_language;
        self.settings = sync.settings.clone();
        self.card.sync(sync);
        if language_changed {
            self.ui_lang = UiLang::from_setting(&self.settings.target_language);
            self.apply_ui_language(hwnd);
        }
    }

    /// 단축키 칸 전체를 이 값으로 채운다.
    unsafe fn show_hotkey(&mut self, hotkey: &HotkeyConfig) {
        self.chk_ctrl = hotkey.ctrl;
        self.chk_alt = hotkey.alt;
        self.chk_shift = hotkey.shift;
        self.chk_win = hotkey.win;
        self.unlisted_vk = hotkey.vk;
        // 목록에 없는 키는 맨 뒤에 붙인다. 이 순번은 `read_hotkey`에서 원래 키로 돌아간다.
        let extra = HOTKEY_KEY_OPTIONS.len();
        SendMessageW(self.hwnd_hk_key, CB_DELETESTRING, WPARAM(extra), LPARAM(0));
        let listed = HOTKEY_KEY_OPTIONS.iter().position(|(code, _)| *code == hotkey.vk);
        let index = listed.unwrap_or_else(|| {
            let name = to_wide(&vk_display_name(hotkey.vk));
            let name = LPARAM(name.as_ptr() as isize);
            SendMessageW(self.hwnd_hk_key, CB_ADDSTRING, WPARAM(0), name);
            extra
        });
        SendMessageW(self.hwnd_hk_key, CB_SETCURSEL, WPARAM(index), LPARAM(0));
        for button in [self.hwnd_hk_ctrl, self.hwnd_hk_alt, self.hwnd_hk_shift, self.hwnd_hk_win] {
            let _ = InvalidateRect(button, None, false);
        }
        self.update_hotkey_preview();
    }

    unsafe fn show_hold_ms(&mut self, ms: u32) {
        self.hold_ms = ms;
        let position = (ms / 50).clamp(4, 60) as isize;
        SendMessageW(self.hwnd_rclick_slider, TBM_SETPOS, WPARAM(1), LPARAM(position));
        self.update_hold_label();
    }

    unsafe fn read_hotkey(&self) -> HotkeyConfig {
        let idx = SendMessageW(self.hwnd_hk_key, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        let vk = HOTKEY_KEY_OPTIONS
            .get(idx as usize)
            .map(|(code, _)| *code)
            .unwrap_or(self.unlisted_vk);

        HotkeyConfig {
            ctrl: self.chk_ctrl,
            alt: self.chk_alt,
            shift: self.chk_shift,
            win: self.chk_win,
            vk,
        }
    }

    unsafe fn update_hotkey_preview(&self) {
        let s = ui_strings(self.ui_lang);
        let hk = self.read_hotkey();
        set_window_text(
            self.hwnd_hk_preview,
            &format!("{} {}", s.lbl_cur_hotkey, hk.display_string()),
        );
    }

    /// 눈금(50ms)을 옮기지 않았으면 눈금 사이의 원래 값을 그대로 둔다.
    unsafe fn read_hold_ms(&self) -> u32 {
        let pos = SendMessageW(self.hwnd_rclick_slider, TBM_GETPOS_MSG, WPARAM(0), LPARAM(0)).0;
        if pos as u32 == self.hold_ms / 50 {
            return self.hold_ms;
        }
        ((pos as u32) * 50).clamp(200, 3000)
    }

    unsafe fn update_hold_label(&self) {
        let s = ui_strings(self.ui_lang);
        let ms = self.read_hold_ms();
        set_window_text(
            self.hwnd_rclick_value,
            &format!("{ms} ms ({:.2}{})", ms as f64 / 1000.0, s.unit_sec),
        );
    }

    /// 창에 보이는 값으로 만든 설정. 이 창에 없는 항목(키 참조, 전송 동의 등)은 지금 값이다.
    unsafe fn drafted_settings(&self) -> Settings {
        let index = SendMessageW(self.hwnd_lang, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
        let language = LANGUAGE_OPTIONS.get(index).map(|(label, _)| label.to_string());
        Settings {
            target_language: language.unwrap_or_else(|| "한국어".to_string()),
            hotkey: self.read_hotkey(),
            right_click_hold_enabled: self.chk_rclick,
            right_click_hold_ms: self.read_hold_ms(),
            custom_translate_prompt: self.draft_custom_translate.clone(),
            custom_qa_prompt: self.draft_custom_qa.clone(),
            auto_save_history: self.chk_auto_save,
            ..self.settings.clone()
        }
    }

    unsafe fn collect_and_save(this: *mut Self, hwnd: HWND) {
        let settings = (*this).drafted_settings();
        let s = ui_strings((*this).ui_lang);
        let hotkey = &settings.hotkey;
        let is_fn_or_special = (0x70..=0x7B).contains(&hotkey.vk) || hotkey.vk == 0x2C;
        let changed = *hotkey != (*this).settings.hotkey;
        if changed && !hotkey.has_modifier() && !is_fn_or_special {
            show_warning(hwnd, s.err_hotkey_title, s.err_hotkey_modifier);
            return;
        }
        let mut request = SaveSettings {
            settings,
            error: None,
        };
        // 저장 중 단축키 경고가 떠도 이 창을 다시 누를 수 없게 한다.
        let _ = EnableWindow(hwnd, false);
        SendMessageW(
            (*this).controller_hwnd,
            WM_APP_SAVE_SETTINGS,
            WPARAM(0),
            LPARAM(&mut request as *mut SaveSettings as isize),
        );
        if let Some(err) = request.error {
            let _ = EnableWindow(hwnd, true);
            show_warning(hwnd, s.err_save_title, &err.text((*this).ui_lang));
            return;
        }
        let _ = DestroyWindow(hwnd);
    }

    /// 적용하지 않은 주소, 모델, 키가 있으면 버려도 되는지 먼저 묻는다.
    unsafe fn after_discarding(this: *mut Self, hwnd: HWND, next: unsafe fn(*mut Self, HWND)) {
        if !(*this).card.drafted() {
            return next(this, hwnd);
        }
        let s = ui_strings((*this).ui_lang);
        let notice = Notice {
            title: s.discard_title,
            body: s.discard_body,
            details: None,
            yes: s.btn_discard,
            no: Some(s.btn_keep_editing),
        };
        let _ = open_notice(hwnd, &notice, move |discard| unsafe {
            if let (true, Some(this)) = (discard, settings_state(hwnd)) {
                (*this).card.discard_drafts();
                next(this, hwnd);
            }
        });
    }

    unsafe fn show_privacy(&self, hwnd: HWND) {
        let s = ui_strings(self.ui_lang);
        let notice = Notice {
            title: s.privacy_title,
            body: s.save_note,
            details: Some(&s.with_auto_save(s.privacy_text, self.settings.auto_save_history)),
            yes: s.btn_close,
            no: None,
        };
        let _ = open_notice(hwnd, &notice, |_| {});
    }
}

/// 창이 이미 닫혔으면 없다.
unsafe fn settings_state(hwnd: HWND) -> Option<*mut SettingsState> {
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    (IsWindow(hwnd).as_bool() && !state.is_null()).then_some(state)
}

pub unsafe fn connection_card(hwnd: HWND) -> Option<*mut ConnectionCard> {
    settings_state(hwnd).map(|state| std::ptr::addr_of_mut!((*state).card))
}

pub unsafe fn choose_file(hwnd: HWND, title: &str, filter: &str) -> Option<PathBuf> {
    let filter: Vec<u16> = format!("{filter}\0*.json\0\0").encode_utf16().collect();
    let title = to_wide(title);
    let mut chosen = [0u16; 1024];
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(chosen.as_mut_ptr()),
        nMaxFile: chosen.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    GetOpenFileNameW(&mut dialog).as_bool().then(|| {
        let end = chosen.iter().position(|c| *c == 0).unwrap_or(chosen.len());
        PathBuf::from(String::from_utf16_lossy(&chosen[..end]))
    })
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font_regular);
            let _ = DeleteObject(self.font_bold);
            let _ = DeleteObject(self.font_small);
            let _ = DeleteObject(self.bg_brush);
            let _ = DeleteObject(self.card_brush);
            let _ = DeleteObject(self.input_brush);
        }
    }
}

pub fn open_settings_window(
    controller_hwnd: HWND,
    state_dir: Arc<StateDir>,
    sync: SyncState,
) -> windows::core::Result<HWND> {
    let settings = sync.settings.clone();
    let ui_lang = UiLang::from_setting(&settings.target_language);
    let s = ui_strings(ui_lang);
    let class_name = to_wide(SETTINGS_CLASS);
    let title = to_wide(s.settings_title);

    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        REGISTER_ONCE.call_once(|| {
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(settings_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: cursor,
                hbrBackground: CreateSolidBrush(COLOR_BG),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&wc);
        });

        let draft_t = settings.custom_translate_prompt.clone();
        let draft_q = settings.custom_qa_prompt.clone();
        let state = Box::new(SettingsState {
            controller_hwnd,
            history_dir: state_dir.history_dir(),
            card: ConnectionCard::new(controller_hwnd, state_dir, sync, ui_lang),
            unlisted_vk: settings.hotkey.vk,
            hold_ms: settings.right_click_hold_ms,
            chk_ctrl: settings.hotkey.ctrl,
            chk_alt: settings.hotkey.alt,
            chk_shift: settings.hotkey.shift,
            chk_win: settings.hotkey.win,
            chk_rclick: settings.right_click_hold_enabled,
            chk_auto_save: settings.auto_save_history,
            settings,
            ui_lang,
            dpi: 96,
            font_regular: HFONT::default(),
            font_bold: HFONT::default(),
            font_small: HFONT::default(),
            bg_brush: CreateSolidBrush(COLOR_BG),
            card_brush: CreateSolidBrush(COLOR_CARD),
            input_brush: CreateSolidBrush(COLOR_INPUT_BG),
            hwnd_lbl_lang: HWND::default(),
            hwnd_lbl_hk_sec: HWND::default(),
            hwnd_lbl_hold: HWND::default(),
            hwnd_lbl_conv_sec: HWND::default(),
            hwnd_lbl_prompt_sec: HWND::default(),
            hwnd_prompt_tip: HWND::default(),
            hwnd_lang: HWND::default(),
            hwnd_hk_ctrl: HWND::default(),
            hwnd_hk_alt: HWND::default(),
            hwnd_hk_shift: HWND::default(),
            hwnd_hk_win: HWND::default(),
            hwnd_hk_key: HWND::default(),
            hwnd_hk_preview: HWND::default(),
            hwnd_rclick_enable: HWND::default(),
            hwnd_rclick_slider: HWND::default(),
            hwnd_rclick_value: HWND::default(),
            hwnd_auto_save: HWND::default(),
            hwnd_open_history: HWND::default(),
            hwnd_prompt_mode: HWND::default(),
            hwnd_prompt_badge: HWND::default(),
            hwnd_prompt_edit: HWND::default(),
            hwnd_prompt_apply: HWND::default(),
            hwnd_prompt_reset: HWND::default(),
            hwnd_save_note: HWND::default(),
            hwnd_cancel: HWND::default(),
            hwnd_save: HWND::default(),
            prompt_mode_idx: 0,
            draft_custom_translate: draft_t,
            draft_custom_qa: draft_q,
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE_BITS | WS_VISIBLE,
            0,
            0,
            CLIENT_SIZE.0,
            CLIENT_SIZE.1,
            None,
            None,
            hinstance,
            Some(state_ptr as *const _),
        );

        match hwnd {
            Ok(h) => {
                enable_dark_titlebar_and_rounded_corners(h);
                let _ = ShowWindow(h, SW_SHOW);
                let _ = SetForegroundWindow(h);
                Ok(h)
            }
            Err(e) => {
                drop(Box::from_raw(state_ptr));
                Err(e)
            }
        }
    }
}

/// 바깥 크기
unsafe fn outer_size(dpi: u32) -> (i32, i32) {
    let mut frame = RECT {
        right: CLIENT_SIZE.0 * dpi as i32 / 96,
        bottom: CLIENT_SIZE.1 * dpi as i32 / 96,
        ..Default::default()
    };
    let _ = AdjustWindowRectExForDpi(&mut frame, WINDOW_STYLE_BITS, false, Default::default(), dpi);
    (frame.right - frame.left, frame.bottom - frame.top)
}

/// 화면 가운데에 놓고 쓸 배율을 돌려준다. 화면보다 크면 저장 단추가 밖으로 나가므로, 들어갈 때까지
/// 배율을 낮춘다.
unsafe fn place_window(hwnd: HWND, dpi: u32) -> u32 {
    let mut screen = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut screen);
    let work = screen.rcWork;
    let (width, height) = (work.right - work.left, work.bottom - work.top);
    let fits = |&dpi: &u32| {
        let (w, h) = outer_size(dpi);
        w <= width && h <= height
    };
    let dpi = (96..=dpi).rev().step_by(4).find(fits).unwrap_or(96);
    let (w, h) = outer_size(dpi);
    let x = ((work.left + work.right - w) / 2).max(work.left);
    let y = ((work.top + work.bottom - h) / 2).max(work.top);
    let _ = MoveWindow(hwnd, x, y, w, h, false);
    dpi
}

unsafe fn create_settings_children(hwnd: HWND, st: &mut SettingsState) {
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    st.dpi = place_window(hwnd, window_dpi(hwnd));
    st.font_regular = create_ui_font(10, false, st.dpi);
    st.font_bold = create_ui_font(10, true, st.dpi);
    st.font_small = create_ui_font(9, false, st.dpi);

    let cls_static = to_wide("STATIC");
    let cls_combo = to_wide("COMBOBOX");
    let cls_btn = to_wide("BUTTON");
    let cls_edit = to_wide("EDIT");
    let cls_trackbar = to_wide("msctls_trackbar32");

    let cur_dpi = st.dpi;
    let f_reg = st.font_regular;
    let f_bold = st.font_bold;
    let f_small = st.font_small;
    let s = move |v: i32| (v * cur_dpi as i32) / 96;
    let set_font = move |h: HWND, f: HFONT| {
        SendMessageW(h, WM_SETFONT, WPARAM(f.0 as usize), LPARAM(1));
    };

    let make_label = |text: &str, x: i32, y: i32, w: i32, h: i32, id: isize, f: HFONT| -> HWND {
        const SS_NOPREFIX: WINDOW_STYLE = WINDOW_STYLE(0x80);
        let wide = to_wide(text);
        let ctrl = CreateWindowExW(
            Default::default(),
            PCWSTR(cls_static.as_ptr()),
            PCWSTR(wide.as_ptr()),
            WS_CHILD | WS_VISIBLE | SS_NOPREFIX,
            s(x),
            s(y),
            s(w),
            s(h),
            hwnd,
            HMENU(id as *mut _),
            hinstance,
            None,
        )
        .unwrap_or_default();
        set_font(ctrl, f);
        wrap_label(ctrl);
        ctrl
    };

    let make_owner_btn = |text: &str, x: i32, y: i32, w: i32, h: i32, id: isize| -> HWND {
        let wide = to_wide(text);
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls_btn.as_ptr()),
            PCWSTR(wide.as_ptr()),
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_OWNERDRAW as u32),
            s(x),
            s(y),
            s(w),
            s(h),
            hwnd,
            HMENU(id as *mut _),
            hinstance,
            None,
        )
        .unwrap_or_default()
    };

    let str_tbl = ui_strings(st.ui_lang);

    // 왼쪽은 연결 카드, 오른쪽은 언어(14..62), 단축키(74..216), 저장(228..338), 프롬프트(350..556)
    st.hwnd_lbl_lang = make_label(str_tbl.sec_lang, 480, 29, 250, 20, 0, f_bold);
    st.hwnd_lang = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_combo.as_ptr()),
        PCWSTR::null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0x0003),
        s(848),
        s(25),
        s(158),
        s(160),
        hwnd,
        HMENU(IDC_LANG_COMBO as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();
    set_font(st.hwnd_lang, f_reg);
    for lang in UiLang::ALL {
        let w = to_wide(lang.short_label());
        SendMessageW(st.hwnd_lang, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
    }
    SendMessageW(st.hwnd_lang, CB_SETCURSEL, WPARAM(st.ui_lang.index()), LPARAM(0));

    let fonts = Fonts {
        bold: f_bold,
        small: f_small,
    };
    st.card.create(hwnd, cur_dpi, &fonts);

    // Card 2: Hotkey & Right-Click Hold
    st.hwnd_lbl_hk_sec = make_label(str_tbl.sec_hotkey_rclick, 480, 86, 300, 20, 0, f_bold);

    // Owner-drawn dark checkboxes -> pure white text + crisp indigo rounded box
    st.hwnd_hk_ctrl = make_owner_btn("Ctrl", 480, 112, 52, 22, IDC_HK_CTRL);
    st.hwnd_hk_alt = make_owner_btn("Alt", 536, 112, 48, 22, IDC_HK_ALT);
    st.hwnd_hk_shift = make_owner_btn("Shift", 588, 112, 58, 22, IDC_HK_SHIFT);
    st.hwnd_hk_win = make_owner_btn("Win", 650, 112, 54, 22, IDC_HK_WIN);

    st.hwnd_hk_key = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_combo.as_ptr()),
        PCWSTR::null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0x0003),
        s(714),
        s(109),
        s(112),
        s(200),
        hwnd,
        HMENU(IDC_HK_KEY_COMBO as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();
    set_font(st.hwnd_hk_key, f_reg);

    for (_, name) in HOTKEY_KEY_OPTIONS {
        let w = to_wide(name);
        SendMessageW(st.hwnd_hk_key, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
    }
    st.hwnd_hk_preview = make_label("", 836, 113, 172, 20, IDC_HK_PREVIEW, f_small);

    st.hwnd_rclick_enable = make_owner_btn(str_tbl.chk_rclick, 480, 146, 420, 24, IDC_RCLICK_ENABLE);

    st.hwnd_lbl_hold = make_label(str_tbl.lbl_hold_time, 480, 180, 76, 20, 0, f_small);
    st.hwnd_rclick_slider = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_trackbar.as_ptr()),
        PCWSTR::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
        s(560),
        s(176),
        s(256),
        s(28),
        hwnd,
        HMENU(IDC_RCLICK_SLIDER as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();
    let range_lparam = ((60u32 << 16) | 4u32) as isize;
    SendMessageW(st.hwnd_rclick_slider, TBM_SETRANGE, WPARAM(1), LPARAM(range_lparam));
    SendMessageW(st.hwnd_rclick_slider, TBM_SETTICFREQ, WPARAM(4), LPARAM(0));

    st.hwnd_rclick_value = make_label("", 826, 180, 175, 20, IDC_RCLICK_VALUE, f_small);
    let hotkey = st.settings.hotkey.clone();
    st.show_hotkey(&hotkey);
    st.show_hold_ms(st.hold_ms);

    // Card 3: Conversation & Save Options + History Folder Button
    st.hwnd_lbl_conv_sec = make_label(str_tbl.sec_conv_save, 480, 240, 240, 20, 0, f_bold);
    st.hwnd_open_history = make_owner_btn(str_tbl.btn_history_folder, 906, 237, 100, 26, IDC_OPEN_HISTORY_BTN);
    st.hwnd_auto_save = make_owner_btn(str_tbl.chk_auto_save, 480, 268, 526, 22, IDC_AUTO_SAVE_HISTORY);

    st.hwnd_save_note = make_label(str_tbl.save_note, 480, 295, 526, 36, IDC_SAVE_NOTE, f_small);

    // Card 4: System Prompt Customization
    st.hwnd_lbl_prompt_sec = make_label(str_tbl.sec_sys_prompt, 480, 364, 130, 20, 0, f_bold);

    st.hwnd_prompt_mode = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_combo.as_ptr()),
        PCWSTR::null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(0x0003),
        s(610),
        s(360),
        s(158),
        s(120),
        hwnd,
        HMENU(IDC_PROMPT_MODE_COMBO as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();
    set_font(st.hwnd_prompt_mode, f_small);
    let m0 = to_wide(str_tbl.prompt_mode_translate);
    let m1 = to_wide(str_tbl.prompt_mode_qa);
    SendMessageW(st.hwnd_prompt_mode, CB_ADDSTRING, WPARAM(0), LPARAM(m0.as_ptr() as isize));
    SendMessageW(st.hwnd_prompt_mode, CB_ADDSTRING, WPARAM(0), LPARAM(m1.as_ptr() as isize));
    SendMessageW(st.hwnd_prompt_mode, CB_SETCURSEL, WPARAM(0), LPARAM(0));

    st.hwnd_prompt_badge = make_label(str_tbl.badge_default, 780, 364, 220, 20, IDC_PROMPT_BADGE, f_bold);

    st.hwnd_prompt_edit = CreateWindowExW(
        Default::default(),
        PCWSTR(cls_edit.as_ptr()),
        PCWSTR::null(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_BORDER
            | WS_VSCROLL
            | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                (ES_MULTILINE | ES_AUTOVSCROLL) as u32,
            ),
        s(480),
        s(390),
        s(526),
        s(94),
        hwnd,
        HMENU(IDC_PROMPT_EDIT as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default();
    set_font(st.hwnd_prompt_edit, f_small);

    st.hwnd_prompt_tip = make_label(str_tbl.prompt_tip, 480, 492, 360, 56, IDC_PROMPT_TIP, f_small);
    st.hwnd_prompt_apply = make_owner_btn(str_tbl.btn_apply_prompt, 850, 498, 74, 30, IDC_PROMPT_APPLY_BTN);
    st.hwnd_prompt_reset = make_owner_btn(str_tbl.btn_reset_prompt, 930, 498, 76, 30, IDC_PROMPT_RESET_BTN);

    st.refresh_prompt_editor();

    // Footer buttons
    st.hwnd_cancel = make_owner_btn(str_tbl.btn_cancel, 844, 565, 78, 32, IDC_CANCEL_BTN);
    st.hwnd_save = make_owner_btn(str_tbl.btn_save_settings, 930, 565, 86, 32, IDC_SAVE_BTN);
}

unsafe fn close_settings(_: *mut SettingsState, hwnd: HWND) {
    let _ = DestroyWindow(hwnd);
}

unsafe fn reload(state: *mut SettingsState, _: HWND) {
    (*state).card.reload();
}

unsafe extern "system" fn settings_wnd_proc(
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

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;

    match msg {
        WM_CREATE => {
            set_window_icons(hwnd);
            create_settings_children(hwnd, state);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            set_window_icons(hwnd);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_settings_cards(hwnd, hdc, state);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut _);
            let ctrl = HWND(lparam.0 as *mut _);
            if ctrl == state.hwnd_prompt_badge {
                let col = if state.is_current_prompt_custom() {
                    COLOR_CUSTOM_BADGE
                } else {
                    COLOR_MUTED
                };
                SetTextColor(hdc, col);
                SetBkColor(hdc, COLOR_CARD);
                return LRESULT(state.card_brush.0 as isize);
            }
            let text_col = if connection_ui::MUTED.contains(&GetDlgCtrlID(ctrl))
                || ctrl == state.hwnd_save_note
                || ctrl == state.hwnd_hk_preview
                || ctrl == state.hwnd_rclick_value
                || ctrl == state.hwnd_prompt_tip
            {
                COLOR_MUTED
            } else {
                COLOR_TEXT
            };
            SetTextColor(hdc, text_col);
            SetBkColor(hdc, COLOR_CARD);
            LRESULT(state.card_brush.0 as isize)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(hdc, COLOR_TEXT);
            SetBkColor(hdc, COLOR_INPUT_BG);
            LRESULT(state.input_brush.0 as isize)
        }
        WM_DRAWITEM => {
            let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
            let id = dis.CtlID as isize;
            match id {
                IDC_HK_CTRL => {
                    draw_modern_checkbox(dis, COLOR_CARD, state.chk_ctrl, state.font_regular, state.dpi);
                }
                IDC_HK_ALT => {
                    draw_modern_checkbox(dis, COLOR_CARD, state.chk_alt, state.font_regular, state.dpi);
                }
                IDC_HK_SHIFT => {
                    draw_modern_checkbox(dis, COLOR_CARD, state.chk_shift, state.font_regular, state.dpi);
                }
                IDC_HK_WIN => {
                    draw_modern_checkbox(dis, COLOR_CARD, state.chk_win, state.font_regular, state.dpi);
                }
                IDC_RCLICK_ENABLE => {
                    draw_modern_checkbox(dis, COLOR_CARD, state.chk_rclick, state.font_regular, state.dpi);
                }
                IDC_AUTO_SAVE_HISTORY => {
                    draw_modern_checkbox(dis, COLOR_CARD, state.chk_auto_save, state.font_regular, state.dpi);
                }
                IDC_SAVE_BTN => {
                    draw_modern_button(dis, COLOR_BG, ModernBtnStyle::Primary, state.font_bold);
                }
                IDC_PROMPT_APPLY_BTN => {
                    draw_modern_button(dis, COLOR_CARD, ModernBtnStyle::Primary, state.font_bold);
                }
                IDC_PROMPT_RESET_BTN | IDC_OPEN_HISTORY_BTN => {
                    draw_modern_button(dis, COLOR_CARD, ModernBtnStyle::Secondary, state.font_small);
                }
                IDC_CANCEL_BTN => {
                    draw_modern_button(dis, COLOR_BG, ModernBtnStyle::Secondary, state.font_small);
                }
                // 나머지는 연결 카드의 단추다.
                _ => {
                    draw_modern_button(dis, COLOR_CARD, ModernBtnStyle::Secondary, state.font_small);
                }
            }
            LRESULT(1)
        }
        WM_HSCROLL => {
            state.update_hold_label();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == connection_ui::TIMER_MODELS => {
            state.card.collect();
            LRESULT(0)
        }
        WM_CLOSE => {
            SettingsState::after_discarding(state_ptr, hwnd, close_settings);
            LRESULT(0)
        }
        WM_APP_SYNC_STATE => {
            state.sync(hwnd, &*(lparam.0 as *const SyncState));
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as isize;
            let notif = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let card = std::ptr::addr_of_mut!((*state_ptr).card);
            if ConnectionCard::command(card, id as i32, notif) {
                return LRESULT(0);
            }
            match id {
                IDC_LANG_COMBO if notif == CBN_SELCHANGE => {
                    let sel = SendMessageW(state.hwnd_lang, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                        as usize;
                    if let Some(&(canonical_lbl, _)) = LANGUAGE_OPTIONS.get(sel) {
                        state.ui_lang = UiLang::from_setting(canonical_lbl);
                        state.apply_ui_language(hwnd);
                    }
                }
                IDC_HK_CTRL => {
                    state.chk_ctrl = !state.chk_ctrl;
                    let _ = InvalidateRect(state.hwnd_hk_ctrl, None, false);
                    state.update_hotkey_preview();
                }
                IDC_HK_ALT => {
                    state.chk_alt = !state.chk_alt;
                    let _ = InvalidateRect(state.hwnd_hk_alt, None, false);
                    state.update_hotkey_preview();
                }
                IDC_HK_SHIFT => {
                    state.chk_shift = !state.chk_shift;
                    let _ = InvalidateRect(state.hwnd_hk_shift, None, false);
                    state.update_hotkey_preview();
                }
                IDC_HK_WIN => {
                    state.chk_win = !state.chk_win;
                    let _ = InvalidateRect(state.hwnd_hk_win, None, false);
                    state.update_hotkey_preview();
                }
                IDC_RCLICK_ENABLE => {
                    state.chk_rclick = !state.chk_rclick;
                    let _ = InvalidateRect(state.hwnd_rclick_enable, None, false);
                }
                IDC_AUTO_SAVE_HISTORY => {
                    state.chk_auto_save = !state.chk_auto_save;
                    let _ = InvalidateRect(state.hwnd_auto_save, None, false);
                }
                IDC_HK_KEY_COMBO if notif == CBN_SELCHANGE => {
                    state.update_hotkey_preview();
                }
                IDC_OPEN_HISTORY_BTN => {
                    if !open_history_folder(&state.history_dir) {
                        show_warning(hwnd, "Whathis", ui_strings(state.ui_lang).err_open);
                    }
                }
                IDC_PROMPT_MODE_COMBO if notif == CBN_SELCHANGE => {
                    let sel =
                        SendMessageW(state.hwnd_prompt_mode, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                            as usize;
                    state.prompt_mode_idx = if sel == 1 { 1 } else { 0 };
                    state.refresh_prompt_editor();
                }
                IDC_PROMPT_APPLY_BTN => {
                    state.apply_prompt_edit();
                }
                IDC_PROMPT_RESET_BTN => {
                    state.reset_prompt_to_default();
                }
                RELOAD => {
                    SettingsState::after_discarding(state_ptr, hwnd, reload);
                }
                PRIVACY => {
                    state.show_privacy(hwnd);
                }
                IDC_SAVE_BTN => {
                    SettingsState::after_discarding(state_ptr, hwnd, SettingsState::collect_and_save);
                }
                IDC_CANCEL_BTN => {
                    SettingsState::after_discarding(state_ptr, hwnd, close_settings);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(state_ptr));
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_settings_cards(hwnd: HWND, hdc: HDC, st: &SettingsState) {
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let _ = FillRect(hdc, &client, st.bg_brush);

    let card_pen = CreatePen(PS_SOLID, 1, COLOR_CARD_BORDER);
    let ob = SelectObject(hdc, st.card_brush);
    let op = SelectObject(hdc, card_pen);

    let cards = [
        (16, 14, 456, 556),    // Connection
        (468, 14, 1018, 62),   // Language
        (468, 74, 1018, 216),  // Hotkey & Right-click
        (468, 228, 1018, 338), // Conversation & Save + History folder
        (468, 350, 1018, 556), // System Prompt
    ];
    for (l, t, r, b) in cards {
        let _ = RoundRect(hdc, st.scale(l), st.scale(t), st.scale(r), st.scale(b), 12, 12);
    }

    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    let _ = DeleteObject(card_pen);
}
