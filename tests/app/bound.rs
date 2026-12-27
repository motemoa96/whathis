//! 모델 ID는 서버 주소에 딸린 값이고, 목록은 주 창이 아는 연결의 번호로만 조회한다. 창과 파일, 서버만
//! 보고 확인한다.

use crate::connection_ui as card;
use crate::desk::*;
use crate::first_run::hold;
use crate::foundation::error::AppError;
use crate::foundation::http::SCALED_PORTS;
use crate::foundation::secrets::CompatKey;
use crate::foundation::state::CREDENTIALS_FILE;
use crate::leaks::deafen;
use crate::llm::{change_connection, ConnectionChange, Place};
use crate::removal::hold_readable;
use crate::screens::*;
use crate::server::{reply, Server};
use crate::tray::*;
use crate::*;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

const OTHER_KEY: &str = "sk-synthetic-another-key";

fn ko(error: AppError) -> String {
    error.text(UiLang::Ko)
}

fn save_key(window: HWND, key: &str) {
    write(window, card::KEY, key);
    press(window, card::SAVE_KEY);
}

fn load(window: HWND) -> String {
    press(window, card::LOAD_MODELS);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    shown(window, card::MESSAGE)
}

/// 주소 칸만 B로 고쳐 적용하고 질문한다. B가 받은 것과 연결 파일 어디에도 키가 없어야 한다.
fn move_to(desk: &Desk, window: HWND, b: &Server) -> (bool, bool) {
    write(window, card::ADDRESS, &url(b));
    press(window, card::APPLY);
    let written = desk.file().contains(FAKE_KEY);
    let popup = desk.capture();
    write(popup, QUESTION, "질문");
    press(popup, SUBMIT);
    pump();
    if notice_text().is_some() {
        answer(true);
        arrived(b, 1);
    }
    settle();
    let sent = b.requests();
    let sent = sent
        .iter()
        .any(|r| String::from_utf8_lossy(&r.body).contains(FAKE_KEY));
    (written, sent)
}

/// 저장한 키와 입력한 키를 모두 섞어 돌려주는 목록에서 고른 것이 키를 바꾼 뒤 B로 가지 않는다.
#[test]
fn a_list_hides_the_saved_key_as_well_as_the_typed_one() {
    let a = Server::start(|_, stream| {
        let ids = ["safe", FAKE_KEY, OTHER_KEY].map(|id| json!({ "id": format!("vision-{id}") }));
        reply(
            stream,
            "200 OK",
            "",
            &json!({ "data": ids.to_vec() }).to_string(),
        );
    });
    let b = chat_server("B");
    let desk = Desk::ready(&url(&a));
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    write(window, card::KEY, OTHER_KEY);
    load(window);
    let listed = dropdown(window, card::MODEL_LIST);
    choose(window, card::MODEL_LIST, listed.len() - 1);
    press(window, card::APPLY);
    press(window, card::SAVE_KEY);
    let leaked = move_to(&desk, window, &b);
    println!("관찰 목록 {listed:?}, (파일, B) {leaked:?}");
    assert_eq!(leaked, (false, false));
    assert_eq!(listed, ["vision-safe"]);
    desk.quit();

    // 저장한 키를 확인할 수 없으면 요청하지 않고 이유를 보인다. 적용하지 않은 주소도 같다.
    let desk = Desk::ready(&url(&a));
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    let before = a.connections();
    for address in [url(&a), format!("{}/other/v1", url(&a))] {
        write(window, card::ADDRESS, &address);
        write(window, card::KEY, OTHER_KEY);
        let held = hold(&desk, CREDENTIALS_FILE);
        let message = load(window);
        drop(held);
        assert!(message.contains("키 파일을 읽을 수 없습니다"), "{message}");
        assert!(dropdown(window, card::MODEL_LIST).is_empty());
    }
    assert_eq!(a.connections(), before);
    load(window);
    assert_eq!(dropdown(window, card::MODEL_LIST), ["vision-safe"]);
    desk.quit();
}

