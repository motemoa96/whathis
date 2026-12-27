//! 생각 기능을 끄는 항목과 온도: 언제 넣는지, 거절당했을 때 그것만 빼고 다시 보내는지

use crate::desk::*;
use crate::foundation::compat::{ModelList, Options};
use crate::foundation::error::AppError;
use crate::foundation::models::{self, Known};
use crate::foundation::secrets::{CompatKey, SecretStore};
use crate::llm::options_for;
use crate::screens::*;
use crate::server::{chunk, end_chunks, reply, stream_head, Request, Server};
use crate::*;
use serde_json::Value;
use std::net::TcpStream;
use std::sync::{mpsc, Mutex};

const EFFORT: &str = "reasoning_effort";
const TEMPERATURE: &str = "temperature";
const PATH: &str = "POST /v1/chat/completions HTTP/1.1";

fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

fn answer_with(stream: &mut TcpStream, content: &str) {
    stream_head(stream);
    chunk(
        stream,
        &format!("{}{}{DONE}", text(content), finish("stop")),
    );
    end_chunks(stream);
}

/// 항목이 있으면 이 응답으로 거절하고, 없으면 답한다.
fn picky(status: &'static str, said: String) -> Server {
    Server::start(
        move |request, stream| match body(request)[EFFORT].is_null() {
            true => answer_with(stream, "답"),
            false => reply(stream, status, "", &said),
        },
    )
}

/// 이 서버의 목록을 받아 둔 앱. `None`이면 받은 적이 없다.
fn app_with(server: &Server, listed: Option<bool>) -> App {
    let app = App::ready(&url(server));
    if let Some(takes_effort) = listed {
        let source = normalize_endpoint(&url(server)).unwrap().canonical();
        let list = ModelList {
            ids: vec![MODEL.into()],
            takes_effort,
            ..ModelList::default()
        };
        models::store(&app.state, LOCAL, &source, &list, 1, &false.into()).unwrap();
    }
    app
}

/// 목록이 없어도 첫 요청부터 끈다. 그것을 알아보려고 다른 요청을 하지 않는다.
#[test]
fn thinking_is_off_from_the_first_request_without_a_list() {
    for (listed, sent) in [(None, true), (Some(true), true), (Some(false), false)] {
        let server = Server::start(|_, stream| answer_with(stream, "답"));
        let mut app = app_with(&server, listed);
        app.run("");
        app.run("질문");
        assert_eq!(app.answers(), ["답", "답"]);
        let requests = server.requests();
        assert_eq!((server.connections(), requests.len()), (2, 2));
        for request in requests {
            assert_eq!(request.first_line(), PATH);
            let expected = if sent { json!("none") } else { Value::Null };
            assert_eq!(body(&request)[EFFORT], expected, "{listed:?}");
        }
    }
    // 이 PC 밖의 서버에는 알아듣는 것을 확인했을 때만 넣는다.
    assert!(!Known::default().tries_effort(false));
    assert!(Known::default().tries_effort(true));

    // 동의하기 전에는 아무것도 보내지 않는다.
    let server = Server::start(|_, stream| answer_with(stream, "답"));
    let desk = Desk::unapproved(&url(&server));
    let popup = desk.capture();
    press(popup, SUBMIT);
    settle();
    assert_eq!(server.connections(), 0);
    answer(true);
    pump_until("답", || enabled(popup, SUBMIT));
    desk.quit();
    let requests = server.requests();
    assert_eq!(requests[0].first_line(), PATH);
    assert_eq!(body(&requests[0])[EFFORT], "none");
}

