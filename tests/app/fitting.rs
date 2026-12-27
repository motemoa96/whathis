//! 연결이 바뀌어 잠긴 팝업에서도 모든 단추가 보이고 눌리는지, 긴 주소를 끝까지 볼 수 있는지

use crate::screens::*;
use crate::server::{chunk, end_chunks, stream_head, Server};
use crate::win_util::{get_window_text, TEST_DPI};
use crate::*;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetDC, GetTextMetricsW, ReleaseDC, SelectObject, HFONT, TEXTMETRICW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// 연결, 언어, 저장, 폴더, 복사, 재캡처, 설정과 새 대화
const FOOTER: [i32; 8] = [3005, 3006, 3008, 3009, 3010, 3011, 3012, 3014];
const LANGUAGES: [&str; 4] = ["한국어", "영어", "일본어", "중국어"];

fn area(window: HWND) -> RECT {
    let mut area = RECT::default();
    unsafe { GetWindowRect(window, &mut area) }.unwrap();
    area
}

/// 가운데를 눌렀을 때 그 단추가 아닌 다른 창이 받는 단추
fn covered(window: HWND, buttons: &[i32]) -> Vec<i32> {
    let hit = |id: &i32| {
        let button = child(window, *id);
        let area = area(button);
        let middle = POINT {
            x: (area.left + area.right) / 2,
            y: (area.top + area.bottom) / 2,
        };
        let hit = unsafe { WindowFromPoint(middle) };
        hit == button
    };
    buttons.iter().copied().filter(|id| !hit(id)).collect()
}

/// 창이 지금 정한 최소 크기
pub fn smallest(window: HWND) -> POINT {
    let mut limit = MINMAXINFO::default();
    let pointer = LPARAM(&mut limit as *mut MINMAXINFO as isize);
    unsafe { SendMessageW(window, WM_GETMINMAXINFO, WPARAM(0), pointer) };
    limit.ptMinTrackSize
}

/// 사용자가 테두리를 끌어 줄이거나 늘린 것과 같다. 창이 정한 최소 크기보다 작아지지 않는다.
fn resize(window: HWND, width: i32, height: i32) -> (i32, i32) {
    let smallest = smallest(window);
    let (width, height) = (width.max(smallest.x), height.max(smallest.y));
    unsafe { MoveWindow(window, 0, 0, width, height, true) }.unwrap();
    pump();
    let area = area(window);
    (area.right - area.left, area.bottom - area.top)
}

fn answering() -> Server {
    Server::start(|_, stream| {
        stream_head(stream);
        chunk(stream, &format!("{}{}{DONE}", text("답"), finish("stop")));
        end_chunks(stream);
    })
}

fn change(app: &mut App, window: HWND, address: &str) {
    app.approve(address);
    app.use_address(address, MODEL);
    sync(window, &app.sync_state());
    pump_until("안내", || locked(window));
}

fn check_buttons(percent: i32) {
    TEST_DPI.set(Some(96 * percent as u32 / 100));
    let controller = hidden_screen();
    let server = answering();
    let all: Vec<i32> = FOOTER.into_iter().chain([CONTINUE]).collect();
    let (mut seen, mut answers) = (Vec::new(), Vec::new());
    for language in LANGUAGES {
        // 최소 크기, 처음 크기, 큰 크기. 잠기기 전에 정한다.
        for size in [Some((0, 0)), None, Some((1000, 700))] {
            let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
            app.settings.target_language = language.into();
            let window = popup(controller, &app);
            press(window, SUBMIT);
            pump_until("답", || shown(window, RESULT) == "답");
            if let Some((width, height)) = size {
                resize(window, width * percent / 100, height * percent / 100);
            }
            let mut check = |stage: &str, buttons: &[i32]| {
                let area = area(window);
                let size = (area.right - area.left, area.bottom - area.top);
                seen.push((stage.to_string(), size, covered(window, buttons)));
                let smallest = smallest(window);
                assert!(size.0 >= smallest.x && size.1 >= smallest.y, "{stage}");
                let answer = self::area(child(window, RESULT));
                answers.push(answer.bottom - answer.top);
            };
            check("잠기기 전", &FOOTER);
            change(&mut app, window, "http://127.0.0.1:9");
            check("잠긴 뒤", &all);
            resize(window, 700 * percent / 100, 0);
            check("잠긴 뒤 높이만 줄임", &all);
            resize(window, 0, 0);
            check("잠긴 뒤 가장 작게", &all);
            go_on(window);
            check("풀린 뒤", &FOOTER);
            resize(window, 0, 0);
            check("풀린 뒤 가장 작게", &FOOTER);
            unsafe { DestroyWindow(window) }.unwrap();
        }
    }
    let covered: Vec<_> = seen.iter().filter(|(_, _, ids)| !ids.is_empty()).collect();
    println!(
        "관찰 {percent}%: {}번 중 가려진 때 {}번 {covered:?}",
        seen.len(),
        covered.len()
    );
    // 처음 잰 것은 잠기지 않은 가장 작은 창이다. 잠겨도 답변 칸이 그보다 줄지 않는다.
    println!(
        "관찰 {percent}% 답변 칸 높이: 처음 {}, 가장 작을 때 {:?}",
        answers[0],
        answers.iter().min()
    );
    assert!(answers.iter().all(|height| *height >= answers[0]));
    assert!(covered.is_empty());
}

