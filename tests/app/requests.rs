//! 서버가 실제로 받은 요청

use crate::foundation::http::normalize_endpoint;
use crate::foundation::secrets::{CompatKey, SecretStore};
use crate::server::{chunk, end_chunks, stream_head, Request, Server};
use crate::*;
use serde_json::Value;

fn answer_all(request: &Request, stream: &mut std::net::TcpStream) {
    let _ = request;
    stream_head(stream);
    chunk(stream, &format!("{}{}{DONE}", text("답"), finish("stop")));
    end_chunks(stream);
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

#[test]
fn every_address_form_reaches_one_exact_path() {
    let cases = [
        ("127.0.0.1:0", "http://127.0.0.1:{}", "/v1/chat/completions"),
        (
            "127.0.0.1:0",
            "http://127.0.0.1:{}/",
            "/v1/chat/completions",
        ),
        (
            "127.0.0.1:0",
            "http://127.0.0.1:{}/v1",
            "/v1/chat/completions",
        ),
        (
            "127.0.0.1:0",
            "http://localhost:{}/v1/",
            "/v1/chat/completions",
        ),
        (
            "127.0.0.1:0",
            "http://127.0.0.1:{}/proxy/v1/chat/completions",
            "/proxy/v1/chat/completions",
        ),
        ("[::1]:0", "http://[::1]:{}/v1", "/v1/chat/completions"),
    ];
    for (listen, form, path) in cases {
        for with_key in [false, true] {
            let server = Server::bind(listen, answer_all);
            let address = form.replace("{}", &server.port.to_string());
            let mut app = App::ready(&address);
            if with_key {
                let endpoint = normalize_endpoint(&address).unwrap();
                let key = CompatKey::bind(&endpoint, FAKE_KEY).unwrap().unwrap();
                let state = app.state.clone();
                let store = SecretStore::new(&state);
                store.replace_key(&mut app.settings, LOCAL, &key).unwrap();
            }
            app.run("");
            assert_eq!(app.answers(), ["답"], "{address}");

            let requests = server.requests();
            assert_eq!((server.connections(), requests.len()), (1, 1), "{address}");
            let request = &requests[0];
            assert_eq!(request.first_line(), format!("POST {path} HTTP/1.1"));
            assert_eq!(request.header("content-type"), ["application/json"]);
            let expected: &[String] = if with_key {
                &[format!("Bearer {FAKE_KEY}")]
            } else {
                &[]
            };
            assert_eq!(request.header("authorization"), expected);
            let everything = String::from_utf8_lossy(&request.body).into_owned();
            assert!(!everything.contains(FAKE_KEY));

            // 보내는 필드는 다섯뿐이다. 온도 말고 다른 생성 옵션은 없다.
            let body = body(request);
            let mut fields: Vec<_> = body.as_object().unwrap().keys().collect();
            fields.sort();
            let expected = [
                "messages",
                "model",
                "reasoning_effort",
                "stream",
                "temperature",
            ];
            assert_eq!(fields, expected);
            assert_eq!(body["temperature"], 0);
            assert_eq!(body["reasoning_effort"], "none");
            assert_eq!(body["model"], MODEL);
            assert_eq!(body["stream"], true);
        }
    }
}

/// 완료된 문답만 순서대로, 그림은 지금 질문에만 한 장
#[test]
fn follow_ups_carry_only_finished_turns_and_one_image() {
    // 두 번째 요청만 답변 도중 끊긴다.
    let server = Server::start(|request, stream| {
        stream_head(stream);
        let count = body(request)["messages"].as_array().unwrap().len();
        let asked = String::from_utf8_lossy(&request.body).into_owned();
        if asked.contains("끊길 질문") && !asked.contains("다음 질문") {
            chunk(stream, &text("버려질 조각"));
            end_chunks(stream);
            return;
        }
        let answer = text(&format!("답{count}"));
        chunk(stream, &format!("{answer}{}{DONE}", finish("stop")));
        end_chunks(stream);
    });
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    app.settings.custom_translate_prompt = Some("번역 지시 {language}".into());
    app.settings.custom_qa_prompt = Some("문답 지시".into());
    app.run("");
    app.run("끊길 질문");
    assert!(
        app.view().contains("버려질 조각\n\n[미완료] "),
        "{}",
        app.view()
    );
    app.run(" 다음 질문 ");
    app.run("마지막");
    // 다시 번역할 때는 앞의 답을 따라 하지 않게 처음과 똑같이 보낸다. 화면의 기록은 그대로다.
    app.run("  ");

    let first = "Translate all text in this image into Korean (한국어).";
    let qa = "문답 지시\nAlways respond in Korean (한국어).";
    let system = |text: &str| json!({ "role": "system", "content": text });
    let user = |text: &str| json!({ "role": "user", "content": text });
    let assistant = |text: &str| json!({ "role": "assistant", "content": text });
    let current = |text: &str| {
        json!({ "role": "user", "content": [
            { "type": "text", "text": text },
            { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{IMAGE}") } },
        ]})
    };
    let sent: Vec<Value> = server
        .requests()
        .iter()
        .map(|r| body(r)["messages"].clone())
        .collect();
    let expected = [
        json!([system("번역 지시 Korean (한국어)"), current(first)]),
        json!([
            system(qa),
            user(first),
            assistant("답2"),
            current("끊길 질문")
        ]),
        json!([
            system(qa),
            user(first),
            assistant("답2"),
            current("다음 질문")
        ]),
        json!([
            system(qa),
            user(first),
            assistant("답2"),
            user("다음 질문"),
            assistant("답4"),
            current("마지막")
        ]),
        json!([system("번역 지시 Korean (한국어)"), current(first)]),
    ];
    assert_eq!(sent, expected);
    for request in server.requests() {
        let raw = String::from_utf8(request.body).unwrap();
        assert_eq!(raw.matches(IMAGE).count(), 1);
        // 화면 표시용 문구와 연결 이름은 보내지 않는다.
        assert!(!raw.contains("보임:") && !raw.contains("OpenAI"));
    }
    assert_eq!(app.answers(), ["답2", "답4", "답6", "답2"]);
    assert_eq!(server.connections(), 5);
}

/// 주소가 바뀌면 이전 대화를 새 주소로 보내지 않는다. 모델만 바뀌거나 같은 값이면 이어 간다.
#[test]
fn a_conversation_never_follows_to_another_address() {
    let first = Server::start(answer_all);
    let second = Server::start(answer_all);
    let at = |server: &Server| format!("http://127.0.0.1:{}", server.port);
    let messages = |server: &Server, n: usize| {
        let requests = server.requests();
        body(&requests[n])["messages"].as_array().unwrap().len()
    };

    let mut app = App::ready(&at(&first));
    app.approve(&at(&second));
    app.run("하나");
    app.reload();
    assert_eq!(app.answers(), ["답"]);
    app.use_address(&at(&first), "다른 모델");
    assert_eq!(app.answers(), ["답"]);
    app.run("둘");
    assert_eq!(messages(&first, 1), 4);

    // 잘못된 파일을 거쳐도 기준은 마지막으로 대화한 주소다.
    app.write_local("깨진 줄");
    app.reload();
    assert_eq!(app.answers().len(), 2);
    // 받은 답은 복사하고 저장할 수 있게 남지만 새 주소로 묻는 순간 비운다.
    app.use_address(&at(&second), MODEL);
    assert_eq!(app.answers().len(), 2);
    app.run("셋");
    assert_eq!((messages(&second, 0), app.answers().len()), (2, 1));

    // 같은 서버라도 경로가 다르면 다른 주소다.
    app.use_address(&format!("{}/proxy/v1", at(&second)), MODEL);
    app.run("넷");
    assert_eq!((messages(&second, 1), app.answers().len()), (2, 1));
    assert_eq!((first.connections(), second.connections()), (2, 2));
}
