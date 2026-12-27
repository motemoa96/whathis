//! 주소 규칙, WinHTTP 동기 전송, SSE 판독. 모든 연결이 함께 쓴다.
//! 요청은 한 번만 보낸다. 자동 이동(30x), 쿠키, 자동 인증을 끄지 못하면 보내지 않는다.

use super::secrets::{wipe, CompatKey};
use std::ffi::c_void;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use url::{Host, Url};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::Networking::WinHttp::*;

const CHAT: &str = "/chat/completions";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressError {
    /// 형식이 모호하거나 지원하지 않는 경로다.
    Invalid,
    /// 다른 PC로 가는 http 주소다.
    RemoteHttp,
}

/// 검사를 통과한 호환 서버 주소. 전송, 표시, 키 결합이 모두 이 값을 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    secure: bool,
    /// 표시용 호스트. IPv6는 대괄호를 포함한다.
    host: String,
    port: u16,
    path: String,
}

/// 앞뒤 공백만 정리하고, 파서가 고쳐 읽을 여지가 있는 표기는 모두 거부한다.
pub fn normalize_endpoint(raw: &str) -> Result<Endpoint, AddressError> {
    // 줄바꿈과 탭도 공백이라서 정리하기 전에 봐야 한다.
    if raw.contains(char::is_control) {
        return Err(AddressError::Invalid);
    }
    let raw = raw.trim();
    // 허용 문자에 %, \, ?, #, @, 공백, 제어 문자, 비 ASCII가 없다.
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~:/[]".contains(&b);
    if !raw.bytes().all(plain) {
        return Err(AddressError::Invalid);
    }
    let (secure, rest) = match (raw.strip_prefix("https://"), raw.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return Err(AddressError::Invalid),
    };
    let (authority, raw_path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (raw_host, raw_port) = match authority.rfind(':') {
        Some(at) if !authority.ends_with(']') => (&authority[..at], Some(&authority[at + 1..])),
        _ => (authority, None),
    };

    let url = Url::parse(raw).map_err(|_| AddressError::Invalid)?;
    let host = match url.host().ok_or(AddressError::Invalid)? {
        Host::Domain(name) => name.to_string(),
        Host::Ipv4(ip) => ip.to_string(),
        Host::Ipv6(ip) => format!("[{ip}]"),
    };
    let port = url.port_or_known_default().ok_or(AddressError::Invalid)?;
    let same_port = raw_port.is_none_or(|text| text == port.to_string());
    if raw_host.is_empty() {
        return Err(AddressError::Invalid);
    }
    if !secure && !matches!(raw_host, "127.0.0.1" | "[::1]" | "localhost") {
        return Err(AddressError::RemoteHttp);
    }
    // 127.1이나 0x7f000001처럼 파서가 다르게 바꿔 읽은 값은 받지 않는다.
    if !host.eq_ignore_ascii_case(raw_host) || host.ends_with('.') || !same_port || port == 0 {
        return Err(AddressError::Invalid);
    }

    let path = raw_path.strip_suffix('/').unwrap_or(raw_path);
    let resolved = url.path().strip_suffix('/').unwrap_or(url.path());
    if path != resolved || path.ends_with('/') || path.contains("//") {
        return Err(AddressError::Invalid);
    }
    let path = if path.is_empty() {
        format!("/v1{CHAT}")
    } else if path.ends_with("/v1") {
        format!("{path}{CHAT}")
    } else if path.ends_with(CHAT) {
        path.to_string()
    } else {
        return Err(AddressError::Invalid);
    };
    Ok(Endpoint {
        secure,
        host,
        port,
        path,
    })
}

impl Endpoint {
    /// 스킴, 호스트, 유효 포트. 전송 동의를 확인하는 단위다.
    pub fn origin(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        format!("{scheme}://{}:{}", self.host, self.port)
    }

    /// 연결 파일에 적는 형태의 주소. 화면에 보일 때 쓴다.
    pub fn base(&self) -> String {
        let path = self.path.strip_suffix(CHAT).unwrap_or(&self.path);
        format!("{}{path}", self.origin())
    }

    /// 추론 주소 전체. 키는 이 값에 묶인다.
    pub fn canonical(&self) -> String {
        format!("{}{}", self.origin(), self.path)
    }

    pub fn is_loopback(&self) -> bool {
        matches!(self.host.as_str(), "127.0.0.1" | "[::1]" | "localhost")
    }

    pub fn chat(&self) -> Target {
        self.target(self.path.clone())
    }

    pub fn models(&self) -> Target {
        let prefix = self.path.strip_suffix(CHAT).unwrap_or(&self.path);
        self.target(format!("{prefix}/models"))
    }

    /// 이 PC의 Ollama가 설치된 모델을 자세히 알려 주는 주소
    pub fn tags(&self) -> Target {
        self.target("/api/tags".to_string())
    }

    fn target(&self, path: String) -> Target {
        // http localhost를 이름으로 다시 찾지 않는다. https는 인증서 확인을 위해 이름을 지킨다.
        let connect_host = match self.host.as_str() {
            "localhost" if !self.secure => "127.0.0.1",
            host => host,
        };
        Target {
            secure: self.secure,
            loopback: self.is_loopback(),
            connect_host: connect_host.to_string(),
            port: self.port,
            path,
            bound_to: self.canonical(),
        }
    }
}

/// 요청 한 건이 갈 곳. `Endpoint`에서만 만들 수 있다.
pub struct Target {
    secure: bool,
    loopback: bool,
    connect_host: String,
    port: u16,
    path: String,
    bound_to: String,
}

impl Target {
    /// 원격 서버의 시간 제한을 루프백 가짜 서버로 시험한다.
    #[cfg(test)]
    pub fn into_remote(mut self) -> Self {
        self.loopback = false;
        self
    }

    #[cfg(test)]
    pub fn path(&self) -> &str {
        &self.path
    }
}

pub enum Body<'a> {
    /// 본문 없는 GET
    Get,
    Json(&'a [u8]),
    Form(&'a str),
}

#[derive(Clone, Copy)]
pub enum Wait {
    /// 추론. 루프백 180초, 원격 120초
    Answer,
    /// 모델 목록. 10초
    List,
}

pub struct HttpRequest<'a> {
    pub target: &'a Target,
    /// 없으면 Authorization 헤더를 만들지 않는다.
    pub key: Option<&'a CompatKey>,
    pub body: Body<'a>,
    pub wait: Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportError {
    Cancelled,
    /// 키가 다른 주소에 묶여 있거나 요청을 안전하게 만들 수 없어 보내지 않았다.
    Blocked,
    Connect,
    Certificate,
    Timeout,
    Redirected,
    TooLarge,
    Network,
}

/// `io::Error`에 담으려면 있어야 한다. 화면에 보일 문구는 `messages`에 있다.
impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

impl std::error::Error for TransportError {}

impl From<windows::core::Error> for TransportError {
    fn from(e: windows::core::Error) -> Self {
        let is = |code: u32| e.code() == WIN32_ERROR(code).to_hresult();
        if is(ERROR_WINHTTP_TIMEOUT) {
            TransportError::Timeout
        } else if is(ERROR_WINHTTP_SECURE_FAILURE) {
            TransportError::Certificate
        } else if is(ERROR_WINHTTP_CANNOT_CONNECT) || is(ERROR_WINHTTP_NAME_NOT_RESOLVED) {
            TransportError::Connect
        } else {
            TransportError::Network
        }
    }
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, TransportError> {
        if raw.is_null() {
            return Err(windows::core::Error::from_win32().into());
        }
        Ok(Self(raw))
    }

    fn option(&self) -> Option<*const c_void> {
        Some(self.0 as *const c_void)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

// 필드는 선언 순서대로 닫힌다. 요청, 연결, 세션 순서를 지킨다.
pub struct HttpResponse<'a> {
    request: Handle,
    _connection: Handle,
    _session: Handle,
    cancel: &'a AtomicBool,
    failed: Option<TransportError>,
    /// 서버가 알린 본문 길이 중 아직 받지 못한 크기. 길이를 알리지 않았으면 `None`이다.
    missing: Option<u64>,
    pub status: u16,
    /// 매개변수를 뺀 소문자 형식. 예: text/event-stream
    pub content_type: String,
    /// 서버가 준 요청 번호. 오류를 서버 쪽에서 찾을 때만 쓴다.
    pub request_id: Option<String>,
    #[cfg(test)]
    pub receive_limit_ms: [u32; 2],
}

pub fn send<'a>(
    request: &HttpRequest<'_>,
    cancel: &'a AtomicBool,
) -> Result<HttpResponse<'a>, TransportError> {
    #[cfg(not(test))]
    let scale = 1;
    #[cfg(test)]
    let scale = {
        let ports = SCALED_PORTS.lock().unwrap();
        let found = ports.iter().find(|(port, _)| *port == request.target.port);
        found.map_or(1, |(_, scale)| *scale)
    };
    send_scaled(request, cancel, scale)
}

/// 시험에서 이 포트로 가는 요청만 대기 시간을 줄인다.
#[cfg(test)]
pub static SCALED_PORTS: std::sync::Mutex<Vec<(u16, i32)>> = std::sync::Mutex::new(Vec::new());

/// `scale`은 시험에서 긴 대기를 같은 비율로 줄이는 값이다. 실제 전송은 항상 1이다.
pub(crate) fn send_scaled<'a>(
    request: &HttpRequest<'_>,
    cancel: &'a AtomicBool,
    scale: i32,
) -> Result<HttpResponse<'a>, TransportError> {
    let target = request.target;
    let (method, content_type, body): (_, _, &[u8]) = match request.body {
        Body::Get => ("GET", None, &[]),
        Body::Json(json) => ("POST", Some("application/json"), json),
        Body::Form(form) => (
            "POST",
            Some("application/x-www-form-urlencoded"),
            form.as_bytes(),
        ),
    };
    let body_len = u32::try_from(body.len()).map_err(|_| TransportError::TooLarge)?;
    let mut headers: Vec<u16> = Vec::new();
    if let Some(kind) = content_type {
        headers.extend(format!("Content-Type: {kind}\r\n").encode_utf16());
    }
    if let Some(key) = request.key {
        if key.bound_to() != target.bound_to {
            return Err(TransportError::Blocked);
        }
        headers.extend("Authorization: Bearer ".encode_utf16());
        headers.extend(key.secret().expose().encode_utf16());
        headers.extend("\r\n".encode_utf16());
    }
    let result = unsafe {
        exchange(
            target,
            method,
            &headers,
            body,
            body_len,
            request.wait,
            scale,
            cancel,
        )
    };
    if request.key.is_some() {
        wipe(&mut headers);
    }
    result
}

