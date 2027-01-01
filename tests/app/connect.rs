//! 주소 전환, 모델 목록, 주소별 동의, 저장 순간의 충돌

use crate::connection_ui as card;
use crate::desk::*;
use crate::first_run::hold;
use crate::foundation::error::AppError;
use crate::foundation::state::{AFTER_CHECK, AFTER_SWAP};
use crate::i18n::ui_strings;
use crate::llm::Place;
use crate::popup::consent_text;
use crate::screens::*;
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::tray::*;
use crate::*;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use windows::Win32::UI::WindowsAndMessaging::*;

fn ko(error: AppError) -> String {
    error.text(UiLang::Ko)
}

/// [목록 갱신]를 누르고 끝날 때까지 기다린다.
fn load(window: windows::Win32::Foundation::HWND) -> String {
    press(window, card::LOAD_MODELS);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    shown(window, card::MESSAGE)
}

/// 주소 A에서 쓰던 키, 목록, 대화, 늦은 답이 B로 넘어가지 않는다.
#[test]
fn nothing_from_the_old_address_reaches_the_new_one() {
    // 주소를 바꾼 뒤에 늦은 조각을 보낸다.
    let slow = Arc::new(AtomicBool::new(false));
    let hold = Arc::new(Mutex::new(()));
    let (late, wait) = (slow.clone(), hold.clone());
    let a = Server::start(move |request, stream| {
        if request.first_line().starts_with("GET") {
            return reply(stream, "200 OK", "", r#"{"data":[{"id":"A-모델"}]}"#);
        }
        stream_head(stream);
        chunk(stream, &text("A의 답"));
        if late.load(Ordering::SeqCst) {
            drop(wait.lock());
            chunk(stream, &text("늦은 조각"));
        }
        chunk(stream, &format!("{}{DONE}", finish("stop")));
        end_chunks(stream);
    });
    let b = chat_server("B의 답");
    let mut app = App::ready(&url(&a));
    app.settings.auto_save_history = true;
    let desk = Desk::from(app);
    let window = desk.settings();
    write(window, card::KEY, FAKE_KEY);
    press(window, card::SAVE_KEY);
    assert_eq!(
        load(window),
        "모델 1개를 불러왔습니다. 목록에서 고르거나 직접 입력하세요."
    );
    let popup = desk.capture();
    assert_eq!(send(popup, "비밀 질문"), "A의 답");
    slow.store(true, Ordering::SeqCst);
    let held = hold.lock().unwrap();
    press(popup, SUBMIT);
    pump_until("조각", || shown(popup, RESULT).ends_with("A의 답"));
    let files = || fs::read_dir(desk.state.history_dir()).unwrap().count();
    assert_eq!(files(), 2);
    // 이전 주소에 쓰려고 적던 키도 넘어가지 않는다.
    write(window, card::KEY, "sk-typed-for-a");

    desk.edit_local(&url(&b), "B-모델");
    desk.tray(IDM_RELOAD);
    assert!(dropdown(window, card::MODEL_LIST).is_empty());
    assert_eq!(shown(window, card::KEY), "");
    assert_eq!(shown(window, card::KEY_STATE), "● 저장된 키를 쓸 수 없음");
    // 확인하기 전에도, 확인한 뒤에도 남은 키를 지우기 전에는 B로 보내지 않는다.
    press(popup, SUBMIT);
    go_on(popup);
    assert!(!shown(popup, RESULT).contains("비밀 질문"));
    press(popup, SUBMIT);
    assert_eq!(shown(popup, RESULT), ko(AppError::KeyUnusable));
    assert_eq!(notice_text(), None);
    drop(held);
    std::thread::sleep(Duration::from_millis(500));
    settle();
    assert_eq!(b.connections(), 0);
    assert!(!shown(popup, RESULT).contains("늦은 조각"));
    assert_eq!(files(), 2);

    // 키를 지우면 B의 첫 사용을 확인한다. 동의하기 전에는 보내지 않는다.
    // [이 연결로 계속]에 이어지는 동의는 보내지 않는다.
    press(window, card::DELETE_KEY);
    go_on(popup);
    assert!(notice_text().unwrap().contains(&url(&b)));
    settle();
    assert_eq!(b.connections(), 0);
    answer(false);
    assert_eq!(b.connections(), 0);
    assert_eq!(shown(popup, RESULT), ko(AppError::NotApproved));
    press(popup, SUBMIT);
    answer(true);
    pump_until("B의 답", || enabled(popup, SUBMIT));
    assert_eq!(shown(popup, RESULT), "B의 답");
    assert_eq!(
        load(window),
        "모델 2개를 불러왔습니다. 목록에서 고르거나 직접 입력하세요."
    );
    for request in b.requests() {
        assert!(request.header("authorization").is_empty());
        let body = String::from_utf8_lossy(&request.body).into_owned();
        assert!(!body.contains("비밀 질문") && !body.contains("A의 답"));
    }
    desk.quit();
}

/// [이 연결로 계속]에 이어서 동의해도, 새로 제출하기 전에는 보내지 않는다.
#[test]
fn a_consent_after_continuing_sends_nothing_by_itself() {
    let (a, b) = (chat_server("A의 답"), chat_server("B의 답"));
    let desk = Desk::ready(&url(&a));
    let popup = desk.capture();
    send(popup, "A에 물음");
    desk.edit_local(&url(&b), MODEL);
    desk.tray(IDM_RELOAD);
    pump_until("잠금 안내", || locked(popup));
    write(popup, QUESTION, "B에 물을 것");
    go_on(popup);
    assert!(notice_text().unwrap().contains(&url(&b)));
    answer(true);
    settle();
    println!(
        "관찰 계속하고 동의한 뒤, 제출 전 B의 연결 {}, 입력칸 {:?}",
        b.connections(),
        shown(popup, QUESTION)
    );
    assert_eq!((notice_text(), b.connections()), (None, 0));
    assert_eq!(shown(popup, QUESTION), "B에 물을 것");
    press(popup, SUBMIT);
    pump_until("B의 답", || enabled(popup, SUBMIT));
    assert_eq!((notice_text(), b.requests().len()), (None, 1));
    let body = String::from_utf8_lossy(&b.requests()[0].body).into_owned();
    assert!(body.contains("B에 물을 것") && !body.contains("A에 물음") && !body.contains("A의 답"));
    assert_eq!(a.requests().len(), 1);
    desk.quit();
}

#[test]
fn a_broken_file_locks_both_addresses_until_it_is_fixed() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let mut app = App::ready(&url(&a));
    app.approve(&url(&b));
    let desk = Desk::from(app);
    let (popup, window) = (desk.capture(), desk.settings());
    for broken in [
        r#"{"name":"L","type":"server","address":"{b},"model":"m"}"#,
        r#"{"name":"L","type":"server","address":"{b}","model":"m","api_key":"sk-in-file"}"#,
        r#"{"name":"L","type":"server","address":"{b}","model":"m","sk-in-file":1}"#,
        r#"{"name":"L","type":"server","address":"http://example.com/v1","model":"m"}"#,
    ] {
        let text = broken.replace("{b}", &url(&b));
        fs::write(desk.state.path_of(LOCAL_FILE), text).unwrap();
        desk.tray(IDM_RELOAD);
        let status = shown(window, card::STATUS);
        assert!(!status.contains("sk-in-file"));
        go_on(popup);
        press(popup, SUBMIT);
        assert_eq!(shown(popup, RESULT), status);
        // 고치던 주소로도 목록을 요청하지 않고, 창에서 덮어쓰지도 않는다.
        write(window, card::ADDRESS, &url(&b));
        press(window, card::LOAD_MODELS);
        assert_eq!(shown(window, card::MESSAGE), status);
        assert_eq!(notice_text(), None);
        let before = desk.file();
        apply(window, &url(&a), MODEL);
        assert_eq!(desk.file(), before);
    }
    settle();
    assert_eq!((a.connections(), b.connections()), (0, 0));
    desk.edit_local(&url(&b), MODEL);
    desk.tray(IDM_RELOAD);
    go_on(popup);
    assert_eq!(send(popup, ""), "B");
    assert_eq!((a.connections(), b.connections()), (0, 1));
    desk.quit();
}

