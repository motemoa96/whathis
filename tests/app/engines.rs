//! 트레이 메뉴의 연결 목록: 보낼 수 없는 까닭과 외부 전송 표시

use crate::desk::*;
use crate::foundation::compat::ModelList;
use crate::foundation::error::AppError;
use crate::foundation::models;
use crate::i18n::ui_strings;
use crate::*;

const LOOPBACK: &str = "http://127.0.0.1:9/v1";
const LANG: UiLang = UiLang::Ko;

fn add(app: &App, id: &str, file: &str) {
    let path = app.state.path_of(&format!("connections\\{id}.json"));
    fs::write(path, file).unwrap();
}

fn server(name: &str, address: &str, model: &str) -> String {
    let file = json!({ "name": name, "type": "server", "address": address, "model": model });
    file.to_string()
}

/// 첫 구분선과 둘째 구분선 사이의 줄. 구분선이 겹치거나 끝에 오면 실패한다.
fn engines(desk: &Desk) -> Vec<MenuLine> {
    let menu = desk.menu();
    let groups: Vec<&[MenuLine]> = menu.split(|line| line.label.is_empty()).collect();
    assert_eq!(groups.len(), 4, "{menu:?}");
    assert!(groups.iter().all(|group| !group.is_empty()), "{menu:?}");
    groups[1].to_vec()
}

fn labels(lines: &[MenuLine]) -> Vec<&str> {
    lines.iter().map(|line| line.label.as_str()).collect()
}

/// 보낼 수 있으면 연결 하나는 한 줄이다. 보낼 수 없을 때만 까닭을 먼저 보인다.
#[test]
fn the_reason_line_is_shown_only_when_nothing_can_be_sent() {
    let desk = Desk::ready(LOOPBACK);
    let name = format!("{NAME} ({MODEL})");
    let lines = engines(&desk);
    assert_eq!(labels(&lines), [name.as_str()]);
    assert!(lines[0].enabled && lines[0].checked);
    desk.quit();

    let desk = Desk::unapproved(LOOPBACK);
    let lines = engines(&desk);
    let reason = ui_strings(LANG).status_unapproved;
    let reason = reason.replace("{to}", LOOPBACK).replace("{model}", MODEL);
    assert_eq!(labels(&lines), [reason.as_str(), name.as_str()]);
    assert!(!lines[0].enabled && lines[1].enabled && lines[1].checked);
    desk.quit();

    let mark = ui_strings(LANG).model_external;
    let broken = |edit: &dyn Fn(&mut App)| {
        let mut app = App::ready(LOOPBACK);
        edit(&mut app);
        let expected = app.connection().unwrap_err().text(LANG);
        let desk = Desk::from(app);
        let lines = engines(&desk);
        desk.quit();
        assert!(!lines[0].enabled && lines[1..].iter().all(|line| line.enabled));
        assert_eq!(lines[0].label.replace("&&", "&"), expected);
        lines[1..].to_vec()
    };
    // 모델이 비었다. 주소는 이 PC다.
    let lines = broken(&|app| app.use_address(LOOPBACK, ""));
    assert_eq!(labels(&lines), [NAME]);
    // 주소가 비었거나 파일을 읽을 수 없으면 어디로 가는지 알 수 없다.
    let lines = broken(&|app| app.use_address("", MODEL));
    assert_eq!(labels(&lines), [format!("{NAME}  ·  {mark}")]);
    let lines = broken(&|app| {
        app.connections = None;
        app.write_local("깨진 줄");
        app.reload();
    });
    assert_eq!(labels(&lines), [format!("{LOCAL}  ·  {mark}")]);
    // 고른 연결이 없다.
    let lines = broken(&|app| app.settings.connection = None);
    assert_eq!(labels(&lines), [NAME]);
    assert!(!lines[0].checked);
}

