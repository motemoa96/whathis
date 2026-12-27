//! 설정과 동의가 없으면 아무것도 보내지 않는다. 메뉴에는 들어 있는 연결만 나온다.

use crate::foundation::config::*;
use crate::foundation::error::AppError;
use crate::foundation::secrets::{CompatKey, SecretStore};
use crate::foundation::state::CREDENTIALS_FILE;
use crate::foundation::{compat::*, http::*};
use crate::server::{reply, Server};
use crate::*;

#[test]
fn nothing_is_sent_until_everything_is_set_and_approved() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", ""));
    let address = format!("http://127.0.0.1:{}", server.port);
    let other_port = format!("http://127.0.0.1:{}", server.port.wrapping_sub(1).max(1));

    type Case = (&'static str, fn(&mut App, &str), AppError);
    let cases: [Case; 9] = [
        (
            "연결 미선택",
            |a, _| a.settings.connection = None,
            AppError::NotSelected,
        ),
        (
            "없는 연결",
            |a, _| a.settings.connection = Some("nowhere".into()),
            AppError::NotSelected,
        ),
        (
            "주소 없음",
            |a, _| a.use_address("", MODEL),
            AppError::AddressOrModel,
        ),
        (
            "모델 없음",
            |a, url| a.use_address(url, ""),
            AppError::AddressOrModel,
        ),
        (
            "동의 없음",
            |a, _| a.settings.approved_destinations.clear(),
            AppError::NotApproved,
        ),
        (
            "이전 안내에 한 동의",
            |a, _| a.settings.approved_destinations[0].notice_version = 0,
            AppError::NotApproved,
        ),
        (
            "다른 종류에 한 동의",
            |a, _| a.settings.approved_destinations[0].kind = ApprovalKind::Command,
            AppError::NotApproved,
        ),
        (
            "안내 미확인",
            |a, _| {
                a.settings.notice_version = None;
                a.connections = None;
            },
            AppError::NoticeNeeded,
        ),
        (
            // 안내 기록만 사라지고 읽어 둔 주소가 남아 있어도 막는다.
            "안내 기록이 사라짐",
            |a, _| a.settings.notice_version = None,
            AppError::NotApproved,
        ),
    ];
    for (name, spoil, expected) in cases {
        let mut app = App::ready(&address);
        assert!(app.connection().is_ok());
        spoil(&mut app, &address);
        app.submit("질문");
        assert!(!app.conversation.busy(), "{name}");
        assert_eq!(app.connection(), Err(expected.clone()), "{name}");
        assert_eq!(app.view(), expected.text(UiLang::Ko), "{name}");
        assert!(app.answers().is_empty(), "{name}");
    }

    let mut app = App::ready(&other_port);
    app.use_address(&address, MODEL);
    assert_eq!(app.connection(), Err(AppError::NotApproved));

    // 파일 오류가 있으면 읽어 둔 정상 주소로도 보내지 않는다.
    let mut app = App::ready(&address);
    app.write_local(&server_file(&address, MODEL).replacen('{', r#"{"api_key":"x","#, 1));
    app.reload();
    assert!(matches!(app.connection(), Err(AppError::File(_))));
    app.submit("");
    assert_eq!(server.connections(), 0);
}

#[test]
fn the_first_start_neither_connects_nor_touches_the_address_file() {
    let app = App::fresh();
    let loaded = load_settings(&app.state).unwrap();
    assert_eq!(loaded.settings.connection, None);
    assert!(loaded.settings.notice().is_none());
    assert_eq!(app.connection(), Err(AppError::NoticeNeeded));
    assert!(!app.state.path_of("connections").exists());
}

/// 시작, 설정 읽기, 연결 선택, 메뉴 만들기, 다시 불러오기로는 접속하지 않는다.
#[test]
fn preparing_never_connects() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", ""));
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    for _ in 0..3 {
        app.reload();
        let sync = app.sync_state();
        assert_eq!(sync.items.len(), 1);
        sync.status(UiLang::Ko);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.connections(), 0);
}

/// 메뉴에는 폴더에 있는 연결만 나오고, 고른 연결에만 모델이 붙는다. 다시 읽어도 번호는 그대로다.
#[test]
fn menus_list_the_connections_in_the_folder() {
    let labels = |app: &App| -> Vec<_> {
        let items = app.sync_state().items.into_iter();
        items.map(|i| (i.slot, i.id, i.label, i.selected)).collect()
    };
    assert!(labels(&App::fresh()).is_empty());
    let mut app = App::ready("http://127.0.0.1:9");
    let local = (0, LOCAL.to_string(), format!("{NAME} ({MODEL})"), true);
    assert_eq!(labels(&app), [local.clone()]);

    let other = server_file("http://127.0.0.1:8", "둘째").replace(NAME, "다른 연결");
    fs::write(app.state.path_of("connections\\another.json"), &other).unwrap();
    fs::write(app.state.path_of("connections\\notes.txt"), &other).unwrap();
    app.reload();
    let another = (1, "another".to_string(), "다른 연결".to_string(), false);
    assert_eq!(labels(&app), [local, another.clone()]);

    // 고른 연결이 사라지면 다른 연결로 바꾸어 보내지 않는다.
    fs::remove_file(app.state.path_of(LOCAL_FILE)).unwrap();
    app.reload();
    assert_eq!(labels(&app), [another]);
    assert_eq!(app.connection(), Err(AppError::NotSelected));

    // 지운 번호를 다른 연결이 이어받지 않는다. 열려 있던 메뉴가 엉뚱한 연결을 고를 수 있다.
    app.use_address("http://127.0.0.1:9", MODEL);
    let slots: Vec<_> = labels(&app).into_iter().map(|line| line.0).collect();
    assert_eq!(slots, [1, 2]);
}

/// 쓸 수 없는 키를 "키 없음"으로 바꾸어 보내지 않는다.
#[test]
fn an_unusable_key_stops_the_request() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", ""));
    let address = format!("http://127.0.0.1:{}", server.port);
    let store_key = |app: &mut App, bound_to: &str| {
        let endpoint = normalize_endpoint(bound_to).unwrap();
        let key = CompatKey::bind(&endpoint, FAKE_KEY).unwrap().unwrap();
        let state = app.state.clone();
        let store = SecretStore::new(&state);
        store.replace_key(&mut app.settings, LOCAL, &key).unwrap();
    };

    let mut other = App::ready(&address);
    store_key(&mut other, &format!("{address}/other/v1"));
    let mut missing = App::ready(&address);
    missing.settings.key_refs = [(LOCAL.into(), "0123456789abcdef".into())].into();
    let mut damaged = App::ready(&address);
    store_key(&mut damaged, &address);
    fs::write(damaged.state.path_of(CREDENTIALS_FILE), b"broken").unwrap();

    for app in [&mut other, &mut missing] {
        app.run("");
        assert_eq!(app.view(), AppError::KeyUnusable.text(UiLang::Ko));
    }
    damaged.run("");
    assert!(damaged.view().contains("잠갔습니다"), "{}", damaged.view());
    for app in [&other, &missing, &damaged] {
        assert!(app.answers().is_empty());
        assert!(!app.view().contains(FAKE_KEY));
    }
    assert_eq!(server.connections(), 0);
}

