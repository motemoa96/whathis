//! OpenAI 호환 Chat Completions의 요청 본문, 전송, 스트림 판독과 완료 판정, 화면 진행 상태.

use super::config::ApprovedEndpoint;
use super::error::AppError;
use super::http::{
    send, Body, HttpRequest, HttpResponse, Incoming, SseReader, StreamError, TransportError, Wait,
};
use super::secrets::{CompatKey, MIN_SOUGHT};
use serde_json::{json, Value};
use std::fmt;
use std::io::BufReader;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MAX_ANSWER: usize = 4 * 1024 * 1024;
const MAX_ERROR: usize = 64 * 1024;
const MAX_MODEL_LIST: usize = 4 * 1024 * 1024;
/// 답변에 섞여 온 키 대신 넣는 글
const MASK: &str = "[***]";
/// 생각 기능을 끄는 항목
const EFFORT: &str = "reasoning_effort";
/// 같은 화면에 같은 답이 나오게 하는 항목
const TEMPERATURE: &str = "temperature";

/// 완료된 문답 하나
pub struct Turn<'a> {
    pub question: &'a str,
    pub answer: &'a str,
}

/// 이번에 보낼 질문과 선택 영역. 이미지는 여기에만 한 장 들어간다.
pub struct Current<'a> {
    pub question: &'a str,
    pub image_base64_png: &'a str,
}

/// 서버가 모를 수 있어, 거절하면 빼고 다시 보내는 항목
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// 생각 기능을 끈다.
    pub no_thinking: bool,
    /// 늘 가장 그럴듯한 답을 고르게 한다.
    pub steady: bool,
}

pub fn build_chat_body(
    model: &str,
    instructions: &str,
    turns: &[Turn<'_>],
    current: &Current<'_>,
    options: Options,
) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": instructions })];
    for turn in turns {
        messages.push(json!({ "role": "user", "content": turn.question }));
        messages.push(json!({ "role": "assistant", "content": turn.answer }));
    }
    let image = format!("data:image/png;base64,{}", current.image_base64_png);
    messages.push(json!({
        "role": "user",
        "content": [
            { "type": "text", "text": current.question },
            { "type": "image_url", "image_url": { "url": image } },
        ],
    }));
    let mut body = json!({ "model": model, "stream": true, "messages": messages });
    if options.no_thinking {
        body[EFFORT] = json!("none");
    }
    if options.steady {
        body[TEMPERATURE] = json!(0);
    }
    body
}

/// 요청을 한 번 보낸다. 서버가 `Options`의 항목을 거절했을 때만 그 항목을 빼고 같은 주소로 다시 보낸다.
/// 보낼 때마다 항목이 하나 이상 줄어드므로 많아야 두 번 더 보낸다. 다른 실패에는 다시 보내지 않고, 다른
/// 주소는 시도하지 않는다.
pub fn stream_answer(
    endpoint: &ApprovedEndpoint,
    key: Option<&CompatKey>,
    body: &Value,
    cancel: &AtomicBool,
    emit: impl FnMut(AnalysisEvent),
) -> Result<String, AppError> {
    let target = endpoint.get().chat();
    let post = |body: &Value| {
        let body = body.to_string();
        let request = HttpRequest {
            target: &target,
            key,
            body: Body::Json(body.as_bytes()),
            wait: Wait::Answer,
        };
        send(&request, cancel)
    };
    let mut body = body.clone();
    let response = loop {
        let response = post(&body)?;
        if response.status == 200 {
            break response;
        }
        let status = response.status;
        let said = read_error(response)?;
        let refused = refused_options(status, &said, &body);
        if refused.is_empty() {
            return Err(refusal(status, &said));
        }
        for name in refused {
            body.as_object_mut().and_then(|body| body.remove(name));
        }
    };
    if response.content_type != "text/event-stream" {
        return Err(AppError::NotStreaming);
    }
    let reader = BufReader::new(response);
    Ok(read_compat_answer(reader, key, cancel, emit)?)
}

