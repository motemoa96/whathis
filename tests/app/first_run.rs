//! 첫 실행 안내, 화면 취득의 범위, 트레이·설정·팝업의 일치, 파일 명령

use crate::app::{
    accept_first_notice, create_controller, first_run_language, pump_one, start_first_run,
};
use crate::config::LANGUAGE_OPTIONS;
use crate::connection_ui as card;
use crate::desk::*;
use crate::foundation::config::{load_settings, Loaded, Warning};
use crate::foundation::error::AppError;
use crate::i18n::ui_strings;
use crate::input::{HOLDING, HOTKEY_ID, TAKEN};
use crate::language;
use crate::notice;
use crate::screens::*;
use crate::tray::*;
use crate::win_util::*;
use crate::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::os::windows::fs::OpenOptionsExt;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, SetFocus, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    static ACTION: Cell<Option<fn(HWND)>> = const { Cell::new(None) };
    static STEPS: RefCell<VecDeque<Step>> = const { RefCell::new(VecDeque::new()) };
}

/// 첫 실행에서 사용자가 차례로 하는 일. 그 창이 열려 있을 때만 한다.
pub enum Step {
    Language(Box<dyn FnOnce(HWND)>),
    Notice(Box<dyn FnOnce(HWND)>),
}

pub fn language_window() -> Option<HWND> {
    windows_of("WhathisLanguageWindowClass").pop()
}

pub fn pick(lang: UiLang) -> Step {
    Step::Language(Box::new(move |window| {
        press(window, language::FIRST + lang.index() as i32)
    }))
}

/// 첫 실행 전체를 지난다. 다음 할 일의 창이 아니라 다른 창이 열려 있으면 실패한다.
pub fn first_run(app: &mut App, steps: Vec<Step>) -> bool {
    unsafe extern "system" fn act(_: HWND, _: u32, _: usize, _: u32) {
        let (asked, told) = (language_window(), notice::open_windows().pop());
        let Some(window) = asked.or(told) else {
            return;
        };
        match STEPS.with_borrow_mut(VecDeque::pop_front) {
            Some(Step::Language(act)) if asked.is_some() && told.is_none() => act(window),
            Some(Step::Notice(act)) if asked.is_none() => act(window),
            None => {}
            Some(_) => {
                // 시험이 멈추지 않게 끝낸다. 할 일이 남아 아래에서 실패한다.
                STEPS.with_borrow_mut(|all| all.push_back(Step::Notice(Box::new(|_| {}))));
                PostQuitMessage(0);
            }
        }
    }
    STEPS.set(steps.into());
    let timer = unsafe { SetTimer(None, 0, 20, Some(act)) };
    let done = start_first_run(HICON::default(), &mut app.settings, &app.state);
    let _ = unsafe { KillTimer(None, timer) };
    assert!(STEPS.with_borrow(VecDeque::is_empty), "순서가 다르다");
    assert!(language_window().is_none() && notice::open_windows().is_empty());
    done
}

/// 안내가 스스로 메시지를 처리하는 동안 사용자가 할 일을 한다.
pub fn first_notice(app: &mut App, action: fn(HWND)) -> bool {
    unsafe extern "system" fn act(_: HWND, _: u32, timer: usize, _: u32) {
        if let Some(window) = notice::open_windows().first() {
            if let Some(action) = ACTION.take() {
                let _ = KillTimer(None, timer);
                action(*window);
            }
        }
    }
    ACTION.set(Some(action));
    unsafe { SetTimer(None, 0, 10, Some(act)) };
    accept_first_notice(HICON::default(), &mut app.settings, &app.state)
}

fn post(window: HWND, msg: u32, key: u16) {
    unsafe { PostMessageW(window, msg, WPARAM(key as usize), LPARAM(0)) }.unwrap();
}

