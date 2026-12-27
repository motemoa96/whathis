//! 설정 창의 'AI 연결' 카드. 연결 고르기, 추가, 수정, 삭제와 키, 모델 목록, 시험, 로그인, 동의를 맡는다.
//! 여기서 고친 값은 초안이고, 단추를 눌러 주 창이 저장한 뒤 `sync`로 돌아와야 확정된다.

use crate::app::now;
use crate::foundation::compat::ModelList;
use crate::foundation::config::{read_chosen, ApprovedCommand, ApprovedEndpoint};
use crate::foundation::connections::{blank, Models};
use crate::foundation::models::lists;
use crate::foundation::error::AppError;
use crate::foundation::http::{normalize_endpoint, Endpoint};
use crate::foundation::program::{command_line, split_args, ProgramError};
use crate::foundation::secrets::{wipe, CompatKey, SecretStore};
use crate::foundation::state::{
    kept_name, StateDir, CONNECTIONS, CONNECTION_LIMIT, CREDENTIALS_FILE,
};
use crate::i18n::{ui_strings, Strings, UiLang};
use crate::llm::{
    analyze_image_streaming, ask_to_send, change_connection, load_models, log_in, refresh_models,
    AnalysisRequest, AnalysisResult, Changed, ConnectionChange, Edit, Outgoing, Permit, Place,
    SyncState,
};
use crate::notice::{open_notice, Notice};
use crate::popup::consent_text;
use crate::settings_ui::{choose_file, connection_card};
use crate::tray::{IDM_OPEN_FILE, IDM_OPEN_FOLDER, IDM_RELOAD};
use crate::win_util::{
    get_window_text, set_window_text, to_menu_wide, to_wide, WM_APP_REFRESH_MODELS,
};
use crate::wrapped_text::wrap_label;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, FILETIME, HWND, LPARAM, LRESULT, RECT, SYSTEMTIME, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DrawTextW, GetDC, InvalidateRect, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
    DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HFONT, TRANSPARENT,
};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::UI::Controls::{GetComboBoxInfo, COMBOBOXINFO};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const PROVIDER: i32 = 4002;
pub const STATUS: i32 = 4022;
pub const OPEN_FILE: i32 = 4023;
pub const RELOAD: i32 = 4024;
pub const ADDRESS: i32 = 4030;
pub const MODEL: i32 = 4031;
pub const MODEL_LIST: i32 = 4032;
pub const LOAD_MODELS: i32 = 4033;
pub const APPLY: i32 = 4034;
pub const MESSAGE: i32 = 4035;
pub const KEY: i32 = 4036;
pub const SAVE_KEY: i32 = 4037;
pub const DELETE_KEY: i32 = 4038;
pub const KEY_STATE: i32 = 4039;
pub const FILE_PATH: i32 = 4040;
pub const OPEN_FOLDER: i32 = 4041;
pub const REVOKE: i32 = 4042;
pub const PRIVACY: i32 = 4044;
pub const NAME: i32 = 4060;
pub const ARGS: i32 = 4061;
pub const LIST_STATE: i32 = 4062;
pub const ADD: i32 = 4063;
pub const REMOVE: i32 = 4064;
pub const TEST: i32 = 4065;
pub const LOG_IN: i32 = 4066;
/// [추가] 메뉴의 항목
pub const ADD_SERVER: i32 = 4070;
pub const ADD_COMMAND: i32 = 4071;
pub const ADD_FILE: i32 = 4072;

/// 흰 칸 위의 안내 글
const COLOR_HINT: COLORREF = COLORREF(0x006B_6B6B);
const TITLE: i32 = 4050;
const ADDRESS_LABEL: i32 = 4051;
const MODEL_LABEL: i32 = 4052;
const KEY_LABEL: i32 = 4053;
const KEY_NOTE: i32 = 4054;
const FILE_LABEL: i32 = 4055;
const FILE_HINT: i32 = 4056;
const NAME_LABEL: i32 = 4057;
const ARGS_LABEL: i32 = 4058;
const ARGS_NOTE: i32 = 4059;

/// 연결 종류에 따라 하나만 보이는 칸
const SERVER_ONLY: [i32; 6] = [KEY_LABEL, KEY_STATE, KEY, SAVE_KEY, DELETE_KEY, KEY_NOTE];
const COMMAND_ONLY: [i32; 4] = [ARGS_LABEL, ARGS, LOG_IN, ARGS_NOTE];

/// [시험하기]가 보내는 합성 이미지. 화면에서 온 내용은 없다.
const SAMPLE: &[u8] = include_bytes!("sample.png");

/// 요청 중에만 켠다. 결과는 여기서만 거둔다.
pub const TIMER_MODELS: usize = 1;

/// 흐린 글씨로 보일 안내
pub const MUTED: [i32; 7] = [
    STATUS, MESSAGE, LIST_STATE, KEY_STATE, KEY_NOTE, ARGS_NOTE, FILE_HINT,
];

/// 작업 스레드가 돌려주는 결과
enum Done {
    /// 저장하지 않은 주소나 키로 받은 목록
    Models(Result<ModelList, AppError>),
    /// 적용된 연결의 목록. 저장하지 못했으면 `unsaved`다.
    Refreshed(Result<ModelList, AppError>),
    Tested(Result<AnalysisResult, AppError>),
    LoggedIn(Result<bool, AppError>),
}

/// 진행 중인 요청 하나. 버리면 취소되고 늦은 결과도 함께 사라진다.
struct Job {
    result: Receiver<Done>,
    permit: Permit,
    /// 기다리는 동안 보일 안내
    waiting: &'static str,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.permit.cancel();
    }
}

/// 동의한 뒤 이어서 할 일
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Nothing,
    List,
    Test,
    LogIn,
}

pub struct Fonts {
    pub bold: HFONT,
    pub small: HFONT,
}