/// 200이 아닌 응답의 본문. 원인을 가려내는 데만 쓰고 밖으로 내보내지 않는다.
fn read_error(mut response: HttpResponse<'_>) -> Result<Value, TransportError> {
    match response.read_all(MAX_ERROR) {
        Ok(body) => Ok(serde_json::from_slice(&body).unwrap_or_default()),
        Err(TransportError::Cancelled) => Err(TransportError::Cancelled),
        // 오류 본문이 너무 길거나 끊겨도 상태 코드로 안내할 수 있다.
        Err(_) => Ok(Value::Null),
    }
}

/// 서버가 적은 까닭. 소문자로 바꾼다.
fn reason(said: &Value) -> String {
    let error = &said["error"];
    let places = [&error["message"], error, &said["message"]];
    let reason = places.into_iter().find_map(Value::as_str);
    reason.unwrap_or_default().to_ascii_lowercase()
}

/// 보낸 항목 가운데 서버가 항목이나 그 값을 거절했다고 밝힌 것
fn refused_options(status: u16, said: &Value, sent: &Value) -> Vec<&'static str> {
    if !matches!(status, 400 | 422 | 500) {
        return Vec::new();
    }
    let mut options = vec![EFFORT, TEMPERATURE];
    options.retain(|name| sent.get(name).is_some());
    // 이름을 따로 적어 주면 그것만 믿는다. 설명에는 쓸 수 있는 다른 항목이 함께 나올 수 있다.
    if let Some(named) = options.iter().find(|name| said["error"]["param"] == **name) {
        return vec![*named];
    }
    let reason = reason(said);
    options.retain(|name| {
        // FastAPI로 만든 서버는 잘못된 항목의 이름을 `loc`에 적는다.
        let mut wrong = said["detail"].as_array().into_iter().flatten();
        // Ollama의 소스에서 확인한 문구다.
        let known: &[&str] = match *name {
            EFFORT => &["invalid reasoning value", "think value", "does not support thinking"],
            _ => &[],
        };
        wrong.any(|one| one["loc"].as_array().is_some_and(|loc| loc.contains(&json!(name))))
            || reason.contains(name)
            || known.iter().any(|known| reason.contains(known))
    });
    options
}