#[test]
fn only_the_accept_button_accepts_the_first_notice() {
    hide();
    let refusals: [fn(HWND); 3] = [
        |window| press(window, notice::NO),
        |window| post(window, WM_CLOSE, 0),
        // 초점이 없는 Enter는 아무 일도 하지 않고 뒤의 Esc가 닫는다.
        |window| {
            assert_eq!(unsafe { GetFocus() }, window);
            post(window, WM_KEYDOWN, VK_RETURN.0);
            post(window, WM_KEYDOWN, VK_ESCAPE.0);
        },
    ];
    for refuse in refusals {
        let mut app = App::fresh();
        assert!(!first_notice(&mut app, refuse));
        assert_eq!(app.settings, Settings::default());
        assert_eq!(fs::read_dir(app.state.path_of("")).unwrap().count(), 1);
        assert!(notice::open_windows().is_empty());
    }

    let mut app = App::fresh();
    assert!(first_notice(&mut app, |window| press(window, notice::YES)));
    assert_eq!(app.settings.notice_version, Some(NOTICE_VERSION));
    let saved = load_settings(&app.state).unwrap().settings;
    assert_eq!(saved, app.settings);
    assert!(!app.state.path_of(LOCAL_FILE).exists());
    // 이미 수락했으면 다시 묻지 않는다.
    let icon = HICON::default();
    assert!(accept_first_notice(icon, &mut app.settings, &app.state));

    // 저장하지 못하면 알리고 이번에만 쓴다. 다음에는 다시 묻는다.
    let mut app = App::fresh();
    fs::create_dir(app.state.path_of("settings.json")).unwrap();
    assert!(first_notice(&mut app, |window| press(window, notice::YES)));
    assert!(app.settings.notice().is_some());
    assert_eq!(messages().len(), 1);
    fs::remove_dir(app.state.path_of("settings.json")).unwrap();
    assert_eq!(
        load_settings(&app.state).unwrap().settings.notice_version,
        None
    );
}

#[test]
fn quitting_during_the_notice_ends_the_app() {
    hide();
    let mut app = App::fresh();
    assert!(!first_notice(&mut app, |_| unsafe { PostQuitMessage(0) }));
    assert_eq!(app.settings.notice_version, None);
    unsafe { PostQuitMessage(0) };
    assert!(!unsafe { pump_one() });
}

/// 새 사용자 환경에서 안내를 수락하기 전에는 어떤 입력에도 화면, 파일, 통신이 없다.
#[test]
fn nothing_is_captured_read_or_sent_before_the_notice() {
    let server = chat_server("답");
    hide();
    let mut app = App::ready(&url(&server));
    app.settings.notice_version = None;
    fs::remove_file(app.state.path_of(LOCAL_FILE)).unwrap();
    let desk = Desk::from(app);
    HOLDING.set(true);
    for msg in [
        (WM_HOTKEY, HOTKEY_ID as usize),
        (WM_APP_START_CAPTURE, 0),
        (WM_APP_RECAPTURE, 0),
        (WM_APP_RBUTTON_DOWN, 0),
        (WM_TIMER, 101),
        (WM_COMMAND, IDM_CAPTURE),
        (WM_COMMAND, IDM_OPEN_FILE),
        (WM_COMMAND, IDM_OPEN_FOLDER),
        (WM_COMMAND, IDM_RELOAD),
    ] {
        desk.send(msg.0, msg.1);
    }
    let locked = AppError::NoticeNeeded.text(UiLang::Ko);
    assert_eq!(messages(), vec![format!("Whathis: {locked}"); 3]);
    assert!(desk.menu().iter().any(|line| line.label == locked));

    let window = desk.settings();
    assert_eq!(shown(window, card::STATUS), locked);
    write(window, card::ADDRESS, &url(&server));
    press(window, card::LOAD_MODELS);
    pump();
    // 동의까지 눌러도 최초 안내 없이는 나가지 않는다.
    if notice_text().is_some() {
        answer(true);
    }
    press(window, card::APPLY);
    settle();
    assert_eq!((screens_taken(), server.connections()), (0, 0));
    assert!(launched().is_empty());
    assert!(!desk.state.path_of(LOCAL_FILE).exists());
    desk.quit();
}