/// 모델 칸이나 파일에 있던 키가 주소만 바꾼 뒤 B로 가지 않는다.
#[test]
fn a_model_never_follows_the_user_to_another_address() {
    let bad = format!("vision-{FAKE_KEY}");
    let mut observed = Vec::new();
    for case in ["지움", "교체", "입력만", "파일·지움", "파일·교체"] {
        let (a, b) = (chat_server("A"), chat_server("B"));
        let desk = Desk::ready(&url(&a));
        let window = desk.settings();
        if case == "입력만" {
            write(window, card::KEY, FAKE_KEY);
        } else {
            save_key(window, FAKE_KEY);
        }
        if case.starts_with("파일") {
            desk.edit_local(&url(&a), &bad);
        } else {
            write(window, card::MODEL, &bad);
            press(window, card::APPLY);
            assert_eq!(shown(window, card::MESSAGE), ko(AppError::ModelHasKey));
        }
        if case.ends_with("지움") {
            press(window, card::DELETE_KEY);
            assert!(desk.saved().key_refs.is_empty());
        } else if case.ends_with("교체") {
            save_key(window, OTHER_KEY);
            assert_eq!(shown(window, card::KEY), "");
        }
        if case.starts_with("파일") {
            desk.tray(IDM_RELOAD);
            assert_eq!(shown(window, card::MODEL), bad);
        }
        // 키가 풀리면 고치던 모델 칸에서도 사라진다. 저장한 적 없는 키는 풀릴 일이 없다.
        let left = !case.starts_with("파일") && shown(window, card::MODEL) == bad;
        let (written, sent) = move_to(&desk, window, &b);
        observed.push((case, left == (case == "입력만"), written, sent));
        assert_eq!(a.connections(), 0);
        desk.quit();
    }
    println!("관찰 (경우, 모델 칸이 맞음, 파일에 키, B로 키) {observed:?}");
    assert!(observed
        .iter()
        .all(|seen| (seen.1, seen.2, seen.3) == (true, false, false)));
}

/// 저장한 키를 확인할 수 없는 동안에는 주소와 모델을 적용하지 않는다.
#[test]
fn a_model_is_not_applied_while_the_saved_key_cannot_be_checked() {
    let desk = Desk::ready("http://127.0.0.1:9");
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    let before = desk.file();
    let held = hold(&desk, CREDENTIALS_FILE);
    write(window, card::MODEL, &format!("vision-{FAKE_KEY}"));
    press(window, card::APPLY);
    println!("관찰 파일에 키 {}", desk.file().contains(FAKE_KEY));
    assert_eq!(desk.file(), before);
    // 잠깐 못 읽는 것이므로 지우라고 하지 않고, 파일도 옮기지 않는다.
    let message = shown(window, card::MESSAGE);
    assert!(message.contains("잠시 뒤"), "{message}");
    assert!(!message.contains("키 지우기"), "{message}");
    for id in [card::DELETE_KEY, card::SAVE_KEY] {
        write(window, card::KEY, OTHER_KEY);
        press(window, id);
        assert_eq!(shown(window, card::MESSAGE), message);
    }
    drop(held);
    assert_eq!(kept(&desk), Vec::<String>::new());
    // 다시 읽을 수 있으면 그대로 이어 쓴다.
    write(window, card::KEY, "");
    press(window, card::APPLY);
    assert_eq!(shown(window, card::MESSAGE), ko(AppError::ModelHasKey));
    apply(window, "http://127.0.0.1:9", "새 모델");
    assert!(desk.file().contains("새 모델"));
    assert_eq!(shown(window, card::KEY_STATE), "● 저장된 키 사용 중");
    desk.quit();
}

