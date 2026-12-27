//! 응답의 판독, 완료 판정, 오류 안내

use crate::foundation::compat::AnswerError;
use crate::foundation::error::AppError;
use crate::foundation::http::{StreamError, TransportError, SCALED_PORTS};
use crate::foundation::secrets::{CompatKey, SecretStore};
use crate::history::{save_conversation, SavedFiles};
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::*;
use std::io::Write;
use std::net::TcpStream;
use std::sync::{mpsc, Mutex};

/// 요청 한 번의 결과. 실패는 대화에 남지 않고 요청은 한 번뿐이어야 한다.
fn ask(respond: impl Fn(&mut TcpStream) + Send + Sync + 'static) -> (App, Vec<Change>) {
    let server = Server::start(move |_, stream| respond(stream));
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let changes = app.run("질문");
    let answered = matches!(changes.last(), Some(Change::Answered { .. }));
    let failed = matches!(changes.last(), Some(Change::Failed));
    assert!(answered != failed);
    assert_eq!(app.answers().len(), usize::from(answered));
    assert_eq!((server.connections(), server.requests().len()), (1, 1));
    (app, changes)
}

fn streamed(parts: String) -> (App, Vec<Change>) {
    ask(move |stream| {
        stream_head(stream);
        chunk(stream, &parts);
        end_chunks(stream);
    })
}

