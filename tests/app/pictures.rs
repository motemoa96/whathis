//! 화면 그림을 파일로 남긴다. 평소에는 건너뛴다. 저장할 폴더를 `WHATHIS_PICTURES`에 넣어 돌린다.
//! 보이지 않는 데스크톱의 창을 그 창에게 그리게 하므로 실제 화면은 찍지 않는다.

use crate::app::{accept_first_notice, start_first_run};
use crate::config::LANGUAGE_OPTIONS;
use crate::connection_ui as card;
use crate::desk::*;
use crate::fake_cli::fake_app;
use crate::first_run::language_window;
use crate::foundation::state::FAULTS;
use crate::llm::SyncState;
use crate::notice;
use crate::removal::hold_readable;
use crate::screens::*;
use crate::tray::{build_tray_menu, IDM_RELOAD};
use crate::win_util::*;
use crate::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use windows::core::HSTRING;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{GetComboBoxInfo, COMBOBOXINFO};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(window: HWND, dc: HDC, flags: u32) -> BOOL;
}

const ANSWERS: [&str; 4] = [
    "도서관은 오늘 여섯 시에 닫습니다. 책을 반납해 주세요.",
    "The library closes at six today. Please return your books.",
    "図書館は今日6時に閉まります。本を返却してください。",
    "图书馆今天六点关门。请归还您的书。",
];

const LANGUAGE_BUTTON: i32 = 3006;

thread_local! {
    static NAME: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
    static LANGUAGE_NAME: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
    static SAVED: Cell<bool> = const { Cell::new(false) };
}

/// 글에 든 시험 폴더를 사용자 이름이 없는 경로로 바꾼다.
fn hide_folder(window: HWND, folder: &str) {
    unsafe extern "system" fn clean(control: HWND, folder: LPARAM) -> BOOL {
        let folder = &*(folder.0 as *const String);
        let text = get_window_text(control);
        if text.contains(folder.as_str()) {
            set_window_text(control, &text.replace(folder.as_str(), r"C:\Temp\whathis"));
        }
        let text = get_window_text(control);
        assert!(!text.contains(r"\Users\"), "{text}");
        true.into()
    }
    let folder = LPARAM(&folder.to_string() as *const String as isize);
    let _ = unsafe { EnumChildWindows(window, Some(clean), folder) };
}

/// 창을 그린 그림의 너비, 높이, RGB
pub fn print(window: HWND) -> (i32, i32, Vec<u8>) {
    let mut area = RECT::default();
    unsafe { GetWindowRect(window, &mut area) }.unwrap();
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let rgb: Vec<u8> = unsafe {
        let dc = CreateCompatibleDC(None);
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, bitmap);
        assert!(PrintWindow(window, dc, 0).as_bool());
        let _ = GdiFlush();
        let count = (width * height) as usize;
        let pixels = std::slice::from_raw_parts(bits as *const [u8; 4], count);
        let rgb = pixels.iter().flat_map(|&[b, g, r, _]| [r, g, b]).collect();
        SelectObject(dc, old);
        let _ = (DeleteObject(bitmap), DeleteDC(dc));
        rgb
    };
    (width, height, rgb)
}

pub fn save(window: HWND, path: &std::path::Path) {
    let (width, height, rgb) = print(window);
    let file = fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&rgb).unwrap();
}

/// 안내나 메뉴는 스스로 메시지를 처리하므로 타이머로 찍고 닫는다.
unsafe extern "system" fn shoot_first_notice(_: HWND, _: u32, timer: usize, _: u32) {
    if let Some(window) = notice::open_windows().first() {
        let _ = KillTimer(None, timer);
        NAME.with_borrow(|path| {
            save(*window, path);
            // 한 쪽씩 끝까지 내린다.
            let details = child(*window, notice::DETAILS);
            let first = || SendMessageW(details, 0x00CE, WPARAM(0), LPARAM(0)).0;
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            for page in 2.. {
                let before = first();
                SendMessageW(
                    details,
                    WM_VSCROLL,
                    WPARAM(SB_PAGEDOWN.0 as usize),
                    LPARAM(0),
                );
                if first() == before {
                    break;
                }
                let name = name.replacen("notice", &format!("notice-page{page}"), 1);
                save(*window, &path.with_file_name(name));
            }
        });
        press(*window, notice::YES);
    }
}