/// 주소 칸과 모델 칸에는 늘 같은 주소의 값만 함께 있다.
#[test]
fn the_address_and_model_boxes_always_hold_one_pair() {
    let (a, b, c) = (
        "http://127.0.0.1:9/a/v1",
        "http://127.0.0.1:9/b/v1",
        "http://127.0.0.1:9/c/v1",
    );
    let desk = Desk::ready(a);
    let window = desk.settings();
    let model = || shown(window, card::MODEL);
    let reload = |address: &str, model: &str| {
        desk.edit_local(address, model);
        desk.tray(IDM_RELOAD);
    };
    // 주소를 고쳤다가 되돌려도 비운 채로 둔다.
    write(window, card::ADDRESS, b);
    assert_eq!(model(), "");
    write(window, card::ADDRESS, a);
    assert_eq!(model(), "");
    // 고치던 모델은 파일의 주소가 바뀌면 버리고 파일의 값을 보인다.
    write(window, card::MODEL, "A에 쓰려던 모델");
    reload(b, "B 모델");
    assert_eq!(model(), "B 모델");
    // 파일을 읽지 못한 동안에는 그대로 두고, 고친 파일의 주소가 다르면 버린다.
    write(window, card::MODEL, "B에 쓰려던 모델");
    fs::write(desk.state.path_of(LOCAL_FILE), "틀린 줄\n").unwrap();
    desk.tray(IDM_RELOAD);
    assert_eq!(model(), "B에 쓰려던 모델");
    reload(c, "C 모델");
    assert_eq!(model(), "C 모델");
    // 모델만 바뀌었으면 고치던 모델을 지키고, 고치지 않았으면 따라간다.
    write(window, card::MODEL, "C에 쓰려던 모델");
    reload(c, "C 모델 2");
    assert_eq!(model(), "C에 쓰려던 모델");
    write(window, card::MODEL, "C 모델 2");
    reload(c, "C 모델 3");
    assert_eq!(model(), "C 모델 3");
    // 주소를 고치던 중이면 다른 주소의 모델을 채우지 않는다.
    reload(c, "");
    write(window, card::ADDRESS, a);
    reload(c, "C 모델");
    assert_eq!(
        (shown(window, card::ADDRESS), model()),
        (a.into(), "".into())
    );
    write(window, card::MODEL, "A 모델");
    reload(b, "B 모델");
    assert_eq!(model(), "A 모델");
    press(window, card::APPLY);
    let env = desk.file();
    assert!(env.contains(a) && env.contains("A 모델"), "{env}");
    // 창을 다시 열면 적용된 한 쌍이다.
    write(window, card::ADDRESS, b);
    unsafe { DestroyWindow(window) }.unwrap();
    let window = desk.settings();
    assert_eq!(shown(window, card::ADDRESS), a);
    assert_eq!(shown(window, card::MODEL), "A 모델");
    desk.quit();
}

/// 처음 설정, 잘못 적은 주소 고치기, 모델만 바꾸기, 키 교체는 막히지 않는다.
#[test]
fn ordinary_changes_still_work() {
    let (typo, a) = (chat_server("오타"), chat_server("A"));
    let mut app = App::fresh();
    app.settings.notice_version = Some(NOTICE_VERSION);
    app.settings.connection = Some(LOCAL.into());
    let desk = Desk::from(app);
    let window = desk.settings();
    let bodies = || {
        let last = a.requests().pop().unwrap();
        let body: serde_json::Value = serde_json::from_slice(&last.body).unwrap();
        let model = body["model"].as_str().unwrap().to_string();
        (model, last.header("authorization").concat())
    };
    // 처음 적는 모델은 비울 것이 없다. 주소를 고치면 모델을 다시 적는다.
    write(window, card::ADDRESS, &url(&typo));
    write(window, card::MODEL, "첫 모델");
    write(window, card::ADDRESS, &url(&a));
    assert_eq!(shown(window, card::MODEL), "");
    let cleared = shown(window, card::MESSAGE);
    assert!(cleared.contains("모델 칸을 비웠습니다"), "{cleared}");
    // 키를 함께 적어도 안내가 남고, 모델을 채우면 바뀐다.
    write(window, card::KEY, FAKE_KEY);
    assert_eq!(shown(window, card::MESSAGE), cleared);
    write(window, card::MODEL, "첫 모델");
    assert_ne!(shown(window, card::MESSAGE), cleared);
    press(window, card::APPLY);
    press(window, card::SAVE_KEY);
    let popup = desk.capture();
    press(popup, SUBMIT);
    answer(true);
    pump_until("답", || shown(popup, RESULT) == "A");
    assert_eq!(bodies(), ("첫 모델".into(), format!("Bearer {FAKE_KEY}")));

    // 같은 서버에서 모델만 바꾼다. 키와 받아 둔 목록이 남는다.
    load(window);
    choose(window, card::MODEL_LIST, 1);
    press(window, card::APPLY);
    assert!(desk.file().contains("모델-2"));
    assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
    assert_eq!(send(desk.capture(), ""), "A");
    assert_eq!(bodies(), ("모델-2".into(), format!("Bearer {FAKE_KEY}")));

    // 키를 바꾸거나 지워도 키가 들어 있지 않은 모델 초안은 남는다.
    write(window, card::MODEL, "고치던 모델");
    save_key(window, OTHER_KEY);
    assert_eq!(shown(window, card::MODEL), "고치던 모델");
    assert_eq!(send(desk.capture(), ""), "A");
    assert_eq!(bodies(), ("모델-2".into(), format!("Bearer {OTHER_KEY}")));
    press(window, card::DELETE_KEY);
    assert_eq!(shown(window, card::MODEL), "고치던 모델");
    assert_eq!(typo.connections(), 0);
    desk.quit();
}