/// 항목이나 값을 거절하면 그것만 빼고 같은 주소로 한 번 더 보내 답을 받는다.
#[test]
fn a_refused_setting_is_left_out_once() {
    let openai = |message: &str| json!({ "error": { "message": message } }).to_string();
    let param = json!({ "error": { "message": "no", "param": EFFORT } }).to_string();
    let plain = json!({ "error": "\"m\" does not support thinking" }).to_string();
    let old_vllm = json!({ "object": "error", "message": "('body', 'reasoning_effort')" });
    let fast_api = json!({ "detail": [{ "loc": ["body", EFFORT], "msg": "extra" }] });
    let (bad, unprocessable) = ("400 Bad Request", "422 Unprocessable Entity");
    let cases = [
        (
            bad,
            openai("Unrecognized request argument: Reasoning_Effort"),
        ),
        (
            bad,
            openai("invalid reasoning value: \"none\" (must be \"high\")"),
        ),
        (
            bad,
            openai("think value \"none\" is not supported for this model"),
        ),
        (bad, openai("\"m\" does not support thinking")),
        (bad, plain),
        (bad, param.clone()),
        (unprocessable, param),
        (bad, old_vllm.to_string()),
        (unprocessable, fast_api.to_string()),
        (
            "500 Internal Server Error",
            openai("got an unexpected keyword argument 'reasoning_effort'"),
        ),
    ];
    for (status, said) in cases {
        for listed in [None, Some(true)] {
            let server = picky(status, said.clone());
            let mut app = app_with(&server, listed);
            let endpoint = normalize_endpoint(&url(&server)).unwrap();
            let key = CompatKey::bind(&endpoint, FAKE_KEY).unwrap().unwrap();
            let state = app.state.clone();
            let store = SecretStore::new(&state);
            store.replace_key(&mut app.settings, LOCAL, &key).unwrap();
            app.run("질문");
            assert_eq!(app.answers(), ["답"], "{said}");
            assert!(!app.view().contains("[미완료]"), "{}", app.view());
            let requests = server.requests();
            assert_eq!((server.connections(), requests.len()), (2, 2), "{said}");
            for request in &requests {
                assert_eq!(request.first_line(), PATH);
                assert_eq!(
                    request.header("authorization"),
                    [format!("Bearer {FAKE_KEY}")]
                );
            }
            let mut first = body(&requests[0]);
            assert_eq!(
                first.as_object_mut().unwrap().remove(EFFORT),
                Some(json!("none"))
            );
            assert_eq!(first, body(&requests[1]));
        }
    }
}

/// 다른 오류, 두 번째 거절, 이미 시작한 답에는 다시 보내지 않는다.
#[test]
fn nothing_else_is_sent_again() {
    let named = json!({ "error": { "message": "reasoning_effort", "param": EFFORT } }).to_string();
    let other = json!({ "error": { "message": "context length exceeded" } }).to_string();
    let cases = [
        ("400 Bad Request", other, AppError::BadRequest),
        ("400 Bad Request", String::new(), AppError::BadRequest),
        ("400 Bad Request", "<html>".into(), AppError::BadRequest),
        ("401 Unauthorized", named.clone(), AppError::Unauthorized),
        ("403 Forbidden", named.clone(), AppError::Forbidden),
        ("404 Not Found", named.clone(), AppError::NotFound),
        (
            "429 Too Many Requests",
            named.clone(),
            AppError::RateLimited,
        ),
        ("503 Service Unavailable", named.clone(), AppError::Server),
    ];
    for (status, said, expected) in cases {
        let server = picky(status, said);
        let mut app = app_with(&server, None);
        app.run("질문");
        assert!(
            app.view().contains(&expected.text(UiLang::Ko)),
            "{status} {}",
            app.view()
        );
        assert_eq!(
            (server.connections(), server.requests().len()),
            (1, 1),
            "{status}"
        );
    }

    // 항목을 빼도 거절하면 거기서 끝난다.
    let said = named.clone();
    let server = Server::start(move |_, stream| reply(stream, "400 Bad Request", "", &said));
    let mut app = app_with(&server, None);
    app.run("질문");
    assert!(app.view().contains(&AppError::BadRequest.text(UiLang::Ko)));
    assert_eq!((server.connections(), server.requests().len()), (2, 2));

    // 목록에서 알아듣지 않는다고 안 서버에는 넣지 않았으므로 다시 보낼 까닭도 없다.
    let said = named.clone();
    let server = Server::start(move |_, stream| reply(stream, "400 Bad Request", "", &said));
    let mut app = app_with(&server, Some(false));
    app.run("질문");
    assert_eq!((server.connections(), server.requests().len()), (1, 1));

    // 답이 나오기 시작한 뒤의 오류
    for begun in [true, false] {
        let said = named.clone();
        let server = Server::start(move |_, stream| {
            stream_head(stream);
            if begun {
                chunk(stream, &text("앞부분"));
            }
            chunk(stream, &format!("data: {said}\n\n"));
            end_chunks(stream);
        });
        let mut app = app_with(&server, None);
        app.run("질문");
        assert!(app.answers().is_empty());
        assert_eq!(app.view().contains("앞부분"), begun);
        assert_eq!((server.connections(), server.requests().len()), (1, 1));
    }
}

