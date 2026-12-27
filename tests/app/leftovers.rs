//! 팝업에 예전 그림이 남지 않는지. 화면에 그려져 있는 그대로 찍은 그림을 처음부터 다시 그리게 한 그림과
//! 비교한다. `PrintWindow`는 새로 그리게 하므로 쓰지 않는다.

use crate::config::LANGUAGE_OPTIONS;
use crate::desk::{write, NEW_CHAT};
use crate::fitting::smallest;
use crate::i18n::ui_strings;
use crate::screens::*;
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::win_util::TEST_DPI;
use crate::*;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::*;

const LANGUAGE_BUTTON: i32 = 3006;
const COPY: i32 = 3010;

pub struct Picture {
    width: i32,
    height: i32,
    pixels: Vec<[u8; 4]>,
}

/// 지금 창에 그려져 있는 것. 창에게 그리라고 하지 않는다.
pub fn on_screen(window: HWND) -> Picture {
    let mut area = RECT::default();
    unsafe { GetClientRect(window, &mut area) }.unwrap();
    let (width, height) = (area.right, area.bottom);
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
    let pixels = unsafe {
        let from = GetDC(window);
        let dc = CreateCompatibleDC(from);
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, bitmap);
        BitBlt(dc, 0, 0, width, height, from, 0, 0, SRCCOPY).unwrap();
        let _ = GdiFlush();
        let count = (width * height) as usize;
        let pixels = std::slice::from_raw_parts(bits as *const [u8; 4], count);
        let pixels = pixels.iter().map(|&[b, g, r, _]| [b, g, r, 0]).collect();
        SelectObject(dc, old);
        let _ = (DeleteObject(bitmap), DeleteDC(dc));
        ReleaseDC(window, from);
        pixels
    };
    Picture {
        width,
        height,
        pixels,
    }
}

/// 창과 모든 단추를 처음부터 다시 그리게 한다.
fn redraw(window: HWND) {
    let all = RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW;
    let _ = unsafe { RedrawWindow(window, None, None, all) };
    pump();
}

/// 두 그림이 다른 곳을 둘러싼 네모
fn difference(a: &Picture, b: &Picture) -> Option<(i32, i32, i32, i32)> {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut area: Option<(i32, i32, i32, i32)> = None;
    for (at, _) in a
        .pixels
        .iter()
        .zip(&b.pixels)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
    {
        let (x, y) = (at as i32 % a.width, at as i32 / a.width);
        let (l, t, r, d) = area.unwrap_or((x, y, x, y));
        area = Some((l.min(x), t.min(y), r.max(x), d.max(y)));
    }
    area
}

pub fn save(picture: &Picture, path: &Path) {
    let file = fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, picture.width as u32, picture.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let rgb: Vec<u8> = picture
        .pixels
        .iter()
        .flat_map(|&[b, g, r, _]| [r, g, b])
        .collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&rgb)
        .unwrap();
}

/// 팝업 하나와 그 창에 할 수 있는 일
struct Seat {
    app: App,
    window: HWND,
    address: String,
    server: Arc<AtomicUsize>,
    /// 확인하기 전에 한 일
    done: Vec<String>,
}

impl Seat {
    fn open(
        controller: HWND,
        (server, level): &(Server, Arc<AtomicUsize>),
        (name, model): (&str, &str),
    ) -> Self {
        let address = format!("http://127.0.0.1:{}", server.port);
        let mut app = App::ready(&address);
        app.approve("http://127.0.0.1:9");
        write_connection(&mut app, &address, name, model);
        Self {
            window: popup(controller, &app),
            app,
            address,
            server: level.clone(),
            done: Vec::new(),
        }
    }

    /// 연결의 이름과 모델을 바꾼다. 주소도 바뀌면 창이 잠긴다.
    fn connect(&mut self, address: &str, name: &str, model: &str) {
        self.done.push(format!("연결 {name} {model}"));
        let before = self.app.sync_state().link();
        write_connection(&mut self.app, address, name, model);
        let now = self.app.sync_state();
        sync(self.window, &now);
        if now.link() != before {
            // 안내는 앞서 들어온 입력을 모두 처리한 뒤에 바뀐다.
            let label = format!("{name} ({model})");
            pump_until("잠금 안내", || {
                shown(self.window, LOCK_TARGET).contains(&label)
            });
        }
    }

    fn language(&mut self, index: usize) {
        self.done.push(format!("언어 {index}"));
        self.app.settings.target_language = LANGUAGE_OPTIONS[index].0.into();
        sync(self.window, &self.app.sync_state());
    }