/// 여러 모니터에 걸친 화면의 네 모서리에서 고른 영역 밖의 점은 서버로 가지 않는다.
#[test]
fn only_the_selected_corner_reaches_the_server() {
    use base64::Engine;
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let (width, height) = (640i32, 360i32);
    for (left, top) in [(0, 0), (600, 0), (0, 340), (600, 340)] {
        // 왼쪽과 위쪽 모니터는 좌표가 음수다.
        fill_screen(-320, -120, width as u32, height as u32, |x, y| {
            let inside = (left..left + 40).contains(&(x as i32));
            if inside && (top..top + 20).contains(&(y as i32)) {
                [x as u8, y as u8, 0x20, 0xFF]
            } else {
                MARK
            }
        });
        desk.select((left, top), (left + 40, top + 20));
        let popup = windows_of("WhathisSpotlightPopupClass")[0];
        let before = server.requests().len();
        assert_eq!(send(popup, ""), "답");
        let requests = server.requests();
        assert_eq!(requests.len(), before + 1);
        let body: serde_json::Value = serde_json::from_slice(&requests[before].body).unwrap();
        let sent = body.to_string();
        let start = sent.find("data:image/png;base64,").unwrap() + 22;
        let end = start + sent[start..].find('"').unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(&sent[start..end])
            .unwrap();
        let mut reader = png::Decoder::new(png.as_slice()).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (40, 20));
        let step = info.color_type.samples();
        for (at, pixel) in pixels[..info.buffer_size()].chunks(step).enumerate() {
            let (x, y) = (left + at as i32 % 40, top + at as i32 / 40);
            assert_eq!(pixel[..3], [0x20, y as u8, x as u8], "{left},{top} {at}");
        }
    }
    desk.quit();
}

#[test]
fn a_cancelled_selection_opens_and_sends_nothing() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let cancels: [fn(HWND); 4] = [
        |overlay| post(overlay, WM_KEYDOWN, VK_ESCAPE.0),
        |overlay| post(overlay, WM_HOTKEY, 9001),
        |overlay| {
            post(overlay, WM_RBUTTONDOWN, 0);
            post(overlay, WM_RBUTTONUP, 0);
        },
        |overlay| unsafe { DestroyWindow(overlay) }.unwrap(),
    ];
    for cancel in cancels {
        desk.send(WM_HOTKEY, HOTKEY_ID as usize);
        // 고르는 동안 다시 눌러도 하나만 뜬다.
        desk.send(WM_HOTKEY, HOTKEY_ID as usize);
        let overlays = windows_of("WhathisOverlayWindowClass");
        assert_eq!(overlays.len(), 1);
        cancel(overlays[0]);
        pump();
        assert!(!alive(overlays[0]));
        assert!(windows_of("WhathisSpotlightPopupClass").is_empty());
    }
    assert_eq!((screens_taken(), server.connections()), (4, 0));

    // 우클릭은 누르고 있을 때만, 켜 두었을 때만 시작한다.
    HOLDING.set(false);
    desk.send(WM_TIMER, 101);
    assert_eq!(screens_taken(), 4);
    HOLDING.set(true);
    desk.send(WM_TIMER, 101);
    assert_eq!(screens_taken(), 5);
    desk.quit();
}

/// 트레이, 설정, 팝업이 같은 이름·대상·준비 상태를 보인다.
fn agree(desk: &Desk, popup: HWND, window: HWND, expected: Result<(&str, &str), String>) {
    let menu = desk.menu();
    let status = shown(window, card::STATUS);
    // 보낼 수 있으면 트레이에는 연결만 보인다.
    let grayed = menu.iter().filter(|l| !l.enabled && !l.label.is_empty());
    let grayed: Vec<_> = grayed.map(|l| &l.label).collect();
    assert_eq!(grayed, Vec::from_iter(expected.is_err().then_some(&status)));
    let provider = IDM_PROVIDER_BASE as u32;
    let line = menu.iter().find(|l| l.id == provider).unwrap();
    let combo = dropdown(window, card::PROVIDER);
    let name = line.label.split("  ·  ").next().unwrap();
    assert_eq!(combo, [name]);
    assert_eq!(chosen(window, card::PROVIDER) == 0, line.checked);
    match expected {
        Ok((address, model)) => {
            let name = format!("로컬 LLM ({model})");
            assert_eq!((&line.label, line.checked), (&name, true));
            assert_eq!(shown(popup, ENGINE), format!("{name} ▾"));
            for text in [status, shown(popup, TARGET)] {
                assert!(text.contains(&format!("{address}/v1")), "{text}");
                assert!(text.contains(model), "{text}");
            }
        }
        Err(reason) => {
            assert_eq!(status, reason);
            assert_eq!(shown(popup, TARGET), reason);
            assert_eq!(shown(popup, ENGINE), "연결 설정 ▾");
            assert_eq!(name, "로컬 LLM");
        }
    }
}

