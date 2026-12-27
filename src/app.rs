//! 주 창. 확정된 설정과 연결을 혼자 쥐고 있고, 모든 변경을 파일에 저장한 뒤 열린 창에 알린다.

use crate::capture::{CroppedImage, ScreenCapture};
use crate::config::LANGUAGE_OPTIONS;
use crate::foundation::config::{Approval, Loaded, NoticeAccepted, Settings, NOTICE_VERSION};
use crate::foundation::connections::{Command, Connections, Document, Draft, Entry, FileError};
use crate::foundation::error::{AppError, HalfRemoved};
use crate::foundation::http::Endpoint;
use crate::foundation::models;
use crate::foundation::secrets::{SecretStore, StoreError};
use crate::foundation::state::{FileIssue, StateDir, StateFile, CONNECTIONS};
use crate::history::open_history_folder;
use crate::i18n::{ui_strings, UiLang};
use crate::input::{
    is_rbutton_still_held, register_global_hotkey, unregister_global_hotkey, InputHooks, HOTKEY_ID,
};
use crate::language;
use crate::llm::{
    listing, refresh_models, AskToSend, ChangeConnection, Changed, ConnectionChange, Edit, Listing,
    Outgoing, Permit, Place, SyncState,
};
use crate::notice::{handle_key, open_notice, Notice};
use crate::overlay::{open_overlay, CaptureId};
use crate::popup::open_analysis_popup;
use crate::settings_ui::{open_settings_window, SaveSettings};
use crate::tray::*;
use crate::win_util::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const TIMER_RBUTTON_HOLD: usize = 101;
/// 다음 UTC 자정
const TIMER_NEW_DAY: usize = 102;
/// 절전에서 깨어난 직후에는 네트워크가 아직 없을 수 있다.
const TIMER_AWAKE: usize = 103;
const AWAKE_DELAY_MS: u32 = 10_000;

pub struct AppState {
    state_dir: Arc<StateDir>,
    settings: Settings,
    /// 최초 안내를 수락한 뒤에만 있다. 그 전에는 연결 파일을 만들지도 읽지도 않는다.
    connections: Option<Connections>,
    icon: HICON,
    taskbar_created_msg: u32,
    tray: Option<TrayIcon>,
    hooks: Option<InputHooks>,
    overlay_hwnd: Option<HWND>,
    /// 결과를 기다리는 선택. 다른 번호의 결과는 지난 것이다.
    capture_id: Option<CaptureId>,
    captures: CaptureId,
    /// 살아 있는 팝업은 언제나 이것 하나다.
    popup_hwnd: Option<HWND>,
    settings_hwnd: Option<HWND>,
    /// 허락한 요청. 연결이나 동의가 바뀌면 창에 알리기 전에 거둔다.
    permits: Vec<(HWND, Outgoing, Permit)>,
    /// 지금 연결과 그 번호. 창은 자신이 받은 번호로 목록을 요청한다.
    link: Link,
    number: u64,
    /// 모델 목록을 날마다 갱신하는지. `start_refreshing`이 켠다.
    refreshes: bool,
    /// 갱신하고 있는 요청. 한 번에 하나만 한다.
    refreshing: Option<Permit>,
    /// 이번 실행에서 자동 갱신을 시도한 (연결, 목록의 출처, UTC 날짜). 파일에 적지 못해도 되풀이하지
    /// 않는다.
    tried: Vec<(String, String, u64)>,
}

/// 하나라도 바뀌면 번호가 오른다. 모델은 목록 요청과 상관없어 넣지 않는다.
#[derive(PartialEq)]
struct Link {
    id: Option<String>,
    endpoint: Option<Endpoint>,
    command: Option<Arc<Command>>,
    issue: Option<FileError>,
    key_ref: Option<String>,
    approved: Vec<Approval>,
}

impl Link {
    fn read(settings: &Settings, connections: Option<&Connections>) -> Self {
        let id = settings.connection.as_deref();
        let entry = connections.and_then(|all| all.get(id?));
        let usable = entry.and_then(|entry| entry.usable().ok());
        Self {
            id: settings.connection.clone(),
            endpoint: usable.and_then(Document::endpoint).cloned(),
            command: usable.and_then(Document::command).cloned(),
            issue: entry.and_then(Entry::issue),
            key_ref: id.and_then(|id| settings.key_refs.get(id).cloned()),
            approved: settings.approved_destinations.clone(),
        }
    }
}

/// 저장한 설정이 없던 첫 실행이면 Windows 표시 언어로 시작한다.
pub fn first_run_language(loaded: &mut Loaded) {
    if loaded.settings == Settings::default() && loaded.warnings.is_empty() {
        let (label, _) = LANGUAGE_OPTIONS[UiLang::system().index()];
        loaded.settings.target_language = label.to_string();
    }
}

/// 첫 실행의 순서. 언어를 고르고 그 언어로 안내를 보인다. 둘 다 마쳤을 때만 저장하고 `true`다.
/// 안내에서 그만두면 고른 언어도 남지 않아 다음에 다시 묻는다.
pub fn start_first_run(icon: HICON, settings: &mut Settings, state_dir: &StateDir) -> bool {
    // 예전 안내를 마친 사용자에게는 바뀐 안내만 보인다.
    if settings.notice_version.is_none() {
        let suggested = UiLang::from_setting(&settings.target_language);
        match language::choose(icon, suggested) {
            Ok(Some(lang)) => settings.target_language = LANGUAGE_OPTIONS[lang.index()].0.into(),
            Ok(None) => return false,
            // 고르는 창을 만들지 못해도 미리 고른 언어로 이어 간다. 설정에서 바꿀 수 있다.
            Err(_) => {}
        }
    }
    accept_first_notice(icon, settings, state_dir)
}