    fn resize(&mut self, width: i32, height: i32, percent: i32) {
        self.done.push(format!("크기 {width}x{height}"));
        // 테두리를 끌 때처럼 창이 정한 최소 크기보다 작아지지 않는다.
        let least = smallest(self.window);
        let width = least.x.max(width * percent / 100);
        let height = least.y.max(height * percent / 100);
        unsafe { MoveWindow(self.window, 0, 0, width, height, true) }.unwrap();
    }

    fn ask(&mut self, question: &str) {
        self.done.push(format!("보냄 {question}"));
        write(self.window, QUESTION, question);
        press(self.window, SUBMIT);
    }

    fn press(&mut self, id: i32) {
        self.done.push(format!("단추 {id}"));
        press(self.window, id);
    }

    fn wait(&mut self, what: &str, done: impl Fn(HWND) -> bool) {
        self.done.push(what.into());
        pump_until(what, || done(self.window));
    }

    /// 서버가 끝까지 답하게 하고 기다린다. 연결이 바뀌어 잠겼으면 계속한다.
    fn rest(&mut self) {
        self.server.store(ALL, Ordering::SeqCst);
        self.done.push("끝".into());
        // 막 바뀐 연결은 한 번 눌러서 풀리지 않을 수 있다. 누를 때마다 타이머가 새로 돈다.
        let pressed = std::cell::Cell::new(None::<Instant>);
        pump_until("끝", || {
            let waited = pressed
                .get()
                .is_none_or(|at| at.elapsed().as_millis() > 150);
            if locked(self.window) && waited {
                press(self.window, CONTINUE);
                pressed.set(Some(Instant::now()));
            }
            can_send(self.window)
        });
        self.server.store(NOTHING, Ordering::SeqCst);
    }

