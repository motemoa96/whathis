//! 제출이 누른 순간의 연결로 한 번만 나가는지 확인한다. 실제 팝업에 글쇠와 마우스 신호를 넣는다.

use crate::foundation::compat::list_compat_models;
use crate::foundation::error::AppError;
use crate::screens::*;
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::settings_ui::open_settings_window;
use crate::win_util::set_window_text;
use crate::*;
use std::sync::atomic::AtomicBool;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Controls::TBM_SETPOS;
use windows::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

const HOTKEY_KEY: i32 = 4008;
const HOLD_SLIDER: i32 = 4011;

fn post(window: HWND, msg: u32, w: usize, l: isize) {
    unsafe { PostMessageW(window, msg, WPARAM(w), LPARAM(l)) }.unwrap();
}

/// Enter를 새로 누르거나(`false`) 누르고 있어서 되풀이된(`true`) 신호
fn enter(popup: HWND, repeated: bool) {
    let flags = if repeated { 0x401C_0001 } else { 0x001C_0001 };
    let question = child(popup, QUESTION);
    post(question, WM_KEYDOWN, VK_RETURN.0 as usize, flags);
}

fn click(popup: HWND, msg: u32) {
    post(child(popup, SUBMIT), msg, 1, 5 << 16 | 5);
}

fn answering() -> Server {
    Server::start(|_, stream| {
        stream_head(stream);
        chunk(stream, &format!("{}{}{DONE}", text("답"), finish("stop")));
        end_chunks(stream);
    })
}