/// 최초 안내를 보이고 답을 기다린다. 이미 지금 안내를 수락했으면 바로 `true`다.
/// 트레이, 단축키, 후크, 연결 파일보다 먼저 불러야 한다.
pub fn accept_first_notice(icon: HICON, settings: &mut Settings, state_dir: &StateDir) -> bool {
    if settings.notice().is_some() {
        return true;
    }
    let lang = UiLang::from_setting(&settings.target_language);
    let s = ui_strings(lang);
    let auto_save = settings.auto_save_history;
    let notice = Notice {
        title: s.notice_title,
        body: &s.with_auto_save(s.notice_body, auto_save),
        details: Some(&s.with_auto_save(s.privacy_text, auto_save)),
        yes: s.btn_accept,
        no: Some(s.btn_quit),
    };
    let answer = Rc::new(Cell::new(None));
    let slot = answer.clone();
    let opened = open_notice(HWND::default(), icon, &notice, move |accepted| {
        slot.set(Some(accepted))
    });
    if opened.is_err() {
        show_warning(HWND::default(), s.err_start, s.err_window);
        return false;
    }
    while answer.get().is_none() {
        if !unsafe { pump_one() } {
            return false;
        }
    }
    if answer.get() != Some(true) {
        return false;
    }
    settings.notice_version = Some(NOTICE_VERSION);
    if let Err(e) = settings.save(state_dir) {
        // 이번 실행에서만 유효하다. 다음에 다시 묻는다.
        show_warning(HWND::default(), s.err_save_title, &e.text(lang));
    }
    true
}

/// 메시지 하나를 기다려 처리한다. 끝내라는 신호이면 `false`다.
pub unsafe fn pump_one() -> bool {
    let mut msg = MSG::default();
    // 오류(-1)에서 헛돌지 않게 한다.
    if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
        return false;
    }
    if !handle_key(&msg) {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    true
}

/// 보이지 않는 주 창을 만든다. 안내를 수락했으면 여기서 처음으로 연결 파일을 읽는다.
pub fn create_controller(
    icon: HICON,
    mut settings: Settings,
    state_dir: Arc<StateDir>,
) -> windows::core::Result<HWND> {
    let notice = settings.notice();
    let connections = notice.map(|notice| start_connections(&mut settings, &state_dir, &notice));
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("WhathisControllerWindowClass");
        // 이미 등록했으면 실패하고, 창은 그대로 만들 수 있다.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(controller_proc),
            hInstance: instance.into(),
            hIcon: icon,
            lpszClassName: class,
            ..Default::default()
        });
        let link = Link::read(&settings, connections.as_ref());
        let state = Box::into_raw(Box::new(AppState {
            state_dir,
            settings,
            connections,
            icon,
            taskbar_created_msg: RegisterWindowMessageW(w!("TaskbarCreated")),
            tray: None,
            hooks: None,
            overlay_hwnd: None,
            capture_id: None,
            captures: 0,
            popup_hwnd: None,
            settings_hwnd: None,
            permits: Vec::new(),
            link,
            number: 0,
            refreshes: false,
            refreshing: None,
            tried: Vec::new(),
        }));
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Whathis Controller"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            instance,
            Some(state as *const _),
        )
        .inspect_err(|_| drop(Box::from_raw(state)))
    }
}

/// 연결 파일을 읽는다. 처음이면 첫 연결을 만들고 고른다.
fn start_connections(
    settings: &mut Settings,
    state_dir: &StateDir,
    notice: &NoticeAccepted,
) -> Connections {
    let name = ui_strings(UiLang::from_setting(&settings.target_language)).local_name;
    let (connections, first) = Connections::start(state_dir, notice, name);
    if let (Some(id), None) = (first, &settings.connection) {
        settings.connection = Some(id.to_string());
        // 저장하지 못하면 다음 실행에서 다시 고르면 된다.
        let _ = settings.save(state_dir);
    }
    connections
}

