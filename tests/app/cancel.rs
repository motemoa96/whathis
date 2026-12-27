//! 취소하거나 닫은 요청의 늦은 결과와 화면이 풀리는 시간

use crate::foundation::compat::{build_chat_body, stream_answer, Current, Options};
use crate::foundation::error::AppError;
use crate::foundation::http::{normalize_endpoint, TransportError, SCALED_PORTS};
use crate::server::{chunk, end_chunks, stream_head, Server};
use crate::*;
use std::io::Write;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;

/// 버려질 때 알려 주는 표식. 작업 스레드가 정말 끝났는지 본다.
struct Ended(#[allow(dead_code)] mpsc::Sender<()>);

fn wait_for_end(ended: &mpsc::Receiver<()>) {
    let result = ended.recv_timeout(Duration::from_secs(30));
    assert_eq!(result, Err(mpsc::RecvTimeoutError::Disconnected));
}

fn submit_watched(app: &mut App, question: &str) -> mpsc::Receiver<()> {
    let (sender, ended) = mpsc::channel();
    let ended_with = Ended(sender);
    let wakes = app.wakes.clone();
    app.conversation.ask(
        Question {
            text: question.into(),
            shown: question.into(),
        },
        &app.settings,
        (app.connection().unwrap(), crate::llm::Permit::grant()),
        app.state.clone(),
        || Some(IMAGE.into()),
        move || {
            let _ = &ended_with;
            wakes.fetch_add(1, Ordering::SeqCst);
        },
    );
    ended
}

/// 본문과 [DONE]을 보내고, 알린 길이의 나머지는 보내지 않은 채 침묵하는 서버.
/// 앱은 남은 길이를 기다리므로 취소해도 통신은 시간 초과로 끝난다.
fn silent_after_done() -> Server {
    let server = Server::start(|_, stream| {
        let body = format!("{}{DONE}", text("가"));
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
            body.len() + 10
        );
        let _ = stream.write_all(head.as_bytes());
        std::thread::sleep(Duration::from_secs(20));
    });
    // 이 서버로 가는 요청만 180초 제한을 3초로 줄인다.
    SCALED_PORTS.lock().unwrap().push((server.port, 60));
    server
}

#[test]
fn a_late_timeout_after_cancelling_is_not_shown() {
    let silent = silent_after_done();
    let next = Server::start(|_, stream| {
        stream_head(stream);
        chunk(stream, &format!("{}{DONE}", text("새 답")));
        end_chunks(stream);
    });
    let silent_at = format!("http://127.0.0.1:{}", silent.port);
    let next_at = format!("http://127.0.0.1:{}", next.port);

    // 전제: 이 상황에서 통신은 Cancelled가 아니라 Timeout을 돌려준다.
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let app = App::ready(&silent_at);
            let endpoint = normalize_endpoint(&silent_at).unwrap();
            let approved = app.settings.approved(&endpoint).unwrap();
            let current = Current {
                question: "",
                image_base64_png: IMAGE,
            };
            let body = build_chat_body(MODEL, "", &[], &current, Options::default());
            let cancel = AtomicBool::new(false);
            // 본문이 온 뒤에 취소한다. [DONE]도 같은 묶음으로 와서 그때는 침묵을 기다리는 중이다.
            let (arrived, body_seen) = mpsc::channel();
            let result = std::thread::scope(|inner| {
                let cancel = &cancel;
                inner.spawn(move || {
                    body_seen.recv().unwrap();
                    std::thread::sleep(Duration::from_millis(500));
                    cancel.store(true, Ordering::SeqCst);
                });
                stream_answer(&approved, None, &body, cancel, |_| {
                    let _ = arrived.send(());
                })
            });
            assert_eq!(result, Err(AppError::Transport(TransportError::Timeout)));
        });

        // 연결을 바꿔 취소하고 새 요청을 보낸 창
        scope.spawn(|| {
            let mut app = App::ready(&silent_at);
            app.approve(&next_at);
            let ended = submit_watched(&mut app, "이전");
            app.poll_until(|app| app.view() == "가");
            app.use_address(&next_at, MODEL);
            assert!(!app.conversation.busy());
            app.run("다음");
            let (view, wakes) = (app.view(), app.wakes.load(Ordering::SeqCst));
            wait_for_end(&ended);
            assert!(app.conversation.poll().is_empty());
            assert_eq!(app.view(), view);
            assert_eq!(app.answers(), ["새 답"]);
            assert_eq!(app.wakes.load(Ordering::SeqCst), wakes);
        });

        // 파일 오류로 취소만 된 창. 취소 안내가 시간 초과 안내로 바뀌지 않는다.
        scope.spawn(|| {
            let mut app = App::ready(&silent_at);
            let ended = submit_watched(&mut app, "이전");
            app.poll_until(|app| app.view() == "가");
            app.write_local("깨진 줄");
            app.reload();
            let expected = format!("가\n\n[미완료] {}", AppError::Superseded.text(UiLang::Ko));
            assert_eq!(app.view(), expected);
            wait_for_end(&ended);
            assert!(app.conversation.poll().is_empty());
            assert_eq!(app.view(), expected);
            assert!(app.answers().is_empty());
        });

        // 닫은 창. 남은 작업 스레드는 창에 신호를 보내지 않고 끝난다.
        scope.spawn(|| {
            let mut app = App::ready(&silent_at);
            let ended = submit_watched(&mut app, "이전");
            app.poll_until(|app| app.view() == "가");
            app.conversation = Conversation::default();
            let wakes = app.wakes.load(Ordering::SeqCst);
            wait_for_end(&ended);
            assert_eq!(app.wakes.load(Ordering::SeqCst), wakes);
            assert!(app.conversation.is_blank());
        });
    });
}

