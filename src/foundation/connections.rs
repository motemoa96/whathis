//! 연결 파일. 연결 하나가 JSON 파일 하나이고, 서버 연결과 명령 연결이 같은 자리에 놓인다.
//! 어떤 프로그램을 어떻게 실행하고 읽는지는 모두 파일이 정한다. 규격은 docs/connections.md에 있다.

use super::config::NoticeAccepted;
use super::http::{normalize_endpoint, AddressError, Endpoint};
use super::program::find_program;
use super::secrets::digest;
use super::state::{FileIssue, StateDir, StateFile, CONNECTION_LIMIT};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// 처음 실행할 때 만드는 연결
pub const FIRST_ID: &str = "local";
const FIRST_ADDRESS: &str = "http://127.0.0.1:11434/v1";
const DEFAULT_TIMEOUT: u64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileProblem {
    File(FileIssue),
    NotUtf8,
    Syntax,
    /// 값이 없거나 자료형이 다르다.
    Value,
    /// 규격에 없는 항목이 있다.
    Unknown,
    /// 키나 토큰처럼 보이는 항목이 있다.
    Credential,
    Address(AddressError),
    /// 질문, 지시문, 이미지 내용을 실행 인수로 넘기려 한다.
    QuestionInArgs,
    /// 질문이 어디에도 들어가지 않는다.
    NoQuestion,
    /// 이미지가 어디에도 들어가지 않는다.
    NoImage,
    /// 이전 오류가 풀리지 않아 쓰지 않았다.
    Locked,
}

/// 파일의 값, 실제 경로, 규격에 없는 이름은 담지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileError {
    /// 1부터 센다.
    pub line: Option<usize>,
    pub item: Option<&'static str>,
    pub problem: FileProblem,
}

impl From<FileProblem> for FileError {
    fn from(problem: FileProblem) -> Self {
        Self {
            line: None,
            item: None,
            problem,
        }
    }
}

impl From<FileIssue> for FileError {
    fn from(issue: FileIssue) -> Self {
        FileProblem::File(issue).into()
    }
}

fn at(item: &'static str, problem: FileProblem) -> FileError {
    FileError {
        item: Some(item),
        ..problem.into()
    }
}

/// 한 줄의 JSON이 이 규칙에 맞는지와 읽을 글의 위치
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    when: Vec<(String, Value)>,
    text: String,
}

impl Rule {
    /// 맞으면 그 위치의 글이다. 글이 없으면 빈 글이다.
    pub fn read<'a>(&self, line: &'a Value) -> Option<&'a str> {
        let fits = |(at, value): &(String, Value)| line.pointer(at) == Some(value);
        let text = || line.pointer(&self.text).and_then(Value::as_str);
        self.when.iter().all(fits).then(|| text().unwrap_or(""))
    }
}

/// JSON 줄로 답하는 프로그램을 읽는 방법
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lines {
    pub piece: Vec<Rule>,
    pub answer: Vec<Rule>,
    pub done: Vec<Rule>,
    pub error: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// 표준 출력 전체가 답변이다.
    Text,
    Lines(Lines),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Text(String),
    /// 글 값 안의 자리표시자를 채워 한 줄로 보낸다.
    Json(Value),
}

