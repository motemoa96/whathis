//! 실제 주 창으로 돌리는 앱. 트레이 아이콘과 전역 입력만 빼고 모두 실제 코드다.
//! 화면은 합성하고, 편집기와 탐색기는 띄우지 않고 무엇을 열려고 했는지만 남긴다.

use crate::app::{create_controller, SCREENS_TAKEN, TEST_SCREEN};
use crate::capture::ScreenCapture;
use crate::connection_ui as card;
use crate::foundation::config::load_settings;
use crate::input::HOTKEY_ID;
use crate::notice;
use crate::screens::*;
use crate::server::Server;
use crate::tray::*;
use crate::win_util::*;
use crate::*;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const ENGINE: i32 = 3005;
pub const TARGET: i32 = 3013;
pub const NEW_CHAT: i32 = 3014;
pub const POPUP_SAVE: i32 = 3008;

pub const BLUE: [u8; 4] = [0xC0, 0x40, 0x20, 0xFF];
pub const MARK: [u8; 4] = [0x00, 0x00, 0xFF, 0xFF];

pub struct Desk {
    pub state: Arc<StateDir>,
    pub controller: HWND,
    pub folder: TempDir,
}

impl Desk {
    /// 폴더에 있는 설정으로 앱을 연다. 단축키를 켜기 직전까지다.
    pub fn open(folder: TempDir) -> Self {
        hide();
        let state = Arc::new(StateDir::open(&folder.0).unwrap());
        let settings = load_settings(&state).unwrap().settings;
        let controller = create_controller(settings, state.clone()).unwrap();
        fill_screen(0, 0, 400, 300, |_, _| BLUE);
        Self {
            state,
            controller,
            folder,
        }
    }

    pub fn from(app: App) -> Self {
        app.settings.save(&app.state).unwrap();
        let App { folder, state, .. } = app;
        release(state);
        Self::open(folder)
    }

    /// 안내를 확인했고 이 주소에 동의했다.
    pub fn ready(address: &str) -> Self {
        Self::from(App::ready(address))
    }

    /// 안내를 확인하고 연결을 골랐다. 주소는 적혀 있지만 아직 동의하지 않았다.
    pub fn unapproved(address: &str) -> Self {
        let mut app = App::ready(address);
        app.settings.approved_destinations.clear();
        Self::from(app)
    }

    /// 창을 모두 닫고 앱을 다시 연다.
    pub fn restart(self) -> Self {
        self.quit();
        let Self { folder, state, .. } = self;
        release(state);
        Self::open(folder)
    }

    pub fn quit(&self) {
        unsafe { DestroyWindow(self.controller) }.unwrap();
        pump();
    }

    pub fn saved(&self) -> Settings {
        load_settings(&self.state).unwrap().settings
    }

    pub fn file(&self) -> String {
        fs::read_to_string(self.state.path_of(LOCAL_FILE)).unwrap()
    }

    /// 외부 편집기로 저장한다.
    pub fn edit_local(&self, address: &str, model: &str) {
        let text = server_file(address, model);
        fs::write(self.state.path_of(LOCAL_FILE), text).unwrap();
    }

    /// 트레이 메뉴의 항목을 고른 것과 같다.
    pub fn tray(&self, id: usize) {
        self.send(WM_COMMAND, id);
    }

    pub fn send(&self, msg: u32, w: usize) {
        unsafe { SendMessageW(self.controller, msg, WPARAM(w), LPARAM(0)) };
        pump();
    }

    /// 단축키를 누르고 영역을 끌어 팝업을 연다.
    pub fn capture(&self) -> HWND {
        self.select((20, 30), (60, 50));
        windows_of("WhathisSpotlightPopupClass")[0]
    }