/// 짧은 조각도 받는 대로 화면에 보인다. 대화 모듈이 "가"를 거둔 뒤에야 서버가 다음을 쓴다.
#[test]
fn a_short_piece_is_on_screen_before_the_server_writes_again() {
    let (signal, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let server = Server::start(move |_, stream| {
        stream_head(stream);
        chunk(stream, &text("가"));
        let seen = wait.lock().unwrap().recv_timeout(Duration::from_secs(5));
        let next = if seen.is_ok() { "나" } else { "너무 늦음" };
        chunk(stream, &format!("{}{DONE}", text(next)));
        end_chunks(stream);
    });
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    app.submit("");
    app.poll_until(|app| app.view() == "가");
    assert!(app.wakes.load(Ordering::SeqCst) >= 1);
    signal.send(()).unwrap();
    app.poll_until(|app| !app.conversation.busy());
    assert_eq!(app.answers(), ["가나"]);
}

#[test]
fn the_answer_does_not_depend_on_how_bytes_arrive() {
    let parts = [
        ": 살아 있음\n\n".to_string(),
        delta(json!({ "role": "assistant" })),
        delta(json!({ "role": "assistant", "content": "" })),
        text("한글과 "),
        // data 행이 둘로 나뉜 이벤트
        "data: {\"choices\":[{\"index\":0,\ndata: \"delta\":{\"content\":\"emoji 🙂\"}}]}\n\n"
            .into(),
        text("\n끝"),
        finish("stop"),
        data(json!({ "choices": [], "usage": { "total_tokens": 3 } })),
        data(json!({ "choices": [], "usage": null })),
        DONE.into(),
    ]
    .concat();
    let expected = "한글과 emoji 🙂\n끝";
    let whole = parts.clone();
    let (app, _) = streamed(whole);
    assert_eq!(app.answers(), [expected]);
    for ending in ["\n", "\r\n", "\r"] {
        let bytes = parts.replace('\n', ending).into_bytes();
        let (app, _) = ask(move |stream| {
            stream_head(stream);
            for byte in &bytes {
                let _ = stream.write_all(&[b'1', b'\r', b'\n', *byte, b'\r', b'\n']);
            }
            end_chunks(stream);
        });
        assert_eq!(app.answers(), [expected], "{ending:?}");
    }
}

/// 어떤 오류 응답도 성공으로 남지 않고, 다시 보내지 않고, 서버가 적은 내용을 드러내지 않는다.
#[test]
fn refusals_become_guidance_without_repeating_what_the_server_said() {
    let secret = "SERVER-SAID-THIS";
    let message = |text: &str| {
        let text = format!("{text} {secret} {FAKE_KEY}");
        json!({ "error": { "message": text, "param": null } }).to_string()
    };
    let no_image = "image input is not supported - hint: you may need to provide the mmproj";
    let oversized = message(&"가".repeat(30_000));
    let cases = [
        ("400 Bad Request", message("bad"), AppError::BadRequest),
        ("400 Bad Request", String::new(), AppError::BadRequest),
        ("400 Bad Request", oversized, AppError::BadRequest),
        ("400 Bad Request", message(no_image), AppError::NoImageInput),
        (
            "500 Internal Server Error",
            message(no_image),
            AppError::NoImageInput,
        ),
        (
            "400 Bad Request",
            message("Unsupported: temperature"),
            AppError::OptionRefused,
        ),
        (
            "422 Unprocessable Entity",
            json!({ "error": { "message": secret, "param": "temperature" } }).to_string(),
            AppError::OptionRefused,
        ),
        (
            "401 Unauthorized",
            message(no_image),
            AppError::Unauthorized,
        ),
        ("403 Forbidden", message(""), AppError::Forbidden),
        ("404 Not Found", message(""), AppError::NotFound),
        ("413 Payload Too Large", message(""), AppError::TooLarge),
        ("429 Too Many Requests", message(""), AppError::RateLimited),
        ("500 Internal Server Error", message(""), AppError::Server),
        (
            "503 Service Unavailable",
            secret.to_string(),
            AppError::Server,
        ),
        ("418 I'm a teapot", message(""), AppError::Status(418)),
        ("204 No Content", String::new(), AppError::Status(204)),
        (
            "307 Temporary Redirect",
            String::new(),
            AppError::Transport(TransportError::Redirected),
        ),
    ];
    let mut seen = Vec::new();
    for (status, body, expected) in cases {
        let server = Server::start(move |_, stream| {
            let echo = format!(
                "Content-Type: application/json\r\nLocation: /v1/other\r\nx-request-id: {FAKE_KEY}\r\n"
            );
            reply(stream, status, &echo, &body);
        });
        let address = format!("http://127.0.0.1:{}", server.port);
        let mut app = App::ready(&address);
        let endpoint = foundation::http::normalize_endpoint(&address).unwrap();
        let key = CompatKey::bind(&endpoint, FAKE_KEY).unwrap().unwrap();
        let state = app.state.clone();
        let store = SecretStore::new(&state);
        store.replace_key(&mut app.settings, LOCAL, &key).unwrap();
        app.run("질문");
        assert_eq!(app.view(), expected.text(UiLang::Ko), "{status}");
        assert!(app.answers().is_empty(), "{status}");
        assert_eq!((server.connections(), server.requests().len()), (1, 1));
        let shown = format!("{expected:?} {}", app.view());
        assert!(!shown.contains(secret) && !shown.contains("sk-"), "{shown}");
        seen.push(expected.text(UiLang::Ko));
    }
    assert!(seen.contains(&"더 작은 영역을 선택하세요.".to_string()));
}

#[test]
fn a_success_that_is_not_an_event_stream_is_refused() {
    let whole = r#"{"choices":[{"message":{"content":"단건"}}]}"#;
    for (kind, body) in [
        ("application/json", whole),
        (
            "application/x-ndjson",
            "{\"message\":{\"content\":\"줄\"}}\n",
        ),
        ("text/html", "<html>"),
    ] {
        let (app, _) = ask(move |stream| {
            let head = format!("Content-Type: {kind}\r\n");
            reply(stream, "200 OK", &head, body);
        });
        assert_eq!(
            app.view(),
            AppError::NotStreaming.text(UiLang::Ko),
            "{kind}"
        );
    }
}

#[test]
fn only_three_endings_count_as_an_answer() {
    let body = || text("본문");
    let stop = || finish("stop");
    for parts in [body() + DONE, body() + &stop() + DONE, body() + &stop()] {
        let (app, _) = streamed(parts);
        assert_eq!(app.answers(), ["본문"]);
        assert_eq!(app.view(), "본문");
    }

    let error = |e| AppError::Answer(e);
    let cases = [
        ("본문만", body(), error(AnswerError::Incomplete)),
        (
            "stop 뒤 오류 이벤트",
            body() + &stop() + "event: error\ndata: {}\n\n",
            error(AnswerError::Server),
        ),
        (
            "stop 뒤 오류 객체",
            body() + &stop() + &data(json!({ "error": { "message": "x" } })),
            error(AnswerError::Server),
        ),
        (
            "잘린 프레임",
            body() + &stop() + "data: {\"choices\"",
            error(AnswerError::Stream(StreamError::Truncated)),
        ),
        (
            "길이 한도",
            body() + &finish("length") + DONE,
            error(AnswerError::LengthLimit),
        ),
        (
            "본문 없는 길이 한도",
            finish("length") + DONE,
            error(AnswerError::LengthLimit),
        ),
        (
            "빈 본문",
            text(" ") + &stop() + DONE,
            error(AnswerError::Empty),
        ),
        (
            "필터",
            body() + &finish("content_filter") + DONE,
            error(AnswerError::Filtered),
        ),
        (
            "도구",
            body() + &finish("tool_calls") + DONE,
            error(AnswerError::UnsupportedFinish),
        ),
        (
            "깨진 JSON",
            body() + "data: {\n\n",
            error(AnswerError::Malformed),
        ),
        (
            "1MiB 넘는 이벤트",
            text(&"a".repeat(1024 * 1024 + 1)),
            error(AnswerError::Stream(StreamError::TooLarge)),
        ),
        (
            "4MiB 넘는 답변",
            text(&"a".repeat(900 * 1024)).repeat(5) + DONE,
            error(AnswerError::Stream(StreamError::TooLarge)),
        ),
    ];
    for (name, parts, expected) in cases {
        let (app, _) = streamed(parts);
        assert!(app.view().ends_with(&expected.text(UiLang::Ko)), "{name}");
    }
}

/// stop을 받은 뒤라도 연결이 정상으로 끝나지 않으면 답변이 아니다.
#[test]
fn a_connection_lost_after_stop_is_not_an_answer() {
    // 끝 표시 없이 닫기, 알린 길이보다 일찍 닫기
    for length in [false, true] {
        let (app, _) = ask(move |stream| {
            let parts = text("본문") + &finish("stop");
            if length {
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{parts}",
                    parts.len() + 10
                );
                let _ = stream.write_all(head.as_bytes());
            } else {
                stream_head(stream);
                chunk(stream, &parts);
            }
        });
        let lost = AppError::from(TransportError::Network);
        assert_eq!(
            app.view(),
            format!("본문\n\n[미완료] {}", lost.text(UiLang::Ko)),
            "{length}"
        );
    }

    // 보내지 않고 침묵하기. 이 서버로 가는 요청만 180초 제한을 3초로 줄인다.
    let server = Server::start(|_, stream| {
        stream_head(stream);
        chunk(stream, &(text("본문") + &finish("stop")));
        std::thread::sleep(Duration::from_secs(20));
    });
    SCALED_PORTS.lock().unwrap().push((server.port, 60));
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    app.run("질문");
    let timeout = AppError::from(TransportError::Timeout);
    assert_eq!(
        app.view(),
        format!("본문\n\n[미완료] {}", timeout.text(UiLang::Ko))
    );
    assert!(app.answers().is_empty());
}

