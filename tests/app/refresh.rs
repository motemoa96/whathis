//! 모델 목록의 날짜별 갱신: UTC 날짜 경계, 꺼져 있던 뒤와 절전 뒤, 실패, 직접 갱신, 외부 전송 표시

use crate::app::{start_refreshing, TEST_NOW};
use crate::connection_ui as card;
use crate::desk::*;
use crate::fake_cli::*;
use crate::foundation::compat::ModelList;
use crate::foundation::error::AppError;
use crate::foundation::models;
use crate::i18n::ui_strings;
use crate::removal::{hold_readable, remove, save_key};
use crate::screens::*;
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::tray::*;
use crate::*;
use std::sync::Mutex;
use windows::Win32::UI::WindowsAndMessaging::*;

const DAY: u64 = 24 * 60 * 60;
/// 어느 날의 UTC 00:00:00
const MIDNIGHT: u64 = 20_900 * DAY;
const NEW_DAY: usize = 102;
const AWAKE: usize = 103;

fn on(desk: &Desk) {
    unsafe { start_refreshing(desk.controller) };
}

/// 자정 알림. 실제로는 Windows가 그 시각에 보낸다.
fn tick(desk: &Desk, now: u64) {
    TEST_NOW.set(now);
    desk.send(WM_TIMER, NEW_DAY);
    settle();
}

/// 목록의 내용을 바꿀 수 있는 서버. `Err`이면 500으로 답한다.
fn list_server(first: &[&str]) -> (Server, Arc<Mutex<Option<Vec<String>>>>) {
    let ids = |ids: &[&str]| Some(ids.iter().map(|id| id.to_string()).collect::<Vec<_>>());
    let list = Arc::new(Mutex::new(ids(first)));
    let now = list.clone();
    let server = Server::start(move |_, stream| match &*now.lock().unwrap() {
        Some(ids) => {
            let data: Vec<_> = ids.iter().map(|id| json!({ "id": id })).collect();
            reply(stream, "200 OK", "", &json!({ "data": data }).to_string())
        }
        None => reply(stream, "500 Internal Server Error", "", ""),
    });
    (server, list)
}

/// 이 연결의 목록을 파일에 적었는지
fn listed(desk: &Desk, id: &str) -> bool {
    let bytes = fs::read(desk.state.path_of("models.json")).unwrap_or_default();
    let all: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    all[id]["ids"].as_array().is_some_and(|ids| !ids.is_empty())
}

#[test]
fn the_wait_ends_exactly_at_utc_midnight() {
    for (now, wait) in [(0, DAY), (1, DAY - 1), (DAY - 1, 1), (MIDNIGHT, DAY)] {
        assert_eq!(models::until_next_day(MIDNIGHT + now).as_secs(), wait);
        assert_eq!(models::day_of(MIDNIGHT + now), 20_900 + now / DAY);
    }
    // 한국 시간으로는 오전 9시다. 이 PC의 시간대는 쓰지 않는다.
    let seoul_midnight = MIDNIGHT + 15 * 60 * 60;
    assert_eq!(
        models::day_of(seoul_midnight - 1),
        models::day_of(seoul_midnight)
    );
}

/// 목록을 받는 동안 연결을 지우면 늦게 온 목록이 되살아나지 않는다. 손상된 목록 파일은 새로 쓴다.
#[test]
fn a_late_list_does_not_come_back_after_it_was_forgotten() {
    let app = App::fresh();
    let read = || fs::read_to_string(app.state.path_of("models.json")).unwrap();
    let store = |cancelled: bool| {
        let list = ModelList {
            ids: vec!["m".into()],
            ..ModelList::default()
        };
        models::store(&app.state, "a", "곳", &list, MIDNIGHT, &cancelled.into()).unwrap()
    };
    store(false);
    assert!(read().contains("곳"));
    models::forget(&app.state, "a").unwrap();
    store(true);
    assert_eq!(read(), "{}");
    fs::write(app.state.path_of("models.json"), "깨진 목록").unwrap();
    models::forget(&app.state, "a").unwrap();
    assert_eq!(read(), "{}");
}