/// 모델 목록 명령의 출력을 읽는 방법
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsFormat {
    /// 한 줄에 하나. 탭 뒤는 설명이다.
    Lines,
    Json {
        items: String,
        rule: Rule,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Models {
    /// 직접 입력한다.
    None,
    Fixed(Vec<String>),
    Ask {
        args: Vec<String>,
        format: ModelsFormat,
    },
}

/// 명령 연결 하나. 파일에 적힌 그대로다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    /// 찾은 실행 파일. 찾지 못했으면 없다.
    pub exe: Option<PathBuf>,
    pub args: Vec<String>,
    pub model: String,
    pub input: Input,
    pub output: Output,
    pub models: Models,
    pub login: Option<Vec<String>>,
    pub status: Option<Vec<String>>,
    pub timeout: Duration,
    /// 파일 내용과 찾은 실행 파일의 해시. 실행에 동의한 표시는 이 값에 묶인다.
    pub mark: String,
}

impl Command {
    pub fn needs_model(&self) -> bool {
        self.args.iter().any(|arg| arg.contains(MODEL))
    }

    /// 모델을 채운 실행 인수
    pub fn answer_args(&self) -> Vec<String> {
        let fill = |arg: &String| arg.replace(MODEL, &self.model);
        self.args.iter().map(fill).collect()
    }

    /// 모델 목록이 어디서 온 것인지. 프로그램이나 목록 명령이 바뀌면 달라진다.
    fn list_source(&self) -> String {
        digest(format!("{:?}\n{:?}", self.exe, self.models).as_bytes())
    }
}

pub const MODEL: &str = "{model}";
pub const IMAGE_PATH: &str = "{image_path}";
pub const PROMPT: &str = "{prompt}";
pub const SYSTEM: &str = "{system}";
pub const IMAGE: &str = "{image_base64}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Server {
        /// 파일에 적힌 주소 그대로
        address: String,
        endpoint: Option<Endpoint>,
    },
    Command(Arc<Command>),
}

/// 읽은 원문과 그 뜻. 원문에 무엇이 있을지 모르므로 `Debug`를 두지 않는다.
#[derive(Clone)]
pub struct Document {
    bytes: Vec<u8>,
    map: Map<String, Value>,
    pub name: String,
    pub model: String,
    pub kind: Kind,
}

/// 설정 창에서 고칠 수 있는 값
pub enum Draft<'a> {
    Server {
        name: &'a str,
        address: &'a str,
        model: &'a str,
    },
    Command {
        name: &'a str,
        program: &'a str,
        args: &'a [String],
        model: &'a str,
    },
}

const SERVER_ITEMS: &[&str] = &["name", "type", "address", "model"];
const COMMAND_ITEMS: &[&str] = &[
    "name",
    "type",
    "program",
    "args",
    "model",
    "input",
    "output",
    "models",
    "login",
    "status",
    "timeout_seconds",
];

impl Document {
    pub fn parse(bytes: Vec<u8>) -> Result<Self, FileError> {
        if bytes.len() > CONNECTION_LIMIT {
            return Err(FileIssue::TooLarge.into());
        }
        if std::str::from_utf8(&bytes).is_err() {
            return Err(FileProblem::NotUtf8.into());
        }
        let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let map: Map<String, Value> = serde_json::from_slice(text).map_err(|e| FileError {
            line: Some(e.line().max(1)),
            ..FileProblem::Syntax.into()
        })?;
        if map.keys().any(|name| is_credential(name)) {
            return Err(FileProblem::Credential.into());
        }
        let known = match map.get("type").and_then(Value::as_str) {
            Some("server") => SERVER_ITEMS,
            Some("command") => COMMAND_ITEMS,
            _ => return Err(at("type", FileProblem::Value)),
        };
        only(&map, known, None)?;
        let name = text_of(&map, "name")?.trim().to_string();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(at("name", FileProblem::Value));
        }
        let model = match map.get("model") {
            None => String::new(),
            Some(_) => text_of(&map, "model")?.to_string(),
        };
        let kind = if known == SERVER_ITEMS {
            let address = text_of(&map, "address")?.to_string();
            let endpoint = match address.trim() {
                "" => None,
                address => Some(
                    normalize_endpoint(address)
                        .map_err(|e| at("address", FileProblem::Address(e)))?,
                ),
            };
            Kind::Server { address, endpoint }
        } else {
            // 모델 이름은 실행 인수가 된다. 옵션처럼 읽힐 이름은 받지 않는다.
            if model.starts_with('-') {
                return Err(at("model", FileProblem::Value));
            }
            Kind::Command(Arc::new(command(&map, &model, &bytes)?))
        };
        Ok(Self {
            bytes,
            map,
            name,
            model,
            kind,
        })
    }

    pub fn endpoint(&self) -> Option<&Endpoint> {
        match &self.kind {
            Kind::Server { endpoint, .. } => endpoint.as_ref(),
            Kind::Command(_) => None,
        }
    }

    pub fn command(&self) -> Option<&Arc<Command>> {
        match &self.kind {
            Kind::Server { .. } => None,
            Kind::Command(command) => Some(command),
        }
    }

    /// 파일에 적힌 주소 그대로. 명령 연결이면 빈 글이다.
    pub fn address(&self) -> &str {
        match &self.kind {
            Kind::Server { address, .. } => address,
            Kind::Command(_) => "",
        }
    }

    /// 받아 둔 모델 목록이 이 연결의 것인지 가리는 값
    pub fn list_source(&self) -> Option<String> {
        match &self.kind {
            Kind::Server { endpoint, .. } => endpoint.as_ref().map(Endpoint::canonical),
            Kind::Command(command) => Some(command.list_source()),
        }
    }

    /// 창에서 고친 값만 바꾼 새 원문. 같은 값이면 원문 그대로다.
    fn edited(&self, draft: &Draft<'_>) -> Result<Vec<u8>, FileError> {
        let mut map = self.map.clone();
        let mut set = |item: &str, value: Value| {
            // 없던 항목을 빈 값으로 만들지 않는다.
            if map.contains_key(item) || value != json!("") {
                map.insert(item.to_string(), value);
            }
        };
        match (draft, &self.kind) {
            (
                Draft::Server {
                    name,
                    address,
                    model,
                },
                Kind::Server { .. },
            ) => {
                set("name", json!(name));
                set("address", json!(address));
                set("model", json!(model));
            }
            (
                Draft::Command {
                    name,
                    program,
                    args,
                    model,
                },
                Kind::Command(_),
            ) => {
                set("name", json!(name));
                set("program", json!(program));
                set("args", json!(args));
                set("model", json!(model));
            }
            _ => return Err(at("type", FileProblem::Value)),
        }
        if map == self.map {
            return Ok(self.bytes.clone());
        }
        written(&map)
    }
}