/// 트레이, 단축키, 후크를 켠다. 트레이를 만들지 못하면 주 창을 닫고 `false`를 돌려준다.
pub unsafe fn connect_inputs(hwnd: HWND) -> bool {
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    let taskbar_created = (*state).taskbar_created_msg;
    let _ = ChangeWindowMessageFilterEx(hwnd, WM_APP_TRAY, MSGFLT_ALLOW, None);
    if taskbar_created != 0 {
        let _ = ChangeWindowMessageFilterEx(hwnd, taskbar_created, MSGFLT_ALLOW, None);
    }
    match TrayIcon::add(hwnd, (*state).icon, &(*state).tooltip_text()) {
        Ok(tray) => (*state).tray = Some(tray),
        Err(code) => {
            let s = ui_strings((*state).ui_lang());
            let body = s.err_tray.replace("{code}", &code.to_string());
            show_warning(hwnd, s.err_start, &body);
            let _ = DestroyWindow(hwnd);
            return false;
        }
    }
    let right_click = (*state).settings.right_click_hold_enabled;
    (*state).hooks = Some(InputHooks::install(hwnd, right_click));
    start_refreshing(hwnd);
    let unready = (*state).sync_state().connection;
    if matches!(
        unready,
        Err(AppError::NotSelected | AppError::AddressOrModel | AppError::ProgramOrModel)
    ) {
        // 연결을 고르고 채우기 전에는 할 수 있는 일이 없다.
        let _ = PostMessageW(hwnd, WM_APP_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
    }
    let warning = (*state).register_hotkey(hwnd);
    if let Some(warning) = warning {
        show_warning(hwnd, "Whathis", &warning);
    }
    true
}

/// 켜진 직후 한 번, 그 뒤로는 UTC 날짜가 바뀔 때마다 모델 목록을 갱신한다.
pub unsafe fn start_refreshing(hwnd: HWND) {
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    (*state).refreshes = true;
    (*state).wait_for_new_day(hwnd);
    let _ = PostMessageW(hwnd, WM_APP_REFRESH_MODELS, WPARAM(0), LPARAM(0));
}

impl AppState {
    fn ui_lang(&self) -> UiLang {
        UiLang::from_setting(&self.settings.target_language)
    }

    fn sync_state(&self) -> SyncState {
        SyncState {
            number: self.number,
            ..SyncState::read(&self.settings, self.connections.as_ref(), &self.state_dir)
        }
    }

    fn tooltip_text(&self) -> String {
        let s = ui_strings(self.ui_lang());
        let hold = if self.settings.right_click_hold_enabled {
            let ms = self.settings.right_click_hold_ms;
            format!("{} {ms}ms", s.tray_rclick_fmt_prefix)
        } else {
            s.tray_rclick_off.to_string()
        };
        let connection = self.sync_state().label(self.ui_lang());
        let hotkey = self.settings.hotkey.display_string();
        format!("Whathis ({connection} | {hotkey} | {hold})")
    }

    /// 등록하지 못했으면 보일 안내를 돌려준다.
    fn register_hotkey(&self, hwnd: HWND) -> Option<String> {
        register_global_hotkey(hwnd, &self.settings.hotkey).err()?;
        let taken = ui_strings(self.ui_lang()).err_hotkey_taken;
        Some(taken.replace("{key}", &self.settings.hotkey.display_string()))
    }

    /// 지금 확정된 상태로 이 창이 이것을 보내도 되는지. 창이 알고 있는 상태는 믿지 않는다.
    fn may_send(&self, window: HWND, outgoing: &Outgoing) -> bool {
        match outgoing {
            Outgoing::Question(target) => {
                self.popup_hwnd == Some(window)
                    && self.sync_state().connection.as_ref() == Ok(target)
            }
            Outgoing::ModelList {
                number,
                endpoint,
                key_ref,
            } => {
                let Some(entry) = self.entry().filter(|entry| entry.usable().is_ok()) else {
                    return false;
                };
                // 적용하기 전의 주소로도 조회할 수 있지만 저장한 키는 적용된 주소에만 보낸다.
                let applied = entry.last_good().and_then(Document::endpoint);
                let key_matches = key_ref.as_ref() == self.settings.key_refs.get(&entry.id)
                    && applied == Some(endpoint.get());
                self.settings_hwnd == Some(window)
                    && *number == self.number
                    && self.settings.approved(endpoint.get()).is_some()
                    && (key_ref.is_none() || key_matches)
            }
            Outgoing::Refresh {
                listing: wanted,
                number,
            } => {
                let asked_here = |number: &u64| {
                    self.settings_hwnd == Some(window) && *number == self.number
                };
                if !number.as_ref().is_none_or(asked_here) {
                    return false;
                }
                let mut entries = self.connections.iter().flat_map(Connections::entries);
                let entry = entries.find(|entry| entry.id == wanted.id);
                entry.and_then(|entry| listing(&self.settings, entry)).as_ref() == Some(wanted)
            }
            Outgoing::Test(target) => {
                self.settings_hwnd == Some(window)
                    && self.sync_state().connection.as_ref() == Ok(target)
            }
            Outgoing::LogIn(command) => {
                let document = self.entry().and_then(|entry| entry.usable().ok());
                let now = document.and_then(Document::command);
                let now = now.and_then(|now| self.settings.approved_command(now));
                self.settings_hwnd == Some(window) && now.as_ref() == Some(command)
            }
        }
    }

    /// 고른 연결
    fn entry(&self) -> Option<&Entry> {
        let id = self.settings.connection.as_deref()?;
        self.connections.as_ref()?.get(id)
    }

    fn is_fresh(&self, outgoing: &Outgoing) -> bool {
        let id = match outgoing {
            Outgoing::Refresh { listing, .. } => Some(&listing.id),
            _ => self.settings.connection.as_ref(),
        };
        // 고른 연결이 없거나 이미 잘못된 파일이면 `may_send`가 막는다.
        let entry = id.and_then(|id| self.connections.as_ref()?.get(id));
        let good = entry.filter(|entry| entry.usable().is_ok());
        let all = self.connections.as_ref();
        good.is_none_or(|entry| all.is_some_and(|all| all.is_fresh(&self.state_dir, &entry.id)))
    }

    fn permit(&mut self, hwnd: HWND, window: HWND, outgoing: Outgoing) -> Option<Permit> {
        // 동의한 뒤 파일이나 프로그램이 바뀌었으면 보내지 않고 다시 읽는다. 부른 창이 아직 자기 상태를
        // 쓰고 있으므로 지금 알리지 않는다.
        if !self.is_fresh(&outgoing) {
            unsafe {
                let _ = PostMessageW(hwnd, WM_APP_READ_CONNECTIONS, WPARAM(0), LPARAM(0));
            }
            return None;
        }
        if !self.may_send(window, &outgoing) {
            return None;
        }
        let permit = Permit::grant();
        self.permits.retain(|(_, _, earlier)| !earlier.cancelled());
        self.permits.push((window, outgoing, permit.clone()));
        Some(permit)
    }

    /// 확정된 상태를 트레이와 열린 창에 알린다. 돌아올 때는 이전 요청이 이미 취소돼 있다.
    unsafe fn sync_windows(&mut self) {
        let link = Link::read(&self.settings, self.connections.as_ref());
        if link != self.link {
            self.link = link;
            self.number += 1;
        }
        let mut permits = std::mem::take(&mut self.permits);
        permits.retain(|(window, outgoing, permit)| {
            let valid = !permit.cancelled() && self.may_send(*window, outgoing);
            if !valid {
                permit.cancel();
            }
            valid
        });
        self.permits = permits;
        if let Some(tray) = &self.tray {
            tray.update_tooltip(&self.tooltip_text());
        }
        let sync = self.sync_state();
        let sync = LPARAM(&sync as *const SyncState as isize);
        for window in [self.popup_hwnd, self.settings_hwnd].into_iter().flatten() {
            if IsWindow(window).as_bool() {
                SendMessageW(window, WM_APP_SYNC_STATE, WPARAM(0), sync);
            }
        }
    }

    /// 파일에 저장한 뒤에만 적용한다. 실패하면 이전 값을 계속 쓰고 보일 안내를 돌려준다.
    unsafe fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) -> Option<String> {
        let mut next = self.settings.clone();
        change(&mut next);
        let saved = next.save(&self.state_dir);
        if saved.is_ok() {
            self.settings = next;
        }
        self.sync_windows();
        saved.err().map(|e| e.text(self.ui_lang()))
    }

    unsafe fn change_connection(
        &mut self,
        hwnd: HWND,
        change: ConnectionChange,
    ) -> Result<Changed, AppError> {
        let result = self.apply_change(change);
        self.sync_windows();
        // 새로 동의했거나 고친 연결의 목록을 받는다. 부른 창의 직접 갱신이 먼저다.
        let _ = PostMessageW(hwnd, WM_APP_REFRESH_MODELS, WPARAM(0), LPARAM(0));
        result
    }

    fn wait_for_new_day(&self, hwnd: HWND) {
        let wait = models::until_next_day(now()).as_millis() as u32;
        unsafe { SetTimer(hwnd, TIMER_NEW_DAY, wait, None) };
    }

    /// 오늘(UTC) 아직 갱신하지 않은 연결 하나의 모델 목록을 받는다. 끝나면 다음 것으로 넘어간다.
    fn refresh_next(&mut self, hwnd: HWND) {
        models::clear_marks(&self.state_dir);
        if !self.refreshes || self.refreshing.is_some() || self.is_listing() {
            return;
        }
        let now = now();
        let today = models::day_of(now);
        self.tried.retain(|(_, _, day)| *day == today);
        let entries = self.connections.iter().flat_map(Connections::entries);
        let mut all = entries.filter_map(|entry| listing(&self.settings, entry));
        let due = |listing: &Listing| {
            let tried = |(id, source, _): &(String, String, u64)| {
                *id == listing.id && *source == listing.source
            };
            !self.tried.iter().any(tried)
                && models::known(&self.state_dir, &listing.id, &listing.source).is_due(now)
        };
        let Some(listing) = all.find(due) else {
            return;
        };
        let (id, source) = (listing.id.clone(), listing.source.clone());
        let noted = models::note_try(&self.state_dir, &id, &source, now);
        self.tried.push((id, source, today));
        let raw = hwnd.0 as usize;
        let done = move || unsafe {
            let hwnd = HWND(raw as *mut std::ffi::c_void);
            let _ = PostMessageW(hwnd, WM_APP_REFRESH_MODELS, WPARAM(1), LPARAM(0));
        };
        // 적지 못했으면 묻지 않는다. 앱을 다시 켜면 같은 날 또 묻게 된다.
        if noted.is_err() {
            return done();
        }
        let outgoing = Outgoing::Refresh {
            listing: listing.clone(),
            number: None,
        };
        let Some(permit) = self.permit(hwnd, hwnd, outgoing) else {
            return done();
        };
        self.refreshing = Some(permit.clone());
        let state_dir = self.state_dir.clone();
        let work = move || {
            // 실패하면 이전 목록을 그대로 둔다. 까닭은 직접 갱신할 때 보인다.
            let _ = refresh_models(&state_dir, &listing, &permit, now);
            done();
        };
        if std::thread::Builder::new().spawn(work).is_err() {
            self.refreshing = None;
        }
    }

    /// 설정 창이 직접 받고 있는 목록이 있는지
    fn is_listing(&self) -> bool {
        self.permits.iter().any(|(_, outgoing, permit)| {
            let list = matches!(outgoing, Outgoing::ModelList { .. } | Outgoing::Refresh { .. });
            list && !permit.cancelled()
        })
    }

    fn apply_change(&mut self, change: ConnectionChange) -> Result<Changed, AppError> {
        let state_dir = self.state_dir.clone();
        let store = SecretStore::new(&state_dir);
        let notice = self.settings.notice().ok_or(AppError::NoticeNeeded)?;
        match change {
            ConnectionChange::Select(id) => {
                if self.connections.as_ref().is_none_or(|all| all.get(&id).is_none()) {
                    return Err(AppError::Superseded);
                }
                self.select(id)?;
            }
            ConnectionChange::Add { stem, bytes } => {
                let connections = self.connections.as_mut().ok_or(AppError::NoticeNeeded)?;
                // 같은 이름으로 지운 연결의 표시를 물려받지 않는다.
                models::clear_marks(&state_dir);
                let id = connections.add(&state_dir, &notice, &stem, bytes)?;
                self.select(id)?;
            }
            ConnectionChange::Remove(id) => self.remove(&id, &notice)?,
            ConnectionChange::Edit(id, edit) => {
                self.must_be_selected(&id)?;
                let (Edit::Server { model, .. } | Edit::Command { model, .. }) = &edit;
                self.check_model(model)?;
                let connections = self.connections.as_mut().ok_or(AppError::NoticeNeeded)?;
                let place = |all: &Connections| {
                    let endpoint = all.get(&id)?.last_good()?.endpoint()?;
                    Some(endpoint.canonical())
                };
                let before = place(connections);
                let draft = match &edit {
                    Edit::Server {
                        name,
                        address,
                        model,
                    } => Draft::Server {
                        name,
                        address,
                        model,
                    },
                    Edit::Command {
                        name,
                        program,
                        args,
                        model,
                    } => Draft::Command {
                        name,
                        program,
                        args,
                        model,
                    },
                };
                connections.save(&state_dir, &notice, &id, &draft)?;
                // 이전 주소의 키를 떼어 낸다. 실패해도 키는 이전 주소에 묶여 있어 새 주소로는
                // 보내지 않고, 참조가 남아 있는 동안 전송이 잠긴다.
                if before != place(connections) {
                    let forgotten = self.forget_list(&id);
                    if self.settings.key_refs.contains_key(&id) {
                        store
                            .delete_key(&mut self.settings, &id)
                            .map_err(|_| AppError::KeyNotDetached)?;
                    }
                    return Ok(forgotten);
                }
            }
            ConnectionChange::SaveKey(key) => {
                let entry = self.entry().ok_or(AppError::NotSelected)?;
                let (id, applied) = (entry.id.clone(), entry.usable()?.endpoint());
                if !applied.is_some_and(|endpoint| key.fits(endpoint)) {
                    return Err(AppError::AddressNotApplied);
                }
                self.check_model(&self.applied_model())?;
                store.replace_key(&mut self.settings, &id, &key)?;
                // 다른 키로 받은 목록은 버린다.
                return Ok(self.forget_list(&id));
            }
            ConnectionChange::DeleteKey => {
                let id = self.settings.connection.clone().ok_or(AppError::NotSelected)?;
                self.check_model(&self.applied_model())?;
                store.delete_key(&mut self.settings, &id)?;
                return Ok(self.forget_list(&id));
            }
            ConnectionChange::ResetKeys(n) => {
                store.set_aside(&mut self.settings, n)?;
                return Ok(Changed::KeySetAside(n));
            }
            ConnectionChange::Approve(place) => self.save_settings(|settings| match &place {
                Place::Server(endpoint) => settings.approve(endpoint),
                Place::Program(command) => settings.approve_command(command),
            })?,
            ConnectionChange::Revoke => {
                // 저장하지 못해도 지금부터는 보내지 않는다.
                self.settings.approved_destinations.clear();
                let saved = self.settings.save(&state_dir);
                saved.map_err(|_| AppError::RevokeNotSaved)?;
            }
        }
        Ok(Changed::Done)
    }

    /// 키, 모델 목록, 연결 파일의 순서로 지운다. 어디서 멈추거나 앱이 꺼져도 연결이 목록에 남아 있어 다시
    /// 지우면 이어진다.
    fn remove(&mut self, id: &str, notice: &NoticeAccepted) -> Result<(), AppError> {
        self.must_be_selected(id)?;
        let not_removed = |e: AppError| AppError::NotRemoved(Box::new(e));
        // 지울 수 없는 까닭을 미리 알 수 있으면 아무것도 바꾸지 않는다.
        let file = self.state_dir.read(&StateFile::connection(id));
        file.map_err(|issue| not_removed(FileError::from(issue).into()))?;
        let key = self.settings.key_refs.contains_key(id);
        if key {
            self.check_model(&self.applied_model()).map_err(not_removed)?;
            let store = SecretStore::new(&self.state_dir);
            let deleted = store.delete_key(&mut self.settings, id);
            deleted.map_err(|e| match e {
                StoreError::RefLeft => AppError::HalfRemoved(HalfRemoved::AtSettings),
                e => not_removed(e.into()),
            })?;
        }
        self.drop_late_lists(id);
        let marked = models::leave_mark(&self.state_dir, id, now());
        marked.map_err(|_| AppError::HalfRemoved(HalfRemoved::AtModels { key }))?;
        let connections = self.connections.as_mut().ok_or(AppError::NoticeNeeded)?;
        let removed = connections.remove(&self.state_dir, notice, id);
        removed.map_err(|_| AppError::HalfRemoved(HalfRemoved::AtFile { key }))?;
        models::clear_marks(&self.state_dir);
        let next = connections.entries().first().map(|entry| entry.id.clone());
        let saved = self.save_settings(|settings| settings.connection = next);
        saved.map_err(|_| AppError::HalfRemoved(HalfRemoved::AtSelection))
    }

    /// 받고 있던 이 연결의 목록을 버린다.
    fn drop_late_lists(&self, id: &str) {
        for (_, outgoing, permit) in &self.permits {
            if matches!(outgoing, Outgoing::Refresh { listing, .. } if listing.id == id) {
                permit.cancel();
            }
        }
    }

    /// 이 연결의 모델 목록을 지운다. 받고 있던 목록도 버린다.
    fn forget_list(&self, id: &str) -> Changed {
        self.drop_late_lists(id);
        match models::forget(&self.state_dir, id) {
            Ok(()) => Changed::Done,
            Err(_) => Changed::ListLeft,
        }
    }

    fn applied_model(&self) -> String {
        let applied = self.entry().and_then(Entry::last_good);
        applied.map_or_else(String::new, |document| document.model.clone())
    }

    /// 모델 ID에 저장한 키가 들어 있으면 거절한다. 키를 떼어 낸 뒤에는 알아볼 수 없어 다른 서버로
    /// 갈 수 있으므로, 키를 떼어 내는 변경은 모두 먼저 확인한다. 확인할 수 없어도 거절한다.
    fn check_model(&self, model: &str) -> Result<(), AppError> {
        if self.settings.key_refs.is_empty() {
            return Ok(());
        }
        let vault = match SecretStore::new(&self.state_dir).load() {
            Ok(vault) => vault,
            // 이 연결에는 떼어 낼 키가 없다.
            Err(_) if self.entry().is_none_or(|e| !self.settings.key_refs.contains_key(&e.id)) => {
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        if vault.has_key_in(model) {
            return Err(AppError::ModelHasKey);
        }
        Ok(())
    }

    /// 파일에 저장한 뒤에만 적용한다.
    fn save_settings(&mut self, change: impl FnOnce(&mut Settings)) -> Result<(), AppError> {
        let mut next = self.settings.clone();
        change(&mut next);
        next.save(&self.state_dir)?;
        self.settings = next;
        Ok(())
    }

    fn select(&mut self, id: String) -> Result<(), AppError> {
        self.save_settings(|settings| settings.connection = Some(id))
    }

    /// 창이 보고 있던 연결이 그새 바뀌었으면 고치거나 지우지 않는다.
    fn must_be_selected(&self, id: &str) -> Result<(), AppError> {
        let same = self.settings.connection.as_deref() == Some(id);
        same.then_some(()).ok_or(AppError::Superseded)
    }

    /// 연결 파일을 처음부터 다시 읽는다.
    unsafe fn read_connections(&mut self) -> Result<(), AppError> {
        let notice = self.settings.notice().ok_or(AppError::NoticeNeeded)?;
        match &mut self.connections {
            Some(connections) => connections.reload(&self.state_dir, &notice),
            None => {
                let started = start_connections(&mut self.settings, &self.state_dir, &notice);
                self.connections = Some(started);
            }
        }
        self.sync_windows();
        match self.entry().and_then(Entry::issue) {
            Some(issue) => Err(issue.into()),
            None => Ok(()),
        }
    }

    /// 고른 연결의 파일이나 연결 폴더를 연다.
    fn open_connection(&self, folder: bool) -> Result<bool, AppError> {
        self.settings.notice().ok_or(AppError::NoticeNeeded)?;
        let path = self.state_dir.path_of(CONNECTIONS);
        self.state_dir.prepare_connections().map_err(FileError::from)?;
        if folder {
            return Ok(open_in_explorer(&path));
        }
        let entry = self.entry().ok_or(AppError::NotSelected)?;
        let path = path.join(format!("{}.json", entry.id));
        if !path.exists() {
            return Err(FileError::from(FileIssue::Deleted).into());
        }
        Ok(open_in_editor(&path))
    }

    unsafe fn close_if_alive(slot: &mut Option<HWND>) {
        if let Some(window) = slot.take() {
            if IsWindow(window).as_bool() {
                let _ = DestroyWindow(window);
            }
        }
    }

    /// 보일 안내가 있으면 돌려준다.
    unsafe fn start_capture(&mut self, hwnd: HWND, by_right_click: bool) -> Option<&'static str> {
        // 안내를 수락하기 전에는 화면을 읽지 않는다.
        self.settings.notice()?;
        if self.overlay_hwnd.is_some_and(|h| IsWindow(h).as_bool()) {
            return None;
        }
        Self::close_if_alive(&mut self.popup_hwnd);
        if self.entry().is_some_and(|entry| {
            let all = self.connections.as_ref();
            !all.is_some_and(|all| all.is_fresh(&self.state_dir, &entry.id))
        }) {
            // 고친 파일을 다시 읽는다. 잘못됐으면 팝업이 까닭을 보인다.
            let _ = self.read_connections();
        }
        let s = ui_strings(self.ui_lang());
        let Ok(screen) = take_screen() else {
            return Some(s.err_capture);
        };
        self.captures += 1;
        let id = self.captures;
        match open_overlay(hwnd, id, screen, by_right_click, self.ui_lang()) {
            Ok(overlay) => (self.overlay_hwnd, self.capture_id) = (Some(overlay), Some(id)),
            Err(_) => return Some(s.err_window),
        }
        None
    }

    /// 새 팝업은 여기서만 연다. 이전 팝업은 먼저 닫는다.
    unsafe fn open_popup(&mut self, hwnd: HWND, image: CroppedImage) -> Option<&'static str> {
        Self::close_if_alive(&mut self.popup_hwnd);
        let (folder, sync) = (self.state_dir.clone(), self.sync_state());
        match open_analysis_popup(hwnd, self.icon, folder, image, sync) {
            Ok(popup) => self.popup_hwnd = Some(popup),
            Err(_) => return Some(ui_strings(self.ui_lang()).err_window),
        }
        None
    }

    unsafe fn open_or_focus_settings(&mut self, hwnd: HWND) -> Option<&'static str> {
        if let Some(window) = self.settings_hwnd.filter(|h| IsWindow(*h).as_bool()) {
            let _ = SetForegroundWindow(window);
            return None;
        }
        let sync = self.sync_state();
        match open_settings_window(hwnd, self.icon, self.state_dir.clone(), sync) {
            Ok(window) => self.settings_hwnd = Some(window),
            Err(_) => return Some(ui_strings(self.ui_lang()).err_window),
        }
        None
    }

    /// 메뉴를 연 사이에 없어진 연결이면 아무것도 하지 않는다. 더 채울 것이 있으면 설정을 연다.
    unsafe fn select_provider(&mut self, hwnd: HWND, slot: usize) -> Option<String> {
        let mut entries = self.connections.iter().flat_map(Connections::entries);
        let id = entries.find(|entry| entry.slot == slot)?.id.clone();
        if let Some(warning) = self.change_settings(|settings| settings.connection = Some(id)) {
            return Some(warning);
        }
        match self.sync_state().connection {
            Ok(_) | Err(AppError::NotApproved) => None,
            Err(_) => self.open_or_focus_settings(hwnd).map(str::to_string),
        }
    }
}