pub struct ConnectionCard {
    window: HWND,
    controller: HWND,
    icon: HICON,
    state_dir: Arc<StateDir>,
    sync: SyncState,
    lang: UiLang,
    job: Option<Job>,
    /// 저장하지 않은 주소나 키로 받은 목록
    fetched: Option<ModelList>,
    /// 드롭다운에 보이는 모델 ID
    listed: Vec<String>,
    /// 코드로 칸을 채우는 동안에는 사용자가 고친 것으로 보지 않는다.
    filling: bool,
    /// 주소를 고쳐서 모델 칸을 비웠다. 다시 채울 때까지 그 까닭을 보인다.
    model_cleared: bool,
}

impl ConnectionCard {
    pub fn new(
        controller: HWND,
        icon: HICON,
        state_dir: Arc<StateDir>,
        sync: SyncState,
        lang: UiLang,
    ) -> Self {
        Self {
            window: HWND::default(),
            controller,
            icon,
            state_dir,
            sync,
            lang,
            job: None,
            fetched: None,
            listed: Vec::new(),
            filling: false,
            model_cleared: false,
        }
    }

    fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.window, id) }.unwrap_or_default()
    }

    fn text(&self, id: i32) -> String {
        get_window_text(self.item(id)).trim().to_string()
    }

    fn fill(&mut self, id: i32, text: &str) {
        self.filling = true;
        set_window_text(self.item(id), text);
        self.filling = false;
    }

    /// 단추를 누른 결과나 지금 할 일을 카드 안에 보인다.
    pub fn say(&self, text: &str) {
        set_window_text(self.item(MESSAGE), text);
    }

    fn fail(&self, error: AppError) {
        self.say(&error.text(self.lang));
    }

    /// 왼쪽 카드의 컨트롤을 만든다. 좌표는 배율을 곱하기 전 값이다.
    pub unsafe fn create(&mut self, window: HWND, dpi: u32, fonts: &Fonts) {
        self.window = window;
        let scale = |value: i32| value * dpi as i32 / 96;
        let add = |class: PCWSTR, style: u32, id: i32, rect: [i32; 4], font: HFONT| {
            let control = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                PCWSTR::null(),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                scale(rect[0]),
                scale(rect[1]),
                scale(rect[2]),
                scale(rect[3]),
                window,
                HMENU(id as *mut _),
                None,
                None,
            )
            .unwrap_or_default();
            SendMessageW(control, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            control
        };
        const SS_NOPREFIX: u32 = 0x80;
        let label = |id, rect, font| wrap_label(add(w!("STATIC"), SS_NOPREFIX, id, rect, font));
        let input = |id, rect, extra: i32| {
            let style = WS_TABSTOP.0 | WS_BORDER.0 | (ES_AUTOHSCROLL | extra) as u32;
            add(w!("EDIT"), style, id, rect, fonts.small);
        };
        let list = |id, rect| {
            let style = WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32;
            add(w!("COMBOBOX"), style, id, rect, fonts.small);
        };
        let button = |id, rect| {
            let style = WS_TABSTOP.0 | BS_OWNERDRAW as u32;
            add(w!("BUTTON"), style, id, rect, fonts.small);
        };

        label(TITLE, [28, 24, 416, 20], fonts.bold);
        list(PROVIDER, [28, 46, 268, 300]);
        button(ADD, [304, 44, 66, 27]);
        button(REMOVE, [378, 44, 66, 27]);
        label(STATUS, [28, 76, 416, 50], fonts.small);

        label(NAME_LABEL, [28, 130, 112, 18], fonts.small);
        input(NAME, [144, 127, 300, 23], 0);
        label(ADDRESS_LABEL, [28, 157, 112, 18], fonts.small);
        input(ADDRESS, [144, 154, 300, 23], 0);
        label(MODEL_LABEL, [28, 184, 112, 18], fonts.small);
        input(MODEL, [144, 181, 188, 23], 0);
        button(APPLY, [340, 179, 104, 27]);
        list(MODEL_LIST, [28, 210, 304, 240]);
        button(LOAD_MODELS, [340, 208, 104, 27]);
        label(LIST_STATE, [28, 237, 416, 18], fonts.small);
        label(MESSAGE, [28, 256, 416, 50], fonts.small);

        label(KEY_LABEL, [28, 312, 150, 18], fonts.small);
        label(KEY_STATE, [180, 312, 264, 18], fonts.small);
        input(KEY, [28, 330, 200, 23], ES_PASSWORD);
        button(SAVE_KEY, [236, 328, 100, 27]);
        button(DELETE_KEY, [344, 328, 100, 27]);
        label(KEY_NOTE, [28, 357, 416, 50], fonts.small);

        label(ARGS_LABEL, [28, 312, 200, 18], fonts.small);
        button(LOG_IN, [344, 307, 100, 27]);
        let lines = WS_TABSTOP.0 | WS_BORDER.0 | WS_VSCROLL.0 | (ES_MULTILINE | ES_AUTOVSCROLL) as u32;
        add(w!("EDIT"), lines, ARGS, [28, 335, 416, 38], fonts.small);
        label(ARGS_NOTE, [28, 376, 416, 34], fonts.small);

        label(FILE_LABEL, [28, 414, 112, 18], fonts.small);
        input(FILE_PATH, [144, 411, 300, 23], ES_READONLY);
        label(FILE_HINT, [28, 438, 416, 34], fonts.small);
        for (column, id) in [TEST, OPEN_FILE, OPEN_FOLDER, RELOAD].into_iter().enumerate() {
            button(id, [28 + 105 * column as i32, 485, 101, 27]);
        }
        // 윗줄 단추 두 개의 너비에 맞춘다.
        for (column, id) in [REVOKE, PRIVACY].into_iter().enumerate() {
            button(id, [28 + 210 * column as i32, 517, 206, 27]);
        }

        self.fill_all();
        self.translate(self.lang);
    }

    /// 언어를 바꾸면 이전 언어로 적힌 결과 안내는 지운다.
    pub unsafe fn translate(&mut self, lang: UiLang) {
        self.lang = lang;
        let s = ui_strings(lang);
        for (id, text) in [
            (TITLE, s.sec_engine),
            (ADD, s.btn_add),
            (REMOVE, s.btn_remove),
            (NAME_LABEL, s.lbl_name),
            (MODEL_LABEL, s.lbl_model),
            (LOAD_MODELS, s.btn_load_models),
            (APPLY, s.btn_apply_address),
            (KEY_LABEL, s.lbl_key),
            (SAVE_KEY, s.btn_save_key),
            (DELETE_KEY, s.btn_delete_key),
            (KEY_NOTE, s.key_note),
            (ARGS_LABEL, s.lbl_args),
            (LOG_IN, s.btn_login),
            (ARGS_NOTE, s.args_note),
            (FILE_LABEL, s.lbl_file),
            (FILE_HINT, s.file_hint),
            (TEST, s.btn_test),
            (OPEN_FILE, s.btn_open_file),
            (OPEN_FOLDER, s.btn_open_folder),
            (RELOAD, s.btn_reload),
            (REVOKE, s.btn_revoke),
            (PRIVACY, s.btn_privacy),
        ] {
            set_window_text(self.item(id), text);
        }
        self.show_items();
        self.show_state();
        self.show_models();
        self.show_pending();
    }

    /// 목록이 비었으면 채우는 방법을, 아직 고르지 않았으면 고르라는 안내를 보인다. 항목이 아니라서
    /// 고르거나 보낼 수 없다.
    unsafe fn show_list_hint(&self) {
        let list = self.item(MODEL_LIST);
        let texts = ui_strings(self.lang) as *const Strings as usize;
        let _ = SetWindowSubclass(list, Some(hint_proc), 1, texts);
        let _ = InvalidateRect(list, None, true);
    }

    fn show_state(&self) {
        let s = ui_strings(self.lang);
        let command = self.sync.command.as_deref();
        set_window_text(self.item(STATUS), &self.sync.status(self.lang));
        let place = if command.is_some() { s.lbl_program } else { s.lbl_address };
        set_window_text(self.item(ADDRESS_LABEL), place);
        let key = match self.sync.key {
            None => s.key_none,
            Some(Ok(())) => s.key_ready,
            Some(Err(_)) => s.key_unusable,
        };
        set_window_text(self.item(KEY_STATE), key);
        let folder = self.state_dir.path_of(CONNECTIONS);
        let path = match &self.sync.settings.connection {
            Some(id) => folder.join(format!("{id}.json")),
            None => folder,
        };
        set_window_text(self.item(FILE_PATH), &path.to_string_lossy());
        for (ids, shown) in [
            (&SERVER_ONLY[..], command.is_none()),
            (&COMMAND_ONLY[..], command.is_some()),
        ] {
            for id in ids {
                let how = if shown { SW_SHOWNA } else { SW_HIDE };
                let _ = unsafe { ShowWindow(self.item(*id), how) };
            }
        }
        self.enable_buttons();
    }

    fn enable_buttons(&self) {
        let free = self.job.is_none();
        let command = self.sync.command.as_deref();
        let asks = command.is_none_or(|c| matches!(c.models, Models::Ask { .. }));
        let logs_in = command.is_some_and(|c| c.login.is_some());
        let chosen = self.sync.settings.connection.is_some();
        for (id, enabled) in [
            (LOAD_MODELS, free && asks),
            (TEST, free),
            (LOG_IN, free && logs_in),
            (REMOVE, chosen),
        ] {
            let _ = unsafe { EnableWindow(self.item(id), enabled) };
        }
    }

    fn show_pending(&self) {
        let s = ui_strings(self.lang);
        self.say(match &self.job {
            Some(job) => job.waiting,
            _ if self.model_cleared && self.text(MODEL).is_empty() => s.model_cleared,
            _ if self.drafted_values() => s.address_pending,
            _ => "",
        });
    }

    /// 콤보의 순서는 `items`와 같다. 고른 연결이 없으면 비어 보인다.
    fn show_items(&self) {
        let combo = self.item(PROVIDER);
        unsafe { SendMessageW(combo, CB_RESETCONTENT, WPARAM(0), LPARAM(0)) };
        for item in &self.sync.items {
            unsafe { add_line(combo, &item.label) };
        }
        let index = self.sync.items.iter().position(|item| item.selected);
        let index = WPARAM(index.unwrap_or(usize::MAX));
        unsafe { SendMessageW(combo, CB_SETCURSEL, index, LPARAM(0)) };
    }

    /// 드롭다운과 그 아래의 갱신 시각. 저장하지 않은 주소나 키가 있으면 저장된 목록은 보이지 않는다.
    fn show_models(&mut self) {
        let s = ui_strings(self.lang);
        let applied = !self.address_drafted() && !self.key_drafted();
        let known = &self.sync.known;
        let (ids, external) = match &self.fetched {
            Some(list) => (list.ids.clone(), list.external.clone()),
            None if applied => (known.ids.clone(), known.external.clone()),
            None => Default::default(),
        };
        let list = self.item(MODEL_LIST);
        let picked = chosen(list).and_then(|at| self.listed.get(at)).cloned();
        unsafe {
            SendMessageW(list, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
            for id in &ids {
                match external.contains(id) {
                    true => add_line(list, &format!("{id}  ·  {}", s.model_external)),
                    false => add_line(list, id),
                }
            }
            // 고른 모델이 모델 칸에 그대로 있으면 다시 고른 채로 둔다.
            let model = self.text(MODEL);
            let again = picked.filter(|id| *id == model);
            let again = again.and_then(|picked| ids.iter().position(|id| *id == picked));
            if let Some(at) = again {
                SendMessageW(list, CB_SETCURSEL, WPARAM(at), LPARAM(0));
            }
            let _ = EnableWindow(list, !ids.is_empty());
            self.show_list_hint();
        }
        self.listed = ids;
        self.show_list_state();
    }

    fn show_list_state(&self) {
        let s = ui_strings(self.lang);
        let known = &self.sync.known;
        let mut text = match self.sync.command.as_deref().map(|command| &command.models) {
            Some(Models::None) => s.models_typed.to_string(),
            Some(Models::Fixed(_)) => s.models_fixed.to_string(),
            _ => match known.refreshed {
                Some(at) => s.models_at.replace("{at}", &local_time(at)),
                None => s.models_never.to_string(),
            },
        };
        let model = self.text(MODEL);
        // 방금 이 창에서 받은 목록이 있으면 보이는 것도 그 목록이다.
        let ids = match &self.fetched {
            Some(list) => list.ids.as_slice(),
            None if self.address_drafted() => &[],
            None => &known.ids,
        };
        if !model.is_empty() && !ids.is_empty() && !lists(ids, &model) {
            text = format!("{text}  ·  {}", s.model_unlisted);
        }
        set_window_text(self.item(LIST_STATE), &text);
    }

    /// 주소나 프로그램 칸의 확정된 값
    fn applied_place(&self) -> &str {
        let command = self.sync.command.as_deref();
        command.map_or(&self.sync.address, |command| &command.program)
    }

    fn applied_args(&self) -> &[String] {
        self.sync.command.as_deref().map_or(&[], |command| &command.args)
    }

    fn address_drafted(&self) -> bool {
        self.text(ADDRESS) != self.applied_place().trim()
    }

    fn model_drafted(&self) -> bool {
        self.text(MODEL) != self.sync.model.trim()
    }

    fn key_drafted(&self) -> bool {
        unsafe { GetWindowTextLengthW(self.item(KEY)) > 0 }
    }

    fn name_drafted(&self) -> bool {
        self.text(NAME) != self.sync.name.trim()
    }

    fn args_drafted(&self) -> bool {
        split_args(&self.text(ARGS)) != self.applied_args()
    }

    /// [적용]을 눌러야 하는 값이 있는지
    fn drafted_values(&self) -> bool {
        self.name_drafted() || self.address_drafted() || self.model_drafted() || self.args_drafted()
    }

    /// 적용하지 않은 값이나 저장하지 않은 키가 있는지
    pub fn drafted(&self) -> bool {
        self.drafted_values() || self.key_drafted()
    }

    /// 모든 칸을 확정된 값으로 채운다.
    fn fill_all(&mut self) {
        let place = self.applied_place().to_string();
        let args = args_text(self.applied_args());
        let (name, model) = (self.sync.name.clone(), self.sync.model.clone());
        for (id, text) in [
            (NAME, name.as_str()),
            (ADDRESS, &place),
            (MODEL, &model),
            (ARGS, &args),
            (KEY, ""),
        ] {
            self.fill(id, text);
        }
        self.model_cleared = false;
    }

    /// 모든 칸을 확정된 값으로 되돌린다.
    pub fn discard_drafts(&mut self) {
        self.fill_all();
        self.forget_models();
        self.show_pending();
    }

    /// 확정된 상태를 반영한다. 사용자가 고치던 칸은 그대로 둔다. 다만 모델 ID는 주소에 딸린 값이라
    /// 두 칸에는 늘 같은 주소의 값만 함께 있다.
    pub unsafe fn sync(&mut self, sync: &SyncState) {
        let kind = |sync: &SyncState| (sync.settings.connection.clone(), sync.command.is_some());
        if kind(&self.sync) != kind(sync) {
            // 다른 연결이다. 고치던 값은 이 연결의 것이 아니다.
            self.sync = sync.clone();
            self.fill_all();
            self.forget_models();
            self.show_items();
            self.show_state();
            return self.show_pending();
        }
        let (address, model) = (self.address_drafted(), self.model_drafted());
        let (name, args) = (self.name_drafted(), self.args_drafted());
        let before = self.applied_place().to_string();
        let moved = self.sync.endpoint != sync.endpoint;
        let consent = |sync: &SyncState| sync.settings.approved_destinations.clone();
        let list_stale = moved
            || self.sync.key_ref() != sync.key_ref()
            || consent(&self.sync) != consent(sync)
            || sync.issue.is_some();
        let quiet = self.sync.number == sync.number && self.sync.link() == sync.link();
        self.sync = sync.clone();
        let place = self.applied_place().to_string();
        let readdressed = !address && before != place;
        let elsewhere = address && self.text(ADDRESS) != place.trim();
        if !name {
            self.fill(NAME, &sync.name);
        }
        if !args {
            self.fill(ARGS, &args_text(self.applied_args().to_vec().as_slice()));
        }
        if !address {
            self.fill(ADDRESS, &place);
            if moved {
                // 이전 주소에 쓰려던 키다.
                self.fill(KEY, "");
            }
        }
        if readdressed || !(model || elsewhere) {
            self.fill(MODEL, &sync.model);
            self.model_cleared = false;
        }
        if list_stale {
            self.forget_models();
        } else {
            self.show_models();
        }
        self.show_items();
        self.show_state();
        // 목록만 새로 받았을 때는 보이던 결과 안내를 지우지 않는다.
        if !quiet {
            self.show_pending();
        }
    }

    /// 이 창에서 받은 목록과 진행 중인 요청을 버린다.
    fn forget_models(&mut self) {
        self.end_job();
        self.fetched = None;
        self.show_models();
    }

    fn end_job(&mut self) {
        self.job = None;
        let _ = unsafe { KillTimer(self.window, TIMER_MODELS) };
        self.enable_buttons();
    }

    /// 카드의 명령이면 처리하고 `true`를 돌려준다. 저장을 맡기는 동안 이 창도 `sync`를 받으므로
    /// 상태를 빌린 채로 부르지 않는다.
    pub unsafe fn command(this: *mut Self, id: i32, notification: u32) -> bool {
        match id {
            ADDRESS if notification == EN_CHANGE => (*this).edited(true),
            MODEL | NAME | ARGS if notification == EN_CHANGE => (*this).edited(false),
            KEY if notification == EN_CHANGE => {
                // 다른 키로 부른 목록은 버린다.
                if !(*this).filling {
                    (*this).forget_models();
                    (*this).show_pending();
                }
            }
            MODEL_LIST if notification == CBN_SELCHANGE => (*this).take_model(),
            PROVIDER if notification == CBN_SELCHANGE => {
                let card = &*this;
                let index = chosen(card.item(PROVIDER));
                let item = index.and_then(|index| card.sync.items.get(index));
                if let Some(id) = item.filter(|item| !item.selected).map(|item| item.id.clone()) {
                    Self::after_discarding(this, move |this| {
                        Self::change(this, ConnectionChange::Select(id), "");
                    });
                }
            }
            ADD => (*this).open_add_menu(),
            ADD_SERVER | ADD_COMMAND => Self::after_discarding(this, move |this| {
                let s = ui_strings((*this).lang);
                let command = id == ADD_COMMAND;
                let (stem, name) = match command {
                    true => ("command", s.new_command),
                    false => ("server", s.new_server),
                };
                let change = ConnectionChange::Add {
                    stem: stem.to_string(),
                    bytes: blank(name, command),
                };
                Self::change(this, change, s.added);
            }),
            ADD_FILE => Self::after_discarding(this, |this| {
                let s = ui_strings((*this).lang);
                if let Some(path) = choose_file((*this).window, s.btn_add, s.file_filter) {
                    Self::import(this, &path);
                }
            }),
            REMOVE => (*this).ask_removal(),
            LOAD_MODELS => (*this).start(Next::List),
            TEST => (*this).start(Next::Test),
            LOG_IN => (*this).start(Next::LogIn),
            APPLY => Self::apply(this),
            SAVE_KEY => Self::save_key(this),
            DELETE_KEY => match SecretStore::new(&(*this).state_dir).broken_file() {
                Ok(Some(n)) if (*this).sync.settings.connection.is_some() => {
                    (*this).ask_key_reset(n)
                }
                Err(e) => (*this).fail(e.into()),
                Ok(_) => {
                    let done = ui_strings((*this).lang).key_deleted;
                    Self::change_key(this, ConnectionChange::DeleteKey, done);
                }
            },
            REVOKE => {
                let done = ui_strings((*this).lang).revoked;
                Self::change(this, ConnectionChange::Revoke, done);
            }
            // 파일 명령은 주 창이 처리한다.
            OPEN_FILE => (*this).ask_controller(IDM_OPEN_FILE),
            OPEN_FOLDER => (*this).ask_controller(IDM_OPEN_FOLDER),
            PROVIDER | STATUS | NAME | ADDRESS | MODEL | ARGS | KEY | MODEL_LIST | FILE_PATH => {}
            _ => return false,
        }
        true
    }

    unsafe fn open_add_menu(&self) {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let s = ui_strings(self.lang);
        for (id, text) in [
            (ADD_SERVER, s.add_server),
            (ADD_COMMAND, s.add_command),
            (ADD_FILE, s.add_file),
        ] {
            let text = to_menu_wide(text);
            let _ = AppendMenuW(menu, MF_STRING, id as usize, PCWSTR(text.as_ptr()));
        }
        let mut button = RECT::default();
        let _ = GetWindowRect(self.item(ADD), &mut button);
        // 고른 항목은 이 창의 명령으로 돌아온다.
        let (x, y) = (button.left, button.bottom);
        let _ = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_TOPALIGN, x, y, 0, self.window, None);
        let _ = DestroyMenu(menu);
    }

    /// 적용하지 않은 값이 있으면 버려도 되는지 먼저 묻는다.
    unsafe fn after_discarding(this: *mut Self, next: impl FnOnce(*mut Self) + 'static) {
        if !(*this).drafted() {
            return next(this);
        }
        let s = ui_strings((*this).lang);
        let notice = Notice {
            title: s.discard_title,
            body: s.discard_body,
            details: None,
            yes: s.btn_discard,
            no: Some(s.btn_keep_editing),
        };
        let window = (*this).window;
        let _ = open_notice(window, (*this).icon, &notice, move |discard| unsafe {
            let Some(card) = connection_card(window) else {
                return;
            };
            if discard {
                (*card).discard_drafts();
                next(card);
            } else {
                // 콤보에서 고르던 것이면 지금 연결로 되돌린다.
                (*card).show_items();
            }
        });
    }

    /// 고른 파일을 검사해 새 연결로 넣는다. 명령 연결이면 바로 확인을 받는다.
    pub unsafe fn import(this: *mut Self, path: &Path) {
        let (lang, s) = ((*this).lang, ui_strings((*this).lang));
        let bytes = match read_chosen(path, CONNECTION_LIMIT) {
            Ok(bytes) => bytes,
            Err(e) => return (*this).say(&e.text(lang)),
        };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let change = ConnectionChange::Add {
            stem: stem.into_owned(),
            bytes,
        };
        Self::change(this, change, s.imported);
    }

    fn ask_removal(&mut self) {
        let Some(id) = self.sync.settings.connection.clone() else {
            return self.fail(AppError::NotSelected);
        };
        let s = ui_strings(self.lang);
        let name = if self.sync.name.is_empty() { &id } else { &self.sync.name };
        let notice = Notice {
            title: s.remove_title,
            body: &s.remove_body.replace("{name}", name),
            details: None,
            yes: s.btn_remove,
            no: Some(s.btn_cancel),
        };
        let window = self.window;
        let _ = open_notice(window, self.icon, &notice, move |agreed| unsafe {
            if let (true, Some(card)) = (agreed, connection_card(window)) {
                let done = ui_strings((*card).lang).removed;
                // 받고 있던 목록의 결과가 삭제 결과를 덮지 않게 한다.
                (*card).forget_models();
                Self::change(card, ConnectionChange::Remove(id), done);
            }
        });
    }

    /// 열 수 없는 키 파일은 옮기는 수밖에 없고, 그러면 모든 연결의 키를 다시 넣어야 한다. 먼저 알리고
    /// 확인을 받는다.
    fn ask_key_reset(&self, n: u8) {
        let s = ui_strings(self.lang);
        let file = kept_name(CREDENTIALS_FILE, n);
        let notice = Notice {
            title: s.reset_keys_title,
            body: &s.reset_keys_body.replace("{file}", &file),
            details: None,
            yes: s.btn_reset_keys,
            no: Some(s.btn_cancel),
        };
        let window = self.window;
        let _ = open_notice(window, self.icon, &notice, move |agreed| unsafe {
            if let (true, Some(card)) = (agreed, connection_card(window)) {
                Self::change_key(card, ConnectionChange::ResetKeys(n), "");
            }
        });
    }

    pub fn reload(&self) {
        self.ask_controller(IDM_RELOAD);
    }

    fn ask_controller(&self, command: usize) {
        unsafe {
            let _ = PostMessageW(self.controller, WM_COMMAND, WPARAM(command), LPARAM(0));
        }
    }

    fn edited(&mut self, address: bool) {
        if self.filling {
            return;
        }
        if address && self.sync.command.is_none() {
            // 이전 주소에 쓰려던 키, 이전 주소의 목록과 모델이다.
            self.fill(KEY, "");
            self.forget_models();
            if !self.text(MODEL).is_empty() {
                self.fill(MODEL, "");
                self.model_cleared = true;
            }
        }
        self.show_list_state();
        self.show_pending();
    }

    fn take_model(&mut self) {
        let index = chosen(self.item(MODEL_LIST));
        let Some(model) = index.and_then(|index| self.listed.get(index)).cloned() else {
            return;
        };
        self.fill(MODEL, &model);
        self.show_list_state();
        self.show_pending();
    }

    /// 주 창에 맡기고 끝난 뒤의 상태를 반영한다.
    unsafe fn request(this: *mut Self, change: ConnectionChange) -> Result<Changed, AppError> {
        let (result, now) = change_connection((*this).controller, change);
        if let Some(now) = now {
            (*this).sync(&now);
        }
        result
    }

    unsafe fn change(this: *mut Self, change: ConnectionChange, done: &str) {
        let asks = !matches!(change, ConnectionChange::Remove(_) | ConnectionChange::Revoke);
        match Self::request(this, change) {
            Ok(Changed::ListLeft) => {
                let left = ui_strings((*this).lang).list_left;
                (*this).say(&format!("{done} {left}"));
            }
            Ok(_) => (*this).say(done),
            Err(e) => return (*this).fail(e),
        }
        // 고르거나 새로 넣거나 고친 명령은 무엇을 실행하는지 바로 보이고 묻는다.
        if let (true, Some(place @ Place::Program(_))) = (asks, (*this).sync.unapproved()) {
            (*this).ask_consent(place, Next::Nothing);
        }
    }

    /// 저장한 키를 바꾸거나 지운다. 고치던 모델 ID에 풀린 키가 들어 있거나 확인할 수 없으면 비운다.
    /// 나중에는 알아볼 수 없기 때문이다.
    unsafe fn change_key(this: *mut Self, change: ConnectionChange, done: &str) -> bool {
        let held = (*this).model_has_stored_key();
        let result = Self::request(this, change);
        let card = &mut *this;
        let s = ui_strings(card.lang);
        let saved = result.is_ok();
        let mut text = match result {
            Ok(Changed::Done) => done.to_string(),
            Ok(Changed::ListLeft) => format!("{done} {}", s.list_left),
            Ok(Changed::KeySetAside(n)) => s
                .key_set_aside
                .replace("{file}", &kept_name(CREDENTIALS_FILE, n)),
            Err(e) => e.text(card.lang),
        };
        let released = match card.model_has_stored_key() {
            Some(still) => !still,
            None => saved,
        };
        if held != Some(false) && released && card.model_drafted() {
            card.fill(MODEL, "");
            text = format!("{text} {}", s.model_key_cleared);
        }
        card.say(&text);
        saved
    }

    /// 모델 칸에 저장한 키가 들어 있는지. 저장소를 열 수 없으면 알 수 없다.
    fn model_has_stored_key(&self) -> Option<bool> {
        let vault = SecretStore::new(&self.state_dir).load().ok()?;
        Some(vault.has_key_in(&self.text(MODEL)))
    }

    unsafe fn apply(this: *mut Self) {
        let card = &*this;
        let Some(id) = card.sync.settings.connection.clone() else {
            return card.fail(AppError::NotSelected);
        };
        let (name, address, model) = (card.text(NAME), card.text(ADDRESS), card.text(MODEL));
        let edit = if card.sync.command.is_some() {
            Edit::Command {
                name,
                program: address.trim_matches('"').to_string(),
                args: split_args(&card.text(ARGS)),
                model,
            }
        } else {
            // 저장한 키는 주 창이 확인한다. 아직 저장하지 않은 키는 여기서만 안다.
            let typed = normalize_endpoint(&address).ok();
            let typed = typed.and_then(|endpoint| card.typed_key(&endpoint).ok()?);
            if typed.is_some_and(|key| key.is_in(&model)) {
                return card.fail(AppError::ModelHasKey);
            }
            Edit::Server {
                name,
                address,
                model,
            }
        };
        let done = ui_strings(card.lang).address_applied;
        Self::change(this, ConnectionChange::Edit(id, edit), done);
    }

    unsafe fn save_key(this: *mut Self) {
        let card = &mut *this;
        if card.address_drafted() {
            return card.fail(AppError::AddressNotApplied);
        }
        let Some(endpoint) = card.sync.endpoint.clone() else {
            return card.fail(
                card.sync
                    .issue
                    .map_or(AppError::AddressOrModel, AppError::File),
            );
        };
        let key = match card.typed_key(&endpoint) {
            Ok(Some(key)) => key,
            Ok(None) => return card.fail(AppError::KeyEmpty),
            Err(e) => return card.fail(e),
        };
        let done = ui_strings(card.lang).key_stored;
        if Self::change_key(this, ConnectionChange::SaveKey(key), done) {
            (*this).fill(KEY, "");
        }
    }

    /// 입력한 키를 이 주소에 묶는다. 옮기는 데 쓴 메모리는 덮는다.
    fn typed_key(&self, endpoint: &Endpoint) -> Result<Option<CompatKey>, AppError> {
        let input = self.item(KEY);
        let mut wide = vec![0u16; unsafe { GetWindowTextLengthW(input) } as usize + 1];
        let length = unsafe { GetWindowTextW(input, &mut wide) } as usize;
        let mut typed = String::from_utf16_lossy(&wide[..length]);
        wipe(&mut wide);
        let key = CompatKey::bind(endpoint, &typed);
        wipe(unsafe { typed.as_bytes_mut() });
        Ok(key?)
    }

    /// [목록 갱신], [시험하기], [로그인]. 동의하지 않은 곳이면 먼저 묻는다.
    fn start(&mut self, next: Next) {
        if self.job.is_some() || next == Next::Nothing {
            return;
        }
        // 파일에 오류가 있으면 고치던 주소로도 보내지 않는다.
        if let Some(issue) = self.sync.issue {
            return self.fail(issue.into());
        }
        if next == Next::Test {
            return self.start_test();
        }
        let Some(command) = self.sync.command.clone() else {
            return self.start_loading();
        };
        if command.exe.is_none() {
            return self.fail(ProgramError::NotFound.into());
        }
        // 모델을 아직 정하지 않았어도 목록과 로그인은 쓸 수 있다.
        match self.sync.settings.approved_command(&command) {
            None => self.ask_consent(Place::Program(command), next),
            Some(approved) if next == Next::LogIn => self.start_login(approved),
            Some(_) => self.refresh(),
        }
    }

    /// 서버의 모델 목록. 적용하기 전의 주소와 저장하기 전의 키로도 물을 수 있다.
    fn start_loading(&mut self) {
        if !self.address_drafted() && !self.key_drafted() && self.sync.listing.is_some() {
            return self.refresh();
        }
        let endpoint = match self.text(ADDRESS) {
            address if address.is_empty() => return self.fail(AppError::AddressOrModel),
            address => match normalize_endpoint(&address) {
                Ok(endpoint) => endpoint,
                Err(e) => return self.say(&e.text(self.lang)),
            },
        };
        match self.sync.settings.approved(&endpoint) {
            Some(approved) => self.load(approved),
            None => self.ask_consent(Place::Server(endpoint), Next::List),
        }
    }

    fn start_test(&mut self) {
        if self.drafted_values() {
            return self.say(ui_strings(self.lang).address_pending);
        }
        if let Some(place) = self.sync.unapproved() {
            return self.ask_consent(place, Next::Test);
        }
        let target = match &self.sync.connection {
            Ok(target) => target.clone(),
            Err(e) => return self.fail(e.clone()),
        };
        let Some(permit) = self.permit(Outgoing::Test(target.clone())) else {
            return;
        };
        let settings = &self.sync.settings;
        let request = AnalysisRequest {
            image_base64_png: sample_base64(),
            question: None,
            target_language: settings.target_language.clone(),
            system_prompt_template: settings.translate_prompt().to_string(),
            history: Vec::new(),
        };
        let waiting = ui_strings(self.lang).test_running;
        self.run(permit, waiting, move |state, permit| {
            Done::Tested(analyze_image_streaming(&request, &target, state, permit, |_| {}))
        });
    }

    fn start_login(&mut self, command: ApprovedCommand) {
        let Some(permit) = self.permit(Outgoing::LogIn(command.clone())) else {
            return;
        };
        let waiting = ui_strings(self.lang).login_running;
        self.run(permit, waiting, move |state, permit| {
            Done::LoggedIn(log_in(state, &command, permit))
        });
    }

    fn refresh(&mut self) {
        let Some(listing) = self.sync.listing.clone() else {
            return self.fail(ProgramError::NoCommand.into());
        };
        self.forget_models();
        let outgoing = Outgoing::Refresh {
            listing: listing.clone(),
            number: Some(self.sync.number),
        };
        let Some(permit) = self.permit(outgoing) else {
            return;
        };
        let (waiting, now) = (ui_strings(self.lang).models_loading, now());
        self.run(permit, waiting, move |state, permit| {
            Done::Refreshed(refresh_models(state, &listing, permit, now))
        });
    }

    fn ask_consent(&mut self, place: Place, next: Next) {
        let s = ui_strings(self.lang);
        let (scope, yes) = match (&place, next) {
            (Place::Program(_), _) => ("", s.btn_agree_run),
            (_, Next::Test) => (s.consent_send, s.btn_agree_send),
            _ => (s.consent_list, s.btn_agree_list),
        };
        let body = consent_text(&place, scope, self.lang);
        let commands = place.commands(self.lang);
        let notice = Notice {
            title: s.consent_title,
            body: &body,
            details: commands.as_deref(),
            yes,
            no: Some(s.btn_decline),
        };
        let window = self.window;
        let opened = open_notice(window, self.icon, &notice, move |agreed| unsafe {
            if let Some(card) = connection_card(window) {
                Self::consented(card, place, next, agreed);
            }
        });
        if opened.is_err() {
            self.fail(AppError::NotApproved);
        }
    }

    unsafe fn consented(this: *mut Self, place: Place, next: Next, agreed: bool) {
        if !agreed {
            return (*this).fail(AppError::NotApproved);
        }
        let shown = place.clone();
        if let Err(e) = Self::request(this, ConnectionChange::Approve(place)) {
            return (*this).fail(e);
        }
        // 확인 창에 보인 곳이 그대로 있을 때만 이어서 요청한다.
        let same = match &shown {
            Place::Server(endpoint) => {
                let now = normalize_endpoint(&(*this).text(ADDRESS));
                now.is_ok_and(|now| now.canonical() == endpoint.canonical())
            }
            Place::Program(command) => (*this).sync.command.as_ref() == Some(command),
        };
        if same {
            (*this).start(next);
        }
    }

    fn load(&mut self, endpoint: ApprovedEndpoint) {
        let typed = match self.typed_key(endpoint.get()) {
            Ok(typed) => typed,
            Err(e) => return self.fail(e),
        };
        // 저장한 키는 적용된 주소에만 쓴다.
        let applied = self.sync.endpoint.as_ref() == Some(endpoint.get());
        let saved_ref = self.sync.key_ref().cloned();
        let key_ref = saved_ref.clone().filter(|_| applied);
        self.forget_models();
        let outgoing = Outgoing::ModelList {
            number: self.sync.number,
            endpoint: endpoint.clone(),
            key_ref: key_ref.clone().filter(|_| typed.is_none()),
        };
        let Some(permit) = self.permit(outgoing) else {
            return;
        };
        let waiting = ui_strings(self.lang).models_loading;
        self.run(permit, waiting, move |state, permit| {
            let (key_ref, saved_ref) = (key_ref.as_deref(), saved_ref.as_deref());
            Done::Models(load_models(state, &endpoint, typed, key_ref, saved_ref, permit))
        });
    }

    fn permit(&mut self, outgoing: Outgoing) -> Option<Permit> {
        match ask_to_send(self.controller, self.window, outgoing) {
            Ok(permit) => Some(permit),
            Err(now) => {
                // 바뀐 상태를 놓쳤어도 다시 누르면 보낼 수 있게 지금 상태로 맞춘다.
                if let Some(now) = now {
                    unsafe { self.sync(&now) };
                }
                self.fail(AppError::Superseded);
                None
            }
        }
    }

    fn run(
        &mut self,
        permit: Permit,
        waiting: &'static str,
        work: impl FnOnce(&StateDir, &Permit) -> Done + Send + 'static,
    ) {
        let (sender, result) = channel();
        self.job = Some(Job {
            result,
            permit: permit.clone(),
            waiting,
        });
        let state = self.state_dir.clone();
        // 스레드를 만들지 못하면 채널이 끊겨 다음 `collect`가 실패로 끝낸다.
        let _ = std::thread::Builder::new().spawn(move || {
            let _ = sender.send(work(&state, &permit));
        });
        unsafe { SetTimer(self.window, TIMER_MODELS, 100, None) };
        self.enable_buttons();
        self.show_pending();
    }

    /// 도착한 결과를 보인다. 모델 칸은 사용자가 고를 때만 바뀐다.
    pub unsafe fn collect(&mut self) {
        let Some(job) = &self.job else {
            return;
        };
        let done = match job.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Done::Models(Err(AppError::Interrupted)),
            Ok(done) => done,
        };
        self.end_job();
        let s = ui_strings(self.lang);
        match done {
            Done::Models(Ok(list)) => self.show_fetched(list),
            Done::Refreshed(Ok(list)) => {
                self.show_fetched(list);
                // 다른 창도 새 목록을 받게 한다.
                let (to, all) = (self.controller, WPARAM(2));
                let _ = PostMessageW(to, WM_APP_REFRESH_MODELS, all, LPARAM(0));
            }
            Done::Tested(Ok(answer)) => {
                let time = format!("{:.1}", answer.elapsed_ms as f64 / 1000.0);
                let text = s.test_done.replace("{time}", &time);
                self.say(&text.replace("{text}", &one_line(&answer.text)));
            }
            Done::LoggedIn(Ok(checked)) => {
                self.say(if checked { s.login_done } else { s.login_ended })
            }
            Done::Models(Err(e))
            | Done::Refreshed(Err(e))
            | Done::Tested(Err(e))
            | Done::LoggedIn(Err(e)) => self.fail(e),
        }
    }

    fn show_fetched(&mut self, list: ModelList) {
        let s = ui_strings(self.lang);
        let done = s.models_loaded.replace("{n}", &list.ids.len().to_string());
        let mut text = match (list.withheld, list.ids.is_empty()) {
            (false, _) => done,
            (true, true) => s.models_withheld.to_string(),
            (true, false) => format!("{done} {}", s.models_withheld),
        };
        if list.unsaved {
            text = format!("{text} {}", s.models_unsaved);
        }
        self.fetched = Some(list);
        self.show_models();
        self.say(&text);
    }
}

