//! 짧은 조각 전달, SSE 판독, 호환 완료 판정, 수신 지연과 취소

use crate::foundation::compat::*;
use crate::foundation::http::*;
use crate::foundation::secrets::CompatKey;
use crate::server::{chunk, end_chunks, reply, stream_head, Server};
use crate::FAKE_KEY;
use serde_json::json;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const DONE: &str = "data: [DONE]\n\n";

fn data(value: serde_json::Value) -> String {
    format!("data: {value}\n\n")
}

fn text(content: &str) -> String {
    data(json!({ "choices": [{ "index": 0, "delta": { "content": content } }] }))
}

fn finish(reason: &str) -> String {
    data(json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }] }))
}

fn target(server: &Server) -> Target {
    let address = format!("http://127.0.0.1:{}", server.port);
    normalize_endpoint(&address).unwrap().chat()
}

fn post(target: &Target) -> HttpRequest<'_> {
    HttpRequest {
        target,
        key: None,
        body: Body::Json(b"{}"),
        wait: Wait::Answer,
    }
}

/// 실제 WinHTTP로 받아 끝까지 판독한다.
fn receive(server: &Server) -> (Result<String, AnswerError>, Vec<AnalysisEvent>) {
    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    let result = send(&post(&target(server)), &cancel)
        .map_err(|e| StreamError::Transport(e).into())
        .and_then(|r| read_compat_answer(BufReader::new(r), None, &cancel, |e| events.push(e)));
    (result, events)
}

/// 짧은 SSE 조각도 받는 대로 넘긴다. 첫 "가"를 받았다는 신호가 있어야 서버가 "나"를 보낸다.
#[test]
fn a_short_first_piece_arrives_before_the_server_writes_again() {
    // 끝 표시 방식 두 가지: chunked와 연결 종료
    for chunked in [true, false] {
        let (signal, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let order: Arc<Mutex<Vec<&str>>> = Arc::default();
        let log = order.clone();
        let server = Server::start(move |_, stream| {
            let send = |stream: &mut TcpStream, part: &str| {
                if chunked {
                    chunk(stream, part);
                } else {
                    let _ = stream.write_all(part.as_bytes());
                }
            };
            if chunked {
                stream_head(stream);
            } else {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n");
            }
            // 미완성 이벤트만으로는 콜백이 없어야 한다.
            let first = text("가");
            let (head, tail) = first.split_at(first.len() - 1);
            send(stream, head);
            std::thread::sleep(Duration::from_millis(100));
            log.lock().unwrap().push("서버: 첫 이벤트 완성");
            send(stream, tail);
            if wait
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .is_err()
            {
                log.lock().unwrap().push("서버: 5초 안에 신호 없음");
            }
            log.lock().unwrap().push("서버: 두 번째 쓰기");
            send(stream, &format!("{}{DONE}", text("나")));
            if chunked {
                end_chunks(stream);
            }
        });

        let cancel = AtomicBool::new(false);
        let response = send(&post(&target(&server)), &cancel).unwrap();
        assert_eq!(
            (response.status, response.content_type.as_str()),
            (200, "text/event-stream")
        );
        let answer = read_compat_answer(BufReader::new(response), None, &cancel, |event| {
            let AnalysisEvent::Text(piece) = event else {
                return;
            };
            order.lock().unwrap().push(if piece == "가" {
                "앱: 가"
            } else {
                "앱: 나"
            });
            let _ = signal.send(());
        });
        assert_eq!(answer, Ok("가나".to_string()));
        let expected = [
            "서버: 첫 이벤트 완성",
            "앱: 가",
            "서버: 두 번째 쓰기",
            "앱: 나",
        ];
        assert_eq!(*order.lock().unwrap(), expected);
    }
}

/// 정한 크기로 잘라 내주는 판독 원본
struct Pieces<'a> {
    bytes: &'a [u8],
    cuts: Vec<usize>,
}

impl Read for Pieces<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let size = self.cuts.pop().unwrap_or(self.bytes.len());
        self.bytes.read(&mut buffer[..size.min(self.bytes.len())])
    }
}

/// 시험용 본문. 길이를 알리지 않은 응답처럼 다룬다.
impl Incoming for &[u8] {
    fn missing(&self) -> Option<u64> {
        None
    }
}

