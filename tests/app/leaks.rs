//! 새어 나가거나 어긋나면 안 되는 것: 남은 팝업의 전송, 되돌아온 키, 남긴 파일의 이름, 짝을 잃은 그림, 안내의
//! 자동 저장 상태. 창과 서버만 보고 확인한다.

use crate::capture::{CroppedImage, RectI};
use crate::connection_ui as card;
use crate::desk::*;
use crate::foundation::error::AppError;
use crate::foundation::state::{AFTER_CHECK, AFTER_SWAP, FAULTS};
use crate::history::TEST_CHOICE;
use crate::i18n::ui_strings;
use crate::input::HOTKEY_ID;
use crate::llm::{change_connection, ConnectionChange};
use crate::notice;
use crate::popup::open_analysis_popup;
use crate::screens::*;
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::tray::*;
use crate::win_util::{COPIED, WM_APP_SYNC_STATE};
use crate::*;
use std::cell::Cell;
use std::path::Path;
use std::sync::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

const OVERLAY: &str = "WhathisOverlayWindowClass";
const POPUP: &str = "WhathisSpotlightPopupClass";
const COPY: i32 = 3010;

fn post(window: HWND, msg: u32, w: usize, at: i32) {
    let l = LPARAM((at << 16 | at) as isize);
    unsafe { PostMessageW(window, msg, WPARAM(w), l) }.unwrap();
}

fn questions(server: &Server) -> usize {
    let requests = server.requests();
    let posts = requests
        .iter()
        .filter(|r| r.first_line().starts_with("POST"));
    posts.count()
}

fn close(window: HWND) {
    unsafe { SendMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0)) };
    pump();
}

/// 동의를 철회하거나 주소를 바꾼다. 설정 창도 닫는다.
fn change(desk: &Desk, revoke: bool, next: Option<&str>) {
    let window = desk.settings();
    if revoke {
        press(window, card::REVOKE);
        assert!(desk.saved().approved_destinations.is_empty());
    }
    if let Some(next) = next {
        apply(window, next, "새 모델");
        assert!(desk.file().contains(next));
    }
    settle();
    close(window);
}

/// 선택한 결과가 도착하기 전에 다시 캡처해도 팝업은 하나이고, 연결을 바꾼 뒤 이전 서버로 가지 않는다.
#[test]
fn an_overlapping_capture_leaves_no_popup_behind() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let mut observed = Vec::new();
    for (revoke, switch) in [(true, false), (false, true), (true, true)] {
        let desk = Desk::ready(&url(&a));
        desk.send(WM_HOTKEY, HOTKEY_ID as usize);
        let first = windows_of(OVERLAY)[0];
        post(first, WM_LBUTTONDOWN, 1, 10);
        post(first, WM_LBUTTONUP, 0, 52);
        post(desk.controller, WM_HOTKEY, HOTKEY_ID as usize, 0);
        pump();
        assert_eq!(windows_of(OVERLAY).len(), 1);
        let early = windows_of(POPUP);
        let second = windows_of(OVERLAY)[0];
        post(second, WM_LBUTTONDOWN, 1, 65);
        post(second, WM_LBUTTONUP, 0, 145);
        settle();
        let popups = windows_of(POPUP);
        change(&desk, revoke, switch.then(|| url(&b)).as_deref());
        // 둘째 팝업을 닫고 남은 팝업에서 묻는다.
        for popup in &popups {
            if !early.contains(popup) {
                close(*popup);
            }
        }
        for popup in early.iter().filter(|popup| alive(**popup)) {
            write(*popup, QUESTION, "철회한 뒤의 질문");
            press(*popup, SUBMIT);
        }
        settle();
        observed.push((early.len(), popups.len(), a.connections(), b.connections()));
        desk.quit();
    }
    println!("관찰 {observed:?}");
    assert_eq!(observed, [(0, 1, 0, 0); 3]);
}

/// 결과가 늦게 와도 이전 팝업은 새 팝업보다 먼저 닫힌다.
#[test]
fn a_new_popup_closes_the_one_before_it() {
    let a = chat_server("A");
    let desk = Desk::ready(&url(&a));
    let first = desk.capture();
    let second = desk.capture();
    assert!(!alive(first) && alive(second));
    assert_eq!(windows_of(POPUP), [second]);
    assert_eq!(send(second, "질문"), "A");
    desk.quit();
}