    /// 남은 메시지를 처리하고 지금 그려진 것이 새로 그린 것과 같은지 본다. 돌려주는 그림은 새로 그리기
    /// 전에 찍은 것이다.
    fn check(&mut self, wrong: &mut Vec<String>) -> Picture {
        // 깜빡이는 커서는 찍을 때마다 다르다.
        let _ = unsafe { HideCaret(None) };
        pump();
        let before = on_screen(self.window);
        redraw(self.window);
        let after = on_screen(self.window);
        let steps = std::mem::take(&mut self.done).join(" > ");
        let state = shown(self.window, STATUS);
        if let Some(area) = difference(&before, &after) {
            wrong.push(format!("{steps} [{state}] {area:?}"));
        }
        before
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

fn write_connection(app: &mut App, address: &str, name: &str, model: &str) {
    app.write_local(&server_file(address, model).replace(NAME, name));
    app.reload();
}

fn can_send(window: HWND) -> bool {
    unsafe { IsWindowEnabled(child(window, SUBMIT)) }.as_bool()
}

/// 서버가 어디까지 답할지
const NOTHING: usize = 0;
const FIRST: usize = 1;
const ALL: usize = 2;

/// 단계마다 멈춰 있을 수 있는 서버. 질문에 `실패`가 있으면 거절한다.
fn held_server() -> (Server, Arc<AtomicUsize>) {
    let level = Arc::new(AtomicUsize::new(NOTHING));
    let now = level.clone();
    let server = Server::start(move |request, stream| {
        let wait = |level| {
            let limit = Instant::now() + Duration::from_secs(20);
            while now.load(Ordering::SeqCst) < level && Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        wait(FIRST);
        if String::from_utf8_lossy(&request.body).contains("실패") {
            return reply(stream, "500 Internal Server Error", "", "");
        }
        stream_head(stream);
        chunk(stream, &text("답"));
        wait(ALL);
        chunk(stream, &format!("{}{DONE}", finish("stop")));
        end_chunks(stream);
    });
    (server, level)
}

const NAMES: [(&str, &str); 4] = [
    ("새 서버", "gemma4:latest"),
    ("a", "b"),
    (
        "아주 긴 이름을 붙인 회사의 공용 서버",
        "organization/vision-model-large-instruct",
    ),
    ("서버", "gpt-oss:120b-cloud"),
];

/// 상태 글이 바뀌는 순서대로, 그리고 그 사이에 창과 연결을 바꾸며 단계마다 본다.
fn every_stage(percent: i32) {
    TEST_DPI.set(Some(96 * percent as u32 / 100));
    let controller = hidden_screen();
    let server = held_server();
    let folder = std::env::var("WHATHIS_PICTURES").map(PathBuf::from).ok();
    let mut wrong = Vec::new();
    for (index, (name, model)) in NAMES.into_iter().enumerate() {
        let mut seat = Seat::open(controller, &server, (name, model));
        seat.check(&mut wrong);
        seat.ask("");
        seat.check(&mut wrong);
        server.1.store(FIRST, Ordering::SeqCst);
        let streaming = ui_strings(UiLang::Ko).popup_streaming;
        seat.wait("받는 중", |window| {
            shown(window, STATUS).starts_with(streaming)
        });
        seat.check(&mut wrong);
        seat.rest();
        let picture = seat.check(&mut wrong);
        if let (Some(folder), 0) = (&folder, index) {
            fs::create_dir_all(folder).unwrap();
            save(&picture, &folder.join(format!("time_ko_{percent}.png")));
        }
        seat.press(COPY);
        seat.check(&mut wrong);
        for (width, height) in [(1000, 700), (560, 346), (0, 0), (700, 346)] {
            seat.resize(width, height, percent);
            seat.check(&mut wrong);
        }
        for language in [1, 2, 3, 0] {
            seat.language(language);
            seat.check(&mut wrong);
        }
        seat.press(NEW_CHAT);
        seat.check(&mut wrong);
        seat.ask("실패");
        seat.rest();
        seat.check(&mut wrong);
        for (name, model) in NAMES {
            let address = seat.address.clone();
            seat.connect(&address, name, model);
            seat.check(&mut wrong);
            seat.rest();
            seat.check(&mut wrong);
        }
        // 주소가 바뀌면 안내가 나타나고, 계속하면 사라진다.
        seat.connect("http://127.0.0.1:9", "다른 서버", "m");
        seat.wait("잠금", locked);
        seat.check(&mut wrong);
        seat.rest();
        seat.check(&mut wrong);
    }
    assert!(wrong.is_empty(), "{}곳\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn nothing_old_is_left_on_the_popup_at_100_percent() {
    every_stage(100);
}

#[test]
fn nothing_old_is_left_on_the_popup_at_150_percent() {
    every_stage(150);
}

/// 여러 일이 겹쳐 그릴 틈이 없었던 뒤에도 남는 것이 없다. 순서는 정해진 수에서 뽑아 늘 같다.
#[test]
fn nothing_old_is_left_after_many_changes_at_once() {
    let controller = hidden_screen();
    let server = held_server();
    let mut wrong = Vec::new();
    for percent in [100, 150] {
        TEST_DPI.set(Some(96 * percent as u32 / 100));
        let mut seed = 7u32;
        let mut pick = |count: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % count
        };
        let mut seat = Seat::open(controller, &server, NAMES[0]);
        for _ in 0..60 {
            for _ in 0..=pick(4) {
                match pick(7) {
                    0 => seat.language(pick(4)),
                    1 => seat.resize(
                        [0, 560, 700, 1000][pick(4)],
                        [0, 346, 600][pick(3)],
                        percent,
                    ),
                    2 => seat.press(COPY),
                    3 => seat.press(NEW_CHAT),
                    4 => seat.ask(["", "질문", "실패"][pick(3)]),
                    5 => seat.rest(),
                    _ => {
                        let ((name, model), address) = (NAMES[pick(4)], seat.address.clone());
                        seat.connect(&address, name, model);
                    }
                }
                if pick(2) == 0 {
                    seat.done.push("그림".into());
                    pump();
                }
            }
            seat.check(&mut wrong);
        }
    }
    assert!(wrong.is_empty(), "{}곳\n{}", wrong.len(), wrong.join("\n"));
}

/// 자리가 그대로인 단추는 상태 글이 바뀌어도 다시 그리지 않는다. 그만큼 깜빡이지 않는다.
#[test]
fn a_button_that_stays_is_not_drawn_again() {
    TEST_DPI.set(Some(96));
    let controller = hidden_screen();
    let server = held_server();
    let mut seat = Seat::open(controller, &server, NAMES[1]);
    let language = child(seat.window, LANGUAGE_BUTTON);
    let waiting = |control: HWND| unsafe { GetUpdateRect(control, None, false) }.as_bool();
    seat.ask("");
    seat.rest();
    for _ in 0..3 {
        // [복사]와 [저장]을 누를 때처럼 짧은 글로 바뀐다. 연결 단추의 너비는 그대로다.
        seat.press(COPY);
        assert!(!waiting(language));
        pump();
    }
}
