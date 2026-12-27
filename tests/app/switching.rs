//! 여러 제출 방법과 여러 상태에 연결 변경을 끼워 넣는다. 연결이 바뀐 팝업은 [이 연결로 계속]을
//! 누를 때까지 무엇을 몇 번 눌러도 보내지 않고, 누른 뒤 새로 제출하면 정확히 한 번 간다.

use crate::popup::{start_directly, STARTED};
use crate::screens::*;
use crate::server::{chunk, end_chunks, stream_head, Server};
use crate::win_util::set_window_text;
use crate::*;
use std::cell::Cell;
use std::thread::sleep;
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, IsWindowEnabled, SetFocus, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const OLD: &str = "A에 쓴 질문";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Enter,
    Space,
    Mouse,
    /// 눌림 알림만 큐에 직접 넣는다.
    Told,
    /// 접근성 도구의 `BM_CLICK`
    Tool,
    /// 위의 모두를 섞는다.
    Mixed,
}

const WAYS: [Way; 5] = [Way::Enter, Way::Space, Way::Mouse, Way::Told, Way::Tool];

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    /// 누름과 뗌이 모두 큐에 있다.
    Queued,
    /// 누름은 처리했고 아직 떼지 않았다.
    Held,
    /// 떼어서 A로 보낸 바로 뒤
    JustSent,
    /// A의 답을 기다리는 동안 누름과 뗌이 큐에 있다.
    WaitingQueued,
    /// A의 답을 기다리는 동안 누른 채
    WaitingHeld,
    /// 앞에 Esc가 큐에 있다.
    AfterEscape,
    /// 누르고 있어 되풀이된 신호가 변경 앞뒤에 섞인다.
    Repeating,
}

const STATES: [State; 7] = [
    State::Queued,
    State::Held,
    State::JustSent,
    State::WaitingQueued,
    State::WaitingHeld,
    State::AfterEscape,
    State::Repeating,
];

fn post(window: HWND, msg: u32, w: usize, l: isize) {
    unsafe { PostMessageW(window, msg, WPARAM(w), LPARAM(l)) }.unwrap();
}

const REPEATED: isize = 1 << 30;

fn down(popup: HWND, way: Way, flags: isize) {
    let (question, button) = (child(popup, QUESTION), child(popup, SUBMIT));
    match way {
        Way::Enter => post(question, WM_KEYDOWN, VK_RETURN.0 as usize, flags | 1),
        Way::Space => post(button, WM_KEYDOWN, VK_SPACE.0 as usize, flags | 1),
        Way::Mouse => post(button, WM_LBUTTONDOWN, 1, 5 << 16 | 5),
        // 누름이 따로 없다.
        Way::Told | Way::Tool => {}
        Way::Mixed => {
            for way in WAYS {
                down(popup, way, flags);
            }
            post(button, WM_LBUTTONDBLCLK, 1, 5 << 16 | 5);
        }
    }
}

fn up(popup: HWND, way: Way) {
    let (question, button) = (child(popup, QUESTION), child(popup, SUBMIT));
    let released = 0xC000_0001_u32 as i32 as isize;
    match way {
        Way::Enter => post(question, WM_KEYUP, VK_RETURN.0 as usize, released),
        Way::Space => post(button, WM_KEYUP, VK_SPACE.0 as usize, released),
        Way::Mouse => post(button, WM_LBUTTONUP, 0, 5 << 16 | 5),
        Way::Told => post(popup, WM_COMMAND, SUBMIT as usize, button.0 as isize),
        Way::Tool => post(button, BM_CLICK, 0, 0),
        Way::Mixed => WAYS.into_iter().for_each(|way| up(popup, way)),
    }
}

fn settle(ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        pump();
        sleep(Duration::from_millis(1));
    }
}

/// 받은 요청 수. PC가 바쁘면 늦게 오므로 이만큼 올 때까지 기다렸다가, `ms` 동안 더 오는지도 본다.
#[track_caller]
fn received(server: &Server, expected: usize, ms: u64) -> usize {
    pump_until("요청", || server.requests().len() >= expected);
    settle(ms);
    server.requests().len()
}

fn server(delay: u64) -> Server {
    Server::start(move |_, stream| {
        stream_head(stream);
        sleep(Duration::from_millis(delay));
        chunk(stream, &format!("{}{}{DONE}", text("답"), finish("stop")));
        end_chunks(stream);
    })
}

/// 주소를 B로 바꾸고 열린 창에 알린다.
fn change_to(app: &mut App, window: HWND, address: &str) {
    app.approve(address);
    app.use_address(address, MODEL);
    assert!(app.connection().is_ok());
    refresh(app, window);
}

fn refresh(app: &App, window: HWND) {
    sync(window, &app.sync_state());
}