fn written(map: &Map<String, Value>) -> Result<Vec<u8>, FileError> {
    let mut bytes =
        serde_json::to_vec_pretty(map).map_err(|_| FileError::from(FileProblem::Syntax))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn is_credential(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD"].iter().any(|word| {
        let rest = upper.strip_suffix(word);
        rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('_') || rest.ends_with("API"))
    })
}

/// 잘못 적은 이름을 조용히 넘기지 않는다.
fn only(
    map: &Map<String, Value>,
    known: &[&str],
    item: Option<&'static str>,
) -> Result<(), FileError> {
    if map.keys().all(|name| known.contains(&name.as_str())) {
        return Ok(());
    }
    Err(FileError {
        item,
        ..FileProblem::Unknown.into()
    })
}

/// 제어 문자가 없는 글. 실행 인수와 화면에 그대로 쓴다.
fn text_of<'a>(map: &'a Map<String, Value>, item: &'static str) -> Result<&'a str, FileError> {
    let text = map.get(item).and_then(Value::as_str);
    text.filter(|text| !text.contains(char::is_control))
        .ok_or(at(item, FileProblem::Value))
}

fn args_of(value: &Value, item: &'static str) -> Result<Vec<String>, FileError> {
    let bad = at(item, FileProblem::Value);
    let mut args = Vec::new();
    for arg in value.as_array().ok_or(bad)? {
        let arg = arg.as_str().ok_or(bad)?;
        if arg.contains(char::is_control) {
            return Err(bad);
        }
        // 질문과 화면에서 온 글은 표준 입력으로만 넘긴다.
        if [PROMPT, SYSTEM, IMAGE]
            .iter()
            .any(|name| arg.contains(name))
        {
            return Err(at(item, FileProblem::QuestionInArgs));
        }
        args.push(arg.to_string());
    }
    Ok(args)
}

fn pointer(value: Option<&Value>, item: &'static str) -> Result<String, FileError> {
    let text = value.and_then(Value::as_str);
    text.filter(|at| at.is_empty() || at.starts_with('/'))
        .map(str::to_string)
        .ok_or(at(item, FileProblem::Value))
}

fn when(value: Option<&Value>, item: &'static str) -> Result<Vec<(String, Value)>, FileError> {
    let bad = at(item, FileProblem::Value);
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let map = value.as_object().ok_or(bad)?;
    if !map.keys().all(|at| at.starts_with('/')) {
        return Err(bad);
    }
    Ok(map.clone().into_iter().collect())
}