fn events(reader: impl BufRead) -> Result<Vec<(String, String)>, StreamError> {
    let mut reader = SseReader::new(reader);
    let mut all = Vec::new();
    while let Some(event) = reader.next_event()? {
        all.push((event.name, event.data));
    }
    Ok(all)
}

#[test]
fn sse_events_do_not_depend_on_line_endings_or_split_points() {
    let source = "\u{feff}: 주석\nid: 1\nretry: 5\ndata: 가나\ndata:다\ndata\ndata:  라\n\n: 하트비트\n\nevent: 이름\n\nevent: e\ndata: {\"a\":1}\n\ndata:\n\n\ndata: 끝\n\n";
    let expected = [
        ("", "가나\n다\n\n 라"),
        ("e", "{\"a\":1}"),
        ("", ""),
        ("", "끝"),
    ]
    .map(|(name, data)| (name.to_string(), data.to_string()));
    for ending in ["\n", "\r\n", "\r"] {
        let stream = source.replace('\n', ending);
        let bytes = stream.as_bytes();
        assert_eq!(events(bytes).unwrap(), expected, "{ending:?} 한 번에");
        let single = Pieces {
            bytes,
            cuts: vec![1; bytes.len()],
        };
        assert_eq!(
            events(BufReader::new(single)).unwrap(),
            expected,
            "{ending:?} 한 바이트씩"
        );
        for at in 1..bytes.len() {
            let split = Pieces {
                bytes,
                cuts: vec![bytes.len() - at, at],
            };
            assert_eq!(
                events(BufReader::new(split)).unwrap(),
                expected,
                "{ending:?} {at}"
            );
        }
    }
}

/// CR로 끝난 이벤트는 뒤에 LF가 올지 기다리지 않고 바로 나온다.
#[test]
fn an_event_ending_in_cr_is_delivered_without_waiting() {
    struct Panics;
    impl Read for Panics {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("이벤트를 내보내기 전에 더 읽었다")
        }
    }
    let input = (&b"data: x\r\n\r"[..]).chain(Panics);
    let mut reader = SseReader::new(BufReader::new(input));
    assert_eq!(reader.next_event().ok().flatten().unwrap().data, "x");
}

#[test]
fn broken_streams_are_errors_not_endings() {
    for cut in ["data: x", "data: x\n", "event: e\n", "data: x\r\n\r\ndata"] {
        assert_eq!(
            events(cut.as_bytes()),
            Err(StreamError::Truncated),
            "{cut:?}"
        );
    }
    assert_eq!(
        events(&b"data: \xEA\xB0\n\n"[..]),
        Err(StreamError::NotUtf8)
    );
    let limit = 1024 * 1024;
    let one_line = format!("data: {}\n\n", "x".repeat(limit));
    assert_eq!(events(one_line.as_bytes()), Err(StreamError::TooLarge));
    let many_lines = "data: 0123456789\n".repeat(limit / 10);
    assert_eq!(events(many_lines.as_bytes()), Err(StreamError::TooLarge));
    let fits = format!("data: {}\n\n", "x".repeat(limit - 100)).repeat(3);
    assert_eq!(events(fits.as_bytes()).unwrap().len(), 3);
}