#[allow(clippy::too_many_arguments)]
unsafe fn exchange<'a>(
    target: &Target,
    method: &str,
    headers: &[u16],
    body: &[u8],
    body_len: u32,
    wait: Wait,
    scale: i32,
    cancel: &'a AtomicBool,
) -> Result<HttpResponse<'a>, TransportError> {
    // 루프백에서는 프록시 자동 검색을 기다리지 않는다.
    let proxy = if target.loopback {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY
    };
    let flags = if target.secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let session = Handle::new(WinHttpOpen(
        &HSTRING::from("whathis"),
        proxy,
        PCWSTR::null(),
        PCWSTR::null(),
        0,
    ))?;
    let host = HSTRING::from(target.connect_host.as_str());
    let connection = Handle::new(WinHttpConnect(session.0, &host, target.port, 0))?;
    let request = Handle::new(WinHttpOpenRequest(
        connection.0,
        &HSTRING::from(method),
        &HSTRING::from(target.path.as_str()),
        PCWSTR::null(),
        PCWSTR::null(),
        std::ptr::null(),
        flags,
    ))?;

    let receive_ms = match wait {
        Wait::List => 10_000,
        Wait::Answer if target.loopback => 180_000,
        Wait::Answer => 120_000,
    } / scale;
    WinHttpSetTimeouts(request.0, 10_000, 10_000, 30_000, receive_ms)?;
    // 헤더 전체를 기다리는 제한은 따로 있고 기본값이 90초다. 함께 늘려야 한다.
    WinHttpSetOption(
        request.option(),
        WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT,
        Some(&receive_ms.to_ne_bytes()),
    )?;
    let applied = [
        option_u32(&request, WINHTTP_OPTION_RECEIVE_TIMEOUT)?,
        option_u32(&request, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT)?,
    ];
    if applied != [receive_ms as u32; 2] {
        return Err(TransportError::Blocked);
    }
    // 세션을 따로 열어도 WinHTTP는 남은 연결을 다시 쓴다. 서버가 이미 닫은 연결이면 요청이
    // 도착하지도 못하고 실패하므로 요청마다 새로 연결한다.
    let disabled = WINHTTP_DISABLE_REDIRECTS
        | WINHTTP_DISABLE_COOKIES
        | WINHTTP_DISABLE_AUTHENTICATION
        | WINHTTP_DISABLE_KEEP_ALIVE;
    WinHttpSetOption(
        request.option(),
        WINHTTP_OPTION_DISABLE_FEATURE,
        Some(&disabled.to_ne_bytes()),
    )
    .map_err(|_| TransportError::Blocked)?;

    if cancel.load(Ordering::SeqCst) {
        return Err(TransportError::Cancelled);
    }
    WinHttpSendRequest(
        request.0,
        (!headers.is_empty()).then_some(headers),
        (!body.is_empty()).then_some(body.as_ptr() as *const c_void),
        body_len,
        body_len,
        0,
    )?;
    WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
    if cancel.load(Ordering::SeqCst) {
        return Err(TransportError::Cancelled);
    }

    let mut status = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    WinHttpQueryHeaders(
        request.0,
        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
        PCWSTR::null(),
        Some(&mut status as *mut u32 as *mut c_void),
        &mut size,
        std::ptr::null_mut(),
    )?;
    if (300..400).contains(&status) {
        return Err(TransportError::Redirected);
    }
    let content_type =
        header(&request, WINHTTP_QUERY_CONTENT_TYPE, PCWSTR::null()).unwrap_or_default();
    let content_type = content_type.split(';').next().unwrap_or_default();
    // chunked이면 Content-Length를 무시하는 것이 HTTP 규칙이다.
    let missing = match header(&request, WINHTTP_QUERY_TRANSFER_ENCODING, PCWSTR::null()) {
        Some(_) => None,
        None => header(&request, WINHTTP_QUERY_CONTENT_LENGTH, PCWSTR::null())
            .and_then(|v| v.trim().parse().ok()),
    };
    let plain = |id: &String| {
        id.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    };
    let request_id = header(&request, WINHTTP_QUERY_CUSTOM, w!("x-request-id")).filter(plain);
    Ok(HttpResponse {
        request,
        _connection: connection,
        _session: session,
        cancel,
        failed: None,
        missing,
        status: status as u16,
        content_type: content_type.trim().to_ascii_lowercase(),
        request_id,
        #[cfg(test)]
        receive_limit_ms: applied,
    })
}