/// 날짜가 같으면 다시 묻지 않고, 바뀌면 한 번만 묻는다. 화면과 질문은 보내지 않는다.
#[test]
fn lists_are_refreshed_once_when_the_utc_day_changes() {
    let (server, _) = list_server(&[MODEL, "둘째"]);
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    TEST_NOW.set(MIDNIGHT - 2);
    settle();
    assert_eq!(server.connections(), 0);
    on(&desk);
    arrived(&server, 1);
    pump_until("목록", || dropdown(window, card::MODEL_LIST).len() == 2);
    assert_eq!(dropdown(window, card::MODEL_LIST), [MODEL, "둘째"]);
    // 1초 앞은 아직 어제, 00:00:00은 오늘이다.
    for (now, total) in [
        (MIDNIGHT - 1, 1),
        (MIDNIGHT, 2),
        (MIDNIGHT + 1, 2),
        (MIDNIGHT + DAY - 1, 2),
        (MIDNIGHT + DAY, 3),
    ] {
        tick(&desk, now);
        arrived(&server, total);
    }
    for request in server.requests() {
        assert_eq!(request.first_line(), "GET /v1/models HTTP/1.1");
        assert!(request.body.is_empty());
    }
    assert_eq!(screens_taken(), 0);

    // 켜고 끄기를 되풀이해도 그날은 다시 묻지 않는다. 여러 날 꺼져 있었으면 켤 때 한 번만 묻는다.
    let mut desk = desk;
    for (now, total) in [
        (MIDNIGHT + DAY + 5, 3),
        (MIDNIGHT + 2 * DAY - 1, 3),
        (MIDNIGHT + 9 * DAY, 4),
        (MIDNIGHT + 9 * DAY + 1, 4),
    ] {
        TEST_NOW.set(now);
        desk = desk.restart();
        on(&desk);
        settle();
        arrived(&server, total);
    }
    // 절전에서 깨면 잠시 뒤 날짜를 확인한다. 시계를 고쳤을 때도 확인한다.
    TEST_NOW.set(MIDNIGHT + 10 * DAY);
    desk.send(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize);
    settle();
    arrived(&server, 4);
    unsafe { KillTimer(desk.controller, AWAKE) }.expect("깨어난 뒤의 알림을 걸어 두어야 한다");
    desk.send(WM_TIMER, AWAKE);
    settle();
    arrived(&server, 5);
    TEST_NOW.set(MIDNIGHT + 11 * DAY);
    desk.send(WM_TIMECHANGE, 0);
    settle();
    arrived(&server, 6);
    desk.quit();
}

/// 실패하면 이전 목록을 그대로 두고 그날은 다시 하지 않는다. 직접 갱신은 언제든 된다.
#[test]
fn a_failed_refresh_keeps_the_old_list_and_waits_for_the_next_day() {
    let (server, list) = list_server(&[MODEL, "둘째"]);
    let desk = Desk::ready(&url(&server));
    TEST_NOW.set(MIDNIGHT);
    on(&desk);
    let window = desk.settings();
    pump_until("목록", || dropdown(window, card::MODEL_LIST).len() == 2);
    *list.lock().unwrap() = None;
    tick(&desk, MIDNIGHT + DAY);
    arrived(&server, 2);
    let desk = desk.restart();
    on(&desk);
    tick(&desk, MIDNIGHT + DAY + 60);
    desk.tray(IDM_RELOAD);
    messages();
    settle();
    arrived(&server, 2);
    let window = desk.settings();
    assert_eq!(dropdown(window, card::MODEL_LIST), [MODEL, "둘째"]);
    let before = shown(window, card::LIST_STATE);

    // 직접 갱신도 실패하면 까닭을 보이고 목록은 남긴다.
    let refresh = || {
        press(window, card::LOAD_MODELS);
        pump_until("목록", || enabled(window, card::LOAD_MODELS));
        settle();
        shown(window, card::MESSAGE)
    };
    assert_eq!(refresh(), AppError::NoModelList.text(UiLang::Ko));
    assert_eq!(dropdown(window, card::MODEL_LIST), [MODEL, "둘째"]);
    assert_eq!(shown(window, card::LIST_STATE), before);

    // 고른 모델이 새 목록에 없으면 바꾸지 않고 알린다.
    *list.lock().unwrap() = Some(vec!["새 모델".into()]);
    TEST_NOW.set(MIDNIGHT + DAY + 3600);
    refresh();
    assert_eq!(dropdown(window, card::MODEL_LIST), ["새 모델"]);
    assert_eq!(shown(window, card::MODEL), MODEL);
    let state = shown(window, card::LIST_STATE);
    let unlisted = ui_strings(UiLang::Ko).model_unlisted;
    assert!(
        state.contains(unlisted) && !state.starts_with(&before),
        "{state}"
    );
    assert_eq!(desk.file(), server_file(&url(&server), MODEL));
    arrived(&server, 4);

    // 직접 갱신한 날에는 자동으로 다시 하지 않는다.
    tick(&desk, MIDNIGHT + 2 * DAY - 1);
    arrived(&server, 4);
    tick(&desk, MIDNIGHT + 2 * DAY);
    arrived(&server, 5);
    desk.quit();
}

