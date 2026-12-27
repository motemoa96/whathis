//! 안내문의 줄이 바뀌는 곳, 빈 목록의 안내, 연결 단추의 자리와 답변 칸의 스크롤 막대

use crate::connection_ui as card;
use crate::desk::*;
use crate::first_run::first_notice;
use crate::i18n::ui_strings;
use crate::layout::{children, errors, inside_the_screen, LANGS};
use crate::notice;
use crate::popup::ENGINE_DRAWN;
use crate::screens::*;
use crate::server::{chunk, end_chunks, stream_head, Server};
use crate::tray::IDM_RELOAD;
use crate::win_util::*;
use crate::wrapped_text::DRAWN;
use crate::*;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{GetComboBoxInfo, COMBOBOXINFO};
use windows::Win32::UI::WindowsAndMessaging::*;

const LANGUAGE_BUTTON: i32 = 3006;
const NEVER_FIRST: &str = "，。、）」』】》！？：；";

thread_local! {
    static PERCENT: Cell<(UiLang, i32)> = const { Cell::new((UiLang::Ko, 100)) };
    static FOUND: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SEEN: Cell<usize> = const { Cell::new(0) };
}

fn ask(control: HWND, msg: u32, w: usize) -> usize {
    unsafe { SendMessageW(control, msg, WPARAM(w), LPARAM(0)) }.0 as usize
}

fn style(control: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(control, GWL_STYLE) as u32 }
}

fn client(control: HWND) -> RECT {
    let mut area = RECT::default();
    unsafe { GetClientRect(control, &mut area) }.unwrap();
    area
}

/// 이 칸의 글꼴로 한 줄에 그린 너비와 높이
fn measure(control: HWND, text: &str) -> SIZE {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    unsafe {
        let font = HFONT(ask(control, WM_GETFONT, 0) as *mut _);
        let dc = GetDC(control);
        let old = SelectObject(dc, font);
        let _ = GetTextExtentPoint32W(dc, &text, &mut size);
        SelectObject(dc, old);
        ReleaseDC(control, dc);
    }
    size
}

/// 여러 줄 칸이 나눈 줄. 줄바꿈 글자는 앞 줄 끝에 있다.
fn edit_lines(edit: HWND) -> Vec<String> {
    let text: Vec<u16> = get_window_text(edit).encode_utf16().collect();
    let count = ask(edit, EM_GETLINECOUNT, 0);
    let starts = (0..count).map(|line| ask(edit, EM_LINEINDEX, line));
    let starts: Vec<usize> = starts.chain([text.len()]).collect();
    let line = |at: &[usize]| String::from_utf16_lossy(&text[at[0]..at[1]]);
    starts.windows(2).map(line).collect()
}

/// 칸이 실제로 나눈 줄과 줄의 너비. 이 규칙으로 나누는 칸이 아니면 없다.
fn wrapped(control: HWND) -> Option<(Vec<String>, i32)> {
    let mut class = [0u16; 32];
    let length = unsafe { GetClassNameW(control, &mut class) } as usize;
    if String::from_utf16_lossy(&class[..length]) == "Edit" {
        if style(control) & ES_MULTILINE as u32 == 0 {
            return None;
        }
        let mut area = RECT::default();
        let pointer = LPARAM(&mut area as *mut RECT as isize);
        unsafe { SendMessageW(control, EM_GETRECT, WPARAM(0), pointer) };
        return Some((edit_lines(control), area.right - area.left));
    }
    DRAWN.with_borrow_mut(|all| all.remove(&(control.0 as isize)));
    unsafe {
        let _ = RedrawWindow(control, None, None, RDW_INVALIDATE | RDW_UPDATENOW);
    }
    let drawn = DRAWN.with_borrow(|all| all.get(&(control.0 as isize)).cloned())?;
    // 그린 줄에는 줄바꿈 글자가 없다. 원문에서 같은 곳에 있으면 되돌려 놓는다.
    let text = get_window_text(control);
    let (mut rest, mut lines) = (text.as_str(), Vec::new());
    for line in drawn {
        let mut line = line;
        rest = rest.strip_prefix(line.as_str()).unwrap_or("");
        if let Some(after) = rest.strip_prefix("\r\n") {
            line.push_str("\r\n");
            rest = after;
        }
        lines.push(line);
    }
    Some((lines, client(control).right))
}

const EM_GETRECT: u32 = 0x00B2;
const EM_LINESCROLL: u32 = 0x00B6;
const EM_GETLINECOUNT: u32 = 0x00BA;
const EM_LINEINDEX: u32 = 0x00BB;
const EM_GETFIRSTVISIBLELINE: u32 = 0x00CE;