/// 큐가 가득 차 선택 영역을 넘기지 못하면 알리고, 다시 캡처할 수 있다.
#[test]
fn a_selection_lost_to_a_full_queue_is_reported() {
    let a = chat_server("A");
    let desk = Desk::ready(&url(&a));
    desk.send(WM_HOTKEY, HOTKEY_ID as usize);
    let overlay = windows_of(OVERLAY)[0];
    let at = |at: i32| LPARAM((at << 16 | at) as isize);
    let mut filled = 0;
    unsafe {
        SendMessageW(overlay, WM_LBUTTONDOWN, WPARAM(1), at(10));
        while PostMessageW(desk.controller, WM_NULL, WPARAM(0), LPARAM(0)).is_ok() {
            filled += 1;
        }
        SendMessageW(overlay, WM_LBUTTONUP, WPARAM(0), at(52));
    }
    let warnings = messages();
    println!("관찰 채운 칸 {filled}, 경고 {warnings:?}");
    assert_eq!(warnings.len(), 1);
    assert!(!alive(overlay));
    settle();
    assert!(windows_of(POPUP).is_empty());
    let popup = desk.capture();
    assert_eq!(send(popup, "질문"), "A");
    desk.quit();
}

/// 주 창에 등록되지 않은 팝업
fn stray(desk: &Desk) -> HWND {
    let settings = desk.saved();
    let compat = Connections::start(&desk.state, &settings.notice().unwrap(), NAME).0;
    let sync = SyncState::read(&settings, Some(&compat), &desk.state);
    let image = CroppedImage {
        width: 9,
        height: 9,
        pixels_bgra: vec![0x7F; 9 * 9 * 4],
        screen_rect: RectI {
            left: 10,
            top: 10,
            right: 19,
            bottom: 19,
        },
    };
    let icon = HICON::default();
    open_analysis_popup(desk.controller, icon, desk.state.clone(), image, sync).unwrap()
}

thread_local! {
    static ORIGINAL: Cell<isize> = const { Cell::new(0) };
}

/// 이 창이 바뀐 상태를 전해 받지 못하게 한다.
pub fn deafen(window: HWND) {
    unsafe extern "system" fn deaf(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_APP_SYNC_STATE {
            return LRESULT(0);
        }
        let original = std::mem::transmute::<isize, WNDPROC>(ORIGINAL.get());
        CallWindowProcW(original, window, msg, w, l)
    }
    let proc = deaf as *const () as usize as isize;
    ORIGINAL.set(unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, proc) });
}

/// 바뀐 상태를 전해 받지 못한 창도 주 창의 확인에서 막힌다.
#[test]
fn a_window_that_missed_the_change_sends_nothing() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let mut observed = Vec::new();
    for (revoke, switch) in [(true, false), (false, true), (true, true), (false, false)] {
        for registered in [false, true] {
            if registered && !revoke && !switch {
                continue;
            }
            let desk = Desk::ready(&url(&a));
            let popup = if registered {
                desk.capture()
            } else {
                stray(&desk)
            };
            if registered {
                deafen(popup);
            }
            change(&desk, revoke, switch.then(|| url(&b)).as_deref());
            write(popup, QUESTION, "질문");
            press(popup, SUBMIT);
            settle();
            observed.push((a.connections(), b.connections()));
            // 보내지 않은 질문은 그대로 있다.
            assert_eq!(shown(popup, QUESTION), "질문");
            assert!(notice::open_windows().is_empty());
            close(popup);
            desk.quit();
        }
    }
    // 모델 목록도 같다.
    for change_address in [false, true] {
        let desk = Desk::ready(&url(&a));
        let window = desk.settings();
        write(window, card::KEY, FAKE_KEY);
        press(window, card::SAVE_KEY);
        deafen(window);
        if change_address {
            // 저장한 키는 이전 주소의 것이다.
            desk.edit_local(&url(&b), MODEL);
            desk.tray(IDM_RELOAD);
        } else {
            // 이 창에서 누른 변경은 결과와 함께 돌아오므로, 다른 곳에서 철회한 것으로 한다.
            let _ = change_connection(desk.controller, ConnectionChange::Revoke);
        }
        press(window, card::LOAD_MODELS);
        settle();
        observed.push((a.connections(), b.connections()));
        assert_eq!(
            shown(window, card::MESSAGE),
            AppError::Superseded.text(UiLang::Ko)
        );
        desk.quit();
    }
    println!("관찰 {observed:?}");
    assert!(observed.iter().all(|counts| *counts == (0, 0)));
}