#[test]
fn the_three_places_always_agree() {
    let server = chat_server("답");
    let address = url(&server);
    let ko = |error: AppError| Err(error.text(UiLang::Ko));
    let desk = Desk::ready(&address);
    let (popup, window) = (desk.capture(), desk.settings());
    agree(&desk, popup, window, Ok((&address, MODEL)));

    // 주소를 고치다가 버려도 확정된 상태는 그대로다.
    write(window, card::ADDRESS, "http://127.0.0.1:9");
    agree(&desk, popup, window, Ok((&address, MODEL)));
    post(window, WM_CLOSE, 0);
    pump();
    assert_eq!(notice_text().unwrap(), ui_strings(UiLang::Ko).discard_body);
    answer(false);
    assert!(alive(window));
    post(window, WM_CLOSE, 0);
    pump();
    answer(true);
    assert!(!alive(window));
    let window = desk.settings();
    assert_eq!(shown(window, card::ADDRESS), address);
    agree(&desk, popup, window, Ok((&address, MODEL)));

    // 모델 교체는 이어서 쓸 수 있고, 모델이 비면 세 곳이 함께 막힌다.
    assert_eq!(
        apply(window, &address, "다른 모델"),
        "연결 파일에 저장하고 적용했습니다."
    );
    agree(&desk, popup, window, Ok((&address, "다른 모델")));
    apply(window, &address, "");
    agree(&desk, popup, window, ko(AppError::AddressOrModel));
    apply(window, "", MODEL);
    agree(&desk, popup, window, ko(AppError::AddressOrModel));
    apply(window, &address, MODEL);
    agree(&desk, popup, window, Ok((&address, MODEL)));

    // 빈 키는 저장되지 않고, 저장한 키가 사라지면 세 곳이 함께 막힌다.
    press(window, card::SAVE_KEY);
    assert_eq!(
        shown(window, card::MESSAGE),
        AppError::KeyEmpty.text(UiLang::Ko)
    );
    agree(&desk, popup, window, Ok((&address, MODEL)));
    write(window, card::KEY, FAKE_KEY);
    press(window, card::SAVE_KEY);
    assert_eq!(shown(window, card::KEY), "");
    assert_eq!(shown(window, card::KEY_STATE), "● 저장된 키 사용 중");
    agree(&desk, popup, window, Ok((&address, MODEL)));
    let bytes = fs::read(desk.state.path_of("credentials.bin")).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(FAKE_KEY));
    fs::remove_file(desk.state.path_of("credentials.bin")).unwrap();
    desk.tray(IDM_RELOAD);
    agree(&desk, popup, window, ko(AppError::KeyUnusable));
    press(window, card::DELETE_KEY);
    assert_eq!(shown(window, card::KEY_STATE), "저장된 키 없음");
    agree(&desk, popup, window, Ok((&address, MODEL)));

    // 저장에 실패하면 이전 값을 계속 쓴다.
    messages();
    let locked = hold(&desk, "settings.json");
    desk.send(WM_APP_LANGUAGE_CHANGED, 1);
    assert_eq!(messages().len(), 1);
    assert_eq!(shown(popup, ENGINE), format!("로컬 LLM ({MODEL}) ▾"));
    drop(locked);
    agree(&desk, popup, window, Ok((&address, MODEL)));

    // 없는 메뉴 번호는 아무 일도 하지 않는다.
    let before = (desk.saved(), desk.file());
    for id in [0, 2000, 2002, 2003, 2010, 2099, 2101, 2102, 9999, 0xFFFF] {
        desk.tray(id);
    }
    desk.send(WM_APP_PROVIDER_CHANGED, 1);
    desk.send(WM_APP_PROVIDER_CHANGED, 77);
    desk.send(WM_APP_LANGUAGE_CHANGED, 77);
    assert_eq!(before, (desk.saved(), desk.file()));
    assert!(messages().is_empty() && launched().is_empty());
    assert_eq!(screens_taken(), 1);
    agree(&desk, popup, window, Ok((&address, MODEL)));

    // 다시 열어도 같다.
    let desk = desk.restart();
    let (popup, window) = (desk.capture(), desk.settings());
    agree(&desk, popup, window, Ok((&address, MODEL)));
    desk.quit();
    assert_eq!(server.connections(), 0);
}