#[test]
fn completion_follows_the_agreed_rules() {
    let read = |stream: String| {
        let mut seen = Vec::new();
        let never = AtomicBool::new(false);
        let result = read_compat_answer(BufReader::new(stream.as_bytes()), None, &never, |e| {
            seen.push(e)
        });
        (result, seen)
    };
    let role = data(
        json!({ "choices": [{ "index": 0, "delta": { "role": "assistant", "content": null } }] }),
    );
    let usage = data(json!({ "choices": [], "usage": { "total_tokens": 3 } }));
    let last = data(
        json!({ "choices": [{ "index": 0, "delta": { "content": "나" }, "finish_reason": "stop" }] }),
    );
    let second_choice = data(
        json!({ "choices": [{ "index": 1, "delta": { "content": "x" }, "finish_reason": "length" }] }),
    );
    let error = data(json!({ "error": { "message": "secret detail" } }));
    let long = text(&"x".repeat(1_000_000));
    let ok = |s: &str| Ok(s.to_string());
    let (ga, stop) = (text("가"), finish("stop"));

    for (stream, expected) in [
        (format!("{ga}{DONE}"), ok("가")),
        (format!("{ga}{stop}{DONE}"), ok("가")),
        (format!("{ga}{stop}"), ok("가")),
        (format!("{role}{ga}{last}{usage}{DONE}"), ok("가나")),
        (format!("{ga}{stop}{usage}{stop}"), ok("가")),
        (format!("{ga}{second_choice}{DONE}"), ok("가")),
        (ga.clone(), Err(AnswerError::Incomplete)),
        (String::new(), Err(AnswerError::Incomplete)),
        (
            format!("{ga}{stop}data: {{"),
            Err(AnswerError::Stream(StreamError::Truncated)),
        ),
        (format!("{ga}{stop}{error}"), Err(AnswerError::Server)),
        (
            format!("{ga}event: error\ndata: {{}}\n\n{DONE}"),
            Err(AnswerError::Server),
        ),
        (
            format!("{ga}data: {{broken\n\n{DONE}"),
            Err(AnswerError::Malformed),
        ),
        (
            format!("{ga}data: [1]\n\n{DONE}"),
            Err(AnswerError::Malformed),
        ),
        (
            format!("{}{DONE}", data(json!({ "choices": 1 }))),
            Err(AnswerError::Malformed),
        ),
        (
            format!("{ga}{stop}{}{DONE}", finish("length")),
            Err(AnswerError::Contradiction),
        ),
        (
            format!("{ga}{stop}{ga}{DONE}"),
            Err(AnswerError::Contradiction),
        ),
        (
            format!("{ga}{}{DONE}", finish("length")),
            Err(AnswerError::LengthLimit),
        ),
        (
            format!("{}{DONE}", finish("length")),
            Err(AnswerError::LengthLimit),
        ),
        (
            format!("{ga}{}", finish("content_filter")),
            Err(AnswerError::Filtered),
        ),
        (
            format!("{ga}{}{DONE}", finish("tool_calls")),
            Err(AnswerError::UnsupportedFinish),
        ),
        (format!("{stop}{DONE}"), Err(AnswerError::Empty)),
        (format!("{}{DONE}", text(" \n")), Err(AnswerError::Empty)),
        (
            long.repeat(5),
            Err(AnswerError::Stream(StreamError::TooLarge)),
        ),
    ] {
        let shown: String = stream.chars().take(300).collect();
        let (result, _) = read(stream);
        assert_eq!(result, expected, "{shown}");
        if let Err(e) = result {
            assert!(!format!("{e:?}").contains("secret detail"));
        }
    }

    // 추론은 본문 전에 한 번만 알리고 원문은 어디에도 싣지 않는다.
    let reasoning = |name: &str, extra: &str| {
        data(
            json!({ "choices": [{ "index": 0, "delta": { name: "hidden-thought", "content": extra } }] }),
        )
    };
    for name in ["reasoning_content", "reasoning"] {
        let stream = [
            &reasoning(name, "").repeat(2),
            &reasoning(name, "가"),
            &reasoning(name, ""),
            DONE,
        ]
        .concat();
        let (result, seen) = read(stream);
        assert_eq!(result, ok("가"));
        assert_eq!(
            seen,
            [AnalysisEvent::Thinking, AnalysisEvent::Text("가".into())]
        );
        let (result, _) = read(format!("{}{stop}{DONE}", reasoning(name, "")));
        assert_eq!(result, Err(AnswerError::Empty));
    }
}

/// 정상 EOF와 끊김을 실제 WinHTTP로 구분한다.
#[test]
fn only_a_clean_end_of_body_completes_an_answer() {
    let body = format!("{}{}", text("가"), finish("stop"));
    let run = |ending: &'static str| {
        let body = body.clone();
        let server = Server::start(move |_, stream| {
            let length = body.len() + usize::from(ending == "짧은 본문");
            if ending.starts_with("chunked") {
                stream_head(stream);
                chunk(stream, &body);
            } else {
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {length}\r\n\r\n{body}");
            }
            match ending {
                "chunked 정상" => end_chunks(stream),
                "chunked 리셋" => {
                    std::thread::sleep(Duration::from_millis(100));
                    reset(stream);
                }
                _ => {}
            }
        });
        receive(&server).0
    };
    assert_eq!(run("정상 본문"), Ok("가".into()));
    assert_eq!(run("chunked 정상"), Ok("가".into()));
    for broken in ["짧은 본문", "chunked 끝 표시 없음", "chunked 리셋"] {
        let result = run(broken);
        let network = AnswerError::Stream(StreamError::Transport(TransportError::Network));
        assert_eq!(result, Err(network), "{broken}");
    }
}