/// 답을 받는 동안 철회하면 창이 전해 받지 못했어도 주 창이 요청을 거둔다.
#[test]
fn a_request_is_withdrawn_even_if_its_window_missed_the_change() {
    let revoked = Arc::new(AtomicU32::new(0));
    let wait = revoked.clone();
    let a = Server::start(move |_, stream| {
        stream_head(stream);
        chunk(stream, &text("앞"));
        while wait.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        chunk(stream, &format!("{}{}{DONE}", text("뒤"), finish("stop")));
        end_chunks(stream);
    });
    let desk = Desk::ready(&url(&a));
    let popup = desk.capture();
    deafen(popup);
    write(popup, QUESTION, "질문");
    press(popup, SUBMIT);
    pump_until("조각", || shown(popup, RESULT) == "앞");
    press(desk.settings(), card::REVOKE);
    revoked.store(1, Ordering::SeqCst);
    pump_until("취소", || enabled(popup, SUBMIT));
    let result = shown(popup, RESULT);
    assert!(result.starts_with("앞\n\n[미완료]"), "{result}");
    desk.quit();
}

/// 받은 키를 그대로 되돌려 주는 모델 목록과 답변
fn echoing(ids: fn(&str) -> serde_json::Value, answer: fn(&str) -> Vec<String>) -> Server {
    Server::start(move |request, stream| {
        let bearer = request.header("authorization");
        let key = bearer
            .first()
            .map_or("", |v| v.trim_start_matches("Bearer "));
        if request.first_line().starts_with("GET") {
            return reply(
                stream,
                "200 OK",
                "",
                &json!({ "data": ids(key) }).to_string(),
            );
        }
        stream_head(stream);
        for piece in answer(key) {
            chunk(stream, &text(&piece));
        }
        chunk(stream, &format!("{}{DONE}", finish("stop")));
        end_chunks(stream);
    })
}

fn load(window: HWND) -> String {
    press(window, card::LOAD_MODELS);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    shown(window, card::MESSAGE)
}

/// 상태 폴더 아래 어느 파일에든 이 글이 평문으로 있는지
fn on_disk(folder: &Path, wanted: &str) -> bool {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).any(|path| {
        if path.is_dir() {
            return on_disk(&path, wanted);
        }
        // 잠금 파일은 읽을 수 없고 비어 있다.
        let bytes = fs::read(&path).unwrap_or_default();
        String::from_utf8_lossy(&bytes).contains(wanted)
    })
}