/// 다른 프로그램이 파일을 혼자 쓰고 있다.
pub fn hold(desk: &Desk, name: &str) -> fs::File {
    let mut options = fs::OpenOptions::new();
    let path = desk.state.path_of(name);
    options.read(true).share_mode(0).open(path).unwrap()
}

#[test]
fn an_unselected_connection_leads_to_the_settings() {
    let mut app = App::ready("http://127.0.0.1:9");
    app.settings.connection = None;
    let desk = Desk::from(app);
    let (popup, window) = (desk.capture(), desk.settings());
    let unset = AppError::NotSelected.text(UiLang::Ko);
    agree(&desk, popup, window, Err(unset));
    unsafe { DestroyWindow(window) }.unwrap();
    // 고르면 바로 저장되고, 채울 것이 없으므로 설정은 열리지 않는다.
    desk.tray(IDM_PROVIDER_BASE);
    assert_eq!(desk.saved().connection.as_deref(), Some(LOCAL));
    assert!(settings_window().is_none());
    desk.edit_local("", "");
    desk.tray(IDM_RELOAD);
    desk.tray(IDM_PROVIDER_BASE);
    let window = settings_window().unwrap();
    let missing = AppError::AddressOrModel.text(UiLang::Ko);
    agree(&desk, popup, window, Err(missing));
    desk.quit();
}

/// 설정 창의 파일 열기·폴더 열기·다시 불러오기를 파일이 있을 때와 없을 때 모두 해 본다.
#[test]
fn the_file_buttons_open_and_reload_the_chosen_connection() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    let path = desk.state.path_of(LOCAL_FILE);
    assert_eq!(shown(window, card::FILE_PATH), path.display().to_string());
    let command = |button: i32| {
        press(window, button);
        pump();
    };
    let folder = path.parent().unwrap();
    for exists in [true, false] {
        for (button, program, target) in [
            (card::OPEN_FILE, "\\notepad.exe", path.as_path()),
            (card::OPEN_FOLDER, "\\explorer.exe", folder),
        ] {
            if !exists {
                fs::remove_file(&path).unwrap();
            }
            command(button);
            let opened = launched();
            // 지워진 파일은 편집기로 열지 않고 알린다. 새로 만들지도 않는다.
            if !exists && button == card::OPEN_FILE {
                assert!(opened.is_empty());
                assert!(messages().concat().contains("지웠습니다"));
            } else {
                assert_eq!(opened.len(), 1);
                assert!(opened[0].0.to_lowercase().ends_with(program));
                assert_eq!(opened[0].1, format!("\"{}\"", target.display()));
                assert!(messages().is_empty());
            }
            assert_eq!(path.exists(), exists);
            desk.edit_local(&url(&server), MODEL);
        }
        if !exists {
            fs::remove_file(&path).unwrap();
        }
        command(card::RELOAD);
        assert_eq!(messages().len(), 1);
        let (model, items) = if exists { (MODEL, 1) } else { ("", 0) };
        assert_eq!(shown(window, card::MODEL), model);
        assert_eq!(dropdown(window, card::PROVIDER).len(), items);
        assert_eq!(path.exists(), exists);
    }
    assert_eq!((screens_taken(), server.connections()), (0, 0));
    desk.quit();
}