unsafe fn option_u32(request: &Handle, option: u32) -> Result<u32, TransportError> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    WinHttpQueryOption(
        request.0,
        option,
        Some(&mut value as *mut u32 as *mut c_void),
        &mut size,
    )?;
    Ok(value)
}

/// 헤더가 없거나 256자를 넘으면 `None`이다.
unsafe fn header(request: &Handle, query: u32, name: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    WinHttpQueryHeaders(
        request.0,
        query,
        name,
        Some(buffer.as_mut_ptr() as *mut c_void),
        &mut size,
        std::ptr::null_mut(),
    )
    .ok()?;
    Some(String::from_utf16_lossy(&buffer[..size as usize / 2]))
}

impl HttpResponse<'_> {
    /// 도착한 만큼만 돌려준다. 0은 서버가 본문을 정상으로 끝냈다는 뜻이다.
    fn read_arrived(&mut self, buffer: &mut [u8]) -> Result<usize, TransportError> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(TransportError::Cancelled);
        }
        let capacity = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        let mut available = 0u32;
        let mut read = 0u32;
        unsafe {
            // WinHttpReadData는 요청한 크기가 찰 때까지 기다린다. 짧은 스트리밍 조각을 바로
            // 내보내려면 도착한 크기를 먼저 물어야 한다.
            WinHttpQueryDataAvailable(self.request.0, &mut available)?;
            // 끝은 available이 아니라 ReadData가 0바이트로 성공했는지로 판단한다.
            let wanted = if available == 0 {
                capacity
            } else {
                available.min(capacity)
            };
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr() as *mut c_void,
                wanted,
                &mut read,
            )?;
        }
        if self.cancel.load(Ordering::SeqCst) {
            return Err(TransportError::Cancelled);
        }
        if let Some(missing) = &mut self.missing {
            // WinHTTP는 알린 길이보다 일찍 끊긴 본문도 정상 끝으로 돌려준다.
            if read == 0 && *missing > 0 {
                return Err(TransportError::Network);
            }
            *missing = missing.saturating_sub(read.into());
        }
        Ok(read as usize)
    }

    /// 목록이나 오류 본문처럼 짧은 응답을 상한까지 읽는다.
    pub fn read_all(&mut self, limit: usize) -> Result<Vec<u8>, TransportError> {
        let mut body = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            match self.read_arrived(&mut buffer)? {
                0 => return Ok(body),
                n if body.len() + n > limit => return Err(TransportError::TooLarge),
                n => body.extend_from_slice(&buffer[..n]),
            }
        }
    }
}

