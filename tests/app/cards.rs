//! 설정 창의 연결 관리: 추가, 수정, 삭제, 파일에서 가져오기, 시험하기, 로그인, 모델 목록, 배치

use crate::connection_ui as card;
use crate::connection_ui::ConnectionCard;
use crate::desk::*;
use crate::fake_cli::*;
use crate::foundation::error::AppError;
use crate::foundation::program::ProgramError;
use crate::foundation::state::CONNECTIONS;
use crate::i18n::ui_strings;
use crate::layout::{children, inside_the_screen, overflows, shown_percent, LANGS};
use crate::notice;
use crate::screens::*;
use crate::settings_ui::connection_card;
use crate::win_util::{TEST_DPI, WM_APP_LANGUAGE_CHANGED};
use crate::*;
use serde_json::Value;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

fn ko(error: AppError) -> String {
    error.text(UiLang::Ko)
}

fn read(state: &StateDir, id: &str) -> Value {
    let path = state.path_of(CONNECTIONS).join(format!("{id}.json"));
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn import(window: HWND, path: &std::path::Path) -> String {
    unsafe { ConnectionCard::import(connection_card(window).unwrap(), path) };
    pump();
    shown(window, card::MESSAGE)
}

fn visible(window: HWND, id: i32) -> bool {
    unsafe { IsWindowVisible(child(window, id)) }.as_bool()
}

/// 눌러서 시작한 일이 끝난 뒤의 안내
fn result_of(window: HWND, button: i32) -> String {
    press(window, button);
    pump_until("결과", || enabled(window, card::TEST));
    settle();
    shown(window, card::MESSAGE)
}

/// 추가한 연결이 바로 골라지고, 고친 값은 그 파일에만 들어가며, 지우면 다음 연결로 간다.
#[test]
fn connections_are_added_edited_and_removed() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let first = desk.file();
    let window = desk.settings();
    let s = ui_strings(UiLang::Ko);
    press(window, card::ADD_SERVER);
    assert_eq!(shown(window, card::MESSAGE), s.added);
    assert_eq!(dropdown(window, card::PROVIDER).len(), 2);
    assert_eq!(shown(window, card::NAME), s.new_server);
    assert_eq!(shown(window, card::ADDRESS), "");
    assert!(visible(window, card::KEY) && !visible(window, card::ARGS));

    write(window, card::NAME, "회사 서버");
    apply(window, "https://example.com/v1", "m");
    let written = json!({
        "name": "회사 서버", "type": "server", "address": "https://example.com/v1", "model": "m",
    });
    assert_eq!(read(&desk.state, "server"), written);
    assert_eq!(desk.file(), first);
    let names = dropdown(window, card::PROVIDER);
    assert!(
        names.iter().any(|name| name.contains("회사 서버")),
        "{names:?}"
    );

    press(window, card::ADD_COMMAND);
    // 프로그램을 적기 전에는 실행할 것이 없으므로 묻지 않는다.
    assert_eq!(notice_text(), None);
    assert!(!visible(window, card::KEY) && visible(window, card::ARGS));
    assert!(!visible(window, card::SAVE_KEY) && !visible(window, card::KEY_STATE));
    assert_eq!(desk.saved().connection.as_deref(), Some("command"));
    write(window, card::ARGS, "run --image {image_path} \"두 낱말\"");
    apply(window, "none-such-program", "모델");
    let file = read(&desk.state, "command");
    assert_eq!(file["program"], "none-such-program");
    assert_eq!(
        file["args"],
        json!(["run", "--image", "{image_path}", "두 낱말"])
    );
    let missing = ko(ProgramError::NotFound.into());
    assert!(shown(window, card::STATUS).contains(&missing));
    // 질문은 인수로 넘길 수 없다.
    write(window, card::ARGS, "{prompt}");
    apply(window, "none-such-program", "모델");
    assert_eq!(read(&desk.state, "command"), file);
    press(window, card::RELOAD);
    answer(true);

    // 지우기 전에 묻는다. 거절하면 그대로다.
    press(window, card::REMOVE);
    assert!(notice_text().unwrap().contains(s.new_command));
    answer(false);
    assert_eq!(read(&desk.state, "command"), file);
    press(window, card::REMOVE);
    answer(true);
    assert_eq!(shown(window, card::MESSAGE), s.removed);
    assert!(!desk.state.path_of("connections\\command.json").exists());
    assert_eq!(dropdown(window, card::PROVIDER).len(), 2);
    assert_eq!(desk.file(), first);
    assert_eq!(server.connections(), 0);
    desk.quit();
}