/// 모델 목록도 동의한 주소로만, 부를 때마다 한 번만 요청한다.
#[test]
fn model_lists_are_read_once_and_only_from_an_approved_address() {
    let list = |status: &'static str, body: &'static str| {
        let server = Server::start(move |_, stream| reply(stream, status, "", body));
        let address = format!("http://127.0.0.1:{}/proxy/v1/chat/completions", server.port);
        let app = App::ready(&address);
        let endpoint = normalize_endpoint(&address).unwrap();
        assert!(Settings::default().approved(&endpoint).is_none());
        let approved = app.settings.approved(&endpoint).unwrap();
        let key = CompatKey::bind(&endpoint, FAKE_KEY).unwrap();
        let result = list_compat_models(&approved, key.as_ref(), &AtomicBool::new(false));
        let requests = server.requests();
        assert_eq!((server.connections(), requests.len()), (1, 1));
        assert_eq!(requests[0].first_line(), "GET /proxy/v1/models HTTP/1.1");
        assert_eq!(
            requests[0].header("authorization"),
            [format!("Bearer {FAKE_KEY}")]
        );
        assert!(requests[0].body.is_empty());
        result.map(|list| list.ids)
    };
    use std::sync::atomic::AtomicBool;
    let body = r#"{"data":[{"id":"나"},{"id":""},{"id":"가"},{"id":3},{"id":"나"},{},{"id":" "},{"id":"a\nb"}]}"#;
    assert_eq!(list("200 OK", body), Ok(vec!["나".into(), "가".into()]));
    for (status, body) in [
        ("404 Not Found", ""),
        ("500 Internal Server Error", ""),
        ("200 OK", r#"{"data":[]}"#),
        ("200 OK", r#"{"models":[{"name":"가"}]}"#),
        ("200 OK", "<html>"),
    ] {
        assert_eq!(
            list(status, body),
            Err(AppError::NoModelList),
            "{status} {body}"
        );
    }
    for status in ["401 Unauthorized", "403 Forbidden"] {
        assert_eq!(list(status, "{}"), Err(AppError::ModelListRefused));
    }
}