/// 미리 골라 둔 언어를 Enter로 고른다.
unsafe extern "system" fn shoot_language(_: HWND, _: u32, timer: usize, _: u32) {
    if let Some(window) = language_window() {
        let _ = KillTimer(None, timer);
        LANGUAGE_NAME.with_borrow(|path| save(window, path));
        let button = GetFocus();
        PostMessageW(button, WM_KEYDOWN, WPARAM(VK_RETURN.0 as usize), LPARAM(0)).unwrap();
    }
}

unsafe extern "system" fn shoot_menu(_: HWND, _: u32, timer: usize, _: u32) {
    let _ = KillTimer(None, timer);
    if let Some(window) = windows_of("#32768").first() {
        NAME.with_borrow(|path| save(*window, path));
        SAVED.set(true);
    }
    let _ = EndMenu();
}

fn take_pictures(percent: u32) {
    let folder = PathBuf::from(std::env::var("WHATHIS_PICTURES").expect("WHATHIS_PICTURES"));
    fs::create_dir_all(&folder).unwrap();
    hide();
    TEST_DPI.set(Some(96 * percent / 100));
    for (index, code) in ["ko", "en", "ja", "zh"].into_iter().enumerate() {
        let name = |screen: &str| folder.join(format!("{screen}_{code}_{percent}.png"));
        let server = chat_server(ANSWERS[index]);

        let mut app = App::ready(&url(&server));
        app.settings.notice_version = None;
        app.settings.approved_destinations.clear();
        app.settings.target_language = LANGUAGE_OPTIONS[index].0.into();
        NAME.set(name("1-first-notice"));
        unsafe { SetTimer(None, 0, 400, Some(shoot_first_notice)) };
        LANGUAGE_NAME.set(name("0-language"));
        unsafe { SetTimer(None, 0, 300, Some(shoot_language)) };
        let icon = HICON::default();
        assert!(start_first_run(icon, &mut app.settings, &app.state));

        if percent == 100 {
            // 자동 저장을 켜 둔 채 고지가 바뀌어 다시 뜬 안내
            app.settings.notice_version = None;
            app.settings.auto_save_history = true;
            NAME.set(name("1-first-notice-autosave"));
            unsafe { SetTimer(None, 0, 400, Some(shoot_first_notice)) };
            assert!(accept_first_notice(icon, &mut app.settings, &app.state));
            app.settings.auto_save_history = false;
            long_answer(&name("4-popup-long-answer"), index);
        }

        let desk = Desk::from(app);
        let hidden = desk.folder.0.to_string_lossy().into_owned();
        let shoot = |window: HWND, screen: &str| {
            pump();
            hide_folder(window, &hidden);
            save(window, &name(screen));
        };
        let popup = desk.capture();
        shoot(popup, "3-popup-empty");
        press(popup, SUBMIT);
        shoot(notice::open_windows()[0], "2-consent");
        answer(true);
        pump_until("답", || enabled(popup, SUBMIT));
        shoot(popup, "4-popup-answer");

        let window = desk.settings();
        shoot(window, "6-settings-empty-list");
        press(window, card::LOAD_MODELS);
        pump_until("목록", || enabled(window, card::LOAD_MODELS));
        shoot(window, "6-settings");
        // 목록만 따로 찍는다. 펼친 목록은 다른 창이다.
        let combo = child(window, LANGUAGE);
        let mut info = COMBOBOXINFO {
            cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            SendMessageW(combo, CB_SHOWDROPDOWN, WPARAM(1), LPARAM(0));
            GetComboBoxInfo(combo, &mut info).unwrap();
            pump();
            save(info.hwndList, &name("6-settings-languages"));
            SendMessageW(combo, CB_SHOWDROPDOWN, WPARAM(0), LPARAM(0));
        }
        NAME.set(name("4-popup-languages"));
        SAVED.set(false);
        unsafe { SetTimer(None, 0, 300, Some(shoot_menu)) };
        press(popup, LANGUAGE_BUTTON);
        assert!(SAVED.get());

        if percent == 100 {
            menu(&desk, name("7-tray-menu"));
        }
        // 창이 열린 동안 주소가 바뀌면 잠긴다.
        desk.edit_local("http://127.0.0.1:1234/v1", "example-vision-model");
        desk.tray(IDM_RELOAD);
        pump_until("잠금", || !shown(popup, LOCK_TARGET).is_empty());
        shoot(popup, "5-popup-locked");
        desk.quit();
        command_pictures(&name, index);
    }
}

