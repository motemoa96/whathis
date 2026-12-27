//! 실제 팝업과 설정 창. 보이지 않는 별도 데스크톱에 띄우므로 사용자 화면과 입력에 닿지 않는다.

use crate::capture::{CroppedImage, RectI};
use crate::foundation::config::load_settings;
use crate::foundation::error::AppError;
use crate::llm::{AskToSend, Permit};
use crate::popup::open_analysis_popup;
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::settings_ui::{open_settings_window, SaveSettings};
use crate::tray::{IDM_OPEN_FILE, IDM_RELOAD};
use crate::win_util::*;
use crate::*;
use std::cell::RefCell;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::StationsAndDesktops::{
    CreateDesktopW, SetThreadDesktop, DESKTOP_CONTROL_FLAGS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const QUESTION: i32 = 3002;
pub const SUBMIT: i32 = 3003;
pub const RESULT: i32 = 3004;
const ENGINE: i32 = 3005;
pub const STATUS: i32 = 3007;
pub const LOCK_TARGET: i32 = 3016;
pub const CONTINUE: i32 = 3017;

pub const LANGUAGE: i32 = 4001;
const PROVIDER: i32 = 4002;
const AUTO_SAVE: i32 = 4014;
const ENV_STATUS: i32 = 4022;
const OPEN_FILE: i32 = 4023;
const RELOAD: i32 = 4024;
pub const SAVE: i32 = 4025;

/// 주 창이 받은 것
#[derive(Default)]
struct Received {
    messages: Vec<(u32, usize)>,
    saved: Vec<Settings>,
}

thread_local! {
    static RECEIVED: RefCell<Received> = RefCell::default();
    /// 주 창에 `WM_CHANGE`가 도착했을 때 할 일
    pub static ON_CHANGE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

pub const WM_CHANGE: u32 = WM_APP + 900;

pub fn saved() -> Option<Settings> {
    RECEIVED.with_borrow_mut(|r| r.saved.pop())
}

/// 주 창 대신 메시지를 기록한다.
unsafe extern "system" fn controller(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_APP_SAVE_SETTINGS {
        let request = &mut *(l.0 as *mut SaveSettings);
        RECEIVED.with_borrow_mut(|r| r.saved.push(request.settings.clone()));
        return LRESULT(0);
    }
    // 창이 스스로 막는지 보는 시험이 쓰므로 언제나 허락한다. 주 창의 확인은 leaks.rs가 본다.
    if msg == WM_APP_ASK_TO_SEND {
        (*(l.0 as *mut AskToSend)).permit = Some(Permit::grant());
        return LRESULT(0);
    }
    if msg == WM_CHANGE {
        if let Some(change) = ON_CHANGE.take() {
            change();
        }
        return LRESULT(0);
    }
    if msg == WM_COMMAND || msg > WM_APP {
        RECEIVED.with_borrow_mut(|r| r.messages.push((msg, w.0)));
    }
    DefWindowProcW(hwnd, msg, w, l)
}

pub fn received() -> Vec<(u32, usize)> {
    RECEIVED.with_borrow_mut(|r| std::mem::take(&mut r.messages))
}

#[repr(C)]
struct ActivationContext {
    size: u32,
    flags: u32,
    source: PCWSTR,
    rest: [usize; 5],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateActCtxW(context: *const ActivationContext) -> isize;
    fn ActivateActCtx(context: isize, cookie: *mut usize) -> i32;
}

/// 시험 실행 파일에는 매니페스트가 없다. 앱의 것을 켜서 이 스레드도 같은 공용 컨트롤(6판)을 쓴다.
fn use_app_manifest() {
    static CONTEXT: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    let context = *CONTEXT.get_or_init(|| {
        let path = HSTRING::from(concat!(env!("CARGO_MANIFEST_DIR"), "\\app.manifest"));
        let context = ActivationContext {
            size: std::mem::size_of::<ActivationContext>() as u32,
            flags: 0,
            source: PCWSTR(path.as_ptr()),
            rest: [0; 5],
        };
        unsafe { CreateActCtxW(&context) }
    });
    assert_ne!(context, -1);
    let mut cookie = 0;
    assert_ne!(unsafe { ActivateActCtx(context, &mut cookie) }, 0);
}

/// 이 스레드의 창을 보이지 않는 데스크톱에 만들고 주 창을 준비한다.
pub fn hidden_screen() -> HWND {
    use_app_manifest();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let name = format!("whathis-app-{}-{number}", std::process::id());
    unsafe {
        let desktop = CreateDesktopW(
            &HSTRING::from(name),
            PCWSTR::null(),
            None,
            DESKTOP_CONTROL_FLAGS(0),
            0x1000_0000, // GENERIC_ALL
            None,
        )
        .unwrap();
        SetThreadDesktop(desktop).unwrap();
        let class = HSTRING::from(format!("whathis-app-controller-{number}"));
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(controller),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        });
        CreateWindowExW(
            Default::default(),
            &class,
            w!(""),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    }
}

pub fn pump() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn pump_until(what: &str, done: impl Fn() -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < limit, "{what}");
        pump();
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub fn child(window: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(window, id) }.unwrap()
}