fn hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// 창에 있는 안내문의 줄을 모두 본다. 안내가 스스로 메시지를 처리하는 동안에도 부르므로 어긋난 것은
/// 모아 두었다가 나중에 알린다.
fn check(window: HWND) {
    let (lang, percent) = PERCENT.get();
    for control in children(window) {
        let text = get_window_text(control);
        let visible = unsafe { IsWindowVisible(control) }.as_bool();
        if text.is_empty() || !visible {
            continue;
        }
        let Some((lines, width)) = wrapped(control) else {
            continue;
        };
        SEEN.set(SEEN.get() + 1);
        let wrong = |what: &str, line: &str| {
            let place = format!("{} {percent}%", lang.short_label());
            FOUND.with_borrow_mut(|all| all.push(format!("{place} {what}: {line:?}")));
        };
        // 설정 창의 연결 상태는 세 줄 칸이라 아주 긴 주소는 앞부분만 보인다. 전체는 주소 칸에 있다.
        let id = unsafe { GetDlgCtrlID(control) };
        let status = id == card::STATUS && text.len() > 180;
        if lines.concat() != text && !(status && text.starts_with(&lines.concat())) {
            wrong("원문과 다름", &lines.join("|"));
        }
        for line in &lines {
            if measure(control, line.trim_end()).cx > width {
                wrong("칸보다 긴 줄", line);
            }
        }
        for pair in lines.windows(2) {
            let (before, after) = (&pair[0], &pair[1]);
            if before.ends_with('\n') || before.is_empty() || after.is_empty() {
                continue;
            }
            let (last, first) = (before.chars().last(), after.chars().next());
            let (last, first) = (last.unwrap(), first.unwrap());
            if NEVER_FIRST.contains(first) {
                wrong("닫는 부호로 시작", after);
            }
            if first == ' ' {
                wrong("띄어쓰기로 시작", after);
            }
            if last == ' ' {
                continue;
            }
            if hangul(last) && hangul(first) {
                wrong("한글 낱말이 끊김", &format!("{before}|{after}"));
            }
            // 띄어쓰기가 아닌 곳에서 끊는 것은 한 줄보다 긴 낱말뿐이다. 중국어와 일본어는 예외다.
            let head = before.rsplit(' ').next().unwrap();
            let tail = after.split([' ', '\r']).next().unwrap();
            let word = format!("{head}{tail}");
            let spaced = matches!(lang, UiLang::Ko | UiLang::En);
            if spaced && measure(control, &word).cx <= width {
                wrong("낱말이 끊김", &format!("{before}|{after}"));
            }
        }
    }
}

/// 창을 끝까지 내리면 마지막 줄이 보이는지
fn reaches_the_end(edit: HWND) -> bool {
    unsafe { SendMessageW(edit, EM_LINESCROLL, WPARAM(0), LPARAM(10_000)) };
    let below = ask(edit, EM_GETLINECOUNT, 0) - ask(edit, EM_GETFIRSTVISIBLELINE, 0);
    let height = measure(edit, "가").cy;
    below as i32 * height <= client(edit).bottom
}