/// 명령 연결의 설정과 실행 동의. 가상의 도구이고 동의하지 않으므로 실행하지 않는다.
fn command_pictures(name: &dyn Fn(&str) -> PathBuf, index: usize) {
    let (app, log) = fake_app("pieces", |file| {
        file["name"] = json!("Acme");
        file["program"] = json!("curl");
        file["args"] = json!(["ask", "--no-tools", "--model", "{model}", "--image", "{image_path}"]);
        file["model"] = json!("small");
        file["models"]["args"] = json!(["models", "--json"]);
        file["login"] = json!(["login"]);
        file["status"] = json!(["login", "status"]);
    });
    let desk = Desk::from(app);
    desk.send(WM_APP_LANGUAGE_CHANGED, index);
    let hidden = desk.folder.0.to_string_lossy().into_owned();
    let window = desk.settings();
    press(window, card::TEST);
    pump();
    save(notice::open_windows()[0], &name("8-command-consent"));
    answer(false);
    write(window, card::MESSAGE, "");
    pump();
    hide_folder(window, &hidden);
    save(window, &name("8-command-settings"));
    assert_eq!(log.count(), 0);
    desk.quit();
}

/// 지우거나 저장하다 실패했을 때의 안내
fn failure_pictures(percent: u32) {
    let folder = PathBuf::from(std::env::var("WHATHIS_PICTURES").expect("WHATHIS_PICTURES"));
    fs::create_dir_all(&folder).unwrap();
    hide();
    TEST_DPI.set(Some(96 * percent / 100));
    for (index, code) in ["ko", "en", "ja", "zh"].into_iter().enumerate() {
        let name = |screen: &str| folder.join(format!("{screen}_{code}_{percent}.png"));
        // (그림, 키가 있는지, 읽을 수만 있는 파일, 누를 단추)
        for (screen, key, busy, button) in [
            ("a1-remove-key-file-broken", true, "", card::REMOVE),
            ("a2-reset-keys", true, "", card::DELETE_KEY),
            ("a3-remove-model-has-key", true, LOCAL, card::REMOVE),
            ("b1-remove-key-file-busy", true, "credentials.bin", card::REMOVE),
            ("b2-remove-settings-busy", true, "settings.json", card::REMOVE),
            ("b3-remove-models-busy", true, "models.json", card::REMOVE),
            ("b4-remove-models-busy-no-key", false, "models.json", card::REMOVE),
            ("b5-remove-connection-busy", true, LOCAL_FILE, card::REMOVE),
            ("b6-remove-connection-busy-no-key", false, LOCAL_FILE, card::REMOVE),
            ("b7-remove-selection-not-saved", false, "settings.json", card::REMOVE),
            ("c1-delete-key-settings-busy", true, "settings.json", card::DELETE_KEY),
            ("c2-delete-key-models-busy", true, "models.json", card::DELETE_KEY),
            ("c3-refresh-models-busy", false, "models.json", card::LOAD_MODELS),
        ] {
            let server = chat_server(ANSWERS[index]);
            let desk = Desk::ready(&url(&server));
            desk.send(WM_APP_LANGUAGE_CHANGED, index);
            let hidden = desk.folder.0.to_string_lossy().into_owned();
            let window = desk.settings();
            if key {
                write(window, card::KEY, FAKE_KEY);
                press(window, card::SAVE_KEY);
            }
            press(window, card::LOAD_MODELS);
            pump_until("목록", || enabled(window, card::LOAD_MODELS));
            pump();
            let held = match busy {
                "" => {
                    fs::write(desk.state.path_of("credentials.bin"), "깨진 파일").unwrap();
                    None
                }
                LOCAL => {
                    desk.edit_local(&url(&server), &format!("vision-{FAKE_KEY}"));
                    desk.tray(IDM_RELOAD);
                    None
                }
                busy => Some(hold_readable(&desk.state, busy)),
            };
            press(window, button);
            pump();
            if let Some(asked) = notice::open_windows().first() {
                if button == card::DELETE_KEY {
                    save(*asked, &name(&format!("{screen}-asked")));
                }
                answer(true);
            }
            let done = || button == card::REMOVE || enabled(window, card::LOAD_MODELS);
            pump_until("끝", done);
            drop(held);
            pump();
            println!("{code} {screen}: {}", shown(window, card::MESSAGE));
            hide_folder(window, &hidden);
            save(window, &name(screen));
            desk.quit();
        }
        let mut app = App::ready("https://api.example.com/v1");
        app.settings.approved_destinations.clear();
        let desk = Desk::from(app);
        desk.send(WM_APP_LANGUAGE_CHANGED, index);
        press(desk.settings(), card::LOAD_MODELS);
        pump();
        save(notice::open_windows()[0], &name("e1-list-consent"));
        answer(false);
        desk.quit();

        let (app, _log) = fake_app("flood", |file| {
            file["output"] = json!({ "piece": file["output"]["piece"] });
        });
        let desk = Desk::from(app);
        desk.send(WM_APP_LANGUAGE_CHANGED, index);
        let popup = desk.capture();
        press(popup, SUBMIT);
        answer(true);
        pump_until("끝", || enabled(popup, SUBMIT));
        save(popup, &name("d1-answer-over-the-limit"));
        desk.quit();
    }
}