/// 설정 창과 편집기가 같은 값을 읽고 쓴다. 초안과 충돌은 확정된 값을 바꾸지 않는다.
#[test]
fn the_window_and_an_editor_round_trip_the_same_values() {
    let server = chat_server("답");
    let mut app = App::fresh();
    app.settings.notice_version = Some(NOTICE_VERSION);
    let desk = Desk::from(app);
    let window = desk.settings();
    // 처음에는 이 PC의 서버 하나가 있고 골라져 있다.
    let first = server_file("http://127.0.0.1:11434/v1", "");
    assert_eq!(desk.file(), first);
    assert_eq!(desk.saved().connection.as_deref(), Some(LOCAL));

    // 창에서 저장한 값은 고친 항목만 바뀌어 파일에 적힌다.
    let model = "vendor/모델 이름#1";
    apply(window, &url(&server), model);
    assert_eq!(desk.file(), server_file(&url(&server), model));
    let notice = desk.saved().notice().unwrap();
    let (read, _) = Connections::start(&desk.state, &notice, NAME);
    let read = read.get(LOCAL).unwrap().usable().unwrap();
    assert_eq!((read.address(), &*read.model), (&*url(&server), model));

    // 편집기로 바꾼 값은 다시 불러올 때까지 적용되지 않는다.
    desk.edit_local("http://127.0.0.1:9/v1", "편집기 모델");
    assert_eq!(shown(window, card::MODEL), model);
    desk.tray(IDM_RELOAD);
    assert_eq!(shown(window, card::ADDRESS), "http://127.0.0.1:9/v1");
    assert_eq!(shown(window, card::MODEL), "편집기 모델");

    // 다시 불러오기는 초안을 버릴지 먼저 묻는다.
    write(window, card::MODEL, "초안");
    press(window, card::RELOAD);
    pump();
    answer(false);
    assert_eq!(shown(window, card::MODEL), "초안");
    press(window, card::RELOAD);
    pump();
    answer(true);
    assert_eq!(shown(window, card::MODEL), "편집기 모델");

    // 읽은 뒤 편집기가 바꾼 파일은 덮지 않는다.
    desk.edit_local("http://127.0.0.1:9/v1", "충돌");
    let changed = apply(window, &url(&server), "내 값");
    assert!(desk.file().contains("충돌"), "{changed}");
    assert_eq!(shown(window, card::STATUS), changed);
    assert_eq!(shown(window, card::MODEL), "내 값");
    press(window, card::RELOAD);
    pump();
    answer(true);
    assert_eq!(shown(window, card::MODEL), "충돌");

    let desk = desk.restart();
    let window = desk.settings();
    assert_eq!(shown(window, card::MODEL), "충돌");
    assert_eq!((screens_taken(), server.connections()), (0, 0));
    desk.quit();
}

#[test]
fn a_taken_hotkey_is_reported_and_the_rest_keeps_working() {
    let desk = Desk::ready("http://127.0.0.1:9");
    TAKEN.set(true);
    press(desk.settings(), SAVE);
    let warned = messages();
    assert_eq!(warned.len(), 1);
    assert!(warned[0].contains("Ctrl+Shift+Q"), "{warned:?}");
    TAKEN.set(false);
    press(desk.settings(), SAVE);
    assert!(messages().is_empty());
    desk.quit();
}

#[test]
fn a_first_run_starts_in_the_windows_language_only_when_nothing_was_saved() {
    let start = |settings: Settings, warnings: Vec<Warning>| {
        let mut loaded = Loaded {
            settings,
            warnings,
            needs_setup: true,
        };
        first_run_language(&mut loaded);
        UiLang::from_setting(&loaded.settings.target_language)
    };
    assert_eq!(start(Settings::default(), Vec::new()), UiLang::system());
    let default = UiLang::from_setting(&Settings::default().target_language);
    let damaged = vec![Warning("target_language")];
    assert_eq!(start(Settings::default(), damaged), default);
    let accepted = Settings {
        notice_version: Some(NOTICE_VERSION),
        ..Settings::default()
    };
    assert_eq!(start(accepted, Vec::new()), default);
}

#[test]
fn a_failed_window_does_not_leak_the_app() {
    // 데스크톱이 없는 스레드에서도 주 창은 만들어진다. 이 시험은 닫을 때 상태까지 지우는지 본다.
    hide();
    let app = App::ready("http://127.0.0.1:9");
    let icon = HICON::default();
    let window = create_controller(icon, app.settings.clone(), app.state.clone()).unwrap();
    assert_eq!(Arc::strong_count(&app.state), 2);
    unsafe { DestroyWindow(window) }.unwrap();
    assert_eq!(Arc::strong_count(&app.state), 1);
}