/// 거절을 기다리는 동안 연결이 바뀌면 이전 주소로도 새 주소로도 다시 보내지 않는다.
#[test]
fn a_changed_connection_stops_the_second_request() {
    changed_while_refusing(EFFORT, "이전");
    changed_while_refusing(TEMPERATURE, "");
}

fn changed_while_refusing(name: &'static str, asked: &str) {
    let (release, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let server = Server::start(move |_, stream| {
        let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
        let said = json!({ "error": { "param": name } }).to_string();
        reply(stream, "400 Bad Request", "", &said);
    });
    let next = chat_server("새 답");
    let mut app = app_with(&server, None);
    app.approve(&url(&next));
    app.submit(asked);
    app.poll_until(|_| server.requests().len() == 1);
    app.use_address(&url(&next), MODEL);
    assert!(!app.conversation.busy());
    release.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    assert!(app.conversation.poll().is_empty());
    assert_eq!((server.connections(), next.connections()), (1, 0));
}

/// 자동 번역에만, 이 PC의 서버에만 온도 0을 넣는다. 다시 번역해도 똑같은 요청을 보낸다.
#[test]
fn only_a_translation_is_steady() {
    for listed in [None, Some(true), Some(false)] {
        let server = Server::start(|_, stream| answer_with(stream, "답"));
        let mut app = app_with(&server, listed);
        for asked in ["", "질문", "  "] {
            app.run(asked);
        }
        let requests = server.requests();
        let sent: Vec<Value> = requests.iter().map(body).collect();
        assert_eq!((server.connections(), sent.len()), (3, 3));
        assert_eq!(sent[0][TEMPERATURE], 0, "{listed:?}");
        assert_eq!(sent[1].get(TEMPERATURE), None, "{listed:?}");
        assert_eq!(sent[0], sent[2], "{listed:?}");
    }
    for (loopback, translating) in [(true, true), (true, false), (false, true), (false, false)] {
        let options = options_for(&Known::default(), loopback, translating);
        let expected = Options {
            no_thinking: loopback,
            steady: loopback && translating,
        };
        assert_eq!(options, expected);
    }
}

/// 이 항목들을 이 응답으로 차례로 거절하고, 남은 것이 없으면 답한다.
fn refusing(cases: Vec<(&'static [&'static str], String)>) -> Server {
    Server::start(move |request, stream| {
        let sent = body(request);
        let has = |name: &&str| sent.get(*name).is_some();
        match cases.iter().find(|(names, _)| names.iter().any(has)) {
            Some((_, said)) => reply(stream, "400 Bad Request", "", said),
            None => answer_with(stream, "답"),
        }
    })
}

/// 번역 요청을 보내 답과, 요청마다 들어 있던 두 항목을 돌려준다. 나머지는 모두 같아야 한다.
fn tries(server: &Server) -> (Vec<String>, Vec<(bool, bool)>) {
    let mut app = app_with(server, None);
    app.run("");
    let mut sent: Vec<Value> = server.requests().iter().map(body).collect();
    assert_eq!(server.connections(), sent.len());
    let had = sent
        .iter_mut()
        .map(|body| {
            let fields = body.as_object_mut().unwrap();
            let effort = fields.remove(EFFORT).is_some();
            (effort, fields.remove(TEMPERATURE).is_some())
        })
        .collect();
    assert!(sent.windows(2).all(|two| two[0] == two[1]));
    let answers = app.answers().into_iter().map(String::from).collect();
    (answers, had)
}