    /// 화면 왼쪽 위가 (0, 0)인 좌표로 끌어 고른다.
    pub fn select(&self, from: (i32, i32), to: (i32, i32)) {
        self.send(WM_HOTKEY, HOTKEY_ID as usize);
        let overlay = windows_of("WhathisOverlayWindowClass")[0];
        let at = |(x, y): (i32, i32)| LPARAM((y << 16 | x & 0xFFFF) as isize);
        unsafe {
            SendMessageW(overlay, WM_LBUTTONDOWN, WPARAM(0), at(from));
            SendMessageW(overlay, WM_MOUSEMOVE, WPARAM(0), at(to));
            SendMessageW(overlay, WM_LBUTTONUP, WPARAM(0), at(to));
        }
        pump();
    }

    pub fn settings(&self) -> HWND {
        self.tray(IDM_SETTINGS);
        settings_window().unwrap()
    }

    /// 트레이 메뉴의 줄. 구분선은 빈 글이다.
    pub fn menu(&self) -> Vec<MenuLine> {
        // 주 창과 같은 방법으로 파일에서 읽은 상태를 쓴다.
        let settings = self.saved();
        let all = settings
            .notice()
            .map(|notice| Connections::start(&self.state, &notice, NAME).0);
        let menu = build_tray_menu(&SyncState::read(&settings, all.as_ref(), &self.state));
        menu_lines(menu.unwrap())
    }
}