/// 저장된 연결이 하나도 없거나 첫 안내를 마치지 않았을 때
#[test]
fn an_empty_list_still_says_why() {
    let app = App::ready(LOOPBACK);
    fs::remove_file(app.state.path_of(LOCAL_FILE)).unwrap();
    let desk = Desk::from(app);
    let lines = engines(&desk);
    assert_eq!(labels(&lines), [AppError::NotSelected.text(LANG)]);
    assert!(!lines[0].enabled);
    desk.quit();

    let desk = Desk::from(App::fresh());
    let lines = engines(&desk);
    assert_eq!(labels(&lines), [AppError::NoticeNeeded.text(LANG)]);
    desk.quit();
}

/// 고른 것이 아니어도 줄마다 그 연결로 판단한다. 설정 창의 목록에는 표시를 붙이지 않는다.
#[test]
fn every_line_is_marked_by_its_own_connection() {
    let mark = ui_strings(LANG).model_external;
    let mut app = App::ready(LOOPBACK);
    app.approve("https://example.com/v1");
    let source = normalize_endpoint(LOOPBACK).unwrap().canonical();
    let relayed = ModelList {
        ids: vec!["big".into(), "small".into()],
        external: vec!["big".into()],
        ..ModelList::default()
    };
    let command = json!({
        "name": "명령", "type": "command", "program": "acme", "args": ["{model}", "{image_path}"], "model": "m",
        "input": { "text": "{prompt}" }, "output": "text",
    });
    // 파일 이름, 연결 이름, 내용, 표시
    let cases = [
        (
            "a1",
            "원격",
            server("원격", "https://example.com/v1", "m"),
            true,
        ),
        (
            "a2",
            "동의 전 원격",
            server("동의 전 원격", "https://other.example/v1", "m"),
            true,
        ),
        (
            "a3",
            "목록의 클라우드",
            server("목록의 클라우드", LOOPBACK, "big:latest"),
            true,
        ),
        (
            "a4",
            "목록의 로컬",
            server("목록의 로컬", LOOPBACK, "small"),
            false,
        ),
        (
            "a5",
            "클라우드",
            server("클라우드", LOOPBACK, "gpt-oss:120b-cloud"),
            true,
        ),
        (
            "a6",
            "클라우드 2",
            server("클라우드 2", LOOPBACK, "kimi:Cloud"),
            true,
        ),
        (
            "a7",
            "로컬",
            server("로컬", LOOPBACK, "cloud-reader:4b"),
            false,
        ),
        (
            "a8",
            "localhost",
            server("localhost", "http://localhost:9/v1", "m"),
            false,
        ),
        ("a9", "주소 없음", server("주소 없음", "", "m"), true),
        ("b1", "명령", command.to_string(), true),
        ("b2", "b2", "{".into(), true),
    ];
    for (id, _, file, _) in &cases {
        add(&app, id, file);
    }
    for id in ["a3", "a4"] {
        models::store(&app.state, id, &source, &relayed, 1, &false.into()).unwrap();
    }
    let desk = Desk::from(app);
    let check = |selected: &str| {
        let lines = engines(&desk);
        for (_, name, _, external) in &cases {
            let mut names = lines.iter().filter(|line| {
                let label = line.label.split("  ·  ").next().unwrap();
                line.enabled && label.split(" (").next() == Some(name)
            });
            let line = names.next().unwrap_or_else(|| panic!("{name} {lines:?}"));
            assert_eq!(names.count(), 0, "{name}");
            assert_eq!(
                line.label.ends_with(&format!("  ·  {mark}")),
                *external,
                "{line:?}"
            );
            assert_eq!(line.checked, *name == selected, "{line:?}");
        }
        let own = lines.iter().find(|line| line.label.starts_with(NAME));
        assert!(!own.unwrap().label.contains(mark));
    };
    check("");
    // 무엇을 골라도 다른 줄의 표시는 그대로다.
    for name in ["원격", "목록의 클라우드", "목록의 로컬", "동의 전 원격"] {
        let lines = engines(&desk);
        let line = lines.iter().find(|line| {
            line.enabled
                && line.label.split("  ·  ").next().unwrap().split(" (").next() == Some(name)
        });
        desk.tray(line.unwrap().id as usize);
        messages();
        check(name);
    }
    let window = desk.settings();
    let shown = dropdown(window, connection_ui::PROVIDER);
    assert!(shown.iter().all(|name| !name.contains(mark)), "{shown:?}");
    desk.quit();
}