/// 메뉴는 `&`를 단축 글쇠로 읽는다. 모델 이름은 그대로 보여야 한다.
#[test]
fn an_ampersand_in_a_model_name_is_shown_in_the_menu() {
    // 동의하기 전에는 까닭을 적은 줄에도 모델 이름이 있다.
    let desk = Desk::unapproved("http://127.0.0.1:9/v1");
    desk.edit_local("http://127.0.0.1:9/v1", "vision&chat");
    desk.tray(IDM_RELOAD);
    let shown: Vec<_> = desk
        .menu()
        .into_iter()
        .filter(|line| line.label.contains("vision"))
        .collect();
    assert_eq!(shown.len(), 2);
    assert!(shown.iter().all(|line| line.label.contains("vision&&chat")));
    desk.quit();
}

/// 첫 안내에 아래로 더 있다는 것이 보여야 한다.
#[test]
fn the_long_notice_shows_its_scroll_bar_at_once() {
    let desk = Desk::ready("http://127.0.0.1:9/v1");
    press(desk.settings(), card::PRIVACY);
    pump();
    let window = notice::open_windows()[0];
    let mut bar = SCROLLBARINFO {
        cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32,
        ..Default::default()
    };
    let mut frame = RECT::default();
    unsafe {
        GetScrollBarInfo(child(window, notice::DETAILS), OBJID_VSCROLL, &mut bar).unwrap();
        GetWindowRect(window, &mut frame).unwrap();
    }
    let x = (bar.rcScrollBar.left + bar.rcScrollBar.right) / 2 - frame.left;
    let y = bar.rcScrollBar.bottom - bar.dxyLineButton - 5 - frame.top;
    let (width, _, rgb) = pictures::print(window);
    let at = ((y * width + x) * 3) as usize;
    assert!(rgb[at] > 0x80, "{:?}", &rgb[at..at + 3]);
    answer(true);
    desk.quit();
}

fn accept_in(lang: UiLang) -> Step {
    Step::Notice(Box::new(move |window| {
        let s = ui_strings(lang);
        assert_eq!(get_window_text(window), s.notice_title);
        assert_eq!(shown(window, notice::YES), s.btn_accept);
        press(window, notice::YES);
    }))
}

/// 언어를 고르면 안내와 그 뒤의 화면이 그 언어로 이어지고, 다음 실행부터는 묻지 않는다.
#[test]
fn a_new_user_picks_a_language_before_the_notice() {
    hide();
    for (index, lang) in UiLang::ALL.into_iter().enumerate() {
        let mut app = App::fresh();
        app.settings.target_language = LANGUAGE_OPTIONS[(index + 1) % 4].0.into();
        assert!(first_run(&mut app, vec![pick(lang), accept_in(lang)]));
        let saved = load_settings(&app.state).unwrap().settings;
        assert_eq!(saved, app.settings);
        assert_eq!(saved.target_language, LANGUAGE_OPTIONS[index].0);
        assert_eq!(saved.notice_version, Some(NOTICE_VERSION));
        assert!(first_run(&mut app, Vec::new()));

        let desk = Desk::from(app);
        let popup = desk.capture();
        assert_eq!(shown(popup, SUBMIT), ui_strings(lang).btn_translate);
        // 설정 창의 목록은 어느 화면 언어에서나 각자의 말이다.
        let window = desk.settings();
        let names = ["한국어", "English", "日本語", "中文"];
        assert_eq!(dropdown(window, LANGUAGE), names);
        desk.send(WM_APP_LANGUAGE_CHANGED, (index + 2) % 4);
        assert_eq!(dropdown(window, LANGUAGE), names);
        let list = child(window, LANGUAGE);
        let at = unsafe { SendMessageW(list, CB_GETCURSEL, WPARAM(0), LPARAM(0)) }.0;
        assert_eq!(at as usize, (index + 2) % 4);
        desk.quit();
    }
}