#[cfg(not(test))]
pub fn now() -> u64 {
    models::now()
}

// 시험에서는 날짜를 정해 넣는다.
#[cfg(test)]
thread_local! {
    pub static TEST_NOW: Cell<u64> = const { Cell::new(1_800_000_000) };
}

#[cfg(test)]
pub fn now() -> u64 {
    TEST_NOW.get()
}

#[cfg(not(test))]
fn take_screen() -> Result<ScreenCapture, String> {
    ScreenCapture::capture_virtual_screen()
}

// 시험에서는 실제 화면을 읽지 않고 합성 화면을 쓰며 몇 번 읽었는지 센다.
#[cfg(test)]
thread_local! {
    pub static TEST_SCREEN: std::cell::RefCell<Option<ScreenCapture>> =
        const { std::cell::RefCell::new(None) };
    pub static SCREENS_TAKEN: Cell<u32> = const { Cell::new(0) };
}

#[cfg(test)]
fn take_screen() -> Result<ScreenCapture, String> {
    SCREENS_TAKEN.set(SCREENS_TAKEN.get() + 1);
    TEST_SCREEN.with_borrow(|screen| screen.clone().ok_or_else(String::new))
}

/// 안내 창이 떠 있는 동안에도 이 창은 다른 메시지를 받는다. 그래서 안내는 상태를 다 바꾼 뒤
/// 마지막에 띄운다.
fn warn(hwnd: HWND, warning: Option<impl AsRef<str>>) {
    if let Some(warning) = warning {
        show_warning(hwnd, "Whathis", warning.as_ref());
    }
}

