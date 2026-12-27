//! 네 언어와 세 배율에서 글이 칸 안에 들어가는지 잰다.

use crate::connection_ui as card;
use crate::desk::*;
use crate::first_run::{first_run, Step};
use crate::foundation::compat::AnswerError;
use crate::foundation::config::LoadError;
use crate::foundation::connections::{FileError, FileProblem};
use crate::foundation::error::{self, AppError};
use crate::foundation::http::{AddressError, StreamError, TransportError};
use crate::foundation::program::ProgramError;
use crate::foundation::secrets::StoreError;
use crate::foundation::state::{FileIssue, CREDENTIALS_FILE};
use crate::i18n::ui_strings;
use crate::language;
use crate::notice;
use crate::screens::*;
use crate::tray::IDM_RELOAD;
use crate::win_util::*;
use crate::wrapped_text::wrapped_height;
use crate::*;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const LANGS: [UiLang; 4] = [UiLang::Ko, UiLang::En, UiLang::Ja, UiLang::Zh];

/// 화면에 나올 수 있는 모든 오류
pub fn errors() -> Vec<AppError> {
    use AppError::*;
    let mut all = vec![
        NotSelected,
        AddressOrModel,
        NoticeNeeded,
        NotApproved,
        KeyUnusable,
        KeyNotDetached,
        ModelHasKey,
        KeyEmpty,
        KeyInvalid,
        AddressNotApplied,
        RevokeNotSaved,
        Image,
        Unauthorized,
        Forbidden,
        RateLimited,
        TooLarge,
        BadRequest,
        NotFound,
        NoImageInput,
        OptionRefused,
        NotStreaming,
        Server,
        Status(599),
        LocalServer,
        NoModelList,
        ModelListRefused,
        Superseded,
        Interrupted,
    ];
    let files = [
        FileIssue::Changed,
        FileIssue::Deleted,
        FileIssue::Unfinished,
        FileIssue::WriteFailed,
        FileIssue::TooLarge,
        FileIssue::Unreadable,
    ];
    let problems = [
        FileProblem::NotUtf8,
        FileProblem::Syntax,
        FileProblem::Value,
        FileProblem::Unknown,
        FileProblem::Credential,
        FileProblem::Address(AddressError::Invalid),
        FileProblem::Address(AddressError::RemoteHttp),
        FileProblem::QuestionInArgs,
        FileProblem::NoQuestion,
        FileProblem::NoImage,
        FileProblem::Locked,
    ];
    for problem in problems.into_iter().chain(files.map(FileProblem::File)) {
        for item in [None, Some("name"), Some("timeout_seconds")] {
            all.push(File(FileError {
                line: item.map(|_| 128),
                item,
                problem,
            }));
        }
    }
    let programs = [
        ProgramError::NotFound,
        ProgramError::TooLong,
        ProgramError::Start,
        ProgramError::TimedOut,
        ProgramError::Failed(String::new()),
        ProgramError::Failed("x".repeat(60)),
        ProgramError::SignedOut,
        ProgramError::NoCommand,
    ];
    all.extend(programs.map(Program));
    all.push(ProgramOrModel);
    all.extend(files.map(|issue| SettingsFile(LoadError::File(issue))));
    let stores = [
        StoreError::Undecryptable,
        StoreError::File(FileIssue::Unreadable),
        StoreError::File(FileIssue::Linked),
        StoreError::NewerVersion,
        StoreError::NotMoved,
        StoreError::MovedNotSaved(99),
        StoreError::File(FileIssue::WriteFailed),
        StoreError::File(FileIssue::Changed),
        StoreError::File(FileIssue::TooLarge),
        StoreError::SettingsNotSaved,
        StoreError::NewKeyLeft,
        StoreError::RefLeft,
        StoreError::OldKeyLeft,
    ];
    all.extend(stores.map(KeyStore));
    let halves = [
        error::HalfRemoved::AtSettings,
        error::HalfRemoved::AtModels { key: true },
        error::HalfRemoved::AtModels { key: false },
        error::HalfRemoved::AtFile { key: true },
        error::HalfRemoved::AtFile { key: false },
        error::HalfRemoved::AtSelection,
    ];
    all.extend(halves.map(HalfRemoved));
    // 연결을 지우기 전에 멈추는 까닭
    let files = [
        FileIssue::Unreadable,
        FileIssue::Linked,
        FileIssue::TooLarge,
    ];
    let files = files.map(|issue| File(issue.into()));
    let keys = [
        StoreError::Undecryptable,
        StoreError::NewerVersion,
        StoreError::File(FileIssue::Unreadable),
        StoreError::File(FileIssue::Linked),
        StoreError::File(FileIssue::TooLarge),
        StoreError::File(FileIssue::Changed),
        StoreError::File(FileIssue::WriteFailed),
    ];
    let whys = files.into_iter().chain(keys.map(KeyStore));
    let whys = whys.chain([ModelHasKey]);
    all.extend(whys.map(|why| NotRemoved(Box::new(why))));
    all.extend(
        [
            AnswerError::LengthLimit,
            AnswerError::Empty,
            AnswerError::Stream(StreamError::TooLarge),
        ]
        .map(Answer),
    );
    all.extend(
        [
            TransportError::Cancelled,
            TransportError::Blocked,
            TransportError::Connect,
            TransportError::Certificate,
            TransportError::Timeout,
            TransportError::Redirected,
            TransportError::TooLarge,
            TransportError::Network,
        ]
        .map(Transport),
    );
    all
}