#[test]
fn leaving_the_first_run_saves_nothing_and_asks_again() {
    hide();
    let mut app = App::fresh();
    let untouched = |app: &App| {
        let loaded = load_settings(&app.state).unwrap();
        assert_eq!(
            (loaded.settings, loaded.needs_setup),
            (Settings::default(), true)
        );
        assert_eq!(fs::read_dir(app.state.path_of("")).unwrap().count(), 1);
    };
    let refuse = || Step::Notice(Box::new(|window| press(window, notice::NO)));
    assert!(!first_run(&mut app, vec![pick(UiLang::Ja), refuse()]));
    untouched(&app);
    // 다시 켜면 파일에서 읽으므로 처음부터 묻는다.
    app.settings = load_settings(&app.state).unwrap().settings;
    let leave: [Box<dyn FnOnce(HWND)>; 2] = [
        Box::new(|window| post(window, WM_CLOSE, 0)),
        Box::new(|_| post(unsafe { GetFocus() }, WM_KEYDOWN, VK_ESCAPE.0)),
    ];
    for leave in leave {
        assert!(!first_run(&mut app, vec![Step::Language(leave)]));
        assert_eq!(app.settings, Settings::default());
        untouched(&app);
    }
    let quit = Step::Language(Box::new(|_| unsafe { PostQuitMessage(0) }));
    assert!(!first_run(&mut app, vec![quit]));
    untouched(&app);
    assert!(first_run(
        &mut app,
        vec![pick(UiLang::Zh), accept_in(UiLang::Zh)]
    ));
}

/// 이미 쓰던 사용자에게는 묻지 않는다. 안내가 바뀌었으면 쓰던 언어로 안내만 다시 보인다.
#[test]
fn people_who_finished_a_notice_are_not_asked_for_a_language() {
    hide();
    let mut app = App::fresh();
    app.settings.target_language = "일본어".into();
    app.settings.notice_version = Some(NOTICE_VERSION);
    let before = app.settings.clone();
    assert!(first_run(&mut app, Vec::new()));
    assert_eq!(app.settings, before);
    app.settings.notice_version = Some(NOTICE_VERSION - 1);
    assert!(first_run(&mut app, vec![accept_in(UiLang::Ja)]));
    assert_eq!(app.settings, before);
}

/// 마우스 없이 고른다. 미리 골라 둔 언어에 초점이 있고 화살표와 Tab으로 움직인다.
#[test]
fn a_language_can_be_picked_with_the_keyboard_alone() {
    hide();
    let keys = [
        (vec![VK_RETURN], UiLang::En),
        (vec![VK_SPACE], UiLang::En),
        (vec![VK_DOWN, VK_RETURN], UiLang::Ja),
        (vec![VK_UP, VK_RETURN], UiLang::Ko),
        (vec![VK_DOWN, VK_DOWN, VK_SPACE], UiLang::Zh),
        // 끝에서 더 눌러도 단추를 벗어나지 않는다.
        (vec![VK_UP, VK_UP, VK_RETURN], UiLang::Ko),
        (vec![VK_TAB, VK_TAB, VK_RETURN], UiLang::Zh),
        (vec![VK_TAB, VK_TAB, VK_TAB, VK_RETURN], UiLang::Ko),
    ];
    for (keys, expected) in keys {
        let mut app = App::fresh();
        app.settings.target_language = "영어".into();
        let mut steps = vec![Step::Language(Box::new(|window| unsafe {
            assert_eq!(GetDlgCtrlID(GetFocus()), language::FIRST + 1);
            // 다른 창에 갔다 돌아와도 초점이 단추로 돌아온다.
            let _ = SetFocus(window);
            assert_eq!(GetDlgCtrlID(GetFocus()), language::FIRST + 1);
        }))];
        for key in keys {
            steps.push(Step::Language(Box::new(move |_| {
                let focus = unsafe { GetFocus() };
                post(focus, WM_KEYDOWN, key.0);
                post(focus, WM_KEYUP, key.0);
            })));
        }
        steps.push(accept_in(expected));
        assert!(first_run(&mut app, steps), "{expected:?}");
        assert_eq!(
            UiLang::from_setting(&app.settings.target_language),
            expected
        );
    }
}