fn rules(value: Option<&Value>, item: &'static str) -> Result<Vec<Rule>, FileError> {
    let bad = at(item, FileProblem::Value);
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let rule = |value: &Value| {
        let map = value.as_object().ok_or(bad)?;
        only(map, &["when", "text"], Some(item))?;
        Ok(Rule {
            when: when(map.get("when"), item)?,
            text: match map.get("text") {
                None => String::new(),
                text => pointer(text, item)?,
            },
        })
    };
    value.as_array().ok_or(bad)?.iter().map(rule).collect()
}

fn command(map: &Map<String, Value>, model: &str, bytes: &[u8]) -> Result<Command, FileError> {
    let program = text_of(map, "program")?.trim().to_string();
    if program.contains('"') {
        return Err(at("program", FileProblem::Value));
    }
    let exe = find_program(&program);
    let optional = |item: &'static str| map.get(item).map(|args| args_of(args, item)).transpose();
    let timeout = match map.get("timeout_seconds") {
        None => DEFAULT_TIMEOUT,
        Some(value) => value
            .as_u64()
            .filter(|seconds| (5..=600).contains(seconds))
            .ok_or(at("timeout_seconds", FileProblem::Value))?,
    };
    let place = exe.as_ref().map(|exe| exe.to_string_lossy().into_owned());
    let args = optional("args")?.unwrap_or_default();
    let input = input(map.get("input"))?;
    let filled = match &input {
        Input::Text(text) => text.clone(),
        Input::Json(json) => json.to_string(),
    };
    let takes_image = |text: &String| text.contains(IMAGE_PATH) || text.contains(IMAGE);
    if !args.iter().chain([&filled]).any(takes_image) {
        return Err(at("args", FileProblem::NoImage));
    }
    let mark = [bytes, b"\0", place.unwrap_or_default().as_bytes()].concat();
    Ok(Command {
        program,
        exe,
        args,
        model: model.trim().to_string(),
        input,
        output: output(map.get("output"))?,
        models: models(map.get("models"))?,
        login: optional("login")?,
        status: optional("status")?,
        timeout: Duration::from_secs(timeout),
        mark: digest(&mark),
    })
}

fn input(value: Option<&Value>) -> Result<Input, FileError> {
    let bad = at("input", FileProblem::Value);
    let Some(value) = value else {
        return Ok(Input::Text(format!("{SYSTEM}\n\n{PROMPT}")));
    };
    let map = value.as_object().ok_or(bad)?;
    only(map, &["text", "json"], Some("input"))?;
    let input = match (map.get("text"), map.get("json")) {
        (Some(Value::String(text)), None) => Input::Text(text.clone()),
        (None, Some(json)) => Input::Json(json.clone()),
        _ => return Err(bad),
    };
    let asks = match &input {
        Input::Text(text) => text.contains(PROMPT),
        Input::Json(json) => json.to_string().contains(PROMPT),
    };
    asks.then_some(input)
        .ok_or(at("input", FileProblem::NoQuestion))
}

fn output(value: Option<&Value>) -> Result<Output, FileError> {
    let bad = at("output", FileProblem::Value);
    let map = match value {
        None => return Ok(Output::Text),
        Some(Value::String(text)) if text == "text" => return Ok(Output::Text),
        Some(value) => value.as_object().ok_or(bad)?,
    };
    only(map, &["piece", "answer", "done", "error"], Some("output"))?;
    let read = |name: &str| rules(map.get(name), "output");
    let lines = Lines {
        piece: read("piece")?,
        answer: read("answer")?,
        done: read("done")?,
        error: read("error")?,
    };
    if lines.piece.is_empty() && lines.answer.is_empty() {
        return Err(bad);
    }
    Ok(Output::Lines(lines))
}