/// 닫을 때 RST를 보내게 한다.
fn reset(stream: &TcpStream) {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::{setsockopt, LINGER, SOCKET, SOL_SOCKET, SO_LINGER};
    let linger = LINGER {
        l_onoff: 1,
        l_linger: 0,
    };
    let bytes = unsafe {
        std::slice::from_raw_parts(
            &linger as *const _ as *const u8,
            std::mem::size_of::<LINGER>(),
        )
    };
    let socket = SOCKET(stream.as_raw_socket() as usize);
    assert_eq!(
        unsafe { setsockopt(socket, SOL_SOCKET, SO_LINGER, Some(bytes)) },
        0
    );
}

struct Run {
    /// 화면에 반영한 사건과 그때의 모의 시각(초)
    shown: Vec<(f32, AnalysisEvent)>,
    result: Option<Result<String, AnswerError>>,
    ended_at: f32,
}

/// 작업 스레드가 전송하고 화면 스레드가 타이머와 결과를 처리하는 구조를 그대로 흉내 낸다.
/// 시간은 `scale`분의 1로 줄인다. `cancel_if`에는 모의 시각(초)과 지금까지 화면에 반영한 것을 준다.
fn run_ui(
    target: Target,
    loopback: bool,
    scale: i32,
    cancel_if: impl Fn(f32, &[(f32, AnalysisEvent)]) -> bool,
    watch_after: Duration,
) -> Run {
    enum Message {
        Event(AnalysisEvent),
        End(Result<String, AnswerError>),
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, inbox) = mpsc::channel();
    let started = Instant::now();
    let worker_cancel = cancel.clone();
    let worker = std::thread::spawn(move || {
        let request = post(&target);
        let result = send_scaled(&request, &worker_cancel, scale)
            .map_err(|e| StreamError::Transport(e).into())
            .and_then(|r| {
                read_compat_answer(BufReader::new(r), None, &worker_cancel, |e| {
                    let _ = sender.send(Message::Event(e));
                })
            });
        let _ = sender.send(Message::End(result));
    });

    let now = || started.elapsed().as_secs_f32() * scale as f32;
    let mut progress = Progress::new(loopback);
    let mut run = Run {
        shown: Vec::new(),
        result: None,
        ended_at: 0.0,
    };
    let mut watch_until = None;
    loop {
        let message = inbox.recv_timeout(Duration::from_millis(2));
        if let Some(hint) = progress.tick(Duration::from_secs_f32(now())) {
            run.shown.push((now(), hint));
        }
        if cancel_if(now(), &run.shown) && progress.close() {
            cancel.store(true, Ordering::SeqCst);
            run.ended_at = now();
            watch_until = Some(Instant::now() + watch_after);
        }
        match message {
            Ok(Message::Event(event)) if progress.accept(&event) => run.shown.push((now(), event)),
            Ok(Message::End(result)) => {
                if progress.close() {
                    run.ended_at = now();
                    watch_until = Some(Instant::now());
                }
                run.result = Some(result);
            }
            _ => {}
        }
        if run.result.is_some() && watch_until.is_some_and(|until| Instant::now() >= until) {
            break;
        }
    }
    worker.join().unwrap();
    run
}

/// WinHTTP는 시간 초과를 PC 전체에서 약 4초마다 한 번만 확인한다(이 PC에서 잰 값). 제한이 지난 뒤
/// 4초 남짓 늦게 끝나므로, 120초와 150초를 구분하려면 배율이 작아야 한다. PC가 바쁠 때 4.7초까지 나왔다.
const TICK_S: f32 = 5.5;