/// 상태를 전해 받지 못한 설정 창은 이전 연결로 목록을 부르지 못하고, 다시 누르면 지금 연결로 부른다.
#[test]
fn a_settings_window_that_missed_the_change_asks_for_no_list() {
    let mut observed = Vec::new();
    for (typed, moved, asked_first) in
        [0, 1, 2, 3, 4, 5, 6, 7].map(|bits| (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0))
    {
        let (a, b) = (chat_server("A"), chat_server("B"));
        let desk = Desk::ready(&url(&a));
        let window = desk.settings();
        if typed {
            write(window, card::KEY, FAKE_KEY);
        }
        deafen(window);
        // 허락한 요청은 서버에 닿기 직전에 멈춰 있다.
        let gate = SCALED_PORTS.lock().unwrap();
        if asked_first {
            press(window, card::LOAD_MODELS);
        }
        if moved {
            desk.edit_local(&url(&b), MODEL);
            desk.tray(IDM_RELOAD);
        } else {
            let endpoint = normalize_endpoint(&url(&a)).unwrap();
            let key = CompatKey::bind(&endpoint, OTHER_KEY).unwrap().unwrap();
            let _ = change_connection(desk.controller, ConnectionChange::SaveKey(key));
            assert!(desk.saved().key_refs.contains_key(LOCAL));
        }
        if !asked_first {
            press(window, card::LOAD_MODELS);
        }
        drop(gate);
        pump_until("끝", || enabled(window, card::LOAD_MODELS));
        settle();
        observed.push((typed, moved, asked_first, a.connections(), b.connections()));

        // 먼저 허락받은 창은 바뀐 것을 아직 모르므로 한 번 더 거절된 뒤에 맞춰진다.
        if asked_first {
            press(window, card::LOAD_MODELS);
        }
        if a.connections() == 0 {
            assert!(dropdown(window, card::MODEL_LIST).is_empty());
            assert_eq!(shown(window, card::MESSAGE), ko(AppError::Superseded));
            let wanted = if moved { &b } else { &a };
            assert_eq!(shown(window, card::ADDRESS), url(wanted));
            press(window, card::LOAD_MODELS);
            pump();
            if moved {
                assert!(notice_text().unwrap().contains(&url(&b)));
                answer(true);
            }
            pump_until("목록", || enabled(window, card::LOAD_MODELS));
            assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
            assert_eq!(wanted.requests().len(), 1);
            assert_eq!(a.connections() + b.connections(), 1);
            let key = match (typed && !moved, moved) {
                (true, _) => format!("Bearer {FAKE_KEY}"),
                (_, false) => format!("Bearer {OTHER_KEY}"),
                _ => String::new(),
            };
            assert_eq!(wanted.requests()[0].header("authorization").concat(), key);
        }
        desk.quit();
    }
    println!("관찰 (키 입력, 주소 변경, 허가 뒤, A, B) {observed:?}");
    assert!(observed.iter().all(|seen| (seen.3, seen.4) == (0, 0)));
}