/// 주소를 적용한 뒤 키 참조를 지우지 못해도, 다시 시작해도 B로 A의 키가 가지 않는다.
#[test]
fn a_key_that_could_not_be_detached_stays_with_its_address() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let mut app = App::ready(&url(&a));
    app.approve(&url(&b));
    let desk = Desk::from(app);
    let window = desk.settings();
    write(window, card::KEY, FAKE_KEY);
    press(window, card::SAVE_KEY);
    let popup = desk.capture();
    assert_eq!(send(popup, ""), "A");
    let bearer = format!("Bearer {FAKE_KEY}");
    assert_eq!(a.requests()[0].header("authorization"), [bearer.as_str()]);

    let locked = hold(&desk, "settings.json");
    assert_eq!(apply(window, &url(&b), MODEL), ko(AppError::KeyNotDetached));
    drop(locked);
    go_on(popup);
    press(popup, SUBMIT);
    assert_eq!(shown(popup, RESULT), ko(AppError::KeyUnusable));
    let desk = desk.restart();
    let (popup, window) = (desk.capture(), desk.settings());
    press(popup, SUBMIT);
    assert_eq!(shown(popup, RESULT), ko(AppError::KeyUnusable));
    press(window, card::LOAD_MODELS);
    pump_until("거절", || enabled(window, card::LOAD_MODELS));
    assert_eq!(b.connections(), 0);
    press(window, card::DELETE_KEY);
    go_on(popup);
    assert_eq!(send(popup, ""), "B");
    assert!(b.requests()[0].header("authorization").is_empty());

    // 정상적으로 바꾸면 이전 키는 저장소에서도 사라진다.
    write(window, card::KEY, FAKE_KEY);
    press(window, card::SAVE_KEY);
    apply(window, &format!("{}/other/v1", url(&b)), MODEL);
    assert_eq!(shown(window, card::KEY_STATE), "저장된 키 없음");
    assert!(desk.saved().key_refs.is_empty());
    go_on(popup);
    let same_origin = send(popup, "");
    assert_eq!(same_origin, "B");
    let last = b.requests().pop().unwrap();
    assert!(last
        .first_line()
        .starts_with("POST /other/v1/chat/completions"));
    assert!(last.header("authorization").is_empty());
    desk.quit();
}

