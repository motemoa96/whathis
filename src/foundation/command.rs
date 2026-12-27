//! 명령 연결 하나로 답변, 모델 목록, 로그인 상태를 얻는다. 어떤 프로그램인지는 알지 못하고 연결
//! 파일에 적힌 규칙대로만 읽는다.

use super::compat::{AnalysisEvent, AnswerError};
use super::config::ApprovedCommand;
use super::connections::{
    Command, Input, Lines, Models, ModelsFormat, Output, Rule, IMAGE, IMAGE_PATH, MODEL, PROMPT,
    SYSTEM,
};
use super::error::AppError;
use super::http::TransportError;
use super::program::{run, run_in_console, shown_error, Ended, ProgramError, Run, RunError};
use super::state::{RunFolder, StateDir};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const MAX_OUTPUT: usize = 16 * 1024 * 1024;
const MAX_ANSWER: usize = 4 * 1024 * 1024;
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const STATUS_TIMEOUT: Duration = Duration::from_secs(30);

impl From<RunError> for AppError {
    fn from(e: RunError) -> Self {
        match e {
            RunError::Cancelled => TransportError::Cancelled.into(),
            RunError::Program(e) => AppError::Program(e),
        }
    }
}

/// 이번에 보낼 질문과 그림
pub struct Asked<'a> {
    pub system: &'a str,
    pub prompt: &'a str,
    pub image_base64_png: &'a str,
}

/// 프로그램을 한 번만 실행한다. 어떤 실패에도 다시 실행하거나 다른 연결을 쓰지 않는다.
pub fn ask(
    command: &ApprovedCommand,
    state: &StateDir,
    asked: &Asked<'_>,
    cancel: &AtomicBool,
    emit: impl FnMut(AnalysisEvent),
) -> Result<String, AppError> {
    let command = command.get();
    let exe = command.exe.as_deref().ok_or(ProgramError::NotFound)?;
    let folder = new_folder(state)?;
    let image_path = if uses_image_file(command) {
        let image = STANDARD
            .decode(asked.image_base64_png)
            .map_err(|_| AppError::Image)?;
        let path = folder.write("image.png", &image);
        path.map_err(|_| ProgramError::Start)?
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    };
    let args: Vec<String> = command
        .answer_args()
        .iter()
        .map(|arg| arg.replace(IMAGE_PATH, &image_path))
        .collect();
    let values = [
        (PROMPT, asked.prompt),
        (SYSTEM, asked.system),
        (IMAGE, asked.image_base64_png),
        (IMAGE_PATH, image_path.as_str()),
        (MODEL, command.model.as_str()),
    ];
    let mut input = match &command.input {
        Input::Text(text) => fill(text, &values),
        Input::Json(json) => fill_json(json, &values).to_string(),
    };
    input.push('\n');
    let run = Run {
        exe,
        args: &args,
        folder: folder.path(),
        input: input.into_bytes(),
        timeout: command.timeout,
    };
    read_answer(&command.output, run, cancel, emit)
}

pub fn uses_image_file(command: &Command) -> bool {
    let in_input = match &command.input {
        Input::Text(text) => text.contains(IMAGE_PATH),
        Input::Json(json) => json.to_string().contains(IMAGE_PATH),
    };
    in_input || command.args.iter().any(|arg| arg.contains(IMAGE_PATH))
}

fn new_folder(state: &StateDir) -> Result<RunFolder, AppError> {
    let folder = state.run_folder();
    Ok(folder.map_err(|_| ProgramError::Start)?)
}