#[test]
fn a_refused_temperature_is_left_out_and_two_refusals_are_the_limit() {
    let message = |text: &str| json!({ "error": { "message": text } }).to_string();
    let param =
        |name: &str, text: &str| json!({ "error": { "message": text, "param": name } }).to_string();
    let loc = |name: &str| json!({ "detail": [{ "loc": ["body", name], "msg": "extra" }] });

    // 온도만 거절하면 생각 기능을 끄는 항목은 남긴다.
    for said in [
        message("Unsupported value: 'temperature' does not support 0"),
        param(TEMPERATURE, "no"),
        param(TEMPERATURE, "use reasoning_effort instead"),
        loc(TEMPERATURE).to_string(),
    ] {
        let server = refusing(vec![(&[TEMPERATURE], said.clone())]);
        let (answers, had) = tries(&server);
        assert_eq!(answers, ["답"], "{said}");
        assert_eq!(had, [(true, true), (true, false)], "{said}");
    }
    // 생각 기능을 끄는 항목만 거절하면 온도는 남긴다.
    let said = param(EFFORT, "supported: temperature, top_p");
    let (answers, had) = tries(&refusing(vec![(&[EFFORT], said)]));
    assert_eq!(answers, ["답"]);
    assert_eq!(had, [(true, true), (false, true)]);

    // 하나씩 거절하면 두 번, 한꺼번에 거절하면 한 번 더 보낸다.
    let (effort, temperature) = (message(EFFORT), message(TEMPERATURE));
    let one_by_one = [
        vec![
            (&[EFFORT][..], effort.clone()),
            (&[TEMPERATURE], temperature.clone()),
        ],
        vec![(&[TEMPERATURE], temperature), (&[EFFORT], effort)],
    ];
    for (cases, between) in one_by_one.into_iter().zip([(false, true), (true, false)]) {
        let (answers, had) = tries(&refusing(cases));
        assert_eq!(answers, ["답"]);
        assert_eq!(had, [(true, true), between, (false, false)]);
    }
    let both = message("unknown fields: reasoning_effort, temperature");
    let (answers, had) = tries(&refusing(vec![(&[EFFORT, TEMPERATURE], both.clone())]));
    assert_eq!(answers, ["답"]);
    assert_eq!(had, [(true, true), (false, false)]);

    // 항목을 다 빼도 거절하면 거기서 끝난다. 처음 것까지 많아야 세 번이다.
    let names = Mutex::new(vec![TEMPERATURE, EFFORT, TEMPERATURE]);
    let server = Server::start(move |_, stream| {
        let name = names.lock().unwrap().pop().unwrap_or(EFFORT);
        let said = json!({ "error": { "param": name } }).to_string();
        reply(stream, "400 Bad Request", "", &said);
    });
    let (answers, had) = tries(&server);
    assert!(answers.is_empty());
    assert_eq!(had, [(true, true), (true, false), (false, false)]);

    // 온도를 말하지 않은 오류에는 다시 보내지 않는다.
    let other = message("context length exceeded");
    let (answers, had) = tries(&refusing(vec![(&[TEMPERATURE], other)]));
    assert!(answers.is_empty());
    assert_eq!(had, [(true, true)]);

    // 답이 나오기 시작했으면 다시 보내지 않는다.
    let server = Server::start(move |_, stream| {
        stream_head(stream);
        chunk(stream, &text("앞부분"));
        chunk(stream, &format!("data: {both}\n\n"));
        end_chunks(stream);
    });
    let (answers, had) = tries(&server);
    assert!(answers.is_empty());
    assert_eq!(had, [(true, true)]);
}