/// 200이 아닌 응답을 안내로 바꾼다.
fn refusal(status: u16, said: &Value) -> AppError {
    let error = &said["error"];
    let reason = reason(said);
    match status {
        401 => AppError::Unauthorized,
        403 => AppError::Forbidden,
        429 => AppError::RateLimited,
        // llama.cpp server는 500, Ollama는 400으로 알린다. 두 서버의 소스에서 확인한 문구만 쓴다.
        _ if reason.contains("image input is not supported")
            || reason.contains("does not support vision") =>
        {
            AppError::NoImageInput
        }
        400 | 422 if error["param"] == TEMPERATURE || reason.contains(TEMPERATURE) => {
            AppError::OptionRefused
        }
        400 => AppError::BadRequest,
        404 => AppError::NotFound,
        413 => AppError::TooLarge,
        500..=599 => AppError::Server,
        _ => AppError::Status(status),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ModelList {
    pub ids: Vec<String>,
    /// 이 PC의 서버가 다른 곳으로 보내 처리하는 모델
    pub external: Vec<String>,
    /// 생각 기능을 끄는 항목을 알아듣는 서버인지
    pub takes_effort: bool,
    /// 이 요청에 쓴 키가 들어 있어 뺀 ID가 있는지
    pub withheld: bool,
    /// 받았지만 파일에 저장하지 못했는지
    pub unsaved: bool,
}

/// 서버가 알려 준 모델 ID를 서버 순서대로, 중복 없이 돌려준다.
pub fn list_compat_models(
    endpoint: &ApprovedEndpoint,
    key: Option<&CompatKey>,
    cancel: &AtomicBool,
) -> Result<ModelList, AppError> {
    let request = HttpRequest {
        target: &endpoint.get().models(),
        key,
        body: Body::Get,
        wait: Wait::List,
    };
    let unavailable = |e| match e {
        TransportError::Cancelled => AppError::Transport(e),
        _ => AppError::NoModelList,
    };
    let mut response = send(&request, cancel).map_err(unavailable)?;
    match response.status {
        200 => {}
        401 | 403 => return Err(AppError::ModelListRefused),
        _ => return Err(AppError::NoModelList),
    }
    let body = response.read_all(MAX_MODEL_LIST).map_err(unavailable)?;
    let json: Value = serde_json::from_slice(&body).map_err(|_| AppError::NoModelList)?;
    let mut ids: Vec<String> = Vec::new();
    let mut withheld = false;
    for entry in json["data"].as_array().into_iter().flatten() {
        match entry["id"].as_str() {
            Some(id) if key.is_some_and(|key| key.is_in(id)) => withheld = true,
            Some(id)
                if !id.trim().is_empty()
                    && !id.contains(char::is_control)
                    && !ids.iter().any(|known| known == id) =>
            {
                ids.push(id.to_string())
            }
            _ => {}
        }
    }
    if ids.is_empty() && !withheld {
        return Err(AppError::NoModelList);
    }
    let mut list = ModelList {
        ids,
        withheld,
        ..ModelList::default()
    };
    let names_owner = |entry: &Value| entry["owned_by"].is_string();
    let owned = json["data"].as_array().is_some_and(|all| all.iter().any(names_owner));
    if endpoint.get().is_loopback() && owned {
        ask_ollama(endpoint, cancel, &mut list);
    }
    Ok(list)
}

/// 이 PC의 서버가 Ollama이면 클라우드에서 도는 모델을 가려낸다. 키는 보내지 않고, 답이 없거나
/// 모양이 다르면 Ollama가 아닌 것으로 본다.
fn ask_ollama(endpoint: &ApprovedEndpoint, cancel: &AtomicBool, list: &mut ModelList) {
    let request = HttpRequest {
        target: &endpoint.get().tags(),
        key: None,
        body: Body::Get,
        wait: Wait::List,
    };
    let Ok(mut response) = send(&request, cancel) else {
        return;
    };
    if response.status != 200 {
        return;
    }
    let body = response.read_all(MAX_MODEL_LIST).unwrap_or_default();
    let json: Value = serde_json::from_slice(&body).unwrap_or_default();
    let filled = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    for model in json["models"].as_array().into_iter().flatten() {
        // 같은 주소를 흉내 내는 다른 서버는 해시를 비워 둔다.
        list.takes_effort |= filled(&model["digest"]);
        if filled(&model["remote_host"]) || filled(&model["remote_model"]) {
            let name = model["name"].as_str();
            list.external.extend(name.map(str::to_string));
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum AnalysisEvent {
    /// 로컬 서버가 모델을 불러오는 중일 수 있다.
    LoadingHint,
    /// 추론만 오고 있다. 추론 원문은 싣지 않는다.
    Thinking,
    Text(String),
    /// 키의 앞부분일 수 있어 아직 내보내지 않은 끝. 답변이 여기서 끊기면 뒤에 붙일 글이다. 다음
    /// `Text`에는 이 부분이 들어 있다.
    Held(String),
}

impl fmt::Debug for AnalysisEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AnalysisEvent::LoadingHint => "LoadingHint",
            AnalysisEvent::Thinking => "Thinking",
            AnalysisEvent::Text(_) => "Text([가림])",
            AnalysisEvent::Held(_) => "Held([가림])",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerError {
    Stream(StreamError),
    /// JSON이 깨졌거나 약속한 형식이 아니다.
    Malformed,
    /// 서버가 스트림 안에서 오류를 알렸다.
    Server,
    /// 종료 사유가 서로 다르거나 종료한 뒤에 본문이 더 왔다.
    Contradiction,
    /// 종료 표시 없이 본문이 끝났다.
    Incomplete,
    LengthLimit,
    Filtered,
    /// 도구 호출처럼 이 앱이 다루지 않는 종료 사유다.
    UnsupportedFinish,
    Empty,
}

impl From<StreamError> for AnswerError {
    fn from(e: StreamError) -> Self {
        AnswerError::Stream(e)
    }
}

/// 답변에서 이 요청에 쓴 키를 가린다. 키는 ASCII라서 글자 가운데를 자르는 일이 없다.
struct Masked<'a> {
    key: Option<&'a str>,
    /// 키의 앞부분과 같아서 다음 조각을 보고 정할 끝
    held: String,
}

impl Masked<'_> {
    /// 이제 내보내도 되는 글을 돌려준다.
    fn pass(&mut self, piece: &str) -> String {
        let Some(key) = self.key else {
            return piece.to_string();
        };
        let mut out = String::new();
        let mut rest = std::mem::take(&mut self.held) + piece;
        while let Some(at) = rest.find(key) {
            out.push_str(&rest[..at]);
            out.push_str(MASK);
            rest.drain(..at + key.len());
        }
        let kept = (1..key.len()).rev().find(|n| rest.ends_with(&key[..*n]));
        self.held = rest.split_off(rest.len() - kept.unwrap_or(0));
        out + &rest
    }

    /// 답변이 여기서 끝날 때 붙일 글. 키를 알아볼 만큼 길면 가린다.
    fn rest(&self) -> &str {
        if self.held.len() >= MIN_SOUGHT {
            MASK
        } else {
            &self.held
        }
    }
}

/// 본문 조각을 받는 대로 `emit`에 넘기고, 정상으로 끝났을 때만 전체 답변을 돌려준다. 둘 다 `key`를
/// 가린 글이다.
pub fn read_compat_answer(
    reader: BufReader<impl Incoming>,
    key: Option<&CompatKey>,
    cancel: &AtomicBool,
    mut emit: impl FnMut(AnalysisEvent),
) -> Result<String, AnswerError> {
    let mut events = SseReader::new(reader);
    let mut answer = String::new();
    let mut masked = Masked {
        key: key.and_then(CompatKey::sought),
        held: String::new(),
    };
    let mut finish: Option<String> = None;
    let mut thinking = false;
    let mut done = false;
    loop {
        let event = if done {
            events.next_after_done()?
        } else {
            events.next_event()?
        };
        if cancel.load(Ordering::SeqCst) {
            return Err(StreamError::Transport(TransportError::Cancelled).into());
        }
        let Some(event) = event else { break };
        // 내용이 무엇이든 오류 이벤트가 먼저다.
        if event.name == "error" {
            return Err(AnswerError::Server);
        }
        if event.data.trim() == "[DONE]" {
            done = true;
            continue;
        }
        let json: Value = serde_json::from_str(&event.data).map_err(|_| AnswerError::Malformed)?;
        if !json["error"].is_null() {
            return Err(AnswerError::Server);
        }
        let Some(choice) = first_choice(&json)? else {
            continue;
        };
        let delta = &choice["delta"];
        let text = optional_text(&delta["content"])?;
        if !text.is_empty() {
            if done || finish.is_some() {
                return Err(AnswerError::Contradiction);
            }
            if answer.len() + masked.held.len() + text.len() > MAX_ANSWER {
                return Err(StreamError::TooLarge.into());
            }
            let text = masked.pass(text);
            if !text.is_empty() {
                answer.push_str(&text);
                emit(AnalysisEvent::Text(text));
            }
            if !masked.held.is_empty() {
                emit(AnalysisEvent::Held(masked.rest().to_string()));
            }
        } else if answer.is_empty() && masked.held.is_empty() && !thinking && has_reasoning(delta) {
            thinking = true;
            emit(AnalysisEvent::Thinking);
        }
        let reason = optional_text(&choice["finish_reason"])?;
        if !reason.is_empty() {
            if finish.as_deref().is_some_and(|earlier| earlier != reason) {
                return Err(AnswerError::Contradiction);
            }
            finish = Some(reason.to_string());
        }
    }
    answer.push_str(masked.rest());
    match finish.as_deref() {
        Some("length") => Err(AnswerError::LengthLimit),
        Some("content_filter") => Err(AnswerError::Filtered),
        Some(reason) if reason != "stop" => Err(AnswerError::UnsupportedFinish),
        None if !done => Err(AnswerError::Incomplete),
        _ if answer.trim().is_empty() => Err(AnswerError::Empty),
        _ => Ok(answer),
    }
}

/// index 0인 선택지. usage만 있는 조각처럼 선택지가 없으면 `None`이다.
fn first_choice(json: &Value) -> Result<Option<&Value>, AnswerError> {
    if !json.is_object() {
        return Err(AnswerError::Malformed);
    }
    match &json["choices"] {
        Value::Null => Ok(None),
        Value::Array(choices) if choices.iter().all(Value::is_object) => match &choices[..] {
            [] => Ok(None),
            [only] => match &only["index"] {
                Value::Null => Ok(Some(only)),
                index if index == 0 => Ok(Some(only)),
                index if index.is_i64() || index.is_u64() => Ok(None),
                _ => Err(AnswerError::Malformed),
            },
            // 여럿이면 어느 것이 우리 답변인지 서버가 분명히 적은 경우만 받는다.
            several => {
                let mut ours = several.iter().filter(|c| c["index"] == 0);
                match (ours.next(), ours.next()) {
                    (Some(choice), None) => Ok(Some(choice)),
                    _ => Err(AnswerError::Malformed),
                }
            }
        },
        _ => Err(AnswerError::Malformed),
    }
}

fn optional_text(value: &Value) -> Result<&str, AnswerError> {
    match value {
        Value::Null => Ok(""),
        Value::String(text) => Ok(text),
        _ => Err(AnswerError::Malformed),
    }
}

fn has_reasoning(delta: &Value) -> bool {
    ["reasoning_content", "reasoning"]
        .iter()
        .any(|name| delta[*name].as_str().is_some_and(|text| !text.is_empty()))
}

/// 요청 한 건의 화면 상태. UI 스레드가 타이머와 작업 스레드의 결과를 모두 여기에 통과시킨다.
/// 단계는 앞으로만 가므로 늦은 타이머나 취소 뒤의 조각이 화면을 바꾸지 못한다.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Phase {
    Waiting,
    Hinted,
    Thinking,
    Answering,
    Closed,
}

pub struct Progress {
    phase: Phase,
    loopback: bool,
}

impl Progress {
    pub const HINT_AFTER: Duration = Duration::from_secs(5);

    pub fn new(loopback: bool) -> Self {
        Self {
            phase: Phase::Waiting,
            loopback,
        }
    }

    /// 루프백에서 5초 동안 아무 신호가 없으면 안내를 한 번 돌려준다.
    pub fn tick(&mut self, elapsed: Duration) -> Option<AnalysisEvent> {
        let due = self.loopback && elapsed >= Self::HINT_AFTER;
        (due && self.advance(Phase::Hinted)).then_some(AnalysisEvent::LoadingHint)
    }

    /// 화면에 반영해도 되는 사건인지 확인하고 단계를 옮긴다.
    pub fn accept(&mut self, event: &AnalysisEvent) -> bool {
        match event {
            AnalysisEvent::LoadingHint => self.advance(Phase::Hinted),
            AnalysisEvent::Thinking => self.advance(Phase::Thinking),
            AnalysisEvent::Text(_) | AnalysisEvent::Held(_) => {
                self.phase == Phase::Answering || self.advance(Phase::Answering)
            }
        }
    }

    /// 완료, 실패, 취소. 처음 한 번만 `true`이고 그 뒤로는 모두 무시한다.
    pub fn close(&mut self) -> bool {
        self.advance(Phase::Closed)
    }

    fn advance(&mut self, next: Phase) -> bool {
        let forward = self.phase < next;
        if forward {
            self.phase = next;
        }
        forward
    }
}