/// 서버가 모델 ID에 섞어 돌려준 키는 목록, 파일, 다른 서버 어디로도 가지 않는다.
#[test]
fn a_key_inside_a_model_id_never_leaves_the_list_request() {
    let ids = |key: &str| {
        if key.is_empty() {
            return json!([{ "id": "safe" }]);
        }
        json!([{ "id": "safe" }, { "id": format!("vision-{key}") }])
    };
    let (a, b) = (echoing(ids, |_| vec!["A".into()]), chat_server("B"));
    for saved in [true, false] {
        let desk = Desk::ready(&url(&a));
        let window = desk.settings();
        write(window, card::KEY, FAKE_KEY);
        if saved {
            press(window, card::SAVE_KEY);
        }
        let message = load(window);
        let listed = dropdown(window, card::MODEL_LIST);
        // 사용자가 마지막 항목을 고르고 적용한다. 그다음 주소만 바꿔 묻는다.
        choose(window, card::MODEL_LIST, listed.len() - 1);
        press(window, card::APPLY);
        let written = desk.file().contains(FAKE_KEY);
        // 모델은 A의 것이라 주소를 바꾸면 비워진다. B의 모델을 새로 적는다.
        write(window, card::ADDRESS, &url(&b));
        assert_eq!(shown(window, card::MODEL), "");
        write(window, card::MODEL, "safe");
        press(window, card::APPLY);
        let popup = desk.capture();
        write(popup, QUESTION, "질문");
        let before = b.requests().len();
        press(popup, SUBMIT);
        answer(true);
        arrived(&b, before + 1);
        let sent = String::from_utf8_lossy(&b.requests()[before].body).into_owned();
        assert!(sent.contains("질문"));
        println!("관찰 저장={saved} 목록 {listed:?} 안내 {message:?} 파일에 키 {written}");
        assert!(!sent.contains(FAKE_KEY));
        assert_eq!(listed, ["safe"]);
        assert!(!written && !message.contains(FAKE_KEY));
        assert!(message.contains(ui_strings(UiLang::Ko).models_withheld));
        assert!(!on_disk(&desk.state.path_of(""), FAKE_KEY));
        desk.quit();
    }

    // 모두 뺐으면 고를 것이 없다고만 알린다. 키가 없는 목록은 그대로다.
    let all = echoing(|key| json!([{ "id": key }]), |_| Vec::new());
    let desk = Desk::ready(&url(&all));
    let window = desk.settings();
    write(window, card::KEY, FAKE_KEY);
    assert_eq!(load(window), ui_strings(UiLang::Ko).models_withheld);
    assert!(dropdown(window, card::MODEL_LIST).is_empty());
    assert!(!enabled(window, card::MODEL_LIST));
    // 8자보다 짧은 키는 보통 이름과 겹칠 수 있어 찾지 않는다.
    write(window, card::KEY, "vision7");
    let message = load(window);
    assert_eq!(dropdown(window, card::MODEL_LIST), ["vision7"]);
    assert!(!message.contains(ui_strings(UiLang::Ko).models_withheld));
    write(window, card::KEY, "vision78");
    assert_eq!(load(window), ui_strings(UiLang::Ko).models_withheld);
    desk.quit();
}

/// 직접 적은 모델 ID나 연결 파일에 이미 있던 모델 ID에 키가 들어 있으면 적용하지도 보내지도 않는다.
#[test]
fn a_key_already_inside_the_model_id_is_refused() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let refused = AppError::ModelHasKey.text(UiLang::Ko);
    let bad = format!("vision-{FAKE_KEY}");
    let desk = Desk::ready(&url(&a));
    let window = desk.settings();
    // 아직 저장하지 않은 키
    write(window, card::KEY, FAKE_KEY);
    write(window, card::MODEL, &bad);
    press(window, card::APPLY);
    assert_eq!(shown(window, card::MESSAGE), refused);
    assert!(!desk.file().contains(FAKE_KEY));
    press(window, card::SAVE_KEY);
    assert!(desk.saved().key_refs.contains_key(LOCAL));
    // 저장한 키. 같은 주소와 키가 풀리는 새 주소
    for address in [url(&a), url(&b)] {
        assert_eq!(apply(window, &address, &bad), refused);
        assert!(!desk.file().contains(FAKE_KEY));
    }

    // 편집기로 적은 값. 이 주소로도, 주소만 바꿔서도, 키를 떼어 내서도 보낼 수 없다.
    for address in [url(&a), url(&b)] {
        desk.edit_local(&address, &bad);
        desk.tray(IDM_RELOAD);
        messages();
        let popup = desk.capture();
        write(popup, QUESTION, "질문");
        press(popup, SUBMIT);
        settle();
        assert!(notice::open_windows().is_empty());
        write(window, card::ADDRESS, &url(&b));
        write(window, card::MODEL, &bad);
        press(window, card::APPLY);
        assert_eq!(shown(window, card::MESSAGE), refused);
        write(window, card::ADDRESS, &address);
        press(window, card::DELETE_KEY);
        assert_eq!(shown(window, card::MESSAGE), refused);
        write(window, card::KEY, "sk-synthetic-another-key");
        press(window, card::SAVE_KEY);
        assert_eq!(shown(window, card::MESSAGE), refused);
        write(window, card::KEY, "");
        assert!(desk.saved().key_refs.contains_key(LOCAL));
        press(popup, SUBMIT);
        settle();
        assert_eq!((questions(&a), questions(&b)), (0, 0));
    }

    // 모델 ID를 고치면 키를 지우고 다시 쓸 수 있다.
    apply(window, &url(&b), "safe");
    press(window, card::DELETE_KEY);
    assert!(desk.saved().key_refs.is_empty());
    let popup = desk.capture();
    write(popup, QUESTION, "질문");
    press(popup, SUBMIT);
    answer(true);
    pump_until("답변", || shown(popup, RESULT) == "B");
    let sent = String::from_utf8_lossy(&b.requests()[0].body).into_owned();
    assert!(!sent.contains(FAKE_KEY));
    desk.quit();
}