/// 목록은 단추를 누를 때만 한 번 요청하고, 고르기 전에는 입력한 값을 바꾸지 않는다.
#[test]
fn models_are_requested_only_by_the_button() {
    let server = Server::start(|_, stream| {
        let list = r#"{"data":[{"id":"vendor/b"},{"id":""},{"id":"a"},{"id":"vendor/b"}]}"#;
        reply(stream, "200 OK", "", list);
    });
    let desk = Desk::ready(&format!("{}/pre/v1", url(&server)));
    let window = desk.settings();
    // 모델이 비어 있어도 목록은 부를 수 있다.
    apply(window, &format!("{}/pre/v1", url(&server)), "");
    write(window, card::MODEL, "직접 입력");
    desk.tray(IDM_RELOAD);
    choose(window, card::PROVIDER, 0);
    settle();
    assert_eq!(server.connections(), 0);
    let loaded = load(window);
    assert_eq!(
        loaded,
        "모델 2개를 불러왔습니다. 목록에서 고르거나 직접 입력하세요."
    );
    let requests = server.requests();
    assert_eq!((server.connections(), requests.len()), (1, 1));
    assert_eq!(requests[0].first_line(), "GET /pre/v1/models HTTP/1.1");
    assert!(requests[0].header("authorization").is_empty());
    let mut listed = dropdown(window, card::MODEL_LIST);
    listed.sort();
    assert_eq!(listed, ["a", "vendor/b"]);
    assert_eq!(shown(window, card::MODEL), "직접 입력");
    let at = dropdown(window, card::MODEL_LIST)
        .iter()
        .position(|m| m == "vendor/b");
    choose(window, card::MODEL_LIST, at.unwrap());
    assert_eq!(shown(window, card::MODEL), "vendor/b");
    assert!(!desk.file().contains("vendor/b"));

    // 아직 저장하지 않은 키로도 확인할 수 있고, 저장되지는 않는다.
    write(window, card::KEY, FAKE_KEY);
    assert!(dropdown(window, card::MODEL_LIST).is_empty());
    load(window);
    let bearer = format!("Bearer {FAKE_KEY}");
    assert_eq!(
        server.requests()[1].header("authorization"),
        [bearer.as_str()]
    );
    assert!(desk.saved().key_refs.is_empty());
    desk.quit();
}