/// 창과 작업 스레드가 할 일을 모두 마칠 만큼 기다린다.
fn settle() {
    let until = Instant::now() + Duration::from_millis(400);
    while Instant::now() < until {
        pump();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn enabled(popup: HWND) -> bool {
    unsafe { IsWindowEnabled(child(popup, SUBMIT)) }.as_bool()
}

/// 받은 요청 수. PC가 바쁘면 늦게 오므로 이만큼 올 때까지 기다렸다가, 더 오는지도 본다.
#[track_caller]
fn received(server: &Server, expected: usize) -> usize {
    pump_until("요청", || server.requests().len() >= expected);
    settle();
    server.requests().len()
}

#[test]
fn a_submit_never_moves_to_a_connection_chosen_after_it() {
    let controller = hidden_screen();
    let mut leaked = Vec::new();
    let mut lost = Vec::new();
    for way in ["Enter 뒤 변경", "변경이 먼저 처리됨", "누른 채 변경"] {
        for _ in 0..5 {
            let (a, b) = (answering(), answering());
            let mut app = App::ready(&format!("http://127.0.0.1:{}", a.port));
            let window = popup(controller, &app);
            set_window_text(child(window, QUESTION), "A에 쓴 질문");
            let to_b = format!("http://127.0.0.1:{}", b.port);
            app.approve(&to_b);
            app.use_address(&to_b, MODEL);
            let state = app.sync_state();
            assert!(state.connection.is_ok());
            let next = state.clone();
            ON_CHANGE.set(Some(Box::new(move || sync(window, &next))));
            match way {
                "Enter 뒤 변경" => {
                    enter(window, false);
                    post(controller, WM_CHANGE, 0, 0);
                }
                "변경이 먼저 처리됨" => {
                    enter(window, false);
                    sync(window, &state);
                }
                _ => {
                    click(window, WM_LBUTTONDOWN);
                    post(controller, WM_CHANGE, 0, 0);
                    click(window, WM_LBUTTONUP);
                }
            }
            settle();
            leaked.push(b.requests().len());
            lost.push(shown(window, QUESTION) != "A에 쓴 질문");
            assert!(a.requests().len() <= 1);

            // 바뀐 연결을 확인한 뒤에 누르면 그곳으로 한 번 간다.
            if leaked.last() == Some(&0) {
                go_on(window);
                enter(window, false);
                assert_eq!(received(&b, 1), 1, "{way}");
                let sent = String::from_utf8(b.requests()[0].body.clone()).unwrap();
                assert!(sent.contains("A에 쓴 질문"));
            }
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    println!("관찰 B가 받은 요청 {leaked:?}");
    println!("관찰 입력칸에서 사라진 질문 {lost:?}");
    assert!(leaked.iter().all(|n| *n == 0) && !lost.contains(&true));
}

#[test]
fn one_press_sends_one_request_however_long_it_is_held() {
    let refusing = || Server::start(|_, stream| reply(stream, "401 Unauthorized", "", "{}"));
    let controller = hidden_screen();
    let mut observed = Vec::new();
    for (name, server) in [("401", refusing()), ("성공", answering())] {
        let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
        let window = popup(controller, &app);
        set_window_text(child(window, QUESTION), "질문");
        enter(window, false);
        pump_until("첫 답", || {
            server.requests().len() == 1 && enabled(window)
        });
        for _ in 0..5 {
            enter(window, true);
            settle();
        }
        observed.push((name, "누르고 있음", server.requests().len()));
        unsafe { DestroyWindow(window) }.unwrap();
    }
    for (name, server) in [("401", refusing()), ("성공", answering())] {
        let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
        let window = popup(controller, &app);
        press(window, SUBMIT);
        // 답은 이미 왔지만 화면은 아직 기다리는 중이다. 이때 새로 누른 것도 예약하지 않는다.
        std::thread::sleep(Duration::from_millis(400));
        assert!(!enabled(window));
        let question = child(window, QUESTION);
        post(question, WM_KEYDOWN, b'A' as usize, 0x001E_0001);
        enter(window, false);
        post(question, WM_KEYDOWN, b'B' as usize, 0x0030_0001);
        click(window, WM_LBUTTONDOWN);
        click(window, WM_LBUTTONUP);
        pump_until("답", || enabled(window));
        observed.push((name, "처리 중에 누름", received(&server, 1)));
        // 함께 친 다른 글자는 순서대로 남는다.
        assert_eq!(shown(window, QUESTION).to_lowercase(), "ab");
        // 답을 기다리는 동안 누른 Esc는 창을 닫는다.
        press(window, SUBMIT);
        std::thread::sleep(Duration::from_millis(400));
        post(question, WM_KEYDOWN, VK_ESCAPE.0 as usize, 0x0001_0001);
        settle();
        assert!(!alive(window));
    }
    let server = answering();
    let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let window = popup(controller, &app);
    let double = (BN_DOUBLECLICKED as usize) << 16 | SUBMIT as usize;
    post(window, WM_COMMAND, double, 0);
    settle();
    observed.push(("성공", "두 번 클릭의 두 번째", server.requests().len()));
    // 뗐다가 다시 누르면 보낸다.
    enter(window, false);
    pump_until("답", || server.requests().len() == 1 && enabled(window));
    settle();
    enter(window, false);
    let again = received(&server, 2);
    unsafe { DestroyWindow(window) }.unwrap();
    println!("관찰 {observed:?}, 다시 누름 {again}");
    let counts: Vec<_> = observed.iter().map(|o| o.2).collect();
    assert_eq!((counts, again), (vec![1, 1, 1, 1, 0], 2));
}

#[test]
fn a_model_of_only_spaces_is_no_model() {
    let server = Server::start(|request, stream| {
        if request.head.starts_with("GET") {
            reply(stream, "200 OK", "", "{\"data\":[{\"id\":\"목록\"}]}");
        } else {
            reply(stream, "200 OK", "", "{}");
        }
    });
    let address = format!("http://127.0.0.1:{}", server.port);
    let mut observed = Vec::new();
    for model in ["", "   ", "\u{3000}", " \u{3000}\u{2003}\u{a0}"] {
        let mut app = App::ready(&address);
        app.use_address(&address, model);
        let before = server.requests().len();
        app.run("질문");
        observed.push((app.connection().err(), server.requests().len() - before));

        // 목록은 모델 없이도 받을 수 있다.
        let endpoint = app.sync_state().endpoint.unwrap();
        let approved = app.settings.approved(&endpoint).unwrap();
        let listed = list_compat_models(&approved, None, &AtomicBool::new(false));
        assert_eq!(listed.map(|list| list.ids), Ok(vec!["목록".to_string()]));
    }
    println!("관찰 {observed:?}");
    let refused = (Some(AppError::AddressOrModel), 0);
    assert!(observed.iter().all(|o| *o == refused));
}

#[test]
fn values_left_alone_in_the_settings_window_are_saved_as_they_were() {
    let controller = hidden_screen();
    let app = App::fresh();
    let mut settings = Settings::default();
    let open = |settings: &Settings| {
        let icon = HICON::default();
        let sync = SyncState::read(settings, None, &app.state);
        open_settings_window(controller, icon, app.state.clone(), sync).unwrap()
    };
    // Alt+Shift+F13, 수정 글쇠가 없는 F13, 목록에 없는 다른 키
    for (alt, shift, vk) in [
        (true, true, 0x7C),
        (false, false, 0x7C),
        (true, false, 0xBA),
    ] {
        for hold in [200, 2001, 2049, 2999, 3000] {
            settings.hotkey.ctrl = false;
            settings.hotkey.alt = alt;
            settings.hotkey.shift = shift;
            settings.hotkey.vk = vk;
            settings.right_click_hold_ms = hold;
            let window = open(&settings);
            press(window, SAVE);
            let after = saved().unwrap();
            let shown = |s: &Settings| {
                let hotkey = s.hotkey.display_string();
                format!("{hotkey} {}ms", s.right_click_hold_ms)
            };
            let (before, after) = (shown(&settings), shown(&after));
            println!("관찰 {before} -> {after}");
            assert_eq!(before, after);
        }
    }

    // 바꾼 값은 바꾼 대로 저장한다.
    let window = open(&settings);
    choose(window, HOTKEY_KEY, 1);
    let slider = child(window, HOLD_SLIDER);
    unsafe { SendMessageW(slider, TBM_SETPOS, WPARAM(1), LPARAM(10)) };
    press(window, SAVE);
    let after = saved().unwrap();
    assert_eq!((after.hotkey.vk, after.right_click_hold_ms), (0x42, 500));
}