/// 바뀌었다가 같은 값으로 돌아와도, 그사이를 놓친 창은 다시 맞춘 뒤에만 목록을 부른다.
#[test]
fn a_change_that_was_undone_still_counts() {
    let a = chat_server("A");
    let desk = Desk::ready(&url(&a));
    let window = desk.settings();
    deafen(window);
    let endpoint = normalize_endpoint(&url(&a)).unwrap();
    let consent = || {
        let _ = change_connection(desk.controller, ConnectionChange::Revoke);
        let _ = change_connection(desk.controller, ConnectionChange::Approve(Place::Server(endpoint.clone())));
    };
    let file = || {
        fs::write(desk.state.path_of(LOCAL_FILE), "틀린 줄\n").unwrap();
        desk.tray(IDM_RELOAD);
        desk.edit_local(&url(&a), MODEL);
        desk.tray(IDM_RELOAD);
    };
    for (count, change) in [&consent as &dyn Fn(), &file].into_iter().enumerate() {
        change();
        press(window, card::LOAD_MODELS);
        settle();
        assert_eq!(shown(window, card::MESSAGE), ko(AppError::Superseded));
        assert_eq!((notice_text(), a.connections()), (None, count));
        load(window);
        assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
        assert_eq!(a.connections(), count + 1);
    }
    desk.quit();
}

/// 적용하지 않은 주소와 동의한 직후의 목록은 한 번에 하나씩 간다.
#[test]
fn ordinary_lists_are_still_requested_once() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let desk = Desk::unapproved(&url(&a));
    let window = desk.settings();
    for (server, count) in [(&a, 1), (&b, 1), (&b, 2)] {
        write(window, card::ADDRESS, &url(server));
        press(window, card::LOAD_MODELS);
        pump();
        // 처음 보내는 곳만 묻고, 동의하면 다시 누르지 않아도 이어진다.
        assert_eq!(notice_text().is_some(), count == 1);
        if count == 1 {
            answer(true);
        }
        pump_until("목록", || enabled(window, card::LOAD_MODELS));
        assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
        assert_eq!(server.requests().len(), count);
    }
    // 철회하면 다시 묻고, 다시 동의하면 이어진다.
    press(window, card::REVOKE);
    press(window, card::LOAD_MODELS);
    answer(true);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    assert_eq!((a.requests().len(), b.requests().len()), (1, 3));

    // 기다리는 동안 모델만 바꾸면 목록은 그대로 온다.
    apply(window, &url(&b), "새 모델");
    let gate = SCALED_PORTS.lock().unwrap();
    press(window, card::LOAD_MODELS);
    desk.edit_local(&url(&b), "편집기 모델");
    desk.tray(IDM_RELOAD);
    drop(gate);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
    assert_eq!(b.requests().len(), 4);
    desk.quit();
}

/// 옆으로 옮긴 키 파일의 이름
fn kept(desk: &Desk) -> Vec<String> {
    let entries = fs::read_dir(desk.state.path_of("")).unwrap().flatten();
    let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
    let mut names: Vec<_> = names
        .filter(|name| name.starts_with(&format!("{CREDENTIALS_FILE}.")))
        .collect();
    names.sort();
    names
}