impl Read for HttpResponse<'_> {
    /// 한 번 실패하면 같은 오류를 계속 돌려주고 다시 읽지 않는다. BufRead가 스스로 재시도하는
    /// `Interrupted`는 쓰지 않는다.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let result = match self.failed {
            Some(error) => Err(error),
            None => self.read_arrived(buffer),
        };
        result.map_err(|error| {
            self.failed = Some(error);
            io::Error::other(error)
        })
    }
}

/// 서버가 본문 길이를 알렸으면 덜 받은 채 끝났는지 알 수 있는 본문
pub trait Incoming: Read {
    /// 아직 받지 못한 바이트 수. 서버가 길이를 알리지 않았으면 `None`이다.
    fn missing(&self) -> Option<u64>;
}

impl Incoming for HttpResponse<'_> {
    fn missing(&self) -> Option<u64> {
        self.missing
    }
}

const MAX_EVENT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamError {
    /// 이벤트 도중에 본문이 끝났다.
    Truncated,
    TooLarge,
    NotUtf8,
    Transport(TransportError),
}

#[derive(PartialEq, Eq)]
pub struct SseEvent {
    /// `event:` 이름. 없으면 빈 문자열이다.
    pub name: String,
    pub data: String,
}

/// 바이트가 어디서 잘려 와도 이벤트 단위로 되살린다. LF, CRLF, CR을 모두 받는다.
pub struct SseReader<R> {
    reader: R,
    line: Vec<u8>,
    name: Vec<u8>,
    data: Vec<u8>,
    has_data: bool,
    after_cr: bool,
    first_line: bool,
}

