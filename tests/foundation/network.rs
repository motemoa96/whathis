//! 주소 규칙, 리디렉션·쿠키·자동 인증 차단, 인증서, 시간 제한 설정값

use crate::foundation::http::*;
use crate::foundation::secrets::CompatKey;
use crate::server::{reply, tls_provider, untrusted_tls, Server};
use crate::FAKE_KEY;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn endpoint(address: &str) -> Endpoint {
    normalize_endpoint(address).unwrap()
}

fn fake_key(endpoint: &Endpoint) -> CompatKey {
    CompatKey::bind(endpoint, FAKE_KEY).unwrap().unwrap()
}

/// GET(목록)과 POST(추론)를 한 번씩 보낸다.
fn both(endpoint: &Endpoint, key: Option<&CompatKey>) -> [Result<u16, TransportError>; 2] {
    let cancel = AtomicBool::new(false);
    let (models, chat) = (endpoint.models(), endpoint.chat());
    [
        HttpRequest {
            target: &models,
            key,
            body: Body::Get,
            wait: Wait::List,
        },
        HttpRequest {
            target: &chat,
            key,
            body: Body::Json(b"{}"),
            wait: Wait::Answer,
        },
    ]
    .map(|request| send(&request, &cancel).map(|response| response.status))
}

#[test]
fn addresses_are_completed_or_refused_before_any_request() {
    let chat = "/chat/completions";
    for (raw, canonical, models) in [
        ("http://127.0.0.1:11434", "http://127.0.0.1:11434/v1", "/v1"),
        (
            " http://localhost:1234/ ",
            "http://localhost:1234/v1",
            "/v1",
        ),
        ("http://[::1]:8080/v1", "http://[::1]:8080/v1", "/v1"),
        ("http://127.0.0.1/v1/", "http://127.0.0.1:80/v1", "/v1"),
        (
            "https://Example.invalid",
            "https://example.invalid:443/v1",
            "/v1",
        ),
        (
            "https://example.invalid:8443/proxy/v1",
            "https://example.invalid:8443/proxy/v1",
            "/proxy/v1",
        ),
        (
            "https://192.0.2.1/v1/chat/completions/",
            "https://192.0.2.1:443/v1",
            "/v1",
        ),
        (
            "https://[2001:db8::1]/a/chat/completions",
            "https://[2001:db8::1]:443/a",
            "/a",
        ),
        ("https://localhost/v1", "https://localhost:443/v1", "/v1"),
    ] {
        let endpoint = endpoint(raw);
        assert_eq!(endpoint.canonical(), format!("{canonical}{chat}"), "{raw}");
        assert!(endpoint
            .canonical()
            .starts_with(&format!("{}/", endpoint.origin())));
        assert_eq!(endpoint.models().path(), format!("{models}/models"));
        // 정규화한 값을 다시 넣어도 같다.
        assert_eq!(normalize_endpoint(&endpoint.canonical()), Ok(endpoint));
    }

    // 다른 PC로 가는 HTTP와, 루프백처럼 보이게 만든 표기
    for raw in [
        "http://192.168.0.10:11434/v1",
        "http://10.0.0.1",
        "http://example.invalid/v1",
        "http://localhost.example.invalid/v1",
        "http://127.0.0.1.example.invalid/v1",
        "http://localhost./v1",
        "http://LOCALHOST/v1",
        "http://127.0.0.2/v1",
        "http://127.1/v1",
        "http://127.0.1/v1",
        "http://2130706433/v1",
        "http://0x7f000001/v1",
        "http://0x7f.0.0.1/v1",
        "http://0177.0.0.1/v1",
        "http://127.0.0.1./v1",
        "http://127.000.000.001/v1",
        "http://0.0.0.0/v1",
        "http://[::]/v1",
        "http://[0:0:0:0:0:0:0:1]/v1",
        "http://[::ffff:127.0.0.1]/v1",
        "http://[fe80::1]/v1",
    ] {
        assert_eq!(
            normalize_endpoint(raw),
            Err(AddressError::RemoteHttp),
            "{raw}"
        );
    }

    for raw in [
        "",
        "   ",
        "127.0.0.1:11434/v1",
        "ftp://127.0.0.1/v1",
        "HTTP://127.0.0.1/v1",
        "http:/127.0.0.1/v1",
        "http:127.0.0.1/v1",
        "http:///127.0.0.1/v1",
        "http://",
        "http://:80/v1",
        "http://127.0.0.1:/v1",
        "http://127.0.0.1:0/v1",
        "http://127.0.0.1:080/v1",
        "http://127.0.0.1:65536/v1",
        "http://127.0.0.1:80:80/v1",
        "http://user@127.0.0.1/v1",
        "http://127.0.0.1@example.invalid/v1",
        "http://127.0.0.1/v1?x=1",
        "http://127.0.0.1/v1#x",
        "http://127.0.0.1\\@example.invalid/v1",
        "http://127.0.0.1/v1\\x",
        "http://127.0.0.1/v1\r\nX: 1",
        "http://127.0.0.1/a b/v1",
        "http://127.0.0.1/a/../v1",
        "http://127.0.0.1/./v1",
        "http://127.0.0.1/%2e%2e/v1",
        "http://127.0.0.1/%76%31",
        "http://127.0.0.1//v1",
        "http://127.0.0.1/v1//",
        "http://127.0.0.1/v2",
        "http://127.0.0.1/xv1",
        "http://127.0.0.1/api/chat",
        "http://127.0.0.1/xchat/completions/x",
        "http://１２７.0.0.1/v1",
        "https://ex%61mple.invalid/v1",
        "https://example.invalid./v1",
        "https://127.1/v1",
        "https://0x7f000001/v1",
        "https://[0:0:0:0:0:0:0:1]/v1",
        "https://[fe80::1%25eth0]/v1",
    ] {
        assert_eq!(
            normalize_endpoint(raw),
            Err(AddressError::Invalid),
            "{raw:?}"
        );
    }
}