#[test]
fn a_refused_connection_says_so() {
    // 닫은 포트는 다른 프로그램이 곧바로 받을 수 있다. 연결된 소켓의 포트는 듣지 않으면서도
    // 이 시험이 쥐고 있어 아무도 받지 못한다.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let held = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let port = held.local_addr().unwrap().port();
    let mut app = App::ready(&format!("http://127.0.0.1:{port}"));
    app.run("질문");
    assert_eq!(app.view(), AppError::LocalServer.text(UiLang::Ko));
}

const THOUGHT: &str = "SYNTHETIC-THOUGHT";

#[test]
fn reasoning_is_announced_once_and_never_shown_or_kept() {
    let server = Server::start(|request, stream| {
        assert!(!String::from_utf8_lossy(&request.body).contains(THOUGHT));
        stream_head(stream);
        for name in ["reasoning_content", "reasoning", "reasoning_content"] {
            chunk(stream, &delta(json!({ name: THOUGHT })));
            std::thread::sleep(Duration::from_millis(150));
        }
        // 추론과 본문이 함께 오면 본문만 쓴다.
        let both = delta(json!({ "reasoning": THOUGHT, "content": "답" }));
        let after = delta(json!({ "reasoning_content": THOUGHT }));
        chunk(stream, &format!("{both}{after}{}{DONE}", finish("stop")));
        end_chunks(stream);
    });
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let mut views = Vec::new();
    for question in ["하나", "둘"] {
        app.submit(question);
        let mut waiting = 0;
        let mut timing = None;
        while app.conversation.busy() {
            for change in app.conversation.poll() {
                match change {
                    Change::Waiting => waiting += 1,
                    Change::Answered { first_token_ms, .. } => timing = first_token_ms,
                    _ => {}
                }
            }
            views.push(app.view());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(waiting, 1);
        // 추론이 먼저 와도 첫 토큰은 본문이 온 시각이다.
        assert!(timing.unwrap() >= 450, "{timing:?}");
    }
    assert!(views.iter().any(|v| v == "생각하는 중..."));
    assert!(views.iter().all(|v| !v.contains(THOUGHT)));
    assert_eq!(app.answers(), ["답", "답"]);

    let file = app.state.history_dir().join("시험.md");
    save_conversation(
        &mut SavedFiles::default(),
        &file,
        Some(b"png"),
        "시각",
        "한국어",
        app.conversation.turns(),
    )
    .unwrap();
    assert!(fs::read_to_string(&file).unwrap().contains("답"));
    for entry in fs::read_dir(app.state.history_dir()).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains(THOUGHT));
    }
}

#[test]
fn reasoning_without_an_answer_explains_why() {
    for name in ["reasoning_content", "reasoning"] {
        let thought = delta(json!({ name: THOUGHT }));
        for (reason, expected) in [
            ("length", AnswerError::LengthLimit),
            ("stop", AnswerError::Empty),
        ] {
            let (app, _) = streamed(format!("{thought}{}{DONE}", finish(reason)));
            assert_eq!(app.view(), AppError::from(expected).text(UiLang::Ko));
        }
    }
}