/// 마지막 연결까지 지울 수 있고, 다시 켜도 기본 연결이 되살아나지 않는다.
#[test]
fn the_last_connection_can_be_removed() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    press(window, card::REMOVE);
    answer(true);
    assert_eq!(desk.saved().connection, None);
    assert_eq!(shown(window, card::ADDRESS), "");
    let desk = desk.restart();
    let (popup, window) = (desk.capture(), desk.settings());
    assert!(dropdown(window, card::PROVIDER).is_empty());
    write(popup, QUESTION, "질문");
    press(popup, SUBMIT);
    assert!(shown(popup, RESULT).contains(&ko(AppError::NotSelected)));
    for button in [card::TEST, card::APPLY, card::REMOVE] {
        press(window, button);
        assert_eq!(shown(window, card::MESSAGE), ko(AppError::NotSelected));
    }
    press(window, card::ADD_SERVER);
    assert_eq!(dropdown(window, card::PROVIDER).len(), 1);
    assert_eq!(server.connections(), 0);
    desk.quit();
}

/// 가져온 명령 연결은 바로 무엇을 실행하는지 보이고 묻는다. 거절하면 아무것도 실행하지 않는다.
#[test]
fn an_imported_file_is_checked_and_asks_before_running() {
    let server = chat_server("답");
    let app = App::ready(&url(&server));
    let log = Log(app.folder.0.join("log"));
    fs::create_dir(&log.0).unwrap();
    let desk = Desk::from(app);
    let window = desk.settings();
    let outside = App::fresh().folder;
    let path = outside.0.join("도구 1.json");
    let file = command_file("pieces", &log);
    fs::write(&path, file.to_string()).unwrap();

    // 읽을 수 없거나 규격에 맞지 않거나 키가 든 파일은 넣지 않는다.
    let bad = outside.0.join("bad.json");
    let mut with_key = file.clone();
    with_key["api_key"] = json!(FAKE_KEY);
    let mut in_args = file.clone();
    in_args["args"] = json!(["{prompt}"]);
    let huge = format!("{{\"name\":\"{}\"}}", "x".repeat(200_000));
    for text in ["", "{", "[]", "{\"type\":\"other\"}", &huge]
        .map(str::to_string)
        .into_iter()
        .chain([with_key.to_string(), in_args.to_string()])
    {
        fs::write(&bad, &text).unwrap();
        let said = import(window, &bad);
        assert_ne!(said, ui_strings(UiLang::Ko).imported);
        assert!(!said.is_empty() && !said.contains(FAKE_KEY), "{said}");
        assert_eq!(notice_text(), None);
        assert_eq!(dropdown(window, card::PROVIDER).len(), 1);
    }

    import(window, &path);
    let body = notice_text().expect("바로 물어야 한다");
    assert!(body.contains("이 프로그램을 실행합니다"));
    answer(false);
    settle();
    assert_eq!(log.count(), 0);
    let first = desk.saved().connection.unwrap();
    assert_eq!(read(&desk.state, &first), file);
    // 같은 파일을 또 가져오면 덮어쓰지 않고 다른 이름으로 넣는다.
    import(window, &path);
    answer(true);
    settle();
    let second = desk.saved().connection.unwrap();
    assert_ne!(first, second);
    assert_eq!(dropdown(window, card::PROVIDER).len(), 3);
    // 원본은 그대로다.
    assert_eq!(fs::read_to_string(&path).unwrap(), file.to_string());
    // 동의는 파일마다 받는다.
    assert_eq!(log.count(), 0);
    let test = result_of(window, card::TEST);
    assert!(test.contains("첫 조각 둘째 조각"), "{test}");
    assert_eq!(log.runs("pieces").len(), 1);
    desk.quit();
}

/// [시험하기]는 앱에 든 이미지로 한 번만 묻고, 화면은 잡지 않는다.
#[test]
fn the_test_button_sends_the_built_in_picture_once() {
    let server = chat_server("시험 답변");
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    let said = result_of(window, card::TEST);
    assert!(said.contains("시험 답변"), "{said}");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    use base64::Engine as _;
    let sample = include_bytes!("../../src/sample.png");
    let sample = base64::engine::general_purpose::STANDARD.encode(sample);
    let body = String::from_utf8(requests[0].body.clone()).unwrap();
    assert!(body.contains(&sample));
    assert_eq!(screens_taken(), 0);
    // 적용하지 않은 값이 있으면 옛 값으로 보내지 않는다.
    write(window, card::MODEL, "다른 모델");
    press(window, card::TEST);
    let pending = ui_strings(UiLang::Ko).address_pending;
    assert_eq!(shown(window, card::MESSAGE), pending);
    assert_eq!(server.requests().len(), 1);
    desk.quit();
}