/// 줄바꿈과 탭은 공백 정리로 사라지기 전에 거부한다.
#[test]
fn control_characters_around_an_address_are_refused() {
    let address = "http://127.0.0.1:11434/v1";
    assert!(normalize_endpoint(&format!("  {address}  ")).is_ok());
    for control in ["\n", "\r\n", "\t", "\0", "\u{b}", "\u{7f}", "\u{85}"] {
        for raw in [format!("{address}{control}"), format!("{control}{address}")] {
            assert_eq!(
                normalize_endpoint(&raw),
                Err(AddressError::Invalid),
                "{raw:?}"
            );
        }
    }
}

#[test]
fn loopback_http_works_in_all_three_spellings_with_and_without_a_key() {
    let ok = |_: &_, stream: &mut _| reply(stream, "200 OK", "Set-Cookie: a=1\r\n", "{}");
    let v4 = Server::start(ok);
    let v6 = Server::bind("[::1]:0", ok);
    for (server, host) in [(&v4, "127.0.0.1"), (&v4, "localhost"), (&v6, "[::1]")] {
        let endpoint = endpoint(&format!("http://{host}:{}", server.port));
        let key = fake_key(&endpoint);
        for key in [None, Some(&key)] {
            let before = server.requests().len();
            assert_eq!(both(&endpoint, key), [Ok(200); 2]);
            let seen = server.requests().split_off(before);
            let lines: Vec<_> = seen.iter().map(|r| r.first_line()).collect();
            assert_eq!(
                lines,
                [
                    "GET /v1/models HTTP/1.1",
                    "POST /v1/chat/completions HTTP/1.1"
                ]
            );
            let expected = Vec::from_iter(key.map(|_| format!("Bearer {FAKE_KEY}")));
            for request in &seen {
                assert_eq!(request.header("authorization"), expected);
                assert_eq!(request.header("cookie"), [] as [&str; 0]);
            }
            assert_eq!(
                (seen[0].body.len(), seen[1].body.as_slice()),
                (0, &b"{}"[..])
            );
            assert_eq!(seen[0].header("content-type"), [] as [&str; 0]);
            assert_eq!(seen[1].header("content-type"), ["application/json"]);
        }
    }
}