fn check_wrapping(percent: i32) {
    TEST_DPI.set(Some(96 * percent as u32 / 100));
    let long = format!(
        "https://gateway.example.com:8443{}/v1",
        "/deployment".repeat(14)
    );
    let longest = format!(
        "https://gateway.example.com:8443{}/v1",
        "/deployment".repeat(170)
    );
    let mut scrolled = 0;
    for (index, lang) in LANGS.into_iter().enumerate() {
        PERCENT.set((lang, percent));
        hide();
        let mut app = App::ready("http://127.0.0.1:9/v1");
        app.settings.notice_version = None;
        app.settings.target_language = config::LANGUAGE_OPTIONS[index].0.into();
        assert!(first_notice(&mut app, |window| {
            check(window);
            if !reaches_the_end(child(window, notice::DETAILS)) {
                FOUND.with_borrow_mut(|all| all.push("첫 안내의 끝이 안 보임".into()));
            }
            press(window, notice::YES);
        }));
        for address in ["http://127.0.0.1:9/v1", &long, &longest] {
            let desk = Desk::unapproved(address);
            desk.send(WM_APP_LANGUAGE_CHANGED, index);
            let (popup, window) = (desk.capture(), desk.settings());
            check(window);
            for (from, id) in [(popup, SUBMIT), (window, card::LOAD_MODELS)] {
                press(from, id);
                let consent = notice::open_windows()[0];
                let body = child(consent, notice::BODY);
                let told = shown(consent, notice::BODY);
                assert!(told.contains(address), "{address}\n{told}");
                check(consent);
                // 아주 긴 주소에서도 단추가 화면 안에 있고, 넘치는 글은 스크롤해서 끝까지 볼 수 있다.
                assert!(inside_the_screen(consent), "{percent}% {}자", address.len());
                let scrolls = style(body) & WS_VSCROLL.0 != 0;
                assert!(!scrolls || address == longest && reaches_the_end(body));
                scrolled += u32::from(scrolls);
                answer(false);
            }
            if address == long {
                for error in errors() {
                    write(window, card::MESSAGE, &error.text(lang));
                    check(window);
                }
            }
            desk.quit();
        }
    }
    let mut found = FOUND.take();
    found.sort();
    found.dedup();
    let seen = SEEN.get();
    println!(
        "관찰 {percent}%: 글 {seen}개, 어긋남 {}개, 스크롤 {scrolled}번",
        found.len()
    );
    assert!(percent < 200 || scrolled > 0);
    assert!(seen > 1000);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn lines_break_between_words_at_100_percent() {
    check_wrapping(100);
}

#[test]
fn lines_break_between_words_at_150_percent() {
    check_wrapping(150);
}

#[test]
fn lines_break_between_words_at_200_percent() {
    check_wrapping(200);
}

fn list_of(window: HWND) -> HWND {
    child(window, card::MODEL_LIST)
}

/// 창에 그린 그림에서 목록 칸 안쪽만 떼어 낸다.
fn list_picture(window: HWND) -> Vec<u8> {
    let (mut frame, mut area) = (RECT::default(), RECT::default());
    unsafe {
        GetWindowRect(window, &mut frame).unwrap();
        GetWindowRect(child(window, card::MODEL_LIST), &mut area).unwrap();
    }
    let (width, _, rgb) = pictures::print(window);
    let row = |y: i32| {
        let start = ((y - frame.top) * width + area.left - frame.left) * 3;
        start as usize..(start + (area.right - area.left) * 3) as usize
    };
    (area.top..area.bottom)
        .flat_map(|y| rgb[row(y)].to_vec())
        .collect()
}

/// 칸이 바뀔 때 Windows가 잠시 흐리게 바꿔 그린다. 다 그린 뒤의 그림을 본다.
fn still_picture(window: HWND) -> Vec<u8> {
    let mut last = list_picture(window);
    for _ in 0..100 {
        settle();
        let now = list_picture(window);
        if now == last {
            return now;
        }
        last = now;
    }
    panic!("그림이 계속 바뀐다");
}

/// 빈 목록에는 채우는 방법이, 불러온 목록에는 고르라는 안내가 보인다. 항목이 아니므로 고르거나 저장하거나 보낼 수 없다.
#[test]
fn an_unchosen_model_list_says_what_to_do() {
    for percent in [100, 150, 200] {
        TEST_DPI.set(Some(96 * percent / 100));
        let mut pictures = Vec::new();
        for (index, lang) in LANGS.into_iter().enumerate() {
            let server = chat_server("답");
            let desk = Desk::ready(&url(&server));
            desk.send(WM_APP_LANGUAGE_CHANGED, index);
            let window = desk.settings();
            let list = list_of(window);
            let hint = ui_strings(lang).models_hint;
            assert!(hint.contains(ui_strings(lang).btn_load_models), "{hint}");
            // 글이 있으면 어두운 점이 많다. 언어가 바뀌면 그림도 바뀐다.
            let picture = list_picture(window);
            let dark = |picture: &[u8]| picture.chunks(3).filter(|rgb| rgb[1] < 0xA0).count();
            assert!(dark(&picture) > 300, "{percent}% {hint} {}", dark(&picture));
            // 바탕은 다른 목록 칸처럼 희다.
            assert!(dark(&picture) < picture.len() / 3 / 3, "{percent}% {hint}");
            assert!(!pictures.contains(&picture));
            pictures.push(picture);
            // 오른쪽 화살표를 뺀 칸에 줄이지 않고 들어간다.
            let mut parts = COMBOBOXINFO {
                cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
                ..Default::default()
            };
            unsafe { GetComboBoxInfo(list, &mut parts) }.unwrap();
            let room = parts.rcItem.right - parts.rcItem.left - 2;
            let needs = measure(list, hint).cx;
            assert!(needs <= room, "{percent}% {hint} {needs} {room}");

            assert!(dropdown(window, card::MODEL_LIST).is_empty());
            assert!(!enabled(window, card::MODEL_LIST));
            choose(window, card::MODEL_LIST, 0);
            assert_eq!(chosen(window, card::MODEL_LIST), -1);
            assert_eq!(shown(window, card::MODEL), MODEL);
            press(window, card::APPLY);
            press(window, SAVE);
            assert!(!desk.file().contains(hint));
            assert_eq!(server.connections(), 0);

            // 목록을 채우면 고르라는 안내로 바뀐다. 이것도 고르거나 저장할 수 없다.
            let window = desk.settings();
            press(window, card::LOAD_MODELS);
            pump_until("목록", || enabled(window, card::LOAD_MODELS));
            assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
            assert!(enabled(window, card::MODEL_LIST));
            let hint = ui_strings(lang).models_pick;
            assert!(
                measure(list_of(window), hint).cx <= room,
                "{percent}% {hint}"
            );
            let picture = still_picture(window);
            assert!(dark(&picture) > 150, "{percent}% {hint} {}", dark(&picture));
            assert!(!pictures.contains(&picture));
            pictures.push(picture);
            assert_eq!(chosen(window, card::MODEL_LIST), -1);
            assert_eq!(shown(window, card::MODEL), MODEL);
            press(window, card::APPLY);
            assert!(!desk.file().contains(hint));
            // 고르면 안내가 없어진다. 남아 있다면 언어를 바꿀 때 그림도 바뀐다.
            choose(window, card::MODEL_LIST, 0);
            assert_eq!(shown(window, card::MODEL), "모델-1");
            let picked = still_picture(window);
            desk.send(WM_APP_LANGUAGE_CHANGED, (index + 1) % 4);
            assert_eq!(chosen(window, card::MODEL_LIST), 0);
            assert!(picked == still_picture(window), "{percent}% {hint}");
            desk.quit();
        }
    }
}

fn resize(window: HWND, width: i32, height: i32) {
    unsafe { MoveWindow(window, 0, 0, width, height, true) }.unwrap();
    pump();
}

/// 단추 줄의 칸이 겹치거나 창 밖으로 나가지 않고, 연결 단추에 모델 이름이 보인다.
fn check_engine(percent: i32) {
    TEST_DPI.set(Some(96 * percent as u32 / 100));
    const FOOTER: [i32; 8] = [
        ENGINE,
        LANGUAGE_BUTTON,
        STATUS,
        POPUP_SAVE,
        3009,
        3010,
        3011,
        3012,
    ];
    let server = chat_server("답");
    let mut seen = 0;
    for (index, lang) in LANGS.into_iter().enumerate() {
        for model in ["qwen3-vl:8b", "gemma-3-27b-it-qat-vision-preview-2026-12"] {
            for approved in [true, false] {
                let mut app = App::ready(&url(&server));
                app.use_address(&url(&server), model);
                if !approved {
                    app.settings.approved_destinations.clear();
                }
                let desk = Desk::from(app);
                desk.send(WM_APP_LANGUAGE_CHANGED, index);
                let popup = desk.capture();
                let mut look = |stage: &str, named: bool| {
                    for (w, h) in [(580, 288), (660, 420), (760, 420), (1100, 700)] {
                        resize(popup, w * percent / 100, h * percent / 100);
                        let place =
                            format!("{} {percent}% {w} {model} {stage}", lang.short_label());
                        let places = FOOTER.map(|id| {
                            let mut area = RECT::default();
                            unsafe { GetWindowRect(child(popup, id), &mut area) }.unwrap();
                            area
                        });
                        for pair in places.windows(2) {
                            assert!(pair[0].right <= pair[1].left, "{place} {places:?}");
                        }
                        let mut frame = RECT::default();
                        unsafe { GetWindowRect(popup, &mut frame) }.unwrap();
                        assert!(places[7].right <= frame.right, "{place}");
                        assert!(places.iter().all(|at| at.bottom <= frame.bottom), "{place}");

                        let button = child(popup, ENGINE);
                        let _ = unsafe {
                            RedrawWindow(button, None, None, RDW_INVALIDATE | RDW_UPDATENOW)
                        };
                        let (drawn, full) = (ENGINE_DRAWN.take(), get_window_text(button));
                        let width = client(button).right;
                        seen += 1;
                        if !named {
                            assert_eq!(drawn, full, "{place}");
                            continue;
                        }
                        // 줄여야 하면 모델 이름으로 시작한다.
                        assert!(
                            drawn == full || drawn == format!("{model} ▾"),
                            "{place} {drawn}"
                        );
                        // 넓은 창에서는 연결 종류까지, 짧은 이름은 가장 좁은 창에서도 모두 보인다.
                        let font = create_ui_font(9, true, 96 * percent as u32 / 100);
                        let needs = unsafe {
                            let dc = GetDC(button);
                            let old = SelectObject(dc, font);
                            let text: Vec<u16> = drawn.encode_utf16().collect();
                            let mut size = SIZE::default();
                            let _ = GetTextExtentPoint32W(dc, &text, &mut size);
                            SelectObject(dc, old);
                            ReleaseDC(button, dc);
                            let _ = DeleteObject(font);
                            size.cx
                        };
                        let whole = needs + 8 * percent / 100 <= width;
                        if w == 1100 {
                            assert!(drawn == full && whole, "{place} {drawn} {needs} {width}");
                        }
                        if model.len() < 12 {
                            assert!(whole, "{place} {drawn} {needs} {width}");
                        }
                    }
                };
                look("처음", true);
                if approved {
                    send(popup, "질문");
                    look("답 뒤", true);
                }
                desk.edit_local("http://127.0.0.1:9/v1", model);
                desk.tray(IDM_RELOAD);
                pump_until("잠금", || locked(popup));
                look("잠김", true);
                fs::write(desk.state.path_of(LOCAL_FILE), r#"{"api_key":"x"}"#).unwrap();
                desk.tray(IDM_RELOAD);
                look("오류", false);
                desk.quit();
            }
        }
    }
    println!("관찰 {percent}%: {seen}번 겹침 없음");
}

#[test]
fn the_connection_button_uses_the_free_space_at_100_percent() {
    check_engine(100);
}

#[test]
fn the_connection_button_uses_the_free_space_at_150_percent() {
    check_engine(150);
}

#[test]
fn the_connection_button_uses_the_free_space_at_200_percent() {
    check_engine(200);
}

/// 답변 칸의 스크롤 막대는 글이 넘칠 때만 있고, 받는 동안에도 나타나며, 끝까지 내려간다.
#[test]
fn the_answer_scrolls_only_when_it_is_too_long() {
    for percent in [100, 150, 200] {
        TEST_DPI.set(Some(96 * percent / 100));
        for (index, lang) in LANGS.into_iter().enumerate() {
            let allowed = Arc::new(AtomicU32::new(0));
            let wait = allowed.clone();
            let server = Server::start(move |_, stream| {
                stream_head(stream);
                chunk(stream, &text("짧은 답"));
                for line in 1..=60 {
                    while wait.load(Ordering::SeqCst) < line {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    chunk(stream, &text(&format!("\n{line}번째 줄")));
                }
                chunk(stream, &format!("{}{DONE}", finish("stop")));
                end_chunks(stream);
            });
            let desk = Desk::ready(&url(&server));
            desk.send(WM_APP_LANGUAGE_CHANGED, index);
            let popup = desk.capture();
            let result = child(popup, RESULT);
            let bar = || style(result) & WS_VSCROLL.0 != 0;
            // 막대가 없을 때의 줄 수로 센다. 이 답은 줄이 짧아 막대가 생겨도 줄 수가 같다.
            let too_long = || {
                let lines = ask(result, EM_GETLINECOUNT, 0) as i32;
                lines * measure(result, "가").cy > client(result).bottom
            };
            assert!(!bar() && !too_long(), "{}", lang.short_label());
            press(popup, SUBMIT);
            pump_until("첫 글", || shown(popup, RESULT) == "짧은 답");
            assert!(!bar());
            let mut appeared = 0;
            for line in 1..=59 {
                allowed.store(line, Ordering::SeqCst);
                let last = format!("\n{line}번째 줄");
                pump_until("다음 줄", || shown(popup, RESULT).ends_with(&last));
                assert_eq!(bar(), too_long(), "{percent}% {line}");
                if bar() && appeared == 0 {
                    appeared = line;
                }
            }
            assert!(appeared > 1);
            allowed.store(60, Ordering::SeqCst);
            pump_until("답", || enabled(popup, SUBMIT));
            assert!(bar());
            assert!(reaches_the_end(result), "{percent}%");
            assert!(edit_lines(result).last().unwrap().starts_with("60번째 줄"));
            println!(
                "관찰 {} {percent}%: {appeared}번째 줄에서 나타남",
                lang.short_label()
            );
            // 창을 늘리면 사라지고 줄이면 다시 나타난다.
            resize(popup, 800, 60 * 60 * percent as i32 / 100);
            assert!(!bar() && !too_long());
            resize(
                popup,
                580 * percent as i32 / 100,
                288 * percent as i32 / 100,
            );
            assert!(bar() && reaches_the_end(result));
            press(popup, NEW_CHAT);
            pump();
            assert!(!bar(), "{}", shown(popup, RESULT));
            desk.quit();
        }
    }
}