/// 바뀐 뒤 확인하지 않고 B가 받은 수와, [이 연결로 계속]을 누른 뒤 새 제출로 받은 수. 창이
/// 닫혔으면 뒤의 값은 없다.
fn observe(controller: HWND, way: Way, state: State) -> (usize, Option<usize>) {
    let (a, b) = (server(3000), server(300));
    let mut app = App::ready(&format!("http://127.0.0.1:{}", a.port));
    let to_b = format!("http://127.0.0.1:{}", b.port);
    let window = popup(controller, &app);
    set_window_text(child(window, QUESTION), OLD);
    if matches!(state, State::WaitingQueued | State::WaitingHeld) {
        press(window, SUBMIT);
        pump_until("A 요청", || a.requests().len() == 1);
    }
    match state {
        State::Queued | State::WaitingQueued => {
            down(window, way, 0);
            up(window, way);
        }
        State::Held | State::WaitingHeld => {
            down(window, way, 0);
            pump();
        }
        State::JustSent => {
            down(window, way, 0);
            up(window, way);
            pump();
        }
        State::AfterEscape => {
            let question = child(window, QUESTION);
            post(question, WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
            let released = 0xC000_0001_u32 as i32 as isize;
            post(question, WM_KEYUP, VK_ESCAPE.0 as usize, released);
            down(window, way, 0);
            up(window, way);
        }
        State::Repeating => {
            down(window, way, 0);
            down(window, way, REPEATED);
            pump();
            down(window, way, REPEATED);
        }
    }
    change_to(&mut app, window, &to_b);
    match state {
        State::Held | State::WaitingHeld => up(window, way),
        State::Repeating => {
            // 되풀이된 신호의 시각은 변경보다 뒤다.
            sleep(Duration::from_millis(40));
            down(window, way, REPEATED);
            down(window, way, REPEATED);
            up(window, way);
        }
        _ => {}
    }
    settle(100);
    if alive(window) {
        // 확인하지 않으면 몇 번을 눌러도 나가지 않는다.
        for again in WAYS {
            down(window, again, 0);
            up(window, again);
        }
        settle(60);
    }
    let leaked = b.requests().len();
    assert!(a.requests().len() <= 1, "{way:?} {state:?}");
    if !alive(window) {
        return (leaked, None);
    }

    if leaked == 0 {
        assert_eq!(shown(window, QUESTION), OLD, "{way:?} {state:?}");
        go_on(window);
        settle(60);
        assert_eq!(b.requests().len(), 0, "계속은 보내지 않는다");
        assert_eq!(shown(window, QUESTION), OLD, "{way:?} {state:?}");
        // 섞어 누르면 어느 것이 먼저든 한 건이어야 한다. 서버가 잠시 뒤에 답한다.
        down(window, way, 0);
        up(window, way);
        pump_until("새 제출", || !b.requests().is_empty());
        settle(100);
        for request in b.requests() {
            let sent = String::from_utf8(request.body.clone()).unwrap();
            assert!(sent.contains(OLD) && !sent.contains("assistant"));
        }
    }
    let fresh = b.requests().len() - leaked;
    unsafe { DestroyWindow(window) }.unwrap();
    (leaked, Some(fresh))
}

fn check(way: Way) {
    let controller = hidden_screen();
    let mut wrong = Vec::new();
    for state in STATES {
        let repeats = matches!(way, Way::Enter | Way::Space | Way::Mixed);
        if state == State::Repeating && !repeats {
            println!("관찰 {way:?} {state:?}: 해당 없음. 되풀이되는 신호가 없다.");
            continue;
        }
        let seen: Vec<_> = (0..3).map(|_| observe(controller, way, state)).collect();
        println!("관찰 {way:?} {state:?}: (확인 전, 확인 뒤 새 제출) {seen:?}");
        let fresh = (state != State::AfterEscape).then_some(1);
        if seen != [(0, fresh); 3] {
            wrong.push((way, state, seen));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn enter_never_crosses_a_change() {
    check(Way::Enter);
}

#[test]
fn space_never_crosses_a_change() {
    check(Way::Space);
}

#[test]
fn the_mouse_never_crosses_a_change() {
    check(Way::Mouse);
}

#[test]
fn a_posted_notification_never_crosses_a_change() {
    check(Way::Told);
}

#[test]
fn an_accessibility_click_never_crosses_a_change() {
    check(Way::Tool);
}

#[test]
fn mixed_input_never_crosses_a_change() {
    check(Way::Mixed);
}

fn typed(window: HWND, text: &str) {
    for unit in text.encode_utf16() {
        post(child(window, QUESTION), WM_CHAR, unit as usize, 1);
    }
}

#[test]
fn queued_letters_and_arrows_keep_their_order() {
    let controller = hidden_screen();
    let mut app = App::ready("http://127.0.0.1:9");
    let window = popup(controller, &app);
    let question = child(window, QUESTION);
    typed(window, "새");
    pump();
    typed(window, "글");
    post(question, WM_KEYDOWN, VK_LEFT.0 as usize, 1);
    typed(window, "큰");
    change_to(&mut app, window, "http://127.0.0.1:10");
    pump();
    let text = shown(window, QUESTION);
    println!("관찰 순서: {text}");
    assert_eq!(text, "새큰글");
    unsafe { DestroyWindow(window) }.unwrap();
}

#[test]
fn a_cancelled_question_comes_back_only_into_an_empty_box() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    for new in ["", "새질문"] {
        let (a, b) = (server(3000), server(0));
        let mut app = App::ready(&format!("http://127.0.0.1:{}", a.port));
        let window = popup(controller, &app);
        set_window_text(child(window, QUESTION), OLD);
        press(window, SUBMIT);
        pump_until("A 요청", || a.requests().len() == 1);
        typed(window, new);
        change_to(&mut app, window, &format!("http://127.0.0.1:{}", b.port));
        settle(80);
        seen.push(shown(window, QUESTION));
        assert!(b.requests().is_empty());
        unsafe { DestroyWindow(window) }.unwrap();
    }
    println!("관찰 되돌림: {seen:?}");
    assert_eq!(seen, [OLD, "새질문"]);
}

/// 다른 곳에서 누르기 시작한 스페이스가 단추로 넘어와도 제출이 아니다.
#[test]
fn a_space_already_down_elsewhere_is_not_a_press() {
    let controller = hidden_screen();
    let server = server(0);
    let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let window = popup(controller, &app);
    down(window, Way::Space, REPEATED);
    up(window, Way::Space);
    settle(150);
    assert!(server.requests().is_empty());
    down(window, Way::Space, 0);
    up(window, Way::Space);
    pump_until("새 제출", || !server.requests().is_empty());
    unsafe { DestroyWindow(window) }.unwrap();
}

/// 보이지 않는 질문은 보내지 않는다. 취소된 질문은 입력칸에 보인 뒤에만 다시 낼 수 있다.
#[test]
fn a_cancelled_question_is_shown_before_it_can_be_sent() {
    let controller = hidden_screen();
    let (a, b) = (server(3000), server(0));
    let mut app = App::ready(&format!("http://127.0.0.1:{}", a.port));
    let window = popup(controller, &app);
    set_window_text(child(window, QUESTION), OLD);
    press(window, SUBMIT);
    pump_until("A 요청", || a.requests().len() == 1);
    down(window, Way::Enter, REPEATED);
    change_to(&mut app, window, &format!("http://127.0.0.1:{}", b.port));
    sleep(Duration::from_millis(40));
    let visible = shown(window, QUESTION);
    down(window, Way::Enter, 0);
    settle(200);
    println!(
        "관찰 누를 때 보인 질문 {visible:?}, B가 받은 수 {}, 지금 보이는 질문 {:?}",
        b.requests().len(),
        shown(window, QUESTION)
    );
    assert!(b.requests().is_empty());
    assert_eq!(shown(window, QUESTION), OLD);
    unsafe { DestroyWindow(window) }.unwrap();
}

/// 답을 기다리는 동안 누른 스페이스는, 그 뒤 두 번 클릭이 섞여도 답이 온 뒤 새 제출이 아니다.
#[test]
fn a_double_click_does_not_renew_an_old_space() {
    let controller = hidden_screen();
    let server = server(300);
    let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let window = popup(controller, &app);
    press(window, SUBMIT);
    // 답은 왔지만 화면은 아직 기다리는 중일 때 누른다.
    sleep(Duration::from_millis(600));
    down(window, Way::Space, 0);
    pump_until("답", || {
        shown(window, RESULT) == "답" && enabled(window, SUBMIT)
    });
    sleep(Duration::from_millis(40));
    post(child(window, SUBMIT), WM_LBUTTONDBLCLK, 1, 5 << 16 | 5);
    up(window, Way::Space);
    settle(200);
    println!("관찰 A가 받은 수 {}", server.requests().len());
    assert_eq!(server.requests().len(), 1);
    unsafe { DestroyWindow(window) }.unwrap();
}

/// 스페이스를 떼기 전에 초점이 옮겨지거나 창이 닫히면 누르지 않은 것이다.
#[test]
fn losing_focus_or_closing_cancels_a_held_space() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    for leave in ["초점 이동", "창 닫기", "창 숨김"] {
        let server = server(0);
        let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
        let window = popup(controller, &app);
        let _ = unsafe { SetFocus(child(window, SUBMIT)) };
        down(window, Way::Space, 0);
        pump();
        match leave {
            "초점 이동" => {
                let _ = unsafe { SetFocus(child(window, QUESTION)) };
            }
            "창 닫기" => unsafe { DestroyWindow(window) }.unwrap(),
            _ => {
                let _ = unsafe { ShowWindow(window, SW_HIDE) };
            }
        }
        settle(200);
        seen.push((leave, server.requests().len()));
        if alive(window) {
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    println!("관찰 {seen:?}");
    assert!(seen.iter().all(|(_, sent)| *sent == 0));
}

/// 접근성 도구는 다른 프로그램에서 부르므로 답 직후라도 큐를 기다리지 않고 바로 받는다.
#[test]
fn an_accessibility_click_right_after_an_answer_is_sent() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    for from_outside in [false, true] {
        for wait in [0, 80, 130] {
            let server = server(0);
            let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
            let window = popup(controller, &app);
            press(window, SUBMIT);
            pump_until("답", || shown(window, RESULT) == "답");
            sleep(Duration::from_millis(wait));
            let button = child(window, SUBMIT).0 as usize;
            let click = move || {
                let button = HWND(button as *mut _);
                unsafe { SendMessageW(button, BM_CLICK, WPARAM(0), LPARAM(0)) };
            };
            if from_outside {
                let caller = std::thread::spawn(click);
                pump_until("바깥의 누름", || caller.is_finished());
            } else {
                click();
            }
            seen.push((from_outside, wait, received(&server, 2, 200)));
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    println!("관찰 (바깥 스레드, 답 뒤 ms, 서버가 받은 수) {seen:?}");
    assert!(seen.iter().all(|(_, _, sent)| *sent == 2));
}

/// 답이 끝나 보내기가 풀렸지만 그 앞의 큐가 아직 비지 않은 짧은 사이에도, 바깥에서 직접 부른
/// 누름은 새 질문이다.
#[test]
fn an_outside_call_before_the_queue_is_drained_is_sent() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    for way in [Way::Tool, Way::Told] {
        let server = server(0);
        let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
        let window = popup(controller, &app);
        press(window, SUBMIT);
        // 하나씩 처리하다가 답이 끝난 바로 다음에 멈춘다.
        let limit = Instant::now() + Duration::from_secs(20);
        let mut msg = MSG::default();
        while !enabled(window, SUBMIT) {
            assert!(Instant::now() < limit);
            if unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            }
        }
        let (button, parent) = (child(window, SUBMIT).0 as usize, window.0 as usize);
        let caller = std::thread::spawn(move || {
            let (target, msg, id) = match way {
                Way::Tool => (button, BM_CLICK, 0),
                _ => (parent, WM_COMMAND, SUBMIT as usize),
            };
            let button = LPARAM(if way == Way::Tool { 0 } else { button as isize });
            unsafe { SendMessageW(HWND(target as *mut _), msg, WPARAM(id), button) };
        });
        while unsafe { GetQueueStatus(QS_SENDMESSAGE) } == 0 {
            assert!(Instant::now() < limit);
            sleep(Duration::from_millis(1));
        }
        pump_until("바깥의 누름", || caller.is_finished());
        seen.push((way, received(&server, 2, 200)));
        unsafe { DestroyWindow(window) }.unwrap();
    }
    println!("관찰 큐가 비기 전에 바깥에서 직접 부름: {seen:?}");
    assert!(seen.iter().all(|(_, sent)| *sent == 2));
}

/// 큐가 가득 차 완료 표식을 넣지 못해도, 먼저 넣은 누름만 버리고 큐가 빈 뒤의 누름은 받는다.
#[test]
fn timed_a_full_queue_does_not_drop_later_clicks() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    for way in [Way::Tool, Way::Told] {
        let server = server(0);
        let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
        let window = popup(controller, &app);
        press(window, SUBMIT);
        // 답이 모두 도착했지만 이 창은 아직 처리하지 않았다.
        sleep(Duration::from_millis(300));
        up(window, way);
        let mut msg = MSG::default();
        let limit = Instant::now() + Duration::from_secs(20);
        let mut full = 0;
        while !enabled(window, SUBMIT) {
            assert!(Instant::now() < limit);
            if unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                // 처리하는 동안 표식을 넣을 자리가 없게 한다.
                while unsafe { PostMessageW(controller, WM_NULL, WPARAM(0), LPARAM(0)) }.is_ok() {
                    full += 1;
                }
                unsafe { DispatchMessageW(&msg) };
            }
        }
        assert!(full > 0);
        // 대신 켠 타이머가 큐가 비기 전에 와도 풀지 않는다.
        unsafe { SendMessageW(window, WM_TIMER, WPARAM(3), LPARAM(0)) };
        // 큐가 비기 전에 넣은 것은 빈 뒤에도 보내지 않는다.
        let once = received(&server, 1, 300);
        up(window, way);
        seen.push((way, once, received(&server, 2, 300)));
        unsafe { DestroyWindow(window) }.unwrap();
    }
    println!("관찰 큐가 가득 참 (방법, 답 전에 넣은 뒤, 큐가 빈 뒤에 넣은 뒤) {seen:?}");
    assert!(seen
        .iter()
        .all(|(_, once, twice)| (*once, *twice) == (1, 2)));
}

/// 잠기지 않았을 때도 어느 단추에서든 Esc로 닫는다. 보내기를 누른 채여도 보내지 않는다.
#[test]
fn escape_closes_the_popup_from_every_button() {
    let controller = hidden_screen();
    let server = server(0);
    let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let mut seen = Vec::new();
    let everywhere = [
        SUBMIT, QUESTION, RESULT, 3001, 3005, 3006, 3008, 3009, 3010, 3011, 3012, 3014,
    ];
    for (from, held) in everywhere
        .map(|id| (id, false))
        .into_iter()
        .chain([(SUBMIT, true)])
    {
        let window = popup(controller, &app);
        let _ = unsafe { SetFocus(child(window, from)) };
        if held {
            post(child(window, from), WM_KEYDOWN, VK_SPACE.0 as usize, 1);
        }
        post(child(window, from), WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
        settle(30);
        seen.push((from, held, !alive(window)));
        if alive(window) {
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    println!("관찰 (초점, 스페이스를 누른 채, Esc로 닫힘) {seen:?}");
    assert!(seen.iter().all(|(_, _, closed)| *closed));
    assert_eq!(server.connections(), 0);
}

/// 완료 알림이 큐에 있고 보내기가 아직 비활성일 때 그 뒤에 넣은 누름은 새 질문이 아니다.
#[test]
fn a_notification_queued_before_the_answer_is_shown_is_not_a_new_question() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    for way in [Way::Tool, Way::Told, Way::Mixed] {
        for _ in 0..3 {
            let server = server(0);
            let app = App::ready(&format!("http://127.0.0.1:{}", server.port));
            let window = popup(controller, &app);
            press(window, SUBMIT);
            // 답이 모두 도착했지만 이 창은 아직 처리하지 않았다.
            sleep(Duration::from_millis(300));
            assert!(!enabled(window, SUBMIT));
            if way == Way::Mixed {
                up(window, Way::Told);
                up(window, Way::Tool);
            }
            up(window, way);
            pump_until("답", || enabled(window, SUBMIT));
            let once = received(&server, 1, 400);
            // 답이 보인 뒤에 넣은 것은 새 질문이다.
            up(window, Way::Tool);
            seen.push((way, once, received(&server, 2, 200)));
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    println!("관찰 (방법, 답 전에 넣은 뒤 받은 수, 답 뒤에 넣은 뒤 받은 수) {seen:?}");
    assert!(seen
        .iter()
        .all(|(_, once, twice)| (*once, *twice) == (1, 2)));
}

/// 보인 연결로 되돌아와도, 그 사이에 누른 것과 바뀌기 전에 누르던 것은 확인이 아니다.
#[test]
fn a_confirmation_does_not_survive_a_round_trip() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    for case in [
        "바뀐 동안 누름",
        "누른 뒤 왕복",
        "누른 채 왕복",
        "큐에 넣고 왕복",
    ] {
        for _ in 0..3 {
            let (b, c) = (server(0), server(0));
            let [to_b, to_c] = [&b, &c].map(|s| format!("http://127.0.0.1:{}", s.port));
            let mut app = App::ready("http://127.0.0.1:9");
            let window = popup(controller, &app);
            change_to(&mut app, window, &to_b);
            pump_until("안내", || locked(window));
            // 안내가 보인 뒤 큐가 비어야 눌린다.
            settle(30);
            let button = child(window, CONTINUE);
            let tap = |msg, w| unsafe { SendMessageW(button, msg, WPARAM(w), LPARAM(5 << 16 | 5)) };
            match case {
                "누른 뒤 왕복" => drop(tap(BM_CLICK, 0)),
                "누른 채 왕복" => drop(tap(WM_LBUTTONDOWN, 1)),
                "큐에 넣고 왕복" => post(button, BM_CLICK, 0, 0),
                _ => {}
            }
            change_to(&mut app, window, &to_c);
            if case == "바뀐 동안 누름" {
                tap(BM_CLICK, 0);
            }
            change_to(&mut app, window, &to_b);
            if case == "누른 채 왕복" {
                tap(WM_LBUTTONUP, 0);
            }
            settle(100);
            let still = locked(window);
            press(window, SUBMIT);
            settle(50);
            let early = b.connections() + c.connections();
            // 다시 누르면 풀린다.
            if still {
                go_on(window);
                press(window, SUBMIT);
                pump_until("B", || b.requests().len() == 1);
            }
            seen.push((case, still, early));
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    println!("관찰 (경우, 잠김 유지, 확인 전 전송) {seen:?}");
    assert!(seen.iter().all(|(_, still, early)| *still && *early == 0));
}

/// 잠긴 동안 초점이 어디에 있든, 없어졌든 Tab으로 [이 연결로 계속]에 간다.
#[test]
fn tab_reaches_the_continue_button_from_anywhere() {
    let controller = hidden_screen();
    let mut seen = Vec::new();
    let everywhere = [
        RESULT,
        LOCK_TARGET,
        3001,
        3005,
        3006,
        3008,
        3009,
        3010,
        3011,
        3012,
    ];
    for from in everywhere.into_iter().map(Some).chain([None]) {
        let mut app = App::ready("http://127.0.0.1:9");
        let window = popup(controller, &app);
        change_to(&mut app, window, "http://127.0.0.1:10");
        pump_until("안내", || locked(window));
        // 초점이 없으면 글쇠는 활성 창에 WM_SYSKEYDOWN으로 온다.
        let (target, msg) = match from {
            Some(id) => (child(window, id), WM_KEYDOWN),
            None => (window, WM_SYSKEYDOWN),
        };
        let focus = from.map_or(HWND::default(), |id| child(window, id));
        let _ = unsafe { SetFocus(focus) };
        post(target, msg, VK_TAB.0 as usize, 1);
        settle(30);
        let reached = unsafe { GetFocus() } == child(window, CONTINUE);
        // Alt와 함께 누른 Tab은 Windows의 것이다.
        let _ = unsafe { SetFocus(focus) };
        post(window, WM_SYSKEYDOWN, VK_TAB.0 as usize, 1 << 29 | 1);
        settle(30);
        assert!(unsafe { GetFocus() } != child(window, CONTINUE));
        let _ = unsafe { SetFocus(focus) };
        post(target, msg, VK_ESCAPE.0 as usize, 1);
        settle(30);
        seen.push((from, reached, !alive(window)));
        if alive(window) {
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    println!("관찰 (초점, Tab으로 도달, Esc로 닫힘) {seen:?}");
    assert!(seen.iter().all(|(_, reached, closed)| *reached && *closed));
}

/// 보내기에 초점이 있을 때 잠기면 그 단추가 비활성이 되어도 키보드로 이어 갈 수 있다.
#[test]
fn a_lock_does_not_strand_the_keyboard() {
    let controller = hidden_screen();
    let mut app = App::ready("http://127.0.0.1:9");
    let window = popup(controller, &app);
    let _ = unsafe { SetFocus(child(window, SUBMIT)) };
    change_to(&mut app, window, "http://127.0.0.1:10");
    pump_until("안내", || locked(window));
    let focus = unsafe { GetFocus() };
    println!(
        "관찰 잠긴 뒤 초점이 보내기에 남음: {}",
        focus == child(window, SUBMIT)
    );
    let (target, msg) = if focus.is_invalid() {
        (window, WM_SYSKEYDOWN)
    } else {
        (focus, WM_KEYDOWN)
    };
    post(target, msg, VK_TAB.0 as usize, 1);
    settle(30);
    assert!(unsafe { GetFocus() } == child(window, CONTINUE));
    unsafe { DestroyWindow(window) }.unwrap();
}

fn enabled(window: HWND, id: i32) -> bool {
    unsafe { IsWindowEnabled(child(window, id)) }.as_bool()
}

/// 종류, 주소, 모델, 키가 바뀌면 잠기고, 다른 설정이나 같은 연결의 알림으로는 잠기지 않는다.
#[test]
fn every_part_of_the_connection_locks_an_open_popup() {
    let controller = hidden_screen();
    let server = server(0);
    let address = format!("http://127.0.0.1:{}", server.port);
    let changes: [(&str, bool, fn(&mut App, &str)); 7] = [
        ("같은 연결", false, |app, _| app.reload()),
        ("언어", false, |app, _| {
            app.settings.target_language = "영어".into()
        }),
        ("주소", true, |app, at| {
            app.use_address(&format!("{at}/other/v1"), MODEL)
        }),
        ("모델", true, |app, at| app.use_address(at, "다른 모델")),
        ("키", true, |app, _| {
            app.settings.key_refs = [(LOCAL.into(), "새 키".into())].into()
        }),
        ("종류", true, |app, _| app.settings.connection = None),
        // 동의는 연결이 아니다. 철회하면 다음에 보낼 때 다시 묻는다.
        ("동의", false, |app, _| {
            app.settings.approved_destinations.clear()
        }),
    ];
    for (name, locks, change) in changes {
        let mut app = App::ready(&address);
        let window = popup(controller, &app);
        set_window_text(child(window, QUESTION), OLD);
        press(window, SUBMIT);
        pump_until("답", || {
            shown(window, RESULT) == "답" && enabled(window, SUBMIT)
        });
        let focus = unsafe { GetFocus() };
        change(&mut app, &address);
        refresh(&app, window);
        assert_eq!(enabled(window, SUBMIT), !locks, "{name}");
        settle(60);
        assert_eq!(
            (locked(window), enabled(window, SUBMIT)),
            (locks, !locks),
            "{name}"
        );
        // 초점을 옮기지 않고, 받은 답은 남고, 질문은 고칠 수 있다.
        assert_eq!(unsafe { GetFocus() }, focus);
        assert_eq!(shown(window, RESULT), "답");
        assert!(enabled(window, QUESTION));
        for button in [3001, 3008, 3009, 3010, 3011, 3012] {
            assert!(enabled(window, button));
        }
        if locks {
            // 원래 연결로 돌아와도 저절로 풀리지 않는다.
            let same = App::ready(&address);
            refresh(&same, window);
            settle(60);
            assert!(locked(window) && !enabled(window, SUBMIT), "{name}");
            assert!(shown(window, LOCK_TARGET).contains(&address));
            assert!(shown(window, LOCK_TARGET).contains(MODEL));
            go_on(window);
            assert!(enabled(window, SUBMIT));
            assert_ne!(shown(window, RESULT), "답");
        }
        unsafe { DestroyWindow(window) }.unwrap();
    }
    assert_eq!(server.requests().len(), 7);
}

/// 새 주소에 동의하지 않았으면 계속을 눌러도 나가지 않는다.
#[test]
fn continuing_does_not_replace_the_consent() {
    let controller = hidden_screen();
    let (a, b) = (server(0), server(0));
    let mut app = App::ready(&format!("http://127.0.0.1:{}", a.port));
    let window = popup(controller, &app);
    app.use_address(&format!("http://127.0.0.1:{}", b.port), MODEL);
    refresh(&app, window);
    go_on(window);
    press(window, SUBMIT);
    settle(100);
    assert_eq!((a.connections(), b.connections()), (0, 0));
    unsafe { DestroyWindow(window) }.unwrap();
}

/// 계속 단추의 누름, 뗌, 알림을 모두 넣는다.
fn press_continue(window: HWND, begin: bool, end: bool) {
    let button = child(window, CONTINUE);
    let released = 0xC000_0001_u32 as i32 as isize;
    if begin {
        post(button, WM_KEYDOWN, VK_SPACE.0 as usize, 1);
        post(button, WM_LBUTTONDOWN, 1, 5 << 16 | 5);
    }
    if end {
        post(button, WM_LBUTTONUP, 0, 5 << 16 | 5);
        post(button, WM_KEYUP, VK_SPACE.0 as usize, released);
    }
}

/// 단추가 나타나기 전에 큐에 있던 입력은 계속을 누른 것이 아니다.
#[test]
fn input_from_before_the_button_appeared_does_not_continue() {
    let controller = hidden_screen();
    let mut app = App::ready("http://127.0.0.1:9");
    let window = popup(controller, &app);
    press_continue(window, true, true);
    post(child(window, CONTINUE), BM_CLICK, 0, 0);
    post(window, WM_COMMAND, CONTINUE as usize, 0);
    press_continue(window, true, false);
    change_to(&mut app, window, "http://127.0.0.1:10");
    press(window, CONTINUE);
    settle(60);
    assert!(locked(window));
    press_continue(window, false, true);
    // 다른 곳에서 누르고 있던 글쇠
    post(
        child(window, CONTINUE),
        WM_KEYDOWN,
        VK_SPACE.0 as usize,
        REPEATED | 1,
    );
    press_continue(window, false, true);
    settle(60);
    assert!(locked(window));
    // 보인 뒤에 새로 누르면 풀린다. Tab으로 옮겨 가 스페이스로 누를 수 있다.
    let question = child(window, QUESTION);
    let _ = unsafe { SetFocus(question) };
    post(question, WM_KEYDOWN, VK_TAB.0 as usize, 1);
    pump();
    assert_eq!(unsafe { GetFocus() }, child(window, CONTINUE));
    post(child(window, CONTINUE), WM_KEYDOWN, VK_RETURN.0 as usize, 1);
    settle(30);
    assert!(locked(window), "기본 단추가 아니다");
    down_up_space(child(window, CONTINUE));
    pump_until("풀림", || !locked(window));
    assert_eq!(unsafe { GetFocus() }, question);
    unsafe { DestroyWindow(window) }.unwrap();
}

fn down_up_space(button: HWND) {
    post(button, WM_KEYDOWN, VK_SPACE.0 as usize, 1);
    post(
        button,
        WM_KEYUP,
        VK_SPACE.0 as usize,
        0xC000_0001_u32 as i32 as isize,
    );
}

/// 보인 연결과 누른 때의 연결이 다르면 풀지 않고 새 연결을 다시 보인다.
#[test]
fn a_second_change_needs_a_second_confirmation() {
    let controller = hidden_screen();
    for way in [
        "누른 채 변경",
        "누른 직후 변경",
        "알림 뒤 변경",
        "변경 직후 알림",
    ] {
        let (b, c) = (server(0), server(0));
        let at = |server: &Server| format!("http://127.0.0.1:{}", server.port);
        let mut app = App::ready("http://127.0.0.1:9");
        let window = popup(controller, &app);
        change_to(&mut app, window, &at(&b));
        pump_until("B 안내", || locked(window));
        assert!(shown(window, LOCK_TARGET).contains(&at(&b)));
        match way {
            "누른 채 변경" => {
                press_continue(window, true, false);
                pump();
                change_to(&mut app, window, &at(&c));
                settle(60);
                press_continue(window, false, true);
            }
            "누른 직후 변경" => {
                press_continue(window, true, true);
                pump();
                change_to(&mut app, window, &at(&c));
            }
            "알림 뒤 변경" => {
                press(window, CONTINUE);
                change_to(&mut app, window, &at(&c));
            }
            _ => {
                change_to(&mut app, window, &at(&c));
                press(window, CONTINUE);
            }
        }
        settle(100);
        let still = locked(window);
        press(window, SUBMIT);
        settle(100);
        println!(
            "관찰 {way}: 잠김 {still}, B {}, C {}",
            b.requests().len(),
            c.requests().len()
        );
        assert!(still, "{way}");
        assert!(shown(window, LOCK_TARGET).contains(&at(&c)));
        assert_eq!((b.connections(), c.connections()), (0, 0));
        go_on(window);
        press(window, SUBMIT);
        pump_until("C", || c.requests().len() == 1);
        assert_eq!(b.connections(), 0);
        unsafe { DestroyWindow(window) }.unwrap();
    }
}

/// 접근성 도구가 계속을 눌러도, 먼저 눌러 둔 제출은 잠긴 것으로 처리한다.
#[test]
fn a_submit_queued_before_continuing_is_dropped() {
    let controller = hidden_screen();
    for way in [Way::Enter, Way::Space, Way::Mouse, Way::Told, Way::Tool] {
        let b = server(0);
        let mut app = App::ready("http://127.0.0.1:9");
        let window = popup(controller, &app);
        change_to(&mut app, window, &format!("http://127.0.0.1:{}", b.port));
        pump_until("안내", || locked(window));
        down(window, way, 0);
        up(window, way);
        let button = child(window, CONTINUE);
        unsafe { SendMessageW(button, BM_CLICK, WPARAM(0), LPARAM(0)) };
        settle(100);
        assert!(!locked(window));
        assert_eq!(b.connections(), 0, "{way:?}");
        unsafe { DestroyWindow(window) }.unwrap();
    }
}

/// 잠금 검사 두 곳이 각각 막는다.
#[test]
fn both_checks_stop_a_locked_popup_on_their_own() {
    let controller = hidden_screen();
    let b = server(0);
    let mut app = App::ready("http://127.0.0.1:9");
    let window = popup(controller, &app);
    change_to(&mut app, window, &format!("http://127.0.0.1:{}", b.port));
    pump_until("안내", || locked(window));
    set_window_text(child(window, QUESTION), OLD);
    let before = STARTED.get();
    down(window, Way::Told, 0);
    down(window, Way::Enter, 0);
    settle(60);
    assert_eq!(STARTED.get(), before);
    start_directly(window);
    settle(100);
    assert_eq!((b.connections(), shown(window, QUESTION)), (0, OLD.into()));
    unsafe { DestroyWindow(window) }.unwrap();
}

thread_local! {
    static POPUP: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    /// 팝업이 상태를 해제한 뒤에 팝업의 자식 창 처리로 들어온 메시지 수
    static TOO_LATE: Cell<u32> = const { Cell::new(0) };
}

/// 팝업이 바꿔 둔 자식 창 처리 앞에 끼어든다. 원래 처리는 창 속성에 적어 둔다.
unsafe extern "system" fn watch(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if GetWindowLongPtrW(POPUP.get(), GWLP_USERDATA) == 0 {
        TOO_LATE.set(TOO_LATE.get() + 1);
        return DefWindowProcW(hwnd, msg, w, l);
    }
    let inner = GetPropW(hwnd, w!("inner")).0 as isize;
    CallWindowProcW(
        std::mem::transmute::<isize, WNDPROC>(inner),
        hwnd,
        msg,
        w,
        l,
    )
}

/// 닫힌 팝업의 상태를 자식 창이 다시 읽으면 메모리 오류가 된다.
#[test]
fn closing_detaches_the_controls_before_the_state_is_gone() {
    let controller = hidden_screen();
    let app = App::ready("http://127.0.0.1:9");
    let window = popup(controller, &app);
    POPUP.set(window);
    for id in [QUESTION, SUBMIT, CONTINUE] {
        let control = child(window, id);
        unsafe {
            let watch = watch as *const () as isize;
            let inner = SetWindowLongPtrW(control, GWLP_WNDPROC, watch);
            SetPropW(control, w!("inner"), HANDLE(inner as *mut _)).unwrap();
        }
    }
    unsafe { DestroyWindow(window) }.unwrap();
    println!("관찰 해제 뒤에 온 메시지: {}", TOO_LATE.get());
    assert_eq!(TOO_LATE.get(), 0);
}

/// 메시지 시계가 0으로 돌아가는 순간에도 앞뒤를 바로 가린다.
#[test]
fn the_clock_may_wrap_between_a_press_and_a_change() {
    let stops = |barrier, pressed| popup::Barrier::at(barrier).stops(pressed);
    for (barrier, pressed, expected) in [
        (1000, 999, true),
        (1000, 1000, true),
        (1000, 1016, false),
        (5, u32::MAX - 10, true),
        (u32::MAX, u32::MAX, true),
        (u32::MAX - 10, 5, false),
    ] {
        assert_eq!(stops(barrier, pressed), expected, "{barrier} {pressed}");
    }
}