pub fn children(window: HWND) -> Vec<HWND> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        (*(list.0 as *mut Vec<HWND>)).push(window);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe {
        EnumChildWindows(
            window,
            Some(add),
            LPARAM(&mut all as *mut Vec<HWND> as isize),
        )
    };
    all
}

/// 칸보다 큰 글을 모은다. 버튼은 한 줄, 글은 줄을 바꿔 가며 잰다.
pub fn overflows(window: HWND, scale: i32) -> Vec<String> {
    let mut found = Vec::new();
    for control in children(window) {
        unsafe {
            let mut class = [0u16; 32];
            let length = GetClassNameW(control, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..length]).to_uppercase();
            let style = GetWindowLongPtrW(control, GWL_STYLE) as u32;
            // SS_ENDELLIPSIS는 스스로 줄여 보인다.
            let shortened = class == "STATIC" && style & 0xC000 == 0x4000;
            let text = get_window_text(control);
            if !["STATIC", "BUTTON"].contains(&&*class) || shortened || text.is_empty() {
                continue;
            }
            // 없으면 `&`가 밑줄로 사라진다.
            if class == "STATIC" && style & 0x80 == 0 {
                found.push(format!("SS_NOPREFIX {text:?}"));
            }
            // 연결 이름은 길면 단추가 스스로 줄여 그린다.
            if !IsWindowVisible(control).as_bool() || GetDlgCtrlID(control) == ENGINE {
                continue;
            }
            let mut client = RECT::default();
            GetClientRect(control, &mut client).unwrap();
            let set = SendMessageW(control, WM_GETFONT, WPARAM(0), LPARAM(0)).0;
            // 직접 그리는 단추는 그릴 때 글꼴을 고른다. 그중 가장 넓은 것으로 잰다.
            let bold = create_ui_font(9, true, 96 * scale as u32 / 100);
            let font = if set == 0 { bold } else { HFONT(set as *mut _) };
            let dc = GetDC(control);
            let old = SelectObject(dc, font);
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let mut area = RECT::default();
            if class == "STATIC" {
                area.bottom = wrapped_height(dc, &text, client.right);
            } else {
                let how = DT_CALCRECT | DT_NOPREFIX | DT_SINGLELINE;
                DrawTextW(dc, &mut wide, &mut area, how);
            }
            SelectObject(dc, old);
            ReleaseDC(control, dc);
            let _ = DeleteObject(bold);
            let margin = if class == "BUTTON" {
                8 * scale / 100
            } else {
                0
            };
            if area.right + margin > client.right || area.bottom > client.bottom + 1 {
                let id = GetDlgCtrlID(control);
                let size = (client.right, client.bottom);
                let needs = (area.right + margin, area.bottom);
                found.push(format!("{id} {size:?} < {needs:?} {text:?}"));
            }
        }
    }
    found
}

/// 설정 창은 화면에 들어가도록 배율을 낮추므로 실제 너비로 구한다.
pub fn shown_percent(window: HWND, percent: i32) -> i32 {
    if Some(window) != settings_window() {
        return percent;
    }
    let mut client = RECT::default();
    unsafe { GetClientRect(window, &mut client) }.unwrap();
    client.right * 100 / 1034
}

/// 창 전체가 작업 영역 안에 있어야 아래쪽 단추를 누를 수 있다.
pub fn inside_the_screen(window: HWND) -> bool {
    let mut screen = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut frame = RECT::default();
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY);
        assert!(GetMonitorInfoW(monitor, &mut screen).as_bool());
        GetWindowRect(window, &mut frame).unwrap();
    }
    let work = screen.rcWork;
    let fits = |value: i32, low: i32, high: i32| (low..=high).contains(&value);
    fits(frame.left, work.left, work.right)
        && fits(frame.right, work.left, work.right)
        && fits(frame.top, work.top, work.bottom)
        && fits(frame.bottom, work.top, work.bottom)
}