#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn failure_pictures_at_100_percent() {
    failure_pictures(100);
}

#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn failure_pictures_at_200_percent() {
    failure_pictures(200);
}

/// 답변이 칸을 넘쳐 스크롤 막대가 보이는 팝업
fn long_answer(path: &std::path::Path, index: usize) {
    let server = server::Server::start(move |_, stream| {
        server::stream_head(stream);
        for line in 1..=12 {
            server::chunk(stream, &text(&format!("{line}. {}\n", ANSWERS[index])));
        }
        server::chunk(stream, &format!("{}{DONE}", finish("stop")));
        server::end_chunks(stream);
    });
    let desk = Desk::ready(&url(&server));
    desk.send(WM_APP_LANGUAGE_CHANGED, index);
    let popup = desk.capture();
    press(popup, SUBMIT);
    pump_until("긴 답", || enabled(popup, SUBMIT));
    save(popup, path);
    desk.quit();
}

/// 트레이 메뉴는 Windows가 그리므로 앱이 정하는 배율이 없다.
fn menu(desk: &Desk, path: PathBuf) {
    let settings = desk.saved();
    let compat = Connections::start(&desk.state, &settings.notice().unwrap(), crate::NAME).0;
    let sync = SyncState::read(&settings, Some(&compat), &desk.state);
    NAME.set(path);
    SAVED.set(false);
    unsafe {
        let menu = build_tray_menu(&sync).unwrap();
        SetTimer(None, 0, 300, Some(shoot_menu));
        let _ = SetForegroundWindow(desk.controller);
        let _ = TrackPopupMenu(menu, TPM_LEFTALIGN, 10, 10, 0, desk.controller, None);
        let _ = DestroyMenu(menu);
    }
    println!("메뉴 그림: {}", SAVED.get());
}