#[test]
fn every_button_can_be_clicked_at_100_percent() {
    check_buttons(100);
}

#[test]
fn every_button_can_be_clicked_at_150_percent() {
    check_buttons(150);
}

#[test]
fn every_button_can_be_clicked_at_200_percent() {
    check_buttons(200);
}

/// 한 줄의 높이
fn line_height(edit: HWND) -> i32 {
    let mut metrics = TEXTMETRICW::default();
    unsafe {
        let font = HFONT(SendMessageW(edit, WM_GETFONT, WPARAM(0), LPARAM(0)).0 as *mut _);
        let dc = GetDC(edit);
        let old = SelectObject(dc, font);
        assert!(GetTextMetricsW(dc, &mut metrics).as_bool());
        SelectObject(dc, old);
        ReleaseDC(edit, dc);
    }
    metrics.tmHeight
}

/// `at`번째 글자가 지금 보이는 줄에 있는지
fn visible(edit: HWND, at: usize) -> bool {
    const EM_LINEFROMCHAR: u32 = 0x00C9;
    const EM_GETFIRSTVISIBLELINE: u32 = 0x00CE;
    let ask = |msg, w| unsafe { SendMessageW(edit, msg, WPARAM(w), LPARAM(0)) }.0 as i32;
    let row = ask(EM_LINEFROMCHAR, at) - ask(EM_GETFIRSTVISIBLELINE, 0);
    let area = area(edit);
    row >= 0 && (row + 1) * line_height(edit) <= area.bottom - area.top
}

/// 호스트와 포트는 창 크기에 상관없이 보이고, 나머지는 스크롤해서 끝까지 볼 수 있다.
#[test]
fn a_long_address_can_be_read_to_the_end() {
    const EM_LINESCROLL: u32 = 0x00B6;
    let controller = hidden_screen();
    let label = "a-very-long-label-of-a-company-name-that-uses-all-63-characters";
    let hosts = [
        "gateway.example.com".to_string(),
        format!("{label}.example.com"),
        format!("{label}.{label}.{label}.{}.example.com", &label[..40]),
    ];
    let paths = [
        "/v1".to_string(),
        format!("{}/v1", "/deployment".repeat(60)),
    ];
    for percent in [100, 150, 200] {
        TEST_DPI.set(Some(96 * percent as u32 / 100));
        for host in &hosts {
            for path in &paths {
                let mut app = App::ready("http://127.0.0.1:9");
                let window = popup(controller, &app);
                change(&mut app, window, &format!("https://{host}:8443{path}"));
                let edit = child(window, LOCK_TARGET);
                let text = get_window_text(edit);
                let port = text.find(":8443").unwrap() + ":8443".len() - 1;
                for (width, height) in [(0, 0), (700, 318), (1000, 700)] {
                    let size = resize(window, width * percent / 100, height * percent / 100);
                    let place = format!("{percent}% {size:?} {}자", text.len());
                    let scroll = |lines: isize| unsafe {
                        SendMessageW(edit, EM_LINESCROLL, WPARAM(0), LPARAM(lines));
                    };
                    scroll(-1000);
                    assert!(visible(edit, 0) && visible(edit, port), "{place}");
                    let whole = visible(edit, text.encode_utf16().count() - 1);
                    let style = unsafe { GetWindowLongPtrW(edit, GWL_STYLE) } as u32;
                    assert_eq!(style & WS_VSCROLL.0 == 0, whole, "{place}");
                    scroll(1000);
                    assert!(visible(edit, text.encode_utf16().count() - 1), "{place}");
                    let buttons: Vec<i32> = FOOTER.into_iter().chain([CONTINUE]).collect();
                    assert_eq!(covered(window, &buttons), [0; 0], "{place}");
                }
                unsafe { DestroyWindow(window) }.unwrap();
            }
        }
    }
}