fn models(value: Option<&Value>) -> Result<Models, FileError> {
    let bad = at("models", FileProblem::Value);
    let Some(value) = value else {
        return Ok(Models::None);
    };
    let map = value.as_object().ok_or(bad)?;
    only(
        map,
        &["list", "args", "items", "when", "id"],
        Some("models"),
    )?;
    if let Some(list) = map.get("list") {
        if map.len() > 1 {
            return Err(bad);
        }
        let ids = args_of(list, "models")?;
        return Ok(Models::Fixed(ids));
    }
    let args = args_of(map.get("args").ok_or(bad)?, "models")?;
    let format = if map.len() == 1 {
        ModelsFormat::Lines
    } else {
        ModelsFormat::Json {
            items: pointer(map.get("items"), "models")?,
            rule: Rule {
                when: when(map.get("when"), "models")?,
                text: pointer(map.get("id"), "models")?,
            },
        }
    };
    Ok(Models::Ask { args, format })
}

pub struct Entry {
    /// 메뉴 번호. 다시 불러와도 같은 연결은 같은 번호다.
    pub slot: usize,
    pub id: String,
    applied: Option<Document>,
    issue: Option<FileError>,
}

impl Entry {
    /// 화면에 보일 마지막 정상값. 전송에는 `usable`만 쓴다.
    pub fn last_good(&self) -> Option<&Document> {
        self.applied.as_ref()
    }

    pub fn issue(&self) -> Option<FileError> {
        self.issue
    }

    /// 파일에 문제가 있으면 이전 값으로도 보내지 않는다.
    pub fn usable(&self) -> Result<&Document, FileError> {
        match (self.issue, &self.applied) {
            (None, Some(document)) => Ok(document),
            (issue, _) => Err(issue.unwrap_or(FileIssue::Unreadable.into())),
        }
    }

    pub fn name(&self) -> &str {
        self.applied.as_ref().map_or(&self.id, |d| &d.name)
    }
}

/// 연결 폴더에서 읽은 연결 전부
#[derive(Default)]
pub struct Connections {
    entries: Vec<Entry>,
    next_slot: usize,
}

impl Connections {
    /// 폴더가 없으면 만들고 `first_name`이라는 서버 연결 하나를 넣는다. 그때만 그 이름을 돌려준다.
    pub fn start(
        state: &StateDir,
        notice: &NoticeAccepted,
        first_name: &str,
    ) -> (Self, Option<&'static str>) {
        let mut all = Self::default();
        let mut first = None;
        if state.prepare_connections() == Ok(true) {
            let map = server_map(first_name, FIRST_ADDRESS);
            let made = written(&map).map(|bytes| {
                let file = StateFile::connection(FIRST_ID);
                state.create(&file, &bytes)
            });
            first = matches!(made, Ok(Ok(true))).then_some(FIRST_ID);
        }
        all.reload(state, notice);
        (all, first)
    }

    /// 폴더를 처음부터 다시 읽는다. 잘못된 파일은 마지막 정상값을 보이되 전송은 막는다.
    pub fn reload(&mut self, state: &StateDir, _: &NoticeAccepted) {
        let ids = match state
            .prepare_connections()
            .and_then(|_| state.connections())
        {
            Ok(ids) => ids,
            Err(issue) => {
                for entry in &mut self.entries {
                    entry.issue = Some(issue.into());
                }
                return;
            }
        };
        self.entries.retain(|entry| ids.contains(&entry.id));
        for id in ids {
            self.read(state, id);
        }
        self.entries.sort_by_key(|entry| entry.slot);
    }