unsafe extern "system" fn controller_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let create = &*(lparam.0 as *const CREATESTRUCTW);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *state_ptr;
    if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
        if let Some(tray) = &state.tray {
            tray.re_add(&state.tooltip_text());
        }
        return LRESULT(0);
    }

    match msg {
        WM_HOTKEY if wparam.0 as i32 == HOTKEY_ID => {
            warn(hwnd, state.start_capture(hwnd, false));
        }
        WM_APP_RBUTTON_DOWN => {
            if state.settings.right_click_hold_enabled {
                let _ = KillTimer(hwnd, TIMER_RBUTTON_HOLD);
                let hold = state.settings.right_click_hold_ms;
                SetTimer(hwnd, TIMER_RBUTTON_HOLD, hold, None);
            }
        }
        WM_APP_RBUTTON_CANCEL => {
            let _ = KillTimer(hwnd, TIMER_RBUTTON_HOLD);
        }
        WM_TIMER if wparam.0 == TIMER_RBUTTON_HOLD => {
            let _ = KillTimer(hwnd, TIMER_RBUTTON_HOLD);
            if state.settings.right_click_hold_enabled && is_rbutton_still_held() {
                warn(hwnd, state.start_capture(hwnd, true));
            }
        }
        WM_APP_START_CAPTURE | WM_APP_RECAPTURE => {
            warn(hwnd, state.start_capture(hwnd, false));
        }
        WM_APP_OVERLAY_RESULT => {
            let image = lparam.0 as *mut CroppedImage;
            let image = (!image.is_null()).then(|| *Box::from_raw(image));
            // 그새 다른 선택을 시작했으면 지난 결과는 버린다.
            if state.capture_id == Some(wparam.0) {
                (state.overlay_hwnd, state.capture_id) = (None, None);
                if let Some(image) = image {
                    warn(hwnd, state.open_popup(hwnd, image));
                }
            }
        }
        WM_APP_TRAY => match lparam.0 as u32 & 0xFFFF {
            WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_context_menu(hwnd, &state.sync_state()),
            WM_LBUTTONDBLCLK => warn(hwnd, state.open_or_focus_settings(hwnd)),
            _ => {}
        },
        WM_APP_OPEN_SETTINGS => warn(hwnd, state.open_or_focus_settings(hwnd)),
        WM_APP_PROVIDER_CHANGED => warn(hwnd, state.select_provider(hwnd, wparam.0)),
        WM_APP_LANGUAGE_CHANGED => {
            if let Some(&(label, _)) = LANGUAGE_OPTIONS.get(wparam.0) {
                let change = |settings: &mut Settings| settings.target_language = label.to_string();
                warn(hwnd, state.change_settings(change));
            }
        }
        WM_APP_CHANGE_CONNECTION => {
            let request = &mut *(lparam.0 as *mut ChangeConnection);
            if let Some(change) = request.change.take() {
                request.result = state.change_connection(hwnd, change);
                request.now = Some(Box::new(state.sync_state()));
            }
        }
        WM_APP_ASK_TO_SEND => {
            let request = &mut *(lparam.0 as *mut AskToSend);
            if let Some(outgoing) = request.outgoing.take() {
                request.permit = state.permit(hwnd, request.window, outgoing);
                if request.permit.is_none() {
                    request.now = Some(Box::new(state.sync_state()));
                }
            }
        }
        WM_APP_READ_CONNECTIONS => {
            // 잘못된 파일이면 열린 창의 상태 줄에 까닭이 보인다.
            let _ = state.read_connections();
        }
        WM_APP_REFRESH_MODELS => {
            if wparam.0 == 1 {
                if let Some(permit) = state.refreshing.take() {
                    permit.cancel();
                }
            }
            if wparam.0 != 0 {
                state.sync_windows();
            }
            state.refresh_next(hwnd);
        }
        WM_TIMER if matches!(wparam.0, TIMER_NEW_DAY | TIMER_AWAKE) => {
            let _ = KillTimer(hwnd, wparam.0);
            state.wait_for_new_day(hwnd);
            state.refresh_next(hwnd);
        }
        WM_TIMECHANGE => {
            state.wait_for_new_day(hwnd);
            state.refresh_next(hwnd);
        }
        WM_POWERBROADCAST => {
            if state.refreshes && wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC {
                SetTimer(hwnd, TIMER_AWAKE, AWAKE_DELAY_MS, None);
            }
            return LRESULT(1);
        }
        WM_APP_SAVE_SETTINGS => {
            let request = &mut *(lparam.0 as *mut SaveSettings);
            if let Err(e) = request.settings.save(&state.state_dir) {
                request.error = Some(e);
                return LRESULT(0);
            }
            state.settings = request.settings.clone();
            // 저장을 맡긴 설정 창은 곧 스스로 닫힌다.
            state.settings_hwnd = None;
            if let Some(hooks) = &state.hooks {
                hooks.set_right_click_enabled(state.settings.right_click_hold_enabled);
            }
            state.sync_windows();
            warn(hwnd, state.register_hotkey(hwnd));
        }
        WM_COMMAND => command(state, hwnd, wparam.0 & 0xFFFF),
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_RBUTTON_HOLD);
            for (_, _, permit) in &state.permits {
                permit.cancel();
            }
            unregister_global_hotkey(hwnd);
            AppState::close_if_alive(&mut state.overlay_hwnd);
            AppState::close_if_alive(&mut state.popup_hwnd);
            AppState::close_if_alive(&mut state.settings_hwnd);
            if let Some(hooks) = &mut state.hooks {
                hooks.uninstall();
            }
            if let Some(tray) = &state.tray {
                tray.remove();
            }
            if !state.icon.is_invalid() {
                let _ = DestroyIcon(state.icon);
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(state_ptr));
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