/// 오늘 시도했다고 적지 못하면 자동으로는 묻지 않는다. 묻고 나서 앱을 다시 켜면 하루에 두 번 묻게 된다.
#[test]
fn a_refresh_that_cannot_be_recorded_is_not_sent() {
    let (server, _) = list_server(&[MODEL]);
    let desk = Desk::ready(&url(&server));
    fs::write(desk.state.path_of("models.json"), "{}").unwrap();
    TEST_NOW.set(MIDNIGHT);
    let held = hold_readable(&desk.state, "models.json");
    on(&desk);
    settle();
    let desk = desk.restart();
    on(&desk);
    settle();
    println!("관찰 적지 못한 날의 요청 {}", server.requests().len());
    assert_eq!(server.requests().len(), 0);
    drop(held);
    tick(&desk, MIDNIGHT + DAY);
    arrived(&server, 1);
    desk.quit();
}

/// 연결 파일을 지우지 못해 삭제가 멈춘 연결은 그날 스스로 목록을 다시 받지 않는다. 앱을 다시 켜도 같고, 다른
/// 연결은 계속 받는다. 직접 누르거나 날짜가 바뀌면 받는다.
#[test]
fn a_connection_whose_removal_stopped_is_not_refreshed_that_day() {
    let mut wrong = Vec::new();
    for (command, key) in [(false, true), (false, false), (true, false)] {
        for (reopened, by_hand) in [(false, false), (false, true), (true, false), (true, true)] {
            let (a, _) = list_server(&[MODEL, "둘째"]);
            let (b, _) = list_server(&["b"]);
            let (mut app, log) = fake_app("pieces", |_| {});
            let id = if command { FAKE } else { LOCAL };
            if command {
                app.reload();
                let entry = app.connections.as_ref().unwrap().get(FAKE).unwrap();
                let program = entry.last_good().unwrap().command().unwrap().clone();
                app.settings.approve_command(&program);
            } else {
                fs::remove_file(app.state.path_of("connections\\fake.json")).unwrap();
                app.write_local(&server_file(&url(&a), MODEL));
                app.approve(&url(&a));
            }
            app.settings.connection = Some(id.into());
            let other = app.state.path_of("connections\\other.json");
            fs::write(other, server_file(&url(&b), "b")).unwrap();
            app.approve(&url(&b));
            let asked = || match command {
                true => log.runs("models").len(),
                false => a.requests().len(),
            };

            let mut desk = Desk::from(app);
            if key {
                save_key(desk.settings(), FAKE_KEY);
            }
            TEST_NOW.set(MIDNIGHT);
            on(&desk);
            // 목록을 적기 전에 앱을 다시 켜면 늦게 적은 목록이 아래에서 고친 파일을 덮는다.
            pump_until("첫 목록", || {
                let saved = |id: &str| listed(&desk, id);
                (asked(), b.requests().len()) == (1, 1) && saved(id) && saved("other")
            });
            settle();
            if reopened {
                desk = desk.restart();
                on(&desk);
            }
            let window = desk.settings();
            let held = hold_readable(&desk.state, &format!("connections\\{id}.json"));
            let message = remove(window);
            assert!(message.contains("모델 목록은 지웠지만"), "{message}");
            settle();
            let after = (asked(), dropdown(window, card::MODEL_LIST).len());
            drop(held);

            // 다시 켜도 그날은 쉰다. 다른 연결은 받을 때가 됐으면 받는다.
            let path = desk.state.path_of("models.json");
            let mut all: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            all.as_object_mut().unwrap().remove("other");
            fs::write(&path, all.to_string()).unwrap();
            let desk = desk.restart();
            on(&desk);
            pump_until("다른 연결", || b.requests().len() == 2);
            settle();
            let window = desk.settings();
            let reopen = (asked(), dropdown(window, card::MODEL_LIST).len());
            let mut seen = vec![after, reopen];
            let mut expected = vec![(1, 0), (1, 0)];
            let mut said = String::new();
            if by_hand {
                press(window, card::LOAD_MODELS);
                pump_until("목록", || enabled(window, card::LOAD_MODELS));
                settle();
                seen.push((asked(), dropdown(window, card::MODEL_LIST).len()));
                expected.push((2, 2));
                said = shown(window, card::MESSAGE);
            }
            tick(&desk, MIDNIGHT + DAY - 1);
            seen.push((asked(), b.requests().len()));
            expected.push((1 + usize::from(by_hand), 2));
            tick(&desk, MIDNIGHT + DAY);
            let next = 2 + usize::from(by_hand);
            pump_until("다음 날", || asked() >= next && b.requests().len() >= 3);
            settle();
            seen.push((asked(), b.requests().len()));
            expected.push((next, 3));

            // 다시 누르면 끝까지 지우고 표시도 남지 않는다.
            assert_eq!(remove(window), ui_strings(UiLang::Ko).removed);
            settle();
            let all = fs::read_to_string(&path).unwrap();
            let clean = !all.contains(&format!("\"{id}\""));
            println!("관찰 명령 {command} 키 {key} 다시 켬 {reopened} 직접 {by_hand}: {seen:?} {said:?} 정리 {clean}");
            if seen != expected || !clean {
                let case = (command, key, reopened, by_hand);
                wrong.push((case, seen, expected, said, clean));
            }
            desk.quit();
        }
    }
    assert!(wrong.is_empty(), "{}개 {wrong:#?}", wrong.len());
}