/// 열 수 없는 키 파일은 [키 지우기]로만, 지우지 않고 옆으로 옮겨서 푼다.
#[test]
fn a_broken_key_file_is_set_aside_by_deleting_the_key() {
    let a = chat_server("A");
    let desk = Desk::ready(&url(&a));
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    let path = desk.state.path_of(CREDENTIALS_FILE);
    let broken = "깨진 파일".as_bytes();
    let sealed = fs::read(&path).unwrap();
    fs::write(&path, broken).unwrap();
    // 이미 있던 파일은 덮지 않는다.
    let first = "credentials.bin.whathis-kept";
    fs::write(desk.state.path_of(first), "먼저 있던 것").unwrap();
    let locked = |desk: &Desk| {
        let popup = desk.capture();
        press(popup, SUBMIT);
        assert!(!shown(popup, RESULT).is_empty());
        settle();
        assert_eq!((notice_text(), a.connections()), (None, 0));
        assert!(desk.saved().key_refs.contains_key(LOCAL));
    };
    let env = desk.file();
    for id in [card::APPLY, card::SAVE_KEY, card::LOAD_MODELS] {
        write(window, card::MODEL, "고치던 모델");
        write(window, card::KEY, OTHER_KEY);
        press(window, id);
        pump_until("끝", || enabled(window, card::LOAD_MODELS));
        let message = shown(window, card::MESSAGE);
        assert!(message.contains("[키 지우기]"), "{id} {message}");
    }
    assert_eq!((desk.file(), a.connections()), (env, 0));
    assert_eq!(fs::read(&path).unwrap(), broken);
    write(window, card::KEY, "");

    // 옮기지 못하면 아무것도 바꾸지 않는다.
    let held = hold_readable(&desk.state, CREDENTIALS_FILE);
    press(window, card::DELETE_KEY);
    answer(true);
    drop(held);
    let message = shown(window, card::MESSAGE);
    assert!(message.contains("옮기지 못했습니다"), "{message}");
    assert_eq!(kept(&desk), [first]);
    assert_eq!(fs::read(&path).unwrap(), broken);
    assert_eq!(shown(window, card::MODEL), "고치던 모델");
    locked(&desk);

    // 묻는 동안 그 이름을 다른 파일이 차지하면 알린 것과 다른 이름으로 옮기지 않는다.
    press(window, card::DELETE_KEY);
    let taken = desk.state.path_of("credentials.bin.whathis-kept-2");
    fs::write(&taken, "").unwrap();
    answer(true);
    let message = shown(window, card::MESSAGE);
    assert!(message.contains("옮기지 못했습니다"), "{message}");
    fs::remove_file(&taken).unwrap();
    // 묻는 동안 파일이 돌아와 열 수 있으면 옮기지 않는다.
    press(window, card::DELETE_KEY);
    fs::write(&path, &sealed).unwrap();
    answer(true);
    assert_eq!(kept(&desk), [first]);
    assert_eq!(fs::read(&path).unwrap(), sealed);
    fs::write(&path, broken).unwrap();
    locked(&desk);

    // 옮긴 뒤 설정을 저장하지 못하면 잠긴 채이고, 다시 누르면 끝까지 된다.
    let held = hold_readable(&desk.state, "settings.json");
    write(window, card::MODEL, "고치던 모델");
    press(window, card::DELETE_KEY);
    answer(true);
    drop(held);
    let second = "credentials.bin.whathis-kept-2";
    let message = shown(window, card::MESSAGE);
    assert!(message.contains(&format!("{second}(으)로")), "{message}");
    assert!(message.contains("다시 누르세요"), "{message}");
    assert_eq!(kept(&desk), [first, second]);
    assert_eq!(shown(window, card::MODEL), "");
    locked(&desk);
    press(window, card::DELETE_KEY);
    assert_eq!(shown(window, card::KEY_STATE), "저장된 키 없음");
    assert_eq!(kept(&desk), [first, second]);
    let contents = [first, second].map(|name| fs::read(desk.state.path_of(name)).unwrap());
    assert_eq!(contents, ["먼저 있던 것".as_bytes(), broken]);
    assert_eq!(send(desk.capture(), ""), "A");

    // 한 번에 되면 이름과 할 일을 알리고, 새 키를 다시 저장할 수 있다.
    save_key(window, FAKE_KEY);
    fs::write(&path, broken).unwrap();
    write(window, card::MODEL, "고치던 모델");
    press(window, card::DELETE_KEY);
    answer(true);
    let message = shown(window, card::MESSAGE);
    assert!(
        message.contains("credentials.bin.whathis-kept-3"),
        "{message}"
    );
    assert!(message.contains("직접 지우세요"), "{message}");
    assert_eq!(shown(window, card::MODEL), "");
    assert!(desk.saved().key_refs.is_empty());
    save_key(window, OTHER_KEY);
    assert_eq!(shown(window, card::KEY_STATE), "● 저장된 키 사용 중");
    assert_eq!(send(desk.capture(), ""), "A");
    let last = a.requests().pop().unwrap();
    let bearer = format!("Bearer {OTHER_KEY}");
    assert_eq!(last.header("authorization"), [bearer.as_str()]);
    desk.quit();
}