fn check_layout(percent: i32) {
    TEST_DPI.set(Some(96 * percent as u32 / 100));
    let mut found = Vec::new();
    hide();
    let look = Step::Language(Box::new(move |window| {
        let found = overflows(window, percent);
        assert!(found.is_empty(), "언어 선택 {percent}%: {found:?}");
        assert!(inside_the_screen(window), "언어 선택 {percent}%");
        press(window, language::FIRST);
    }));
    let accept = Step::Notice(Box::new(|window| press(window, notice::YES)));
    assert!(first_run(&mut App::fresh(), vec![look, accept]));
    let long = "https://gateway.long-company-name.example.com/openai/deployments/v1";
    for (index, lang) in LANGS.into_iter().enumerate() {
        let desk = Desk::unapproved(long);
        desk.send(WM_APP_LANGUAGE_CHANGED, index);
        let mut note = |place: &str, window: HWND| {
            let place = format!("{place} {} {percent}%", lang.short_label());
            found.extend(
                overflows(window, shown_percent(window, percent))
                    .into_iter()
                    .map(|o| format!("{place}: {o}")),
            );
        };
        let (popup, window) = (desk.capture(), desk.settings());
        assert!(inside_the_screen(window), "{percent}%");
        note("팝업", popup);
        note("설정", window);
        press(window, card::LOAD_MODELS);
        note("목록 동의", notice::open_windows()[0]);
        answer(false);
        press(popup, SUBMIT);
        note("전송 동의", notice::open_windows()[0]);
        answer(false);
        for id in [card::PRIVACY, card::MODEL] {
            if id == card::PRIVACY {
                press(window, id);
            } else {
                write(window, id, "초안");
                press(window, card::RELOAD);
            }
            note("확인 창", notice::open_windows()[0]);
            answer(true);
        }
        messages();
        // 손상된 키 파일을 옮기기 전의 확인 창
        fs::write(desk.state.path_of(CREDENTIALS_FILE), "x").unwrap();
        press(window, card::DELETE_KEY);
        note("키 저장소 복구", notice::open_windows()[0]);
        answer(false);
        let s = ui_strings(lang);
        let moved = s
            .key_set_aside
            .replace("{file}", "credentials.bin.whathis-kept-99");
        let unsaved = AppError::KeyStore(StoreError::MovedNotSaved(99)).text(lang);
        // 키를 지우거나 바꾸면서 모델 칸도 비우면 두 글이 이어진다.
        let with_list = |done: &str| format!("{done} {}", s.list_left);
        let after_key = [
            moved.clone(),
            unsaved,
            s.key_deleted.to_string(),
            s.key_stored.to_string(),
            with_list(s.key_deleted),
            with_list(s.key_stored),
        ]
        .map(|text| format!("{text} {}", s.model_key_cleared));
        let loaded = s.models_loaded.replace("{n}", "999");
        let mut texts: Vec<_> = errors().iter().map(|error| error.text(lang)).collect();
        texts.push(s.model_cleared.to_string());
        texts.extend(after_key);
        texts.push(with_list(s.address_applied));
        texts.push(format!(
            "{loaded} {} {}",
            s.models_withheld, s.models_unsaved
        ));
        for text in texts {
            // 두 칸 모두 같은 너비와 높이다.
            write(window, card::MESSAGE, &text);
            note("오류", window);
        }
        fs::write(desk.state.path_of(LOCAL_FILE), r#"{"api_key":"x"}"#).unwrap();
        desk.tray(IDM_RELOAD);
        note("잠김", window);
        note("잠김", popup);
        desk.quit();
    }
    found.sort();
    found.dedup();
    assert!(found.is_empty(), "{}개\n{}", found.len(), found.join("\n"));
}

#[test]
fn text_fits_at_100_percent() {
    check_layout(100);
}

#[test]
fn text_fits_at_150_percent() {
    check_layout(150);
}

#[test]
fn text_fits_at_200_percent() {
    check_layout(200);
}

/// 오류 문구는 네 언어가 모두 있고 서로 다르며 다른 언어의 글자가 섞이지 않는다.
#[test]
fn every_error_is_written_in_all_four_languages() {
    let hangul = |text: &str| text.chars().any(|c| ('가'..='힣').contains(&c));
    for error in errors() {
        let texts = LANGS.map(|lang| error.text(lang));
        assert!(hangul(&texts[0]), "{error:?}");
        for (at, text) in texts.iter().enumerate() {
            assert!(!text.trim().is_empty(), "{error:?}");
            assert!(at == 0 || !hangul(text), "{error:?}: {text}");
            assert!(
                texts.iter().filter(|t| *t == text).count() == 1,
                "{error:?}"
            );
        }
        assert!(
            texts[1].is_ascii() || texts[1].contains('·'),
            "{}",
            texts[1]
        );
    }
}