/// 삭제하는 사이 앱이 꺼져 표시만 남은 경우. 연결이 있으면 그날 쉬고, 연결이 없는 표시는 켤 때 지운다.
#[test]
fn a_mark_without_its_connection_is_dropped() {
    let (server, _) = list_server(&[MODEL]);
    let desk = Desk::ready(&url(&server));
    let path = desk.state.path_of("models.json");
    let day = MIDNIGHT / DAY;
    let marks = json!({ LOCAL: { "tried": day }, "gone": { "tried": day } });
    fs::write(&path, marks.to_string()).unwrap();
    TEST_NOW.set(MIDNIGHT);
    let held = hold_readable(&desk.state, "models.json");
    on(&desk);
    settle();
    drop(held);
    let desk = desk.restart();
    on(&desk);
    settle();
    let left = fs::read_to_string(&path).unwrap();
    println!("관찰 요청 {}, 남은 것 {left}", server.requests().len());
    assert_eq!(server.requests().len(), 0);
    assert!(left.contains(LOCAL) && !left.contains("gone"), "{left}");
    tick(&desk, MIDNIGHT + DAY);
    arrived(&server, 1);
    desk.quit();
}

/// 자동 갱신은 동의한 연결만 한다. 고르지 않은 연결도 동의했으면 하나씩 차례로 한다.
#[test]
fn only_approved_connections_are_refreshed() {
    let (a, _) = list_server(&["a"]);
    let (b, _) = list_server(&["b"]);
    let (app, log) = fake_app("pieces", |_| {});
    let mut app = app;
    app.write_local(&server_file(&url(&a), "a"));
    let second = app.state.path_of("connections\\second.json");
    fs::write(&second, server_file(&url(&b), "b")).unwrap();
    app.approve(&url(&a));
    let desk = Desk::from(app);
    TEST_NOW.set(MIDNIGHT);
    on(&desk);
    pump_until("첫 목록", || a.connections() == 1);
    settle();
    assert_eq!((a.connections(), b.connections(), log.count()), (1, 0, 0));

    // 명령 연결은 내용에 동의한 뒤에만 목록 명령을 실행한다.
    let window = desk.settings();
    press(window, card::TEST);
    answer(true);
    pump_until("목록", || {
        log.runs("models").len() == 1 && enabled(window, card::TEST)
    });
    tick(&desk, MIDNIGHT + DAY);
    pump_until("다음 날", || {
        log.runs("models").len() == 2 && a.connections() == 2
    });
    assert_eq!((a.connections(), b.connections()), (2, 0));
    // 내용이 바뀌면 다시 동의할 때까지 실행하지 않는다. 다시 불러오지 않았어도 마찬가지다.
    let mut file = command_file("pieces", &log);
    file["models"]["args"][1] = json!("lines");
    write_file(&desk.state, &file);
    tick(&desk, MIDNIGHT + 2 * DAY);
    arrived(&a, 3);
    assert_eq!((log.runs("models").len(), log.runs("lines").len()), (2, 0));
    // 철회하면 아무 곳에도 묻지 않는다.
    press(window, card::REVOKE);
    let seen = (a.connections(), b.connections(), log.count());
    tick(&desk, MIDNIGHT + 3 * DAY);
    assert_eq!((a.connections(), b.connections(), log.count()), seen);
    desk.quit();
}