/// 넣은 값 안에 다른 자리표시자처럼 보이는 글이 있어도 다시 바꾸지 않는다.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match values.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.push_str(value);
                rest = &rest[name.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn fill_json(template: &Value, values: &[(&str, &str)]) -> Value {
    match template {
        Value::String(text) => Value::String(fill(text, values)),
        Value::Array(all) => all.iter().map(|v| fill_json(v, values)).collect(),
        Value::Object(map) => {
            let filled = map.iter().map(|(k, v)| (k.clone(), fill_json(v, values)));
            Value::Object(filled.collect())
        }
        other => other.clone(),
    }
}

fn read_answer(
    output: &Output,
    request: Run<'_>,
    cancel: &AtomicBool,
    emit: impl FnMut(AnalysisEvent),
) -> Result<String, AppError> {
    let mut answer = Answer {
        emit,
        text: String::new(),
        last: String::new(),
        finished: false,
        problem: None,
    };
    let mut lines = LineReader::default();
    let ended = run(request, cancel, |bytes| match output {
        Output::Text => {
            // 글자 가운데에서 끊긴 조각은 다음 조각과 함께 보낸다.
            let text = lines.whole_characters(bytes);
            lines.too_large || answer.piece(&text)
        }
        Output::Lines(rules) => lines.push(bytes, |line| answer.line(rules, line)),
    })?;
    if lines.too_large {
        // 받은 데까지를 답변으로 보면 안 된다.
        return Err(TransportError::TooLarge.into());
    }
    if let Some(ended) = ended {
        // 마지막 줄에는 줄바꿈이 없을 수 있다.
        let rest = lines.rest();
        match output {
            Output::Text => answer.piece(&String::from_utf8_lossy(&rest)),
            Output::Lines(rules) => answer.line(rules, &rest),
        };
        if answer.problem.is_none() && ended.code != 0 {
            return Err(failure(&ended).into());
        }
    }
    if let Some(problem) = answer.problem {
        return Err(problem);
    }
    // 끝을 알리는 줄이 정해진 프로그램인데 그 줄이 오지 않았다.
    let expects_end = matches!(output, Output::Lines(r) if r.answer.len() + r.done.len() > 0);
    if expects_end && !answer.finished {
        return Err(AnswerError::Incomplete.into());
    }
    let text = if answer.last.trim().is_empty() {
        answer.text
    } else {
        answer.last
    };
    if text.trim().is_empty() {
        return Err(AnswerError::Empty.into());
    }
    Ok(text)
}

fn failure(ended: &Ended) -> ProgramError {
    ProgramError::Failed(shown_error(&String::from_utf8_lossy(&ended.errors)))
}

struct Answer<F> {
    emit: F,
    /// 화면에 내보낸 글
    text: String,
    /// 프로그램이 마지막에 알려 준 전체 답변
    last: String,
    finished: bool,
    problem: Option<AppError>,
}

impl<F: FnMut(AnalysisEvent)> Answer<F> {
    /// 더 읽을 필요가 없으면 `true`다.
    fn piece(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        if self.text.len() + text.len() > MAX_ANSWER {
            self.problem = Some(TransportError::TooLarge.into());
            return true;
        }
        self.text.push_str(text);
        (self.emit)(AnalysisEvent::Text(text.to_string()));
        false
    }

    fn line(&mut self, rules: &Lines, line: &[u8]) -> bool {
        // 진행 안내처럼 JSON이 아닌 줄은 답변이 아니다.
        let Ok(line) = serde_json::from_slice::<Value>(line) else {
            return false;
        };
        let read = |rules: &[Rule]| {
            rules
                .iter()
                .find_map(|rule| rule.read(&line).map(str::to_string))
        };
        if let Some(text) = read(&rules.error) {
            self.problem = Some(ProgramError::Failed(shown_error(&text)).into());
            return true;
        }
        if let Some(text) = read(&rules.piece) {
            if self.piece(&text) {
                return true;
            }
        }
        let answered = read(&rules.answer);
        self.finished = match rules.done.is_empty() {
            true => answered.is_some(),
            false => read(&rules.done).is_some(),
        };
        if let Some(text) = answered {
            // 조각을 주지 않는 프로그램은 답변을 받는 대로 보인다.
            if self.text.is_empty() && self.piece(&text) {
                return true;
            }
            self.last = text;
        }
        self.finished
    }
}

/// 받은 바이트를 줄이나 온전한 글자로 나눈다. 어디서 끊겨 와도 결과가 같다.
#[derive(Default)]
struct LineReader {
    held: Vec<u8>,
    /// 줄이나 글자로 내보낸 바이트 수
    passed: usize,
    /// 한도를 넘었다. 한도를 넘어서 끝나는 줄부터는 내보내지 않는다.
    too_large: bool,
}

impl LineReader {
    /// `read`가 `true`를 돌려주거나 한도를 넘으면 거기서 멈추고 `true`를 돌려준다.
    fn push(&mut self, bytes: &[u8], mut read: impl FnMut(&[u8]) -> bool) -> bool {
        self.held.extend(bytes);
        while let Some(at) = self.held.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.held.drain(..=at).collect();
            self.passed += line.len();
            self.too_large = self.passed > MAX_OUTPUT;
            if self.too_large || read(&line) {
                return true;
            }
        }
        self.too_large = self.passed + self.held.len() > MAX_OUTPUT;
        self.too_large
    }

    fn whole_characters(&mut self, bytes: &[u8]) -> String {
        self.held.extend(bytes);
        self.too_large = self.passed + self.held.len() > MAX_OUTPUT;
        // 앞에 잘못된 바이트가 있어도 끝에서 끊긴 글자는 남겨 둔다.
        let last = self.held.utf8_chunks().last();
        let last = last.map_or(&[][..], |chunk| chunk.invalid());
        let cut_off = std::str::from_utf8(last).is_err_and(|e| e.error_len().is_none());
        let cut = self.held.len() - if cut_off { last.len() } else { 0 };
        self.passed += cut;
        let whole: Vec<u8> = self.held.drain(..cut).collect();
        String::from_utf8_lossy(&whole).replace('\r', "")
    }

    fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }
}

