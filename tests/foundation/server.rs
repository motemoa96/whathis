//! 루프백 가짜 HTTP·TLS 서버

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone)]
pub struct Request {
    pub head: String,
    pub body: Vec<u8>,
}

impl Request {
    pub fn first_line(&self) -> &str {
        self.head.lines().next().unwrap_or_default()
    }

    pub fn header(&self, name: &str) -> Vec<&str> {
        let fields = self.head.lines().skip(1).filter_map(|l| l.split_once(':'));
        fields
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .collect()
    }
}

pub struct Server {
    pub port: u16,
    address: SocketAddr,
    connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Request>>>,
    stopped: Arc<AtomicBool>,
}

impl Server {
    pub fn start(respond: impl Fn(&Request, &mut TcpStream) + Send + Sync + 'static) -> Self {
        Self::bind("127.0.0.1:0", respond)
    }

    pub fn bind(
        address: &str,
        respond: impl Fn(&Request, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
        let log = requests.clone();
        Self::raw(address, requests, move |mut stream| {
            if let Some(request) = read_request(&mut stream) {
                log.lock().unwrap().push(request.clone());
                respond(&request, &mut stream);
            }
        })
    }

    pub fn raw(
        address: &str,
        requests: Arc<Mutex<Vec<Request>>>,
        handle: impl Fn(TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind(address).unwrap();
        let address = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::new(AtomicBool::new(false));
        let (count, stop, handle) = (connections.clone(), stopped.clone(), Arc::new(handle));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                count.fetch_add(1, Ordering::SeqCst);
                stream.set_nodelay(true).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let handle = handle.clone();
                std::thread::spawn(move || handle(stream));
            }
        });
        Self {
            port: address.port(),
            address,
            connections,
            requests,
            stopped,
        }
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.address);
    }
}

/// 머리글과 Content-Length만큼의 본문을 읽는다. 남기고 닫으면 상대 쪽에서 연결이 끊긴다.
fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&bytes[..at]).into_owned();
            let mut request = Request {
                head,
                body: bytes[at + 4..].to_vec(),
            };
            let length = request
                .header("content-length")
                .first()
                .map_or(0, |v| v.parse().unwrap());
            if request.body.len() >= length {
                request.body.truncate(length);
                return Some(request);
            }
        }
        match stream.read(&mut buffer) {
            Ok(n) if n > 0 => bytes.extend_from_slice(&buffer[..n]),
            _ => return None,
        }
    }
}

pub fn reply(stream: &mut TcpStream, status: &str, headers: &str, body: &str) {
    let length = body.len();
    let text = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n{headers}\r\n{body}");
    let _ = stream.write_all(text.as_bytes());
}

pub fn stream_head(stream: &mut TcpStream) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: Text/Event-Stream; charset=utf-8\r\nTransfer-Encoding: chunked\r\n\r\n";
    let _ = stream.write_all(head.as_bytes());
}

pub fn chunk(stream: &mut TcpStream, text: &str) {
    let framed = format!("{:x}\r\n{text}\r\n", text.len());
    let _ = stream.write_all(framed.as_bytes());
    let _ = stream.flush();
}

pub fn end_chunks(stream: &mut TcpStream) {
    let _ = stream.write_all(b"0\r\n\r\n");
}

// 양자 내성 알고리즘이 없다는 이유로 폐기 표시됐다. 루프백 시험 서버에는 영향이 없다.
#[allow(deprecated)]
pub fn tls_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// 신뢰할 수 없는 자체 서명 인증서로 응답하는 서버. 복호화한 바이트 수를 함께 돌려준다.
pub fn untrusted_tls(name: &str) -> (Server, Arc<AtomicUsize>) {
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    let made = rcgen::generate_simple_self_signed([name.to_string()]).unwrap();
    let private = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
    let provider = Arc::new(tls_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], PrivateKeyDer::Pkcs8(private))
        .unwrap();
    let config = Arc::new(config);
    let received = Arc::new(AtomicUsize::new(0));
    let count = received.clone();
    let server = Server::raw("127.0.0.1:0", Arc::default(), move |mut socket| {
        let mut tls = rustls::ServerConnection::new(config.clone()).unwrap();
        while tls.complete_io(&mut socket).is_ok() {
            let mut plain = [0u8; 4096];
            match tls.reader().read(&mut plain) {
                Ok(0) => return,
                Ok(n) => {
                    count.fetch_add(n, Ordering::SeqCst);
                }
                Err(_) => {}
            }
        }
    });
    (server, received)
}