/// 다시 열 수 있게 상태 폴더를 놓는다. 폴더는 한 번에 하나만 열 수 있는데, 창을 닫은 뒤에도 끝나 가는 작업
/// 스레드가 잠시 쥐고 있다. 실제 앱에서는 프로세스가 끝나며 놓는다.
#[track_caller]
pub fn release(state: Arc<StateDir>) {
    let limit = Instant::now() + Duration::from_secs(20);
    // 마지막 하나는 여기서 놓아야 돌아갈 때 잠금이 풀려 있다.
    while Arc::strong_count(&state) > 1 {
        let others = Arc::strong_count(&state) - 1;
        assert!(
            Instant::now() < limit,
            "앱을 닫고 20초가 지나도 상태 폴더를 놓지 않은 곳이 {others}개 있다"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// 창을 만든 뒤에는 데스크톱을 바꿀 수 없으므로 스레드마다 한 번만 바꾼다.
pub fn hide() {
    thread_local! {
        static HIDDEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !HIDDEN.replace(true) {
        hidden_screen();
    }
}

pub fn settings_window() -> Option<HWND> {
    windows_of("WhathisDarkSettingsWindowClass").pop()
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuLine {
    pub id: u32,
    pub label: String,
    pub enabled: bool,
    pub checked: bool,
}

pub fn menu_lines(menu: HMENU) -> Vec<MenuLine> {
    unsafe {
        let lines = (0..GetMenuItemCount(menu)).map(|at| {
            let mut text = [0u16; 512];
            let length = GetMenuStringW(menu, at as u32, Some(&mut text), MF_BYPOSITION);
            let state = GetMenuState(menu, at as u32, MF_BYPOSITION);
            MenuLine {
                id: GetMenuItemID(menu, at),
                label: String::from_utf16_lossy(&text[..length as usize]),
                enabled: state & MF_GRAYED.0 == 0,
                checked: state & MF_CHECKED.0 != 0,
            }
        });
        let lines = lines.collect();
        let _ = DestroyMenu(menu);
        lines
    }
}

/// 이 스레드가 만든 창 가운데 이 종류
pub fn windows_of(class: &str) -> Vec<HWND> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        (*(list.0 as *mut Vec<HWND>)).push(window);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let list = LPARAM(&mut all as *mut Vec<HWND> as isize);
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(add), list) };
    all.retain(|window| {
        let mut name = [0u16; 128];
        let length = unsafe { GetClassNameW(*window, &mut name) };
        String::from_utf16_lossy(&name[..length as usize]) == class
    });
    all
}

/// 다음 캡처가 읽을 합성 화면
pub fn fill_screen(x: i32, y: i32, width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 4]) {
    let pixels = (0..height).flat_map(|row| (0..width).map(move |column| (column, row)));
    let pixels_bgra = pixels
        .flat_map(|(column, row)| color(column, row))
        .collect();
    TEST_SCREEN.set(Some(ScreenCapture {
        origin_x: x,
        origin_y: y,
        width,
        height,
        pixels_bgra,
    }));
}

pub fn screens_taken() -> u32 {
    SCREENS_TAKEN.get()
}

/// 확인 창의 단추를 누른다. 떠 있는 확인 창은 하나뿐이어야 한다.
pub fn answer(yes: bool) {
    let open = notice::open_windows();
    assert_eq!(open.len(), 1);
    press(open[0], if yes { notice::YES } else { notice::NO });
    pump();
}

pub fn notice_text() -> Option<String> {
    let open = notice::open_windows();
    open.first().map(|window| shown(*window, notice::BODY))
}

pub fn launched() -> Vec<(String, String)> {
    LAUNCHED.take()
}

pub fn messages() -> Vec<String> {
    MESSAGES.take()
}

pub fn write(window: HWND, id: i32, text: &str) {
    set_window_text(child(window, id), text);
}

pub fn enabled(window: HWND, id: i32) -> bool {
    unsafe { IsWindowEnabled(child(window, id)) }.as_bool()
}

/// 주소와 모델을 적고 [적용]을 누른다.
pub fn apply(window: HWND, address: &str, model: &str) -> String {
    write(window, card::ADDRESS, address);
    write(window, card::MODEL, model);
    press(window, card::APPLY);
    shown(window, card::MESSAGE)
}

/// 질문을 보내고 끝날 때까지 기다린다.
pub fn send(popup: HWND, question: &str) -> String {
    write(popup, QUESTION, question);
    press(popup, SUBMIT);
    pump_until("답변", || enabled(popup, SUBMIT));
    shown(popup, RESULT)
}

/// 잠시 메시지를 처리한다. 아무 일도 없어야 하는 것을 확인할 때만 쓴다.
pub fn settle() {
    let until = Instant::now() + Duration::from_millis(200);
    while Instant::now() < until {
        pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// 받은 요청이 정확히 이만큼이다. PC가 바쁘면 늦게 오므로 기다렸다가, 더 오지 않는지도 본다.
#[track_caller]
pub fn arrived(server: &Server, total: usize) {
    pump_until("요청", || server.requests().len() >= total);
    settle();
    assert_eq!(server.requests().len(), total);
}

pub fn dropdown(window: HWND, id: i32) -> Vec<String> {
    let list = child(window, id);
    unsafe {
        let count = SendMessageW(list, CB_GETCOUNT, WPARAM(0), LPARAM(0)).0;
        let line = |at| {
            let length = SendMessageW(list, CB_GETLBTEXTLEN, WPARAM(at), LPARAM(0)).0;
            let mut text = vec![0u16; length as usize + 1];
            let target = LPARAM(text.as_mut_ptr() as isize);
            SendMessageW(list, CB_GETLBTEXT, WPARAM(at), target);
            PCWSTR(text.as_ptr()).to_string().unwrap()
        };
        (0..count as usize).map(line).collect()
    }
}

/// 답 하나를 주는 서버. 모델 목록도 준다.
pub fn chat_server(answer: &'static str) -> server::Server {
    server::Server::start(move |request, stream| {
        if request.first_line().starts_with("GET") {
            let list = json!({ "data": [{ "id": "모델-1" }, { "id": "모델-2" }] });
            return server::reply(stream, "200 OK", "", &list.to_string());
        }
        server::stream_head(stream);
        let body = format!("{}{}{DONE}", text(answer), finish("stop"));
        server::chunk(stream, &body);
        server::end_chunks(stream);
    })
}

pub fn url(server: &server::Server) -> String {
    format!("http://127.0.0.1:{}", server.port)
}