/// 표준 출력 전체를 모은다.
fn collect(
    command: &Command,
    args: &[String],
    state: &StateDir,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Ended), AppError> {
    let exe = command.exe.as_deref().ok_or(ProgramError::NotFound)?;
    let folder = new_folder(state)?;
    let mut output = Vec::new();
    let request = Run {
        exe,
        args,
        folder: folder.path(),
        input: Vec::new(),
        timeout,
    };
    let ended = run(request, cancel, |bytes| {
        output.extend(bytes);
        output.len() > MAX_OUTPUT
    })?;
    Ok((output, ended.ok_or(TransportError::TooLarge)?))
}

/// 연결 파일에 적힌 방법으로 모델 목록을 얻는다. 화면이나 질문은 넘기지 않는다.
pub fn list_models(
    command: &ApprovedCommand,
    state: &StateDir,
    cancel: &AtomicBool,
) -> Result<Vec<String>, AppError> {
    let command = command.get();
    let (args, format) = match &command.models {
        Models::None => return Err(ProgramError::NoCommand.into()),
        Models::Fixed(ids) => return Ok(ids.clone()),
        Models::Ask { args, format } => (args, format),
    };
    let (output, ended) = collect(command, args, state, LIST_TIMEOUT, cancel)?;
    if ended.code != 0 {
        return Err(failure(&ended).into());
    }
    let mut ids: Vec<String> = Vec::new();
    let mut add = |id: &str| {
        // 실행 인수가 될 이름이다. 옵션처럼 읽힐 것과 안내 문장은 뺀다.
        let usable = !id.is_empty()
            && !id.starts_with('-')
            && !id.contains(|c: char| c.is_control() || c.is_whitespace());
        if usable && !ids.iter().any(|known| known == id) {
            ids.push(id.to_string());
        }
    };
    match format {
        ModelsFormat::Lines => {
            let text = String::from_utf8_lossy(&output);
            for line in text.lines() {
                add(line.split('\t').next().unwrap_or_default().trim());
            }
        }
        ModelsFormat::Json { items, rule } => {
            let json: Value = serde_json::from_slice(&output).unwrap_or_default();
            let items = json.pointer(items).and_then(Value::as_array);
            for item in items.into_iter().flatten() {
                add(rule.read(item).unwrap_or_default());
            }
        }
    }
    if ids.is_empty() {
        return Err(AppError::NoModelList);
    }
    Ok(ids)
}

/// 상태 확인 명령의 종료 코드만 본다. 출력에는 계정 정보가 있을 수 있어 버린다.
pub fn check_login(
    command: &ApprovedCommand,
    state: &StateDir,
    cancel: &AtomicBool,
) -> Result<(), AppError> {
    let command = command.get();
    let args = command.status.as_ref().ok_or(ProgramError::NoCommand)?;
    let (_, ended) = collect(command, args, state, STATUS_TIMEOUT, cancel)?;
    match ended.code {
        0 => Ok(()),
        _ => Err(ProgramError::SignedOut.into()),
    }
}

/// 그 프로그램의 로그인 명령을 보이는 콘솔 창에서 실행하고, 끝나면 상태를 확인한다.
/// 상태 확인 명령이 없으면 `false`다.
pub fn log_in(
    command: &ApprovedCommand,
    state: &StateDir,
    cancel: &AtomicBool,
) -> Result<bool, AppError> {
    let inner = command.get();
    let exe: &Path = inner.exe.as_deref().ok_or(ProgramError::NotFound)?;
    let args = inner.login.as_ref().ok_or(ProgramError::NoCommand)?;
    let folder = new_folder(state)?;
    run_in_console(exe, args, folder.path(), cancel)?;
    if inner.status.is_none() {
        return Ok(false);
    }
    check_login(command, state, cancel).map(|()| true)
}