#[test]
fn timed_slow_first_bytes_follow_the_loopback_and_remote_limits() {
    let timeout = Some(Err(AnswerError::Stream(StreamError::Transport(
        TransportError::Timeout,
    ))));
    std::thread::scope(|scope| {
        for before_header in [true, false] {
            for loopback in [true, false] {
                let timeout = timeout.clone();
                scope.spawn(move || {
                    const SCALE: i32 = 5;
                    let server = Server::start(move |_, stream| {
                        let delay = Duration::from_secs(150) / SCALE as u32;
                        if before_header {
                            std::thread::sleep(delay);
                        }
                        stream_head(stream);
                        if !before_header {
                            std::thread::sleep(delay);
                        }
                        chunk(stream, &format!("{}{DONE}", text("답")));
                        end_chunks(stream);
                    });
                    let target = target(&server);
                    let target = if loopback {
                        target
                    } else {
                        target.into_remote()
                    };
                    let run = run_ui(target, loopback, SCALE, |_, _| false, Duration::ZERO);
                    if loopback {
                        // 루프백: 5초에 안내하고 150초에 정상 완료
                        assert_eq!(run.result, Some(Ok("답".into())), "헤더 전 {before_header}");
                        let [(hint_at, hint), (text_at, answer)] = &run.shown[..] else {
                            panic!("{:?}", run.shown)
                        };
                        assert_eq!(hint, &AnalysisEvent::LoadingHint);
                        assert_eq!(answer, &AnalysisEvent::Text("답".into()));
                        assert!((5.0..6.0).contains(hint_at), "{hint_at}");
                        assert!((150.0..155.0).contains(text_at), "{text_at}");
                    } else {
                        // 원격: 안내 없이 120초 제한에서 종료
                        assert_eq!(run.result, timeout, "헤더 전 {before_header}");
                        assert!(run.shown.is_empty());
                        let latest = 120.0 + TICK_S * SCALE as f32;
                        assert!((119.0..latest).contains(&run.ended_at), "{}", run.ended_at);
                    }
                });
            }
            // 루프백에서 끝내 응답이 없으면 180초 제한에서 종료
            let timeout = timeout.clone();
            scope.spawn(move || {
                const SCALE: i32 = 15;
                let server = Server::start(move |_, stream| {
                    if !before_header {
                        stream_head(stream);
                    }
                    let _ = stream.set_read_timeout(None);
                    let _ = stream.read(&mut [0u8; 1]);
                });
                let run = run_ui(target(&server), true, SCALE, |_, _| false, Duration::ZERO);
                assert_eq!(run.result, timeout, "헤더 전 {before_header}");
                assert_eq!(run.shown.len(), 1);
                let latest = 180.0 + TICK_S * SCALE as f32;
                assert!((179.0..latest).contains(&run.ended_at), "{}", run.ended_at);
            });
        }
    });
}

/// 취소하면 화면은 바로 풀리고, 그 뒤 도착한 조각은 읽지도 보여 주지도 않는다.
#[test]
fn timed_cancelling_frees_the_screen_and_drops_late_pieces() {
    for before_header in [true, false] {
        let server = Server::start(move |_, stream| {
            if !before_header {
                stream_head(stream);
                chunk(stream, &text("가"));
            }
            std::thread::sleep(Duration::from_millis(500));
            if before_header {
                stream_head(stream);
            }
            chunk(stream, &text("늦음"));
            std::thread::sleep(Duration::from_millis(100));
            chunk(stream, &format!("{}{DONE}", text("더 늦음")));
            end_chunks(stream);
        });
        let run = run_ui(
            target(&server),
            true,
            100,
            // 프로세스의 첫 요청은 WinHTTP 준비에 0.5초쯤 걸리므로 시각만으로 정하지 않는다.
            |now, shown| {
                let waiting = if before_header {
                    server.requests().len() == 1
                } else {
                    shown
                        .iter()
                        .any(|(_, e)| matches!(e, AnalysisEvent::Text(_)))
                };
                now >= 20.0 && waiting
            },
            Duration::from_millis(800),
        );
        assert!(run.ended_at >= 20.0);
        let texts: Vec<_> = run
            .shown
            .iter()
            .filter(|(_, e)| matches!(e, AnalysisEvent::Text(_)))
            .collect();
        assert_eq!(texts.len(), usize::from(!before_header), "{texts:?}");
        assert!(run.shown.iter().all(|(at, _)| *at <= run.ended_at));
        let cancelled = StreamError::Transport(TransportError::Cancelled).into();
        assert_eq!(run.result, Some(Err(cancelled)));
        assert_eq!((server.connections(), server.requests().len()), (1, 1));
    }
}