#[test]
fn redirects_never_reach_a_second_request() {
    let second = Server::start(|_, stream| reply(stream, "200 OK", "", "{}"));
    for status in ["301 M", "302 F", "303 S", "307 T", "308 P"] {
        for same_host in [false, true] {
            let port = second.port;
            let first = Server::start(move |_, stream| {
                let to = if same_host {
                    String::new()
                } else {
                    format!("http://127.0.0.1:{port}")
                };
                reply(stream, status, &format!("Location: {to}/v1/models\r\n"), "");
            });
            let endpoint = endpoint(&format!("http://127.0.0.1:{}", first.port));
            let key = fake_key(&endpoint);
            assert_eq!(
                both(&endpoint, Some(&key)),
                [Err(TransportError::Redirected); 2]
            );
            assert_eq!((first.connections(), first.requests().len()), (2, 2));
        }
    }
    assert_eq!(second.connections(), 0);
}

#[test]
fn login_challenges_get_no_windows_credentials() {
    for (status, header) in [
        ("401 U", "WWW-Authenticate"),
        ("407 P", "Proxy-Authenticate"),
    ] {
        let server = Server::start(move |_, stream| {
            let offers =
                format!("{header}: Negotiate\r\n{header}: NTLM\r\n{header}: Basic realm=\"x\"\r\n");
            reply(stream, status, &offers, "");
        });
        let endpoint = endpoint(&format!("http://localhost:{}", server.port));
        let key = fake_key(&endpoint);
        for key in [None, Some(&key)] {
            let before = server.requests().len();
            // 407도 상태를 그대로 받거나 오류로 끝난다. 다시 보내지 않는 것이 조건이다.
            for result in both(&endpoint, key) {
                assert!(result.is_err() || matches!(result, Ok(401 | 407)));
            }
            let seen = server.requests().split_off(before);
            assert_eq!(seen.len(), 2, "{status}");
            for request in seen {
                let expected = Vec::from_iter(key.map(|_| format!("Bearer {FAKE_KEY}")));
                assert_eq!(request.header("authorization"), expected);
                assert_eq!(request.header("proxy-authorization"), [] as [&str; 0]);
            }
        }
        assert_eq!(server.connections(), 4);
    }
}

#[test]
fn a_key_for_another_address_is_stopped_before_connecting() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", "{}"));
    let here = endpoint(&format!("http://127.0.0.1:{}/v1", server.port));
    let elsewhere = [
        "http://127.0.0.1:1/v1".to_string(),
        format!("http://127.0.0.1:{}/proxy/v1", server.port),
        format!("http://localhost:{}/v1", server.port),
        format!("https://127.0.0.1:{}/v1", server.port),
    ];
    for other in elsewhere {
        let key = fake_key(&endpoint(&other));
        assert_eq!(both(&here, Some(&key)), [Err(TransportError::Blocked); 2]);
    }
    assert_eq!(server.connections(), 0);
}