/// 이 PC의 Ollama가 다른 곳으로 보내는 모델은 표시하고, 생각 기능을 끄는 항목은 알아듣는 서버에만
/// 보낸다.
#[test]
fn cloud_models_are_marked_and_thinking_is_turned_off_where_it_works() {
    let start = |tags: &'static str, owner: &'static str| {
        Server::start(move |request, stream| {
            let line = request.first_line();
            if line.starts_with("GET /api/tags ") {
                return reply(stream, "200 OK", "", tags);
            }
            if line.starts_with("GET") {
                let mut all = json!([{ "id": "local:4b" }, { "id": "big:cloud" }]);
                if !owner.is_empty() {
                    all[0]["owned_by"] = json!(owner);
                }
                return reply(stream, "200 OK", "", &json!({ "data": all }).to_string());
            }
            stream_head(stream);
            chunk(stream, &format!("{}{}{DONE}", text("답"), finish("stop")));
            end_chunks(stream);
        })
    };
    let ollama = r#"{"models":[
        {"name":"local:4b","digest":"0123"},
        {"name":"big:cloud","digest":"4567","remote_host":"https://ollama.example","remote_model":"big"}]}"#;
    let mark = ui_strings(UiLang::Ko).model_external;
    for (tags, owner, is_ollama, asked) in [
        (ollama, "library", true, true),
        (
            r#"{"models":[{"name":"local:4b","digest":""}]}"#,
            "x",
            false,
            true,
        ),
        ("<html>", "x", false, true),
        (ollama, "", false, false),
    ] {
        let server = start(tags, owner);
        let mut app = App::ready(&url(&server));
        app.use_address(&url(&server), "big:cloud");
        let desk = Desk::from(app);
        let window = desk.settings();
        press(window, card::LOAD_MODELS);
        pump_until("목록", || enabled(window, card::LOAD_MODELS));
        settle();
        let requests = server.requests();
        let tag_requests = requests
            .iter()
            .filter(|r| r.first_line().contains("/api/tags"));
        assert_eq!(tag_requests.count(), usize::from(asked));
        let shown_cloud = match is_ollama {
            true => format!("big:cloud  ·  {mark}"),
            false => "big:cloud".to_string(),
        };
        let list = dropdown(window, card::MODEL_LIST);
        assert_eq!(list, ["local:4b".to_string(), shown_cloud]);
        // 표시는 고르는 이름에 섞이지 않는다.
        choose(window, card::MODEL_LIST, 1);
        assert_eq!(shown(window, card::MODEL), "big:cloud");
        let popup = desk.capture();
        for place in [shown(window, card::STATUS), shown(popup, TARGET)] {
            assert_eq!(place.contains(mark), is_ollama, "{place}");
        }
        assert_eq!(send(popup, "질문"), "답");
        let requests = server.requests();
        let body: serde_json::Value =
            serde_json::from_slice(&requests.last().unwrap().body).unwrap();
        let effort = is_ollama.then_some("none");
        assert_eq!(body["reasoning_effort"].as_str(), effort);
        desk.quit();
    }
}