/// 실행하는 것과 같은 글. 나누면 같은 인수가 된다.
fn args_text(args: &[String]) -> String {
    match args {
        [] => String::new(),
        [first, rest @ ..] => command_line(first, rest),
    }
}

fn sample_base64() -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(SAMPLE)
}

fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.chars().count() > 60 {
        true => line.chars().take(60).chain(Some('…')).collect(),
        false => line,
    }
}

/// 이 PC의 시간대로 적은 월-일 시:분
fn local_time(seconds: u64) -> String {
    // FILETIME은 1601년부터 센 100나노초다.
    let ticks = (seconds + 11_644_473_600) * 10_000_000;
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&time, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut local);
    }
    let (month, day) = (local.wMonth, local.wDay);
    format!("{month:02}-{day:02} {:02}:{:02}", local.wHour, local.wMinute)
}

/// 고른 것이 없는 목록 칸에 안내를 그린다. 공용 컨트롤의 안내(cue banner)는 비활성 칸에 보이지 않는다.
unsafe extern "system" fn hint_proc(
    list: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    texts: usize,
) -> LRESULT {
    let result = DefSubclassProc(list, msg, wparam, lparam);
    if msg != WM_PAINT || chosen(list).is_some() {
        return result;
    }
    let texts = &*(texts as *const Strings);
    let empty = SendMessageW(list, CB_GETCOUNT, WPARAM(0), LPARAM(0)).0 == 0;
    let hint = if empty {
        texts.models_hint
    } else {
        texts.models_pick
    };
    let mut parts = COMBOBOXINFO {
        cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    if GetComboBoxInfo(list, &mut parts).is_ok() {
        let dc = GetDC(list);
        let font = SendMessageW(list, WM_GETFONT, WPARAM(0), LPARAM(0)).0;
        let old = SelectObject(dc, HFONT(font as *mut _));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLOR_HINT);
        let mut text: Vec<u16> = hint.encode_utf16().collect();
        parts.rcItem.left += 2;
        let how = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        DrawTextW(dc, &mut text, &mut parts.rcItem, how);
        SelectObject(dc, old);
        ReleaseDC(list, dc);
    }
    result
}

unsafe fn add_line(combo: HWND, text: &str) {
    let text = to_wide(text);
    let text = LPARAM(text.as_ptr() as isize);
    SendMessageW(combo, CB_ADDSTRING, WPARAM(0), text);
}

fn chosen(combo: HWND) -> Option<usize> {
    let index = unsafe { SendMessageW(combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)) }.0;
    usize::try_from(index).ok()
}