#[test]
fn an_untrusted_certificate_receives_no_http_bytes() {
    // 이름이 맞는 자체 서명 인증서와 이름까지 틀린 인증서
    for name in ["localhost", "wrong.invalid"] {
        let (server, received) = untrusted_tls(name);
        for host in ["localhost", "127.0.0.1"] {
            let endpoint = endpoint(&format!("https://{host}:{}/v1", server.port));
            let key = fake_key(&endpoint);
            for key in [None, Some(&key)] {
                let before = server.connections();
                assert_eq!(both(&endpoint, key), [Err(TransportError::Certificate); 2]);
                assert!(server.connections() >= before + 2, "실제로 접속했어야 한다");
            }
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(received.load(Ordering::SeqCst), 0);
    }
}

/// 인증서 시험의 0바이트가 서버 결함 때문이 아닌지 확인한다. 검사를 끈 클라이언트로 같은 서버에
/// 보내면 바이트가 집계돼야 한다.
#[test]
fn the_tls_server_does_count_plaintext() {
    use std::io::Write;
    use std::sync::Arc;
    #[derive(Debug)]
    struct TrustAnything;
    use rustls::client::danger::*;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    impl ServerCertVerifier for TrustAnything {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Ok(HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Ok(HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            tls_provider()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }
    let (server, received) = untrusted_tls("localhost");
    let provider = Arc::new(tls_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(TrustAnything))
        .with_no_client_auth();
    let name = ServerName::try_from("localhost").unwrap();
    let mut tls = rustls::ClientConnection::new(Arc::new(config), name).unwrap();
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", server.port)).unwrap();
    rustls::Stream::new(&mut tls, &mut socket)
        .write_all(b"hello")
        .unwrap();
    let started = Instant::now();
    while received.load(Ordering::SeqCst) < 5 && started.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(received.load(Ordering::SeqCst), 5);
}

/// WinHTTP에서 다시 읽은 실제 적용값이다. 줄인 배율을 쓰지 않는다.
#[test]
fn receive_limits_are_applied_to_every_request() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", "{}"));
    let endpoint = endpoint(&format!("http://127.0.0.1:{}", server.port));
    let cancel = AtomicBool::new(false);
    let limit = |target: &Target, wait| {
        let request = HttpRequest {
            target,
            key: None,
            body: Body::Json(b"{}"),
            wait,
        };
        send(&request, &cancel).unwrap().receive_limit_ms
    };
    assert_eq!(limit(&endpoint.chat(), Wait::Answer), [180_000; 2]);
    assert_eq!(
        limit(&endpoint.chat().into_remote(), Wait::Answer),
        [120_000; 2]
    );
    assert_eq!(limit(&endpoint.models(), Wait::List), [10_000; 2]);
}

#[test]
fn a_cancelled_request_is_never_sent_and_bodies_are_capped() {
    let server = Server::start(|_, stream| reply(stream, "500 E", "", &"x".repeat(100_000)));
    let endpoint = endpoint(&format!("http://127.0.0.1:{}", server.port));
    let target = endpoint.models();
    let request = HttpRequest {
        target: &target,
        key: None,
        body: Body::Get,
        wait: Wait::List,
    };
    let cancel = AtomicBool::new(true);
    assert_eq!(
        send(&request, &cancel).err(),
        Some(TransportError::Cancelled)
    );
    assert_eq!(server.connections(), 0);

    cancel.store(false, Ordering::SeqCst);
    let read = |limit| {
        send(&request, &cancel)
            .unwrap()
            .read_all(limit)
            .map(|b| b.len())
    };
    assert_eq!(read(64 * 1024), Err(TransportError::TooLarge));
    assert_eq!(read(100_000), Ok(100_000));
}

#[test]
fn the_request_id_is_kept_only_when_it_is_a_plain_token() {
    for (sent, kept) in [
        ("X-Request-Id: req_a-1\r\n", Some("req_a-1")),
        ("X-Request-Id: <b>x</b>\r\n", None),
        ("", None),
    ] {
        let server = Server::start(move |_, stream| reply(stream, "200 OK", sent, "{}"));
        let target = endpoint(&format!("http://127.0.0.1:{}", server.port)).models();
        let request = HttpRequest {
            target: &target,
            key: None,
            body: Body::Get,
            wait: Wait::List,
        };
        let response = send(&request, &AtomicBool::new(false)).map(|r| r.request_id.clone());
        assert_eq!(response, Ok(kept.map(str::to_string)));
    }
}

/// 응답 뒤 예고 없이 연결을 닫는 서버다. 남은 연결을 다시 쓰면 일부 요청이 서버에 닿지 못한다.
#[test]
fn every_request_opens_its_own_connection() {
    let server = Server::start(|_, stream| reply(stream, "200 OK", "", "{}"));
    let endpoint = endpoint(&format!("http://127.0.0.1:{}", server.port));
    for _ in 0..50 {
        assert_eq!(both(&endpoint, None), [Ok(200); 2]);
    }
    assert_eq!(server.connections(), 100);
    for request in server.requests() {
        assert_eq!(request.header("connection"), ["Close"]);
    }
}