pub fn shown(window: HWND, id: i32) -> String {
    get_window_text(child(window, id)).replace("\r\n", "\n")
}

pub fn press(window: HWND, id: i32) {
    unsafe { SendMessageW(window, WM_COMMAND, WPARAM(id as usize), LPARAM(0)) };
}

pub fn choose(window: HWND, id: i32, index: usize) {
    unsafe {
        SendMessageW(child(window, id), CB_SETCURSEL, WPARAM(index), LPARAM(0));
        let changed = (CBN_SELCHANGE as usize) << 16 | id as usize;
        SendMessageW(window, WM_COMMAND, WPARAM(changed), LPARAM(0));
    }
}

pub fn chosen(window: HWND, id: i32) -> isize {
    unsafe { SendMessageW(child(window, id), CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 }
}

pub fn sync(window: HWND, state: &SyncState) {
    let state = state as *const SyncState as isize;
    unsafe { SendMessageW(window, WM_APP_SYNC_STATE, WPARAM(0), LPARAM(state)) };
}

/// [이 연결로 계속]이 보이는지
pub fn locked(window: HWND) -> bool {
    let style = unsafe { GetWindowLongPtrW(child(window, CONTINUE), GWL_STYLE) };
    style as u32 & WS_VISIBLE.0 != 0
}

/// 바뀐 연결이 보일 때까지 기다렸다가 [이 연결로 계속]을 누른다.
pub fn go_on(window: HWND) {
    pump_until("잠금 안내", || locked(window));
    press(window, CONTINUE);
    pump_until("잠금 풀림", || !locked(window));
}

pub fn alive(window: HWND) -> bool {
    unsafe { IsWindow(window) }.as_bool()
}

pub fn popup(controller: HWND, app: &App) -> HWND {
    let image = CroppedImage {
        width: 40,
        height: 20,
        pixels_bgra: vec![0x7F; 40 * 20 * 4],
        screen_rect: RectI {
            left: 100,
            top: 100,
            right: 140,
            bottom: 120,
        },
    };
    let state = app.state.clone();
    let icon = HICON::default();
    open_analysis_popup(controller, icon, state, image, app.sync_state()).unwrap()
}

/// 저장된 파일 이름의 확장자
fn saved_files(app: &App) -> Vec<String> {
    let Ok(entries) = fs::read_dir(app.state.history_dir()) else {
        return Vec::new();
    };
    let kind = |e: std::io::Result<fs::DirEntry>| {
        let path = e.unwrap().path();
        path.extension().unwrap().to_string_lossy().into_owned()
    };
    let mut kinds: Vec<_> = entries.map(kind).collect();
    kinds.sort();
    kinds
}

#[test]
fn timed_the_popup_shows_answers_and_saves_only_finished_ones() {
    let server = Server::start(|request, stream| {
        let asked = String::from_utf8_lossy(&request.body).into_owned();
        stream_head(stream);
        if asked.contains("실패할 질문") {
            chunk(stream, &text("조각"));
        } else {
            chunk(stream, &text("첫 줄\n"));
            chunk(stream, &text("둘째 줄"));
            chunk(stream, &format!("{}{DONE}", finish("stop")));
        }
        end_chunks(stream);
    });
    let controller = hidden_screen();
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    app.settings.auto_save_history = true;
    let popup = popup(controller, &app);
    let enabled = |id| unsafe { IsWindowEnabled(child(popup, id)) }.as_bool();
    assert_eq!(shown(popup, ENGINE), format!("로컬 LLM ({MODEL}) ▾"));

    // 창을 여는 것만으로는 보내지 않는다.
    std::thread::sleep(Duration::from_millis(200));
    pump();
    assert_eq!(server.connections(), 0);

    set_window_text(child(popup, QUESTION), "실패할 질문");
    press(popup, SUBMIT);
    assert!(!enabled(SUBMIT) && !enabled(ENGINE));
    assert_eq!(shown(popup, RESULT), "분석 중...");
    assert_eq!(shown(popup, QUESTION), "");
    pump_until("실패", || enabled(SUBMIT));
    assert_eq!(
        shown(popup, RESULT),
        "조각\n\n[미완료] 답변이 완성되지 않았습니다. 다시 시도하세요."
    );
    assert_eq!(shown(popup, STATUS), "분석 실패");
    assert!(saved_files(&app).is_empty());

    press(popup, SUBMIT);
    pump_until("답변", || enabled(SUBMIT));
    assert_eq!(shown(popup, RESULT), "첫 줄\n둘째 줄");
    assert!(shown(popup, STATUS).ends_with("자동 저장됨"));
    assert_eq!(saved_files(&app), ["md", "png"]);

    set_window_text(child(popup, QUESTION), "이어서");
    press(popup, SUBMIT);
    pump_until("이어 묻기", || enabled(SUBMIT));
    let turn = |asked: &str| format!("[나] {asked}\n[로컬 LLM ({MODEL})] 첫 줄\n둘째 줄");
    assert_eq!(
        shown(popup, RESULT),
        format!("{}\n\n{}", turn("자동 번역"), turn("이어서"))
    );
    assert_eq!(saved_files(&app), ["md", "png"]);
    assert_eq!(server.requests().len(), 3);

    // 보낸 그림은 선택 영역 그대로다.
    let body: serde_json::Value = serde_json::from_slice(&server.requests()[2].body).unwrap();
    let last = body["messages"].as_array().unwrap().last().unwrap().clone();
    let url = last["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap()
        .to_string();
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD
        .decode(url.strip_prefix("data:image/png;base64,").unwrap())
        .unwrap();
    let decoded = png::Decoder::new(png.as_slice()).read_info().unwrap();
    assert_eq!((decoded.info().width, decoded.info().height), (40, 20));
    unsafe { DestroyWindow(popup) }.unwrap();
}

#[test]
fn timed_a_locked_popup_keeps_the_question_and_sends_nothing() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", ""));
    let controller = hidden_screen();
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    app.settings.approved_destinations.clear();
    let popup = popup(controller, &app);
    assert_eq!(shown(popup, ENGINE), format!("로컬 LLM ({MODEL}) ▾"));
    set_window_text(child(popup, QUESTION), "질문");
    press(popup, SUBMIT);
    // 동의 창이 떠 있는 동안 팝업은 잠긴다. 보내지 않기를 고르면 이유만 보인다.
    assert!(!unsafe { IsWindowEnabled(popup) }.as_bool());
    press(crate::notice::open_windows()[0], crate::notice::NO);
    assert_eq!(shown(popup, RESULT), AppError::NotApproved.text(UiLang::Ko));
    assert_eq!(shown(popup, QUESTION), "질문");
    assert!(unsafe { IsWindowEnabled(child(popup, SUBMIT)) }.as_bool());
    std::thread::sleep(Duration::from_millis(200));
    pump();
    assert_eq!(server.connections(), 0);
    unsafe { DestroyWindow(popup) }.unwrap();
}

/// 답을 기다리는 창을 닫거나 연결을 바꾸면 화면이 바로 풀린다. 늦은 결과는 새 창에 섞이지 않는다.
#[test]
fn timed_closing_or_switching_frees_the_window_at_once() {
    let server = Server::start(|_, stream| {
        stream_head(stream);
        chunk(stream, &text("이전"));
        std::thread::sleep(Duration::from_millis(1200));
        chunk(stream, &format!("{}{DONE}", text("늦음")));
        end_chunks(stream);
    });
    let controller = hidden_screen();
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let mut delays = Vec::new();
    for _ in 0..3 {
        let window = popup(controller, &app);
        press(window, SUBMIT);
        pump_until("조각", || shown(window, RESULT) == "이전");
        let started = Instant::now();
        unsafe { DestroyWindow(window) }.unwrap();
        delays.push(started.elapsed());
        assert!(!alive(window));
    }

    let window = popup(controller, &app);
    press(window, SUBMIT);
    pump_until("조각", || shown(window, RESULT) == "이전");
    let started = Instant::now();
    app.settings.connection = None;
    let off = app.sync_state();
    sync(window, &off);
    delays.push(started.elapsed());
    let expected = format!("이전\n\n[미완료] {}", AppError::Superseded.text(UiLang::Ko));
    assert_eq!(shown(window, RESULT), expected);
    // 다른 단추는 바로 쓸 수 있고, 보내기만 바뀐 연결을 확인할 때까지 잠긴다.
    assert!(unsafe { IsWindowEnabled(child(window, ENGINE)) }.as_bool());
    assert!(!unsafe { IsWindowEnabled(child(window, SUBMIT)) }.as_bool());
    let until = Instant::now() + Duration::from_millis(1800);
    while Instant::now() < until {
        pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(shown(window, RESULT), expected);
    delays.sort();
    assert!(delays[1] < Duration::from_millis(100), "{delays:?}");
    unsafe { DestroyWindow(window) }.unwrap();
}

/// 연결이 거부될 때까지 팝업이 메시지를 계속 처리한다. 제출하는 동안 멈춘 시간도 센다.
#[test]
fn timed_the_popup_keeps_responding_while_a_server_is_unreachable() {
    // 연결된 소켓의 포트는 듣지 않으므로 거부되고, 쥐고 있는 동안 다른 프로그램이 받지 못한다.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let held = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let port = held.local_addr().unwrap().port();
    let controller = hidden_screen();
    let app = App::ready(&format!("http://127.0.0.1:{port}"));
    let window = popup(controller, &app);
    let waiting = || !unsafe { IsWindowEnabled(child(window, SUBMIT)) }.as_bool();
    let (started, mut last, mut longest) = (Instant::now(), Instant::now(), Duration::ZERO);
    press(window, SUBMIT);
    assert!(waiting());
    while waiting() {
        assert!(started.elapsed() < Duration::from_secs(20));
        pump();
        longest = longest.max(last.elapsed());
        last = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
    }
    let refused = AppError::LocalServer.text(UiLang::Ko);
    assert_eq!(shown(window, RESULT), refused);
    println!("관찰 가장 긴 멈춤 {longest:.0?}");
    assert!(longest < Duration::from_millis(400), "{longest:?}");
    unsafe { DestroyWindow(window) }.unwrap();
}

#[test]
fn timed_the_settings_window_keeps_drafts_and_everything_it_does_not_show() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", ""));
    let controller = hidden_screen();
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    app.settings.right_click_hold_ms = 2500;
    app.settings.custom_qa_prompt = Some("내 지시".into());
    let before = app.settings.clone();
    let with = |settings: &Settings| SyncState::read(settings, app.connections.as_ref(), &app.state);
    let open = |settings: &Settings| {
        let icon = HICON::default();
        open_settings_window(controller, icon, app.state.clone(), with(settings)).unwrap()
    };
    let saved = || RECEIVED.with_borrow_mut(|r| r.saved.pop());

    // 아무것도 바꾸지 않고 저장하면 그대로다.
    let window = open(&before);
    assert_eq!(chosen(window, PROVIDER), 0);
    assert!(shown(window, ENV_STATUS).contains(MODEL));
    press(window, SAVE);
    assert_eq!(saved(), Some(before.clone()));
    assert!(!alive(window));

    // 고르는 동안에는 주 창에 알리지 않는다. 저장해야 확정된다.
    let mut unset = before.clone();
    unset.connection = None;
    let window = open(&unset);
    assert_eq!(chosen(window, PROVIDER), -1);
    choose(window, LANGUAGE, 1);
    press(window, AUTO_SAVE);
    assert_eq!(received(), []);
    // 연결은 고르는 즉시 주 창에 맡긴다. 카드의 다른 칸이 모두 고른 연결의 것이기 때문이다.
    choose(window, PROVIDER, 0);
    assert_eq!(received(), [(WM_APP_CHANGE_CONNECTION, 0)]);
    assert_eq!(get_window_text(window), "Whathis Settings");
    // 다른 곳에서 온 알림이 초안을 지우지 않는다.
    sync(window, &with(&unset));
    assert_eq!((chosen(window, PROVIDER), chosen(window, LANGUAGE)), (-1, 1));
    assert_eq!(
        shown(window, ENV_STATUS),
        AppError::NotSelected.text(UiLang::En)
    );
    press(window, SAVE);
    let mut expected = unset.clone();
    expected.target_language = "영어".into();
    expected.auto_save_history = true;
    assert_eq!(saved(), Some(expected));

    // 연결을 고르지 않았으면 저장해도 고르지 않은 상태다.
    let window = open(&unset);
    press(window, SAVE);
    assert_eq!(saved(), Some(unset.clone()));

    // 파일 명령은 트레이와 같은 번호로 주 창에 맡긴다.
    let window = open(&unset);
    press(window, OPEN_FILE);
    press(window, RELOAD);
    pump();
    assert_eq!(
        received(),
        [(WM_COMMAND, IDM_OPEN_FILE), (WM_COMMAND, IDM_RELOAD)]
    );
    unsafe { DestroyWindow(window) }.unwrap();
    assert_eq!(saved(), None);
    assert_eq!(server.connections(), 0);
    assert_eq!(
        load_settings(&app.state).unwrap().settings,
        Settings::default()
    );
}