/// 로그인 명령을 한 번 실행하고 끝나면 상태를 확인한다. 상태 명령의 출력은 보이지 않는다.
#[test]
fn signing_in_runs_the_login_command_and_then_checks() {
    let s = ui_strings(UiLang::Ko);
    let signed_out = ko(ProgramError::SignedOut.into());
    for (login, status, said) in [
        ("login", Some("status"), s.login_done.to_string()),
        // 로그인하지 않고 끝난 경우
        ("early", Some("status"), signed_out),
        ("login", None, s.login_ended.to_string()),
    ] {
        let (app, log) = fake_app("pieces", |file| {
            file["login"][1] = json!(login);
            if status.is_none() {
                file.as_object_mut().unwrap().remove("status");
            }
        });
        let desk = Desk::from(app);
        let window = desk.settings();
        press(window, card::LOG_IN);
        assert_eq!(log.count(), 0);
        answer(true);
        pump_until("로그인", || enabled(window, card::LOG_IN));
        let shown = shown(window, card::MESSAGE);
        assert_eq!(shown, said);
        assert!(!shown.contains("someone"));
        assert_eq!(log.runs(login).len(), 1);
        assert_eq!(log.runs("status").len(), usize::from(status.is_some()));
        assert_eq!(log.runs("pieces").len(), 0);
        desk.quit();
    }
    // 로그인 명령이 없는 연결
    let (app, log) = fake_app("pieces", |file| {
        file.as_object_mut().unwrap().remove("login");
    });
    let desk = Desk::from(app);
    let window = desk.settings();
    if enabled(window, card::LOG_IN) {
        press(window, card::LOG_IN);
        answer(true);
        pump_until("로그인", || enabled(window, card::LOG_IN));
        assert_eq!(
            shown(window, card::MESSAGE),
            ko(ProgramError::NoCommand.into())
        );
    }
    assert_eq!(log.count(), 0);
    desk.quit();
}

/// 목록은 JSON, 한 줄에 하나, 파일에 적은 고정 목록, 없음 네 가지다. 인수로 쓸 수 없는 이름은 뺀다.
#[test]
fn model_lists_come_from_the_command_or_the_file() {
    let s = ui_strings(UiLang::Ko);
    let lines = |file: &mut Value| {
        let args = file["models"]["args"].clone();
        file["models"] = json!({ "args": args });
        file["models"]["args"][1] = json!("lines");
    };
    type Change<'a> = &'a dyn Fn(&mut Value);
    let cases: [(Change, &[&str], Option<&str>); 4] = [
        (&|_| {}, &["m1", "m2"], None),
        (&lines, &["l1", "l2"], None),
        (
            &|file| file["models"] = json!({ "list": ["작은 것", "큰 것"] }),
            &["작은 것", "큰 것"],
            Some(s.models_fixed),
        ),
        (
            &|file| {
                file.as_object_mut().unwrap().remove("models");
            },
            &[],
            Some(s.models_typed),
        ),
    ];
    for (change, expected, state) in cases {
        let (app, log) = fake_app("pieces", |file| change(file));
        let desk = Desk::from(app);
        let window = desk.settings();
        if state.is_none() {
            assert!(dropdown(window, card::MODEL_LIST).is_empty());
            press(window, card::LOAD_MODELS);
            answer(true);
            pump_until("목록", || enabled(window, card::LOAD_MODELS));
            settle();
        }
        assert_eq!(dropdown(window, card::MODEL_LIST), expected);
        let line = shown(window, card::LIST_STATE);
        if let Some(state) = state {
            assert!(line.starts_with(state), "{line}");
            assert_eq!(log.count(), 0);
        }
        // 목록에 없는 이름도 직접 적을 수 있다.
        write(window, card::MODEL, "직접 적은 것");
        press(window, card::APPLY);
        assert_eq!(read(&desk.state, FAKE)["model"], "직접 적은 것");
        let unlisted = shown(window, card::LIST_STATE).contains(s.model_unlisted);
        assert_eq!(unlisted, !expected.is_empty());
        desk.quit();
    }
}