/// 취소한 뒤 늦게 온 본문과 정상 완료도 화면과 대화에 들어가지 않는다.
#[test]
fn a_late_answer_after_cancelling_is_not_kept() {
    let (signal, wait) = mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    let server = Server::start(move |_, stream| {
        stream_head(stream);
        chunk(stream, &text("가"));
        let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(5));
        chunk(stream, &format!("{}{}{DONE}", text("나"), finish("stop")));
        end_chunks(stream);
    });
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let ended = submit_watched(&mut app, "질문");
    app.poll_until(|app| app.view() == "가");
    app.settings.connection = None;
    assert!(app.conversation.connection_changed(&app.connection()));
    signal.send(()).unwrap();
    wait_for_end(&ended);
    assert!(app.conversation.poll().is_empty());
    assert!(!app.view().contains('나'));
    assert!(app.answers().is_empty());
}

/// 창을 닫으면 서버가 계속 답하는 중이어도 통신을 끊는다. 모르게 끝까지 받지 않는다.
#[test]
fn timed_closing_also_stops_the_transfer() {
    let server = Server::start(|_, stream| {
        stream_head(stream);
        for _ in 0..500 {
            chunk(stream, &text("가"));
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let ended = submit_watched(&mut app, "질문");
    app.poll_until(|app| app.view().contains('가'));
    app.conversation = Conversation::default();
    // 서버는 10초 동안 보낸다.
    let result = ended.recv_timeout(Duration::from_secs(3));
    assert_eq!(result, Err(mpsc::RecvTimeoutError::Disconnected));
}

/// 취소 신호부터 화면이 풀릴 때까지의 상한. 통신을 기다리는 동안에도 지켜야 한다.
///
/// PC가 바쁘면 스레드가 한 번쯤 밀릴 수 있으므로 여러 번의 가운뎃값을 본다. 앱이 매번 기다리는
/// 200ms짜리 멈춤은 가운뎃값에 그대로 드러난다.
const CLOSES_WITHIN: Duration = Duration::from_millis(100);

#[test]
fn timed_cancelling_frees_the_screen_within_the_limit() {
    const TRIES: usize = 7;
    // 머리글을 기다릴 때와 본문을 기다릴 때, 연결 변경과 창 닫기
    for after_header in [false, true] {
        for closing in [false, true] {
            let mut delays: Vec<Duration> = std::thread::scope(|scope| {
                let tries: Vec<_> = (0..TRIES)
                    .map(|_| scope.spawn(move || one_cancel(after_header, closing)))
                    .collect();
                tries.into_iter().map(|t| t.join().unwrap()).collect()
            });
            delays.sort();
            assert!(
                delays[TRIES / 2] < CLOSES_WITHIN,
                "본문 전 {after_header}, 닫기 {closing}: {delays:?}"
            );
        }
    }
}

fn one_cancel(after_header: bool, closing: bool) -> Duration {
    let server = Server::start(move |_, stream| {
        if after_header {
            stream_head(stream);
            chunk(stream, &text("가"));
        }
        std::thread::sleep(Duration::from_millis(1500));
    });
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    app.submit("질문");
    app.poll_until(|app| {
        if after_header {
            app.view() == "가"
        } else {
            server.requests().len() == 1
        }
    });
    // 화면 스레드는 계속 결과를 거두고, 취소 신호는 다른 스레드에서 온다.
    let (cancel, signals) = mpsc::channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        let _ = cancel.send(Instant::now());
    });
    loop {
        app.conversation.poll();
        if let Ok(signalled) = signals.recv_timeout(Duration::from_millis(1)) {
            if closing {
                app.conversation = Conversation::default();
            } else {
                app.settings.connection = None;
                app.conversation.connection_changed(&app.connection());
            }
            assert!(!app.conversation.busy());
            assert!(!app.view().contains("분석 중"));
            return signalled.elapsed();
        }
    }
}

/// 5초 안내는 로컬 서버에서 한 번만 나오고 본문이 오면 사라진다.
#[test]
fn timed_the_loading_hint_appears_once_for_a_slow_local_server() {
    let server = Server::start(|_, stream| {
        std::thread::sleep(Duration::from_millis(5600));
        stream_head(stream);
        chunk(stream, &format!("{}{DONE}", text("답")));
        end_chunks(stream);
    });
    let mut app = App::ready(&format!("http://127.0.0.1:{}", server.port));
    let started = Instant::now();
    app.submit("질문");
    app.poll_until(|app| app.view() == "모델을 불러오는 중일 수 있습니다.");
    assert!((5.0..5.5).contains(&started.elapsed().as_secs_f32()));
    let rest = app.poll_until(|app| !app.conversation.busy());
    assert!(!rest.iter().any(|c| matches!(c, Change::Waiting)));
    assert_eq!(app.view(), "답");
}