/// 답변에 섞여 온 키는 화면, 복사, 자동 저장, 직접 저장, 다음 요청에서 모두 같은 표시로 바뀐다.
#[test]
fn a_key_inside_an_answer_is_masked_everywhere() {
    let answer = |key: &str| {
        let (head, tail) = key.split_at(7);
        ["키는 ", head, tail, "입니다"].map(String::from).to_vec()
    };
    let a = echoing(|_| json!([]), answer);
    let mut app = App::ready(&url(&a));
    app.settings.auto_save_history = true;
    let desk = Desk::from(app);
    let window = desk.settings();
    write(window, card::KEY, FAKE_KEY);
    press(window, card::SAVE_KEY);
    let popup = desk.capture();
    let result = send(popup, "질문");
    COPIED.take();
    press(popup, COPY);
    let copied = COPIED.take();
    TEST_CHOICE.set(Some(desk.state.path_of("고른 이름.md")));
    press(popup, POPUP_SAVE);
    send(popup, "이어서");
    let again = String::from_utf8_lossy(&a.requests()[1].body).into_owned();
    let seen = [
        result.contains(FAKE_KEY),
        copied[0].contains(FAKE_KEY),
        on_disk(&desk.state.path_of(""), FAKE_KEY),
        again.contains(FAKE_KEY),
    ];
    println!("관찰 화면·복사·파일·다음 요청 {seen:?}");
    assert_eq!(seen, [false; 4]);
    let expected = "키는 [***]입니다";
    assert_eq!((result.as_str(), copied[0].as_str()), (expected, expected));
    assert!(again.contains(expected));
    let manual = fs::read_to_string(desk.state.path_of("고른 이름.md")).unwrap();
    assert!(manual.contains(expected));
    desk.quit();
}

/// 키의 앞부분과 같은 끝은 답이 오류나 취소로 끊겨도 화면에 남는다. 8자부터는 가린다.
#[test]
fn an_answer_that_stops_inside_a_key_keeps_its_end() {
    for (sent, expected) in [("끝 sk-sy", "끝 sk-sy"), ("끝 sk-synthetic-7", "끝 [***]")] {
        for cancelled in [false, true] {
            // 취소할 때까지 끝내지 않는다.
            let hold = Arc::new(Mutex::new(()));
            let wait = hold.clone();
            let held = cancelled.then(|| hold.lock().unwrap());
            let a = Server::start(move |_, stream| {
                stream_head(stream);
                chunk(stream, &text("앞 "));
                chunk(stream, &text(sent));
                drop(wait.lock());
                end_chunks(stream);
            });
            let desk = Desk::ready(&url(&a));
            let window = desk.settings();
            write(window, card::KEY, FAKE_KEY);
            press(window, card::SAVE_KEY);
            let popup = desk.capture();
            write(popup, QUESTION, "질문");
            press(popup, SUBMIT);
            if cancelled {
                pump_until("조각", || shown(popup, RESULT) == "앞 끝 ");
                for _ in 0..20 {
                    pump();
                    std::thread::sleep(Duration::from_millis(5));
                }
                press(window, card::REVOKE);
            }
            drop(held);
            pump_until("끊김", || shown(popup, RESULT).contains("[미완료]"));
            let result = shown(popup, RESULT);
            assert!(
                result.starts_with(&format!("앞 {expected}\n\n")),
                "{result}"
            );
            desk.quit();
        }
    }
}