/// 취소 뒤에는 BufRead가 다시 시도해도 WinHTTP를 더 읽지 않는다.
#[test]
fn a_failed_response_keeps_failing_without_reading_again() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", "line\nmore\n"));
    let cancel = AtomicBool::new(false);
    let mut response = send(&post(&target(&server)), &cancel).unwrap();
    cancel.store(true, Ordering::SeqCst);
    let mut line = String::new();
    let error = BufReader::new(&mut response)
        .read_line(&mut line)
        .unwrap_err();
    assert_ne!(error.kind(), io::ErrorKind::Interrupted);
    cancel.store(false, Ordering::SeqCst);
    assert!(response.read(&mut [0u8; 8]).is_err());
    assert_eq!(line, "");
}

#[test]
fn an_unreachable_server_is_a_connect_error() {
    // 연결된 소켓의 포트는 듣지 않으므로 거부되고, 쥐고 있는 동안 다른 프로그램이 받지 못한다.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let held = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let port = held.local_addr().unwrap().port();
    let target = normalize_endpoint(&format!("http://127.0.0.1:{port}"))
        .unwrap()
        .chat();
    let run = run_ui(target, false, 100, |_, _| false, Duration::ZERO);
    let refused = StreamError::Transport(TransportError::Connect).into();
    assert_eq!(run.result, Some(Err(refused)));
}

#[test]
fn progress_only_moves_forward() {
    let text = AnalysisEvent::Text("가".into());
    let six = Duration::from_secs(6);
    let mut progress = Progress::new(true);
    assert_eq!(progress.tick(Duration::from_millis(4999)), None);
    assert!(progress.accept(&AnalysisEvent::Thinking));
    // 이미 추론이나 본문이 시작됐으면 늦은 타이머가 되돌리지 않는다.
    assert_eq!(progress.tick(six), None);
    assert!(progress.accept(&text) && progress.accept(&text));
    assert!(!progress.accept(&AnalysisEvent::Thinking));
    assert_eq!(progress.tick(six), None);
    assert!(progress.close() && !progress.close());
    assert!(!progress.accept(&text));

    let mut waiting = Progress::new(true);
    assert_eq!(waiting.tick(six), Some(AnalysisEvent::LoadingHint));
    assert_eq!(waiting.tick(six), None);
    assert_eq!(Progress::new(false).tick(six), None);
}

/// `[DONE]`을 받은 뒤에도 본문 끝과 이미 받은 뒤쪽 내용을 확인한다.
#[test]
fn what_follows_done_can_still_refuse_the_answer() {
    let sized = |body: &str, extra: usize| {
        let body = body.to_string();
        let server = Server::start(move |_, stream| {
            let length = body.len() + extra;
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {length}\r\n\r\n{body}");
        });
        receive(&server).0
    };
    let chunked = |body: &str| {
        let body = body.to_string();
        let server = Server::start(move |_, stream| {
            stream_head(stream);
            chunk(stream, &body);
            end_chunks(stream);
        });
        receive(&server)
    };
    let done = format!("{}{DONE}", text("A"));
    let network = AnswerError::Stream(StreamError::Transport(TransportError::Network));
    assert_eq!(sized(&done, 10), Err(network));
    assert_eq!(sized(&done, 1), Err(network));
    assert_eq!(sized(&done, 0), Ok("A".into()));

    let usage = data(json!({ "choices": [], "usage": {} }));
    let error = data(json!({ "error": { "message": "x" } }));
    for (tail, expected) in [
        (format!("{usage}{DONE}: 주석\n\n"), Ok("A".to_string())),
        (error, Err(AnswerError::Server)),
        ("event: error\ndata: x\n\n".into(), Err(AnswerError::Server)),
        (text("B"), Err(AnswerError::Contradiction)),
        (finish("length"), Err(AnswerError::LengthLimit)),
        ("data: {broken\n\n".into(), Err(AnswerError::Malformed)),
    ] {
        let body = format!("{done}{tail}");
        assert_eq!(sized(&body, 0), expected, "길이를 앎 {tail}");
        let (result, seen) = chunked(&body);
        assert_eq!(result, expected, "chunked {tail}");
        // 뒤에 온 본문은 화면에도 내보내지 않는다.
        assert_eq!(seen, [AnalysisEvent::Text("A".into())]);
    }
}