/// 설정에 연결된 키가 저장소에 없으면 어느 주소의 목록도 부르지 않고, 키를 지우면 다시 부른다.
#[test]
fn a_missing_key_stops_every_list_until_it_is_deleted() {
    let mut observed = Vec::new();
    for case in 0..16 {
        let [removed, restarted, other, typed] = [8, 4, 2, 1].map(|bit| case & bit != 0);
        let (a, b) = (chat_server("A"), chat_server("B"));
        let desk = Desk::ready(&url(&a));
        let window = desk.settings();
        save_key(window, FAKE_KEY);
        let path = desk.state.path_of(CREDENTIALS_FILE);
        if removed {
            // 사용자가 파일을 직접 지웠다.
            fs::remove_file(&path).unwrap();
        } else {
            // 깨진 파일은 옮겼지만 설정에서 연결을 끊지 못했다.
            fs::write(&path, "깨진 파일").unwrap();
            let held = hold_readable(&desk.state, "settings.json");
            press(window, card::DELETE_KEY);
            answer(true);
            drop(held);
            assert!(!path.exists());
        }
        assert!(desk.saved().key_refs.contains_key(LOCAL));
        let desk = if restarted { desk.restart() } else { desk };
        let window = desk.settings();
        let server = if other { &b } else { &a };
        if other {
            write(window, card::ADDRESS, &url(server));
        }
        if typed {
            write(window, card::KEY, OTHER_KEY);
        }
        let ask = || {
            press(window, card::LOAD_MODELS);
            pump();
            if notice_text().is_some() {
                answer(true);
            }
            pump_until("목록", || enabled(window, card::LOAD_MODELS));
            shown(window, card::MESSAGE)
        };
        let message = ask();
        let told = message.contains("[키 지우기]");
        observed.push((case, a.connections(), b.connections(), told));
        if observed[case].1 + observed[case].2 == 0 {
            press(window, card::DELETE_KEY);
            assert!(desk.saved().key_refs.is_empty());
            ask();
            assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
            assert_eq!(server.requests().len(), 1);
            assert_eq!(a.connections() + b.connections(), 1);
            let sent = server.requests()[0].header("authorization").concat();
            let bearer = format!("Bearer {OTHER_KEY}");
            assert_eq!(sent, if typed { &bearer } else { "" });
        }
        desk.quit();
    }
    println!("관찰 (경우, A, B, 안내) {observed:?}");
    assert!(observed
        .iter()
        .all(|seen| (seen.1, seen.2, seen.3) == (0, 0, true)));
}

/// 저장한 키가 정상이면 저장한 키, 입력한 키, 적용하지 않은 주소의 목록이 모두 간다.
#[test]
fn a_healthy_saved_key_does_not_get_in_the_way() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let desk = Desk::ready(&url(&a));
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    let sent = |server: &Server| {
        assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
        let last = server.requests().pop().unwrap();
        last.header("authorization").concat()
    };
    load(window);
    assert_eq!(sent(&a), format!("Bearer {FAKE_KEY}"));
    write(window, card::KEY, OTHER_KEY);
    load(window);
    assert_eq!(sent(&a), format!("Bearer {OTHER_KEY}"));
    write(window, card::ADDRESS, &url(&b));
    press(window, card::LOAD_MODELS);
    answer(true);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    assert_eq!(sent(&b), "");
    write(window, card::KEY, OTHER_KEY);
    load(window);
    assert_eq!(sent(&b), format!("Bearer {OTHER_KEY}"));
    assert_eq!((a.requests().len(), b.requests().len()), (2, 2));
    desk.quit();
}