/// 다른 연결로 바꾸면 목록, 키, 안내가 섞이지 않고 [모델 목록]에서 고른 값도 옮겨 가지 않는다.
#[test]
fn switching_kinds_shows_only_that_connections_values() {
    let server = chat_server("답");
    let (mut app, log) = fake_app("pieces", |_| {});
    app.write_local(&server_file(&url(&server), MODEL));
    app.approve(&url(&server));
    let desk = Desk::from(app);
    let window = desk.settings();
    let select = |id: &str| {
        let names = dropdown(window, card::PROVIDER);
        let at = names.iter().position(|name| name.contains(id)).unwrap();
        choose(window, card::PROVIDER, at);
    };
    for _ in 0..2 {
        select("가짜 CLI");
        if notice_text().is_some() {
            answer(false);
        }
        assert_eq!(shown(window, card::MODEL), "m1");
        assert!(shown(window, card::ARGS).contains("{image_path}"));
        assert!(!visible(window, card::KEY) && visible(window, card::LOG_IN));
        assert!(dropdown(window, card::MODEL_LIST).is_empty());
        select(NAME);
        assert_eq!(notice_text(), None);
        assert_eq!(shown(window, card::MODEL), MODEL);
        assert_eq!(shown(window, card::ADDRESS), url(&server));
        assert!(visible(window, card::KEY) && !visible(window, card::LOG_IN));
        press(window, card::LOAD_MODELS);
        pump_until("목록", || enabled(window, card::LOAD_MODELS));
        settle();
        assert_eq!(dropdown(window, card::MODEL_LIST), ["모델-1", "모델-2"]);
    }
    assert_eq!(log.count(), 0);
    desk.quit();
}

/// 보이는 칸끼리 겹치는 곳
fn overlaps(window: HWND) -> Vec<String> {
    let mut all = Vec::new();
    for control in children(window) {
        let mut rect = RECT::default();
        unsafe {
            let own = GetParent(control).unwrap_or_default() == window;
            if own && IsWindowVisible(control).as_bool() {
                GetWindowRect(control, &mut rect).unwrap();
                all.push((GetDlgCtrlID(control), rect));
            }
        }
    }
    let mut found = Vec::new();
    for (at, (a, one)) in all.iter().enumerate() {
        for (b, two) in &all[at + 1..] {
            let wide = one.left.max(two.left) < one.right.min(two.right);
            if wide && one.top.max(two.top) < one.bottom.min(two.bottom) {
                found.push(format!("{a}와 {b}"));
            }
        }
    }
    found
}

/// 명령 연결의 화면과 확인 창, 결과 안내도 네 언어와 세 배율에서 칸 안에 들어간다.
#[test]
fn command_connections_fit_in_every_language_and_scale() {
    let mut found = Vec::new();
    for percent in [100, 150, 200] {
        TEST_DPI.set(Some(96 * percent as u32 / 100));
        for (index, lang) in LANGS.into_iter().enumerate() {
            let s = ui_strings(lang);
            let (app, _log) = fake_app("pieces", |file| {
                file["name"] = json!("이름이 아주 길어서 한 줄에 다 들어가지 않는 명령 연결입니다");
                file["model"] = json!("some-very-long-model-name-2026-12-25-preview-low");
            });
            let desk = Desk::from(app);
            desk.send(WM_APP_LANGUAGE_CHANGED, index);
            let mut note = |place: &str, window: HWND| {
                let place = format!("{place} {} {percent}%", lang.short_label());
                let bad = overflows(window, shown_percent(window, percent));
                let bad = bad.into_iter().chain(overlaps(window));
                found.extend(bad.map(|text| format!("{place}: {text}")));
            };
            let (popup, window) = (desk.capture(), desk.settings());
            note("팝업", popup);
            note("설정", window);
            press(window, card::TEST);
            let asked = notice::open_windows()[0];
            assert!(inside_the_screen(asked), "{percent}%");
            note("실행 동의", asked);
            answer(false);
            press(window, card::REMOVE);
            note("삭제", notice::open_windows()[0]);
            answer(false);
            let long = "가".repeat(61);
            let tested = s.test_done.replace("{time}", "120.0");
            for text in [
                s.added,
                s.imported,
                s.removed,
                s.login_running,
                s.login_done,
                s.login_ended,
                s.test_running,
                s.address_pending,
                &s.models_loaded.replace("{n}", "999"),
                &tested.replace("{text}", &long),
            ] {
                write(window, card::MESSAGE, text);
                note("안내", window);
            }
            write(window, card::MESSAGE, "");
            // 목록이 없는 연결에는 "목록에 없음"이 붙지 않는다.
            let unlisted = |text: &str| format!("{text}  ·  {}", s.model_unlisted);
            for text in [
                s.models_typed.to_string(),
                unlisted(s.models_fixed),
                unlisted(&s.models_at.replace("{at}", "12-25 23:59")),
            ] {
                write(window, card::LIST_STATE, &text);
                note("목록 상태", window);
            }
            desk.quit();
        }
    }
    found.sort();
    found.dedup();
    assert!(found.is_empty(), "{}개\n{}", found.len(), found.join("\n"));
}