/// 길이를 모르는 응답은 서버가 연결을 열어 두어도 `[DONE]`에서 바로 끝난다.
#[test]
fn timed_done_without_a_length_does_not_wait_for_the_server() {
    // 뒤쪽 이벤트가 덜 온 경우에도 나머지를 기다리지 않는다.
    for tail in ["", "data: {\"cho"] {
        let (release, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let server = Server::start(move |_, stream| {
            stream_head(stream);
            chunk(stream, &format!("{}{DONE}{tail}", text("A")));
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
            end_chunks(stream);
        });
        let started = Instant::now();
        assert_eq!(receive(&server).0, Ok("A".into()));
        assert!(started.elapsed() < Duration::from_secs(5), "{tail:?}");
        drop(release);
    }
}

#[test]
fn error_events_and_ambiguous_choices_are_refused() {
    let read = |stream: String| {
        let never = AtomicBool::new(false);
        read_compat_answer(BufReader::new(stream.as_bytes()), None, &never, |_| {})
    };
    let choices = |list: serde_json::Value| {
        read(format!(
            "{}{}{DONE}",
            text("A"),
            data(json!({ "choices": list }))
        ))
    };
    let piece = |index: serde_json::Value| json!({ "index": index, "delta": { "content": "x" } });
    let unnamed = json!({ "delta": { "content": "x" } });
    let length = json!({ "index": 0, "delta": {}, "finish_reason": "length" });

    for payload in ["[DONE]", "", "{}", "not json"] {
        let stream = format!("{}event: error\ndata: {payload}\n\n{DONE}", text("A"));
        assert_eq!(read(stream), Err(AnswerError::Server), "{payload}");
    }
    for (list, expected) in [
        (json!([]), Ok("A")),
        (json!([unnamed]), Ok("Ax")),
        (json!([piece(json!(0))]), Ok("Ax")),
        (json!([piece(json!(1))]), Ok("A")),
        (json!([piece(json!(1)), piece(json!(0))]), Ok("Ax")),
        (json!([unnamed, length]), Err(AnswerError::LengthLimit)),
        (json!([length, unnamed]), Err(AnswerError::LengthLimit)),
        (json!([unnamed, unnamed]), Err(AnswerError::Malformed)),
        (
            json!([unnamed, piece(json!(1))]),
            Err(AnswerError::Malformed),
        ),
        (
            json!([piece(json!(1)), piece(json!(2))]),
            Err(AnswerError::Malformed),
        ),
        (
            json!([piece(json!(0)), piece(json!(0))]),
            Err(AnswerError::Malformed),
        ),
        (json!([piece(json!("0"))]), Err(AnswerError::Malformed)),
        (json!([1]), Err(AnswerError::Malformed)),
        (json!([null]), Err(AnswerError::Malformed)),
    ] {
        let shown = list.to_string();
        assert_eq!(choices(list), expected.map(String::from), "{shown}");
    }
}

/// 이 조각들로 온 답변을 키를 알고 읽는다. 전체 답변, 화면에 차례로 나온 글, 남은 끝을 돌려준다.
fn read_with_key(
    pieces: &[&str],
    key: &str,
    end: &str,
) -> (Result<String, AnswerError>, String, String) {
    let endpoint = normalize_endpoint("http://127.0.0.1:1").unwrap();
    let key = CompatKey::bind(&endpoint, key).unwrap();
    let stream: String = pieces.iter().map(|piece| text(piece)).collect();
    let stream = stream + end;
    let (mut shown, mut held) = (String::new(), String::new());
    let never = AtomicBool::new(false);
    let reader = BufReader::new(stream.as_bytes());
    let answer = read_compat_answer(reader, key.as_ref(), &never, |event| match event {
        AnalysisEvent::Text(piece) => {
            assert!(!piece.is_empty());
            shown.push_str(&piece);
            held.clear();
        }
        AnalysisEvent::Held(rest) => held = rest,
        _ => panic!("다른 사건"),
    });
    (answer, shown, held)
}

/// 규칙을 어긴 서버가 키를 되돌려 주어도 어디서 나뉘었든 같은 표시로 바뀐다. 정상 글은 그대로다.
#[test]
fn an_echoed_key_is_masked_wherever_the_pieces_are_cut() {
    let stop = format!("{}{DONE}", finish("stop"));
    let check = |pieces: &[&str], key: &str, expected: &str| {
        let (answer, shown, held) = read_with_key(pieces, key, &stop);
        assert_eq!(answer.as_deref(), Ok(expected), "{pieces:?}");
        assert_eq!(shown + &held, expected, "{pieces:?}");
        // 끝나지 않은 답도 같은 글이 남는다.
        let (answer, shown, held) = read_with_key(pieces, key, "");
        assert_eq!(answer, Err(AnswerError::Incomplete));
        assert_eq!(shown + &held, expected, "{pieces:?}");
    };
    // 자기 앞부분이 되풀이되는 키도 넣는다.
    for key in [FAKE_KEY, "abcabcabd", "aaaaaaaa", "[***][**"] {
        let near = format!("{}#{}", &key[..key.len() - 1], &key[1..]);
        let cases = [
            (format!("앞 {key} 뒤"), "앞 [***] 뒤".to_string()),
            (key.to_string(), "[***]".to_string()),
            (format!("{key}가{key}"), "[***]가[***]".to_string()),
            (format!("{key}{key}"), "[***][***]".to_string()),
            // 앞부분만 같은 글, 한글이 섞인 글
            (format!("한글{near}끝"), format!("한글{near}끝")),
            (
                format!("가{}나", &key[..key.len() - 1]),
                format!("가{}나", &key[..key.len() - 1]),
            ),
        ];
        for (sent, expected) in &cases {
            let cuts: Vec<usize> = (0..=sent.len())
                .filter(|at| sent.is_char_boundary(*at))
                .collect();
            for (n, &one) in cuts.iter().enumerate() {
                for &two in &cuts[n..] {
                    let pieces = [&sent[..one], &sent[one..two], &sent[two..]];
                    check(&pieces, key, expected);
                }
            }
            let letters: Vec<String> = sent.chars().map(String::from).collect();
            let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
            check(&letters, key, expected);
        }
    }

    // 키의 앞부분에서 끝나면 8자부터 가린다.
    for length in 1..FAKE_KEY.len() {
        let expected = if length < 8 {
            &FAKE_KEY[..length]
        } else {
            "[***]"
        };
        check(
            &["끝 ", &FAKE_KEY[..length]],
            FAKE_KEY,
            &format!("끝 {expected}"),
        );
    }
    // 8자보다 짧은 키는 찾지 않고, 8자는 찾는다.
    check(&["the ", "1234567", " end"], "1234567", "the 1234567 end");
    check(&["the ", "12345678", " end"], "12345678", "the [***] end");
    // 키 없이 보낸 요청은 그대로 받는다.
    check(&[FAKE_KEY], " ", FAKE_KEY);
}

/// 키가 아닌 글자가 오면 잡아 둔 글을 바로 내보낸다.
#[test]
fn an_ordinary_answer_is_not_delayed() {
    let mut seen = Vec::new();
    let stream = format!("{}{}{}{DONE}", text("is"), text(" it"), text(" s"));
    let endpoint = normalize_endpoint("http://127.0.0.1:1").unwrap();
    let key = CompatKey::bind(&endpoint, FAKE_KEY).unwrap();
    let reader = BufReader::new(stream.as_bytes());
    let never = AtomicBool::new(false);
    let answer = read_compat_answer(reader, key.as_ref(), &never, |e| seen.push(e));
    assert_eq!(answer, Ok("is it s".into()));
    let expected = [
        AnalysisEvent::Text("i".into()),
        AnalysisEvent::Held("s".into()),
        AnalysisEvent::Text("s it".into()),
        AnalysisEvent::Text(" ".into()),
        AnalysisEvent::Held("s".into()),
    ];
    assert!(seen == expected);
}