/// 다 쓴 새 파일로 바꿔 놓는 편집기
fn swap_in(path: &Path, text: &str) {
    let draft = path.with_file_name("editor.tmp");
    fs::write(&draft, text).unwrap();
    fs::rename(draft, path).unwrap();
}

/// 안내에 나온 이름의 파일에 실제로 먼저 한 편집이 있다.
#[test]
fn the_conflict_message_names_the_file_that_holds_the_edit() {
    let desk = Desk::ready("http://127.0.0.1:9");
    for (index, lang) in crate::layout::LANGS.into_iter().enumerate() {
        desk.send(crate::win_util::WM_APP_LANGUAGE_CHANGED, index);
        let window = desk.settings();
        let edit = format!("첫 편집 {}", lang.short_label());
        let first = edit.clone();
        AFTER_CHECK.set(Some(Box::new(move |path| swap_in(path, &first))));
        AFTER_SWAP.set(Some(Box::new(|path| swap_in(path, "{}"))));
        let message = apply(window, "http://127.0.0.1:9", "내 값");
        (AFTER_CHECK.take(), AFTER_SWAP.take());
        let kept = fs::read_dir(desk.state.path_of("connections")).unwrap();
        let kept = kept.map(|entry| entry.unwrap().path());
        let holder = kept
            .filter(|path| fs::read_to_string(path).is_ok_and(|text| text == edit))
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .next()
            .unwrap();
        println!("관찰 {holder}: {message}");
        assert!(holder.starts_with("local.json.whathis-kept"), "{holder}");
        assert!(message.contains(" .whathis-kept"), "{message}");
        desk.edit_local("http://127.0.0.1:9", MODEL);
        desk.tray(IDM_RELOAD);
        close(window);
    }
    desk.quit();
}

/// 되돌렸을 때만 그대로라고 한다. 되돌리지 못했으면 두 자리를 확인하라고만 하고, 이전 내용은 안내에 나온 이름의
/// 파일에 있다. 다른 프로그램이 바꿨다는 말은 하지 않는다.
#[test]
fn a_failed_save_says_which_content_is_in_use() {
    let desk = Desk::ready("http://127.0.0.1:9");
    let window = desk.settings();
    let kept = desk.state.path_of("connections\\local.json.whathis-kept");
    // (실패시킬 자리, 제자리에 남는 것, 안내에 있어야 하는 말)
    for (faults, there, words) in [
        (&["access"][..], Some("이전 값"), "파일은 그대로 두었습니다"),
        (&["access", "back"], Some("새 값"), "마치지 못했습니다"),
        (&["access", "back", "undo"], None, "마치지 못했습니다"),
    ] {
        desk.edit_local("http://127.0.0.1:9", "이전 값");
        desk.tray(IDM_RELOAD);
        FAULTS.set(faults.to_vec());
        let message = apply(window, "http://127.0.0.1:9", "새 값");
        FAULTS.take();
        println!("관찰 {faults:?}: {message}");
        assert!(message.contains(words), "{message}");
        assert!(!message.contains("다른 프로그램"), "{message}");
        let there = there.map(String::from);
        let path = desk.state.path_of("connections\\local.json");
        let model = |path: &std::path::Path| {
            let text = fs::read_to_string(path).ok()?;
            let file: serde_json::Value = serde_json::from_str(&text).unwrap();
            Some(file["model"].as_str().unwrap().to_string())
        };
        assert_eq!(model(&path), there);
        let moved = there.as_deref() != Some("이전 값");
        assert_eq!(message.contains(" .whathis-kept"), moved, "{message}");
        assert_eq!(model(&kept), moved.then(|| "이전 값".to_string()));
        let _ = fs::remove_file(&kept);
    }
    desk.quit();
}