#[test]
fn a_failed_list_keeps_direct_input_usable() {
    let hit = Server::start(|_, stream| reply(stream, "200 OK", "", "{}"));
    let elsewhere = format!("Location: {}/v1/models\r\n", url(&hit));
    let cases = [
        ("404 Not Found", String::new(), ""),
        ("401 Unauthorized", String::new(), "sk-secret-echo"),
        ("403 Forbidden", String::new(), ""),
        ("307 Temporary Redirect", elsewhere, ""),
        ("200 OK", String::new(), r#"{"data":[]}"#),
        ("200 OK", String::new(), r#"{"data":"#),
        ("200 OK", String::new(), r#"{"data":[{"id":7}]}"#),
    ];
    for (status, headers, body) in cases {
        let server = Server::start(move |request, stream| {
            if request.first_line().starts_with("GET") {
                return reply(stream, status, &headers, body);
            }
            stream_head(stream);
            chunk(stream, &format!("{}{}{DONE}", text("답"), finish("stop")));
            end_chunks(stream);
        });
        let desk = Desk::ready(&url(&server));
        let window = desk.settings();
        write(window, card::MODEL, "직접 적은 모델");
        let failed = load(window);
        assert!(
            !failed.is_empty() && !failed.contains("불러왔습니다"),
            "{status}: {failed}"
        );
        assert!(!failed.contains("sk-secret-echo"));
        assert_eq!(server.requests().len(), 1);
        assert_eq!(shown(window, card::MODEL), "직접 적은 모델");
        assert!(!enabled(window, card::MODEL_LIST));
        press(window, card::APPLY);
        assert_eq!(send(desk.capture(), ""), "답", "{status}");
        desk.quit();
    }
    assert_eq!(hit.connections(), 0);
}

#[test]
fn a_late_list_is_dropped_when_the_address_or_key_changes() {
    let hold = Arc::new(Mutex::new(()));
    let wait = hold.clone();
    let server = Server::start(move |_, stream| {
        drop(wait.lock());
        reply(stream, "200 OK", "", r#"{"data":[{"id":"늦은 모델"}]}"#);
    });
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    let changes: [&dyn Fn(); 4] = [
        &|| write(window, card::ADDRESS, "http://127.0.0.1:9"),
        &|| write(window, card::KEY, "sk-other"),
        &|| press(window, card::REVOKE),
        &|| {
            desk.edit_local("http://127.0.0.1:9", MODEL);
            desk.tray(IDM_RELOAD);
        },
    ];
    for (at, change) in changes.iter().enumerate() {
        let held = hold.lock().unwrap();
        press(window, card::LOAD_MODELS);
        // 요청 중에는 겹쳐 누를 수 없다.
        press(window, card::LOAD_MODELS);
        pump_until("요청", || server.requests().len() == at + 1);
        change();
        assert!(enabled(window, card::LOAD_MODELS));
        drop(held);
        std::thread::sleep(Duration::from_millis(400));
        settle();
        assert!(dropdown(window, card::MODEL_LIST).is_empty(), "{at}");
        assert_eq!(server.requests().len(), at + 1);
        write(window, card::KEY, "");
        write(window, card::ADDRESS, &url(&server));
        if at == 2 {
            press(window, card::LOAD_MODELS);
            answer(true);
            pump_until("목록", || enabled(window, card::LOAD_MODELS));
            return check_unusable_addresses(&desk, window);
        }
    }
}

/// 원격 HTTP와 잘못된 주소에는 동의도 묻지 않고 아무것도 보내지 않는다.
fn check_unusable_addresses(desk: &Desk, window: windows::Win32::Foundation::HWND) {
    let before = desk.file();
    for address in ["http://example.com/v1", "ftp://127.0.0.1", "주소", ""] {
        write(window, card::ADDRESS, address);
        press(window, card::LOAD_MODELS);
        assert!(enabled(window, card::LOAD_MODELS));
        assert_eq!(notice_text(), None, "{address}");
        assert!(!shown(window, card::MESSAGE).is_empty());
        if !address.is_empty() {
            press(window, card::APPLY);
            assert_eq!(desk.file(), before);
        }
    }
    desk.quit();
}

/// 새 서버는 한 번만 확인한다. 모델 변경과 재시작은 다시 묻지 않는다.
#[test]
fn a_server_is_confirmed_once_until_something_important_changes() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let mut app = App::fresh();
    app.settings.notice_version = Some(NOTICE_VERSION);
    app.settings.connection = Some(LOCAL.into());
    let desk = Desk::from(app);
    let window = desk.settings();
    apply(window, &url(&a), "모델-1");
    press(window, card::LOAD_MODELS);
    let asked = notice_text().unwrap();
    assert!(asked.contains(&format!("{}/v1", url(&a))), "{asked}");
    assert!(asked.contains("모델 목록") && asked.contains("이 PC의 서버"));
    settle();
    assert_eq!(a.connections(), 0);
    answer(false);
    assert_eq!(shown(window, card::MESSAGE), ko(AppError::NotApproved));
    assert_eq!(
        (a.connections(), desk.saved().approved_destinations.len()),
        (0, 0)
    );
    assert!(desk.file().contains("모델-1"));

    press(window, card::LOAD_MODELS);
    answer(true);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
    assert_eq!(a.requests().len(), 1);
    let popup = desk.capture();
    assert_eq!(send(popup, ""), "A");
    // 모델이 바뀌면 대화는 새로 시작하지만 동의는 다시 묻지 않는다.
    apply(window, &url(&a), "모델-2");
    assert!(!enabled(popup, SUBMIT));
    press(popup, SUBMIT);
    go_on(popup);
    settle();
    assert_eq!((notice_text(), a.requests().len()), (None, 2));
    assert_eq!(send(popup, ""), "A");
    let desk = desk.restart();
    let window = desk.settings();
    let popup = desk.capture();
    assert_eq!(send(popup, ""), "A");
    apply(window, &format!("{}/other/v1", url(&a)), "모델-2");
    go_on(popup);
    assert_eq!(send(popup, ""), "A");
    assert_eq!(a.requests().len(), 5);

    // 포트가 다르면 다른 서버다.
    apply(window, &url(&b), "모델-1");
    go_on(popup);
    assert!(notice_text().unwrap().contains(&url(&b)));
    answer(false);
    assert_eq!(shown(popup, RESULT), ko(AppError::NotApproved));
    assert!(desk.file().contains(&url(&b)));
    // 이미 동의한 곳으로 돌아오면 묻지 않는다.
    apply(window, &url(&a), "모델-1");
    go_on(popup);
    assert_eq!(send(popup, ""), "A");

    // 철회하면 다시 묻는다.
    press(window, card::REVOKE);
    assert!(desk.saved().approved_destinations.is_empty());
    press(popup, SUBMIT);
    assert!(notice_text().is_some());
    answer(true);
    pump_until("답", || enabled(popup, SUBMIT));
    assert_eq!(shown(popup, RESULT).matches("] A").count(), 2);

    // 고지 내용이 바뀌면 예전 동의는 쓰지 않는다.
    desk.quit();
    let mut settings = desk.saved();
    settings.approved_destinations[0].notice_version = NOTICE_VERSION - 1;
    settings.save(&desk.state).unwrap();
    let desk = desk_again(desk);
    let popup = desk.capture();
    press(popup, SUBMIT);
    assert!(notice_text().is_some());
    answer(false);
    assert_eq!((a.requests().len(), b.connections()), (7, 0));
    desk.quit();
}

fn desk_again(desk: Desk) -> Desk {
    let Desk { folder, state, .. } = desk;
    release(state);
    Desk::open(folder)
}

/// 동의 창이 떠 있는 동안 대상이 바뀌면 보인 곳에도 바뀐 곳에도 보내지 않는다.
#[test]
fn consent_covers_only_the_server_it_named() {
    let (a, b) = (chat_server("A"), chat_server("B"));
    let desk = Desk::unapproved(&url(&a));
    let popup = desk.capture();
    write(popup, QUESTION, "질문");
    press(popup, SUBMIT);
    desk.edit_local(&url(&b), MODEL);
    desk.tray(IDM_RELOAD);
    answer(true);
    settle();
    assert_eq!((a.connections(), b.connections()), (0, 0));
    assert_eq!(notice_text(), None);
    assert_eq!(shown(popup, QUESTION), "질문");
    // 바뀐 곳은 확인한 뒤에 다시 묻는다. 여기서 동의해도 보내지는 않는다.
    go_on(popup);
    assert!(notice_text().unwrap().contains(&url(&b)));
    answer(true);
    settle();
    assert_eq!((a.connections(), b.connections()), (0, 0));
    assert_eq!(shown(popup, QUESTION), "질문");
    press(desk.settings(), card::REVOKE);

    // 저장하지 못한 동의로는 보내지 않는다.
    let locked = hold(&desk, "settings.json");
    press(popup, SUBMIT);
    answer(true);
    settle();
    assert_eq!(b.connections(), 0);
    drop(locked);
    // 동의 창을 띄운 채 팝업이나 앱을 닫아도 보내지 않는다.
    press(popup, SUBMIT);
    let _ = unsafe { DestroyWindow(popup) };
    pump();
    assert_eq!(notice_text(), None);
    let popup = desk.capture();
    press(popup, SUBMIT);
    desk.quit();
    assert_eq!(notice_text(), None);
    assert_eq!((a.connections(), b.connections()), (0, 0));
}

/// 철회를 저장하지 못해도 이번 실행에서는 바로 멈춘다.
#[test]
fn a_revocation_works_even_when_it_cannot_be_saved() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let (popup, window) = (desk.capture(), desk.settings());
    let locked = hold(&desk, "settings.json");
    press(window, card::REVOKE);
    assert_eq!(shown(window, card::MESSAGE), ko(AppError::RevokeNotSaved));
    press(popup, SUBMIT);
    assert!(notice_text().is_some());
    answer(false);
    drop(locked);
    assert_eq!(server.connections(), 0);
    desk.quit();
}

#[test]
fn a_remote_server_is_not_called_local() {
    let remote = normalize_endpoint("https://api.example.com/v1").unwrap();
    for lang in [UiLang::Ko, UiLang::En, UiLang::Ja, UiLang::Zh] {
        let s = ui_strings(lang);
        let asked = consent_text(&Place::Server(remote.clone()), s.consent_send, lang);
        assert!(asked.contains("https://api.example.com"));
        assert!(!asked.contains(s.consent_local));
    }
}

/// 다 쓴 새 파일로 바꿔 놓는 편집기. 저장 중인 앱이 원본을 쥐고 있어도 된다.
fn swap_in(path: &std::path::Path, text: &str) {
    let draft = path.with_file_name("editor.tmp");
    fs::write(&draft, text).unwrap();
    fs::rename(draft, path).unwrap();
}

/// 저장하는 바로 그 순간 편집기가 끼어들어도 편집한 내용은 남고, 화면이 그 사실을 알린다.
#[test]
fn an_edit_during_the_save_survives_and_is_reported() {
    let desk = Desk::ready("http://127.0.0.1:9");
    let window = desk.settings();
    let kept = || {
        let entries = fs::read_dir(desk.state.path_of("connections")).unwrap();
        let entries = entries.map(|e| e.unwrap().path());
        let named = |p: &PathBuf| p.to_string_lossy().contains(".whathis-kept");
        let mut texts = Vec::new();
        for path in entries.filter(named) {
            texts.push(fs::read_to_string(&path).unwrap());
            fs::remove_file(path).unwrap();
        }
        texts
    };
    let reload = || {
        desk.edit_local("http://127.0.0.1:9", MODEL);
        desk.tray(IDM_RELOAD);
    };
    // 확인하고 나면 같은 파일에 덧쓰는 편집기는 막힌다.
    AFTER_CHECK.set(Some(Box::new(|path| {
        assert!(fs::write(path, "덧쓰기").is_err());
    })));
    let done = apply(window, "http://127.0.0.1:9", "내 값");
    assert_eq!(done, ui_strings(UiLang::Ko).address_applied);
    assert!(desk.file().contains("내 값") && kept().is_empty());

    // 교체 직전에 바뀌면 편집본을 제자리에 되돌린다.
    let edited = server_file("http://127.0.0.1:8/v1", "편집기");
    let theirs = edited.clone();
    AFTER_CHECK.set(Some(Box::new(move |path| swap_in(path, &theirs))));
    let first = apply(window, "http://127.0.0.1:9", "내 값 2");
    assert_eq!(desk.file(), edited);
    assert!(kept().is_empty());
    assert!(first.contains("다른 프로그램이"), "{first}");
    assert_eq!(shown(window, card::STATUS), first);

    // 되돌리는 사이에 또 바뀌면 둘 다 남기고 어디에 있는지 알린다.
    reload();
    AFTER_CHECK.set(Some(Box::new(|path| swap_in(path, "첫 편집"))));
    AFTER_SWAP.set(Some(Box::new(|path| swap_in(path, "둘째 편집"))));
    let second = apply(window, "http://127.0.0.1:9", "내 값 3");
    assert!(second.contains(".whathis-kept"), "{second}");
    let mut both = kept();
    both.push(desk.file());
    both.sort();
    assert_eq!(both, ["둘째 편집", "첫 편집"]);

    // 되돌리지 못하면 편집본은 따로 남는다.
    reload();
    let holder = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = holder.clone();
    AFTER_CHECK.set(Some(Box::new(|path| swap_in(path, "편집"))));
    AFTER_SWAP.set(Some(Box::new(move |path| {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = fs::OpenOptions::new();
        *slot.borrow_mut() = Some(options.read(true).share_mode(0).open(path).unwrap());
    })));
    let third = apply(window, "http://127.0.0.1:9", "내 값 4");
    assert!(third.contains(".whathis-kept"), "{third}");
    holder.take();
    assert_eq!(kept(), ["편집"]);
    desk.quit();
}

/// 저장한 키는 적용된 주소의 것이다. 아직 적용하지 않은 주소의 목록은 키 없이 부른다.
#[test]
fn a_draft_address_is_listed_without_the_saved_key() {
    let (saved, draft) = (chat_server("답"), chat_server("답"));
    let desk = Desk::ready(&url(&saved));
    let window = desk.settings();
    write(window, card::KEY, FAKE_KEY);
    press(window, card::SAVE_KEY);
    write(window, card::ADDRESS, &url(&draft));
    press(window, card::LOAD_MODELS);
    answer(true);
    pump_until("목록", || enabled(window, card::LOAD_MODELS));
    assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
    assert!(draft.requests()[0].header("authorization").is_empty());
    assert_eq!(saved.connections(), 0);
    desk.quit();
}

/// 묻는 동안 연결이 바뀌면 그 답은 동의로 남지 않고, 바뀐 곳으로 이어지지도 않는다.
#[test]
fn an_answer_is_dropped_when_the_connection_changes_while_asking() {
    let (asked, other) = (chat_server("답"), chat_server("답"));
    let from_popup = |desk: &Desk| press(desk.capture(), SUBMIT);
    let from_settings = |desk: &Desk| press(desk.settings(), card::LOAD_MODELS);
    for (ask, keeps) in [
        (&from_popup as &dyn Fn(&Desk), false),
        (&from_settings, true),
    ] {
        let mut app = App::ready(&url(&other));
        app.use_address(&url(&asked), MODEL);
        let desk = Desk::from(app);
        ask(&desk);
        assert!(notice_text().unwrap().contains(&url(&asked)));
        desk.edit_local(&url(&other), MODEL);
        desk.tray(IDM_RELOAD);
        answer(true);
        settle();
        assert_eq!(notice_text(), None);
        assert_eq!((asked.connections(), other.connections()), (0, 0));
        // 설정 창에서 한 동의는 물은 서버의 것으로 남는다.
        let approved = desk.saved().approved_destinations;
        let kept = approved
            .iter()
            .any(|a| a.origin_or_registration_ref == url(&asked));
        assert_eq!(kept, keeps);
        desk.quit();
    }
}