/// 연결 하나인 평소와 동의 전, 외부로 나가는 연결이 섞인 목록. 아무 데도 연결하지 않는다.
#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn tray_menu_pictures() {
    let folder = PathBuf::from(std::env::var("WHATHIS_PICTURES").expect("WHATHIS_PICTURES"));
    fs::create_dir_all(&folder).unwrap();
    let server = |name: &str, address: &str, model: &str| {
        json!({ "name": name, "type": "server", "address": address, "model": model }).to_string()
    };
    let ollama = "http://127.0.0.1:11434/v1";
    for (screen, approved, mixed) in [
        ("tray-normal", true, false),
        ("tray-unapproved", false, false),
        ("tray-mixed", true, true),
    ] {
        let mut app = App::ready(ollama);
        if !approved {
            app.settings.approved_destinations.clear();
        }
        app.write_local(&server("새 서버", ollama, "gemma4:latest"));
        if mixed {
            let command = json!({
                "name": "명령 연결", "type": "command", "program": "acme", "args": ["{model}", "{image_path}"],
                "model": "small", "input": { "text": "{prompt}" }, "output": "text",
            });
            for (id, file) in [
                ("m1", server("Ollama 클라우드", ollama, "gpt-oss:120b-cloud")),
                ("m2", server("회사 서버", "https://api.example.com/v1", "vision-large")),
                ("m3", command.to_string()),
                ("m4", server("다른 로컬 서버", "http://127.0.0.1:1234/v1", "small")),
            ] {
                let path = app.state.path_of(&format!("connections\\{id}.json"));
                fs::write(path, file).unwrap();
            }
        }
        let desk = Desk::from(app);
        menu(&desk, folder.join(format!("{screen}.png")));
        assert!(SAVED.get());
        desk.quit();
    }
}

#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn pictures_at_100_percent() {
    take_pictures(100);
}

#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn pictures_at_150_percent() {
    take_pictures(150);
}

#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn pictures_at_200_percent() {
    take_pictures(200);
}

/// 메시지 상자도 스스로 메시지를 처리하므로 타이머로 찍고 닫는다.
unsafe extern "system" fn shoot_message(_: HWND, _: u32, timer: usize, _: u32) {
    if let Some(window) = windows_of("#32770").pop() {
        let _ = KillTimer(None, timer);
        NAME.with_borrow(|path| save(window, path));
        let _ = PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// 저장을 마치지도 되돌리지도 못했을 때의 안내
fn rollback_pictures(percent: u32) {
    let folder = PathBuf::from(std::env::var("WHATHIS_PICTURES").expect("WHATHIS_PICTURES"));
    fs::create_dir_all(&folder).unwrap();
    hide();
    TEST_DPI.set(Some(96 * percent / 100));
    for (index, code) in ["ko", "en", "ja", "zh"].into_iter().enumerate() {
        let name = |what: &str| folder.join(format!("{what}-unfinished_{code}_{percent}.png"));
        let desk = Desk::ready("http://127.0.0.1:9");
        desk.send(WM_APP_LANGUAGE_CHANGED, index);
        let window = desk.settings();
        FAULTS.set(vec!["access", "back"]);
        let message = apply(window, "http://127.0.0.1:9", "new-model");
        FAULTS.take();
        println!("{code} connection: {message}");
        hide_folder(window, &desk.folder.0.to_string_lossy());
        save(window, &name("connection"));
        desk.quit();

        // 설정의 안내는 Windows의 메시지 상자라 배율을 바꿀 수 없다.
        if percent != 100 {
            continue;
        }
        let desk = Desk::ready("http://127.0.0.1:9");
        desk.send(WM_APP_LANGUAGE_CHANGED, index);
        let window = desk.settings();
        MESSAGES.take();
        FAULTS.set(vec!["access", "back"]);
        press(window, SAVE);
        FAULTS.take();
        let message = MESSAGES.take().pop().unwrap();
        println!("{code} settings: {message}");
        let (title, text) = message.split_once(": ").unwrap();
        NAME.set(name("settings"));
        unsafe {
            SetTimer(None, 0, 300, Some(shoot_message));
            let (text, title) = (HSTRING::from(text), HSTRING::from(title));
            MessageBoxW(None, &text, &title, MB_OK | MB_ICONWARNING);
        }
        desk.quit();
    }
}

#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn rollback_pictures_at_100_percent() {
    rollback_pictures(100);
}

#[test]
#[ignore = "그림을 남길 때만 돌린다"]
fn rollback_pictures_at_200_percent() {
    rollback_pictures(200);
}