/// 트레이 메뉴와 설정 창의 파일 단추가 함께 쓴다. 모르는 번호이면 아무것도 하지 않는다.
unsafe fn command(state: &mut AppState, hwnd: HWND, id: usize) {
    let lang = state.ui_lang();
    let s = ui_strings(lang);
    match id {
        IDM_CAPTURE => warn(hwnd, state.start_capture(hwnd, false)),
        IDM_SETTINGS => warn(hwnd, state.open_or_focus_settings(hwnd)),
        IDM_OPEN_HISTORY => {
            let opened = open_history_folder(&state.state_dir.history_dir());
            warn(hwnd, (!opened).then_some(s.err_open));
        }
        IDM_OPEN_FILE | IDM_OPEN_FOLDER => match state.open_connection(id == IDM_OPEN_FOLDER) {
            Ok(opened) => warn(hwnd, (!opened).then_some(s.err_open)),
            Err(e) => warn(hwnd, Some(e.text(lang))),
        },
        IDM_RELOAD => match state.read_connections() {
            Ok(()) => {
                let status = state.sync_state().status(lang);
                show_info(hwnd, s.reloaded_title, &status);
            }
            Err(e) => warn(hwnd, Some(e.text(lang))),
        },
        IDM_EXIT => {
            let _ = DestroyWindow(hwnd);
        }
        _ => {
            if let Some(offset) = id.checked_sub(IDM_PROVIDER_BASE) {
                warn(hwnd, state.select_provider(hwnd, offset));
            }
        }
    }
}