/// 저장한 그림을 옮기거나 바꾼 뒤 이어서 저장하면 두 파일을 새 이름으로 함께 남긴다.
#[test]
fn a_moved_picture_starts_a_new_pair() {
    let a = chat_server("답");
    for auto in [true, false] {
        for replaced in [false, true] {
            let mut app = App::ready(&url(&a));
            app.settings.auto_save_history = auto;
            let desk = Desk::from(app);
            let folder = desk.state.history_dir();
            fs::create_dir_all(&folder).unwrap();
            let popup = desk.capture();
            let save = || {
                if !auto {
                    TEST_CHOICE.set(Some(folder.join("대화.md")));
                    press(popup, POPUP_SAVE);
                }
            };
            let notes = || {
                let entries = fs::read_dir(&folder).unwrap().flatten();
                let mut paths: Vec<_> = entries.map(|e| e.path()).collect();
                paths.retain(|path| path.extension().is_some_and(|e| e == "md"));
                paths
            };
            send(popup, "하나");
            save();
            let first = notes().pop().unwrap();
            let picture = first.with_extension("png");
            let (before, png) = (fs::read(&first).unwrap(), fs::read(&picture).unwrap());
            fs::rename(&picture, desk.folder.0.join("옮김.png")).unwrap();
            if replaced {
                fs::write(&picture, "다른 그림").unwrap();
            }
            send(popup, "둘");
            save();
            assert_eq!(notes().len(), 2, "auto={auto} replaced={replaced}");
            let mut others = notes();
            others.retain(|path| *path != first);
            let second = others.pop().unwrap();
            assert_eq!(fs::read(second.with_extension("png")).unwrap(), png);
            let written = fs::read_to_string(&second).unwrap();
            let image = second.with_extension("png");
            let link = format!("](./{})", image.file_name().unwrap().to_string_lossy());
            assert!(written.contains("둘") && written.contains(&link));
            // 남아 있던 파일은 건드리지 않는다.
            assert_eq!(fs::read(&first).unwrap(), before);
            assert_eq!(picture.exists(), replaced);
            // 짝이 맞으면 계속 같은 두 파일을 갱신한다.
            if auto {
                send(popup, "셋");
                assert_eq!(notes().len(), 2);
                assert!(fs::read_to_string(&second).unwrap().contains("셋"));
            }
            desk.quit();
        }
    }
}

/// 안내는 자동 저장이 실제로 켜져 있는지 말한다.
#[test]
fn the_notice_tells_whether_auto_save_is_on() {
    let words = [
        ["꺼져 있습니다", "켜져 있습니다"],
        ["Auto-save is off", "Auto-save is on"],
        ["自動保存はオフです", "自動保存はオンです"],
        ["已关闭", "已开启"],
    ];
    hide();
    for (index, words) in words.into_iter().enumerate() {
        for on in [false, true] {
            let mut app = App::ready("http://127.0.0.1:9");
            app.settings.notice_version = None;
            app.settings.auto_save_history = on;
            app.settings.target_language = crate::config::LANGUAGE_OPTIONS[index].0.into();
            thread_local! {
                static SEEN: std::cell::RefCell<[String; 2]> = std::cell::RefCell::default();
            }
            unsafe extern "system" fn read(_: HWND, _: u32, timer: usize, _: u32) {
                if let Some(window) = notice::open_windows().first() {
                    let _ = KillTimer(None, timer);
                    SEEN.set([notice::BODY, notice::DETAILS].map(|id| shown(*window, id)));
                    press(*window, notice::YES);
                }
            }
            unsafe { SetTimer(None, 0, 10, Some(read)) };
            let icon = HICON::default();
            let settings = &mut app.settings;
            assert!(crate::app::accept_first_notice(icon, settings, &app.state));
            let mut texts = SEEN.take().to_vec();
            // 설정의 개인정보 안내도 같은 글이다.
            let desk = Desk::from(app);
            press(desk.settings(), card::PRIVACY);
            texts.push(shown(notice::open_windows()[0], notice::DETAILS));
            answer(true);
            desk.quit();
            for text in texts {
                assert!(text.contains(words[on as usize]), "{text}");
                assert!(!text.contains(words[!on as usize]), "{text}");
                assert!(!text.contains(['{', '}']), "{text}");
            }
        }
    }
}