/// 읽은 만큼 처리한 결과
enum Step {
    Event(SseEvent),
    More,
    End,
}

impl<R: BufRead> SseReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            line: Vec::new(),
            name: Vec::new(),
            data: Vec::new(),
            has_data: false,
            after_cr: false,
            first_line: true,
        }
    }

    /// 완성된 이벤트를 하나 돌려준다. `None`은 이벤트 경계에서 정상으로 끝났다는 뜻이다.
    pub fn next_event(&mut self) -> Result<Option<SseEvent>, StreamError> {
        loop {
            match self.step()? {
                Step::Event(event) => return Ok(Some(event)),
                Step::End => return Ok(None),
                Step::More => {}
            }
        }
    }

    fn step(&mut self) -> Result<Step, StreamError> {
        let chunk = self.reader.fill_buf().map_err(|e| {
            let known = e.get_ref().and_then(|inner| inner.downcast_ref());
            StreamError::Transport(known.copied().unwrap_or(TransportError::Network))
        })?;
        if chunk.is_empty() {
            let clean = self.line.is_empty() && self.name.is_empty() && !self.has_data;
            return if clean {
                Ok(Step::End)
            } else {
                Err(StreamError::Truncated)
            };
        }
        if std::mem::take(&mut self.after_cr) && chunk[0] == b'\n' {
            self.reader.consume(1);
            return Ok(Step::More);
        }
        let end = chunk.iter().position(|b| matches!(b, b'\n' | b'\r'));
        let taken = end.unwrap_or(chunk.len());
        if self.line.len() + self.name.len() + self.data.len() + taken > MAX_EVENT {
            return Err(StreamError::TooLarge);
        }
        self.line.extend_from_slice(&chunk[..taken]);
        self.after_cr = end.is_some_and(|at| chunk[at] == b'\r');
        self.reader.consume(taken + usize::from(end.is_some()));
        if end.is_some() {
            if let Some(event) = self.end_line()? {
                return Ok(Step::Event(event));
            }
        }
        Ok(Step::More)
    }

    fn end_line(&mut self) -> Result<Option<SseEvent>, StreamError> {
        let line = std::mem::take(&mut self.line);
        let mut line = line.as_slice();
        if std::mem::take(&mut self.first_line) {
            line = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(line);
        }
        if line.is_empty() {
            let name = std::mem::take(&mut self.name);
            let data = std::mem::take(&mut self.data);
            if !std::mem::take(&mut self.has_data) {
                return Ok(None);
            }
            let text = |bytes| String::from_utf8(bytes).map_err(|_| StreamError::NotUtf8);
            return Ok(Some(SseEvent {
                name: text(name)?,
                data: text(data)?,
            }));
        }
        let (field, value) = match line.iter().position(|b| *b == b':') {
            Some(at) => (&line[..at], &line[at + 1..]),
            None => (line, &[][..]),
        };
        let value = value.strip_prefix(b" ").unwrap_or(value);
        match field {
            b"data" => {
                if self.has_data {
                    self.data.push(b'\n');
                }
                self.has_data = true;
                self.data.extend_from_slice(value);
            }
            b"event" => self.name = value.to_vec(),
            _ => {} // 주석(빈 필드 이름), id, retry
        }
        Ok(None)
    }
}

impl<R: Incoming> SseReader<BufReader<R>> {
    /// `[DONE]` 뒤에 남은 이벤트. 본문 길이를 알면 끝까지 받아 확인하고, 모르면 이미 받아 둔
    /// 것만 보고 서버를 더 기다리지 않는다.
    pub fn next_after_done(&mut self) -> Result<Option<SseEvent>, StreamError> {
        if self.reader.get_ref().missing().is_some() {
            return self.next_event();
        }
        while !self.reader.buffer().is_empty() {
            if let Step::Event(event) = self.step()? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }
}