    fn read(&mut self, state: &StateDir, id: String) {
        let read = state.read(&StateFile::connection(&id));
        let read = match read {
            // 목록을 읽은 직후에 지워졌다.
            Ok(None) => return self.entries.retain(|entry| entry.id != id),
            Ok(Some(bytes)) => Document::parse(bytes),
            Err(issue) => Err(issue.into()),
        };
        let at = match self.entries.iter().position(|entry| entry.id == id) {
            Some(at) => at,
            None => {
                self.entries.push(Entry {
                    slot: self.next_slot,
                    id,
                    applied: None,
                    issue: None,
                });
                self.next_slot += 1;
                self.entries.len() - 1
            }
        };
        let entry = &mut self.entries[at];
        match read {
            Ok(document) => (entry.applied, entry.issue) = (Some(document), None),
            Err(issue) => entry.issue = Some(issue),
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// 읽은 뒤 파일이 바뀌지 않았는지. 보내기 직전에 확인한다.
    pub fn is_fresh(&self, state: &StateDir, id: &str) -> bool {
        let Some(Ok(document)) = self.get(id).map(Entry::usable) else {
            return false;
        };
        let now = state.read(&StateFile::connection(id));
        now.is_ok_and(|now| now.as_ref() == Some(&document.bytes))
    }

    /// 읽은 뒤 파일이 바뀌었거나 지워졌으면 쓰지 않는다.
    pub fn save(
        &mut self,
        state: &StateDir,
        _: &NoticeAccepted,
        id: &str,
        draft: &Draft<'_>,
    ) -> Result<(), FileError> {
        let mut entries = self.entries.iter_mut();
        let entry = entries
            .find(|entry| entry.id == id)
            .ok_or(FileError::from(FileIssue::Deleted))?;
        let base = match (&entry.issue, &entry.applied) {
            (None, Some(base)) => base,
            _ => return Err(FileProblem::Locked.into()),
        };
        // 여기까지의 실패는 초안만 거절된 것이다. 디스크와 활성값이 여전히 같다.
        let bytes = base.edited(draft)?;
        let next = Document::parse(bytes)?;
        let file = StateFile::connection(id);
        let saved = state
            .replace(&file, &next.bytes, Some(&base.bytes))
            // 저장한 직후 다른 프로그램이 다시 바꿨으면 이 값을 적용하지 않는다.
            .and_then(|()| match state.read(&file) {
                Ok(Some(now)) if now == next.bytes => Ok(()),
                Ok(None) => Err(FileIssue::Deleted),
                Ok(Some(_)) | Err(FileIssue::TooLarge) => Err(FileIssue::Changed),
                Err(issue) => Err(issue),
            });
        match saved {
            Ok(()) => entry.applied = Some(next),
            Err(issue @ (FileIssue::WriteFailed | FileIssue::TooLarge)) => return Err(issue.into()),
            Err(issue) => {
                entry.issue = Some(issue.into());
                return Err(issue.into());
            }
        }
        Ok(())
    }

    /// 새 파일로 넣고 그 이름을 돌려준다. 같은 이름이 있으면 번호를 붙인다. 있는 파일은 덮지 않는다.
    pub fn add(
        &mut self,
        state: &StateDir,
        _: &NoticeAccepted,
        stem: &str,
        bytes: Vec<u8>,
    ) -> Result<String, FileError> {
        let document = Document::parse(bytes)?;
        state.prepare_connections()?;
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        let mut stem: String = stem.chars().filter(|c| plain(*c)).take(40).collect();
        if stem.is_empty() {
            stem = "connection".to_string();
        }
        for n in 1..100 {
            let id = match n {
                1 => stem.clone(),
                n => format!("{stem}-{n}"),
            };
            if state.create(&StateFile::connection(&id), &document.bytes)? {
                self.read(state, id.clone());
                return Ok(id);
            }
        }
        Err(FileIssue::WriteFailed.into())
    }

    pub fn remove(
        &mut self,
        state: &StateDir,
        _: &NoticeAccepted,
        id: &str,
    ) -> Result<(), FileError> {
        let file = StateFile::connection(id);
        // 없으면 이미 지워진 것이다.
        if let Some(bytes) = state.read(&file)? {
            state.remove(&file, &bytes)?;
        }
        self.entries.retain(|entry| entry.id != id);
        Ok(())
    }
}

fn server_map(name: &str, address: &str) -> Map<String, Value> {
    let map = json!({ "name": name, "type": "server", "address": address, "model": "" });
    map.as_object().cloned().unwrap_or_default()
}

/// [추가]로 만드는 빈 연결
pub fn blank(name: &str, command: bool) -> Vec<u8> {
    let map = if command {
        let map = json!({ "name": name, "type": "command", "program": "", "args": [IMAGE_PATH], "model": "" });
        map.as_object().cloned().unwrap_or_default()
    } else {
        server_map(name, "")
    };
    written(&map).unwrap_or_default()
}
