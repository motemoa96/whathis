//! 연결 종류와 관계없는 분석 요청과 결과, 프롬프트 구성, 보낼 곳의 결정.

use crate::config::canonical_language_name;
use crate::foundation::command::{self, Asked};
use crate::foundation::compat::{
    build_chat_body, list_compat_models, stream_answer, AnalysisEvent, Current, ModelList, Options, Turn,
};
use crate::foundation::config::{ApprovedCommand, ApprovedEndpoint, Settings};
use crate::foundation::connections::{Command, Connections, Document, Entry, FileError, Kind, Models};
use crate::foundation::error::AppError;
use crate::foundation::http::{Endpoint, TransportError};
use crate::foundation::models::{self, Known};
use crate::foundation::program::{command_line, ProgramError};
use crate::foundation::secrets::{CompatKey, KeyState, SecretStore, StoreError};
use crate::foundation::state::StateDir;
use crate::history::ChatTurn;
use crate::i18n::{ui_strings, UiLang};
use crate::win_util::{WM_APP_ASK_TO_SEND, WM_APP_CHANGE_CONNECTION};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

pub struct AnalysisRequest {
    pub image_base64_png: String,
    pub question: Option<String>,
    pub target_language: String,
    pub system_prompt_template: String,
    pub history: Vec<ChatTurn>,
}

pub struct AnalysisResult {
    pub text: String,
    pub user_prompt_used: String,
    pub provider_label: String,
    pub first_token_ms: Option<u128>,
    pub elapsed_ms: u128,
}

/// 요청 한 건이 갈 곳의 고정된 사본. 전송에 동의한 곳만 담을 수 있고 키 원문은 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Server {
        id: String,
        name: String,
        endpoint: ApprovedEndpoint,
        model: String,
        key_ref: Option<String>,
    },
    Command {
        name: String,
        command: ApprovedCommand,
    },
}

/// 지금 설정으로 보낼 수 있는 곳. 보낼 수 없으면 그 이유다.
pub type Connection = Result<Target, AppError>;

impl Target {
    /// 같은 값이면 대화를 이어 갈 수 있다. 모델만 바뀐 것은 같은 곳이다.
    pub fn destination(&self) -> String {
        match self {
            Target::Server { endpoint, .. } => endpoint.get().canonical(),
            Target::Command { command, .. } => format!("{:?}", command.get().exe),
        }
    }

    /// 화면에 보일 주소나 프로그램. 주소는 `/v1`까지의 경로를 포함한다.
    pub fn shown_address(&self) -> String {
        match self {
            Target::Server { endpoint, .. } => endpoint.get().base(),
            Target::Command { command, .. } => program_name(command.get()),
        }
    }

    pub fn is_loopback(&self) -> bool {
        matches!(self, Target::Server { endpoint, .. } if endpoint.get().is_loopback())
    }

    pub fn label(&self) -> String {
        match self {
            Target::Server { name, model, .. } => label(name, model),
            Target::Command { name, command } => label(name, &command.get().model),
        }
    }
}

/// 동의를 받아야 하는 곳
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Server(Endpoint),
    Program(Arc<Command>),
}

impl Place {
    pub fn shown(&self) -> String {
        match self {
            Place::Server(endpoint) => endpoint.base(),
            Place::Program(command) => program_name(command),
        }
    }

    /// 실행할 프로그램과 인수를 적힌 그대로 모두 보인다. 서버이면 없다.
    pub fn commands(&self, lang: UiLang) -> Option<String> {
        let Place::Program(command) = self else {
            return None;
        };
        let s = ui_strings(lang);
        let exe = command.exe.as_ref();
        let exe = exe.map_or(command.program.clone(), |exe| exe.to_string_lossy().into_owned());
        let answer = command.answer_args();
        let list = match &command.models {
            Models::Ask { args, .. } => Some(args),
            _ => None,
        };
        let all = [
            (s.run_answer, Some(&answer)),
            (s.run_models, list),
            (s.run_login, command.login.as_ref()),
            (s.run_status, command.status.as_ref()),
        ];
        let line = |(what, args): (&str, Option<&Vec<String>>)| {
            Some(format!("{what}\n{}", command_line(&exe, args?)))
        };
        Some(all.into_iter().filter_map(line).collect::<Vec<_>>().join("\n\n"))
    }
}

/// 화면에는 폴더를 뺀 이름만 보인다.
fn program_name(command: &Command) -> String {
    let name = command.program.rsplit(['/', '\\']).next();
    name.unwrap_or_default().to_string()
}

fn label(name: &str, model: &str) -> String {
    match model.trim() {
        "" => name.to_string(),
        model => format!("{name} ({model})"),
    }
}

fn selected<'a>(settings: &Settings, connections: Option<&'a Connections>) -> Option<&'a Entry> {
    connections?.get(settings.connection.as_deref()?)
}

/// `connections`는 최초 안내를 수락한 뒤에만 있다.
pub fn connection(settings: &Settings, connections: Option<&Connections>) -> Connection {
    if connections.is_none() {
        return Err(AppError::NoticeNeeded);
    }
    let entry = selected(settings, connections).ok_or(AppError::NotSelected)?;
    let document = entry.usable()?;
    let name = document.name.clone();
    match &document.kind {
        Kind::Server { endpoint, .. } => {
            let endpoint = endpoint.as_ref().ok_or(AppError::AddressOrModel)?;
            // 전각 공백과 탭까지 공백만 있으면 없는 것이다.
            if document.model.trim().is_empty() {
                return Err(AppError::AddressOrModel);
            }
            Ok(Target::Server {
                id: entry.id.clone(),
                name,
                endpoint: settings.approved(endpoint).ok_or(AppError::NotApproved)?,
                model: document.model.clone(),
                key_ref: settings.key_refs.get(&entry.id).cloned(),
            })
        }
        Kind::Command(command) => {
            if command.program.is_empty() || (command.needs_model() && command.model.is_empty()) {
                return Err(AppError::ProgramOrModel);
            }
            if command.exe.is_none() {
                return Err(ProgramError::NotFound.into());
            }
            let command = settings.approved_command(command);
            Ok(Target::Command {
                name,
                command: command.ok_or(AppError::NotApproved)?,
            })
        }
    }
}

/// 모델 목록을 물을 곳. 동의한 연결에만 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub id: String,
    pub source: String,
    place: ListPlace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ListPlace {
    Server(ApprovedEndpoint, Option<String>),
    Command(ApprovedCommand),
}

/// 물을 방법이 없거나 동의하지 않은 연결이면 없다.
pub fn listing(settings: &Settings, entry: &Entry) -> Option<Listing> {
    let document = entry.usable().ok()?;
    let place = match &document.kind {
        Kind::Server { endpoint, .. } => ListPlace::Server(
            settings.approved(endpoint.as_ref()?)?,
            settings.key_refs.get(&entry.id).cloned(),
        ),
        Kind::Command(command) => {
            let asks = matches!(command.models, Models::Ask { .. }) && command.exe.is_some();
            ListPlace::Command(settings.approved_command(command).filter(|_| asks)?)
        }
    };
    Some(Listing {
        id: entry.id.clone(),
        source: document.list_source()?,
        place,
    })
}

/// 트레이, 팝업, 설정 창이 함께 쓰는 연결 한 줄
#[derive(Clone)]
pub struct ProviderItem {
    /// 메뉴 번호
    pub slot: usize,
    pub id: String,
    pub label: String,
    pub selected: bool,
    /// 보내면 이 PC 밖으로 나갈 수 있는지
    pub external: bool,
}

/// 파일에 확정된 상태의 사본. 트레이, 팝업, 설정 창이 모두 이것만 보고 그린다.
#[derive(Clone)]
pub struct SyncState {
    pub settings: Settings,
    pub connection: Connection,
    pub items: Vec<ProviderItem>,
    /// 연결 파일에 적힌 값 그대로. 파일에 오류가 있으면 마지막 정상값이다.
    pub name: String,
    pub address: String,
    pub model: String,
    /// 고른 것이 명령 연결이면 그 내용. 파일에 오류가 있으면 마지막 정상값이다.
    pub command: Option<Arc<Command>>,
    /// 지금 쓸 수 있는 주소. 파일에 오류가 있으면 없다.
    pub endpoint: Option<Endpoint>,
    /// 연결 파일의 오류. 있으면 어디로도 보내지 않는다.
    pub issue: Option<FileError>,
    /// 저장한 키를 지금 주소에 쓸 수 있는지. 저장한 키가 없으면 `None`이다.
    pub key: Option<Result<(), AppError>>,
    /// 마지막으로 받은 모델 목록. 동의하지 않은 연결이면 비어 있다.
    pub known: Known,
    /// 모델 목록을 물을 곳. 동의하지 않았거나 물을 방법이 없으면 없다.
    pub listing: Option<Listing>,
    /// 주 창이 붙인 연결의 번호. 주소, 키, 동의나 파일의 오류가 바뀔 때마다 오른다.
    pub number: u64,
}

impl SyncState {
    /// 저장한 키를 쓸 수 있는지도 미리 확인해 세 화면이 같은 준비 상태를 보이게 한다.
    pub fn read(settings: &Settings, connections: Option<&Connections>, state: &StateDir) -> Self {
        let entry = selected(settings, connections);
        let shown = entry.and_then(Entry::last_good);
        let usable = entry.and_then(|entry| entry.usable().ok());
        let endpoint = usable.and_then(Document::endpoint).cloned();
        let key_ref = entry.and_then(|entry| settings.key_refs.get(&entry.id));
        let model = shown.map_or("", |d| &d.model);
        let mut model_has_key = false;
        let key = key_ref.map(|key_ref| match &endpoint {
            Some(endpoint) => stored_key(state, Some(key_ref), endpoint)
                .map(|key| model_has_key = key.is_some_and(|key| key.is_in(model))),
            None => Err(AppError::KeyUnusable),
        });
        let connection = connection(settings, connections);
        let mut sync = Self {
            settings: settings.clone(),
            // 키를 먼저 고쳐야 보낼 수 있으므로 그 전에는 전송 동의를 묻지 않는다.
            connection: match (connection, &key) {
                (Ok(_) | Err(AppError::NotApproved), Some(Err(e))) => Err(e.clone()),
                (Ok(_) | Err(AppError::NotApproved), _) if model_has_key => {
                    Err(AppError::ModelHasKey)
                }
                (connection, _) => connection,
            },
            items: Vec::new(),
            name: shown.map_or_else(String::new, |d| d.name.clone()),
            address: shown.map_or_else(String::new, |d| d.address().to_string()),
            model: model.to_string(),
            command: shown.and_then(Document::command).cloned(),
            endpoint,
            issue: entry.and_then(Entry::issue),
            key,
            known: entry.map_or_else(Known::default, |entry| known(settings, entry, state)),
            listing: entry.and_then(|entry| listing(settings, entry)),
            number: 0,
        };
        let ready = sync.connection.is_ok() || sync.unapproved().is_some();
        let item = |other: &Entry| {
            let selected = entry.is_some_and(|entry| entry.id == other.id);
            ProviderItem {
                slot: other.slot,
                id: other.id.clone(),
                label: match selected && ready {
                    true => label(&sync.name, &sync.model),
                    false => other.name().to_string(),
                },
                selected,
                external: may_leave(settings, other, state),
            }
        };
        let entries = connections.map_or(&[][..], Connections::entries);
        sync.items = entries.iter().map(item).collect();
        sync
    }

    /// 전송 동의만 남은 곳
    pub fn unapproved(&self) -> Option<Place> {
        match self.connection {
            Err(AppError::NotApproved) => match &self.command {
                Some(command) => Some(Place::Program(command.clone())),
                None => self.endpoint.clone().map(Place::Server),
            },
            _ => None,
        }
    }

    /// 모델 이름. 모델을 고르지 않는 프로그램이면 연결 이름이다.
    pub fn shown_model(&self) -> &str {
        match self.model.trim() {
            "" => &self.name,
            model => model,
        }
    }

    /// 고른 모델이 이 PC의 서버를 거쳐 다른 곳에서 도는지
    pub fn is_external(&self) -> bool {
        self.known.is_external(self.model.trim())
    }

    /// 팝업이 묶이는 연결. 전송 동의만 달라진 것은 같은 연결이다.
    pub fn link(&self) -> Link {
        Link {
            id: self.settings.connection.clone(),
            endpoint: self.endpoint.clone(),
            command: self.command.clone(),
            model: self.model.clone(),
            key_ref: self.key_ref().cloned(),
            problem: match &self.connection {
                Ok(_) | Err(AppError::NotApproved) => None,
                Err(e) => Some(e.clone()),
            },
        }
    }

    /// 고른 연결에 저장한 키의 참조
    pub fn key_ref(&self) -> Option<&String> {
        self.settings.key_refs.get(self.settings.connection.as_deref()?)
    }

    /// 연결 이름. 아직 쓸 수 없으면 '연결 설정'이다.
    pub fn label(&self, lang: UiLang) -> String {
        match &self.connection {
            Ok(_) | Err(AppError::NotApproved) => label(&self.name, &self.model),
            Err(_) => ui_strings(lang).connect_setup.to_string(),
        }
    }

    /// 상태 줄에 보일 문구
    pub fn status(&self, lang: UiLang) -> String {
        let s = ui_strings(lang);
        match (&self.connection, self.unapproved()) {
            (Ok(target), _) => {
                let shown = format!("{}  ·  {}", target.label(), target.shown_address());
                self.mark_external(shown, lang)
            }
            (_, Some(place)) => s
                .status_unapproved
                .replace("{to}", &place.shown())
                .replace("{model}", self.shown_model()),
            (Err(e), _) => e.text(lang),
        }
    }

    pub fn mark_external(&self, text: String, lang: UiLang) -> String {
        match self.is_external() {
            true => format!("{text}  ·  {}", ui_strings(lang).model_external),
            false => text,
        }
    }
}

/// 이 연결로 보낸 것이 이 PC 밖으로 나갈 수 있는지. 알 수 없으면 나가는 것으로 본다.
fn may_leave(settings: &Settings, entry: &Entry, state: &StateDir) -> bool {
    let Ok(document) = entry.usable() else {
        return true;
    };
    let model = document.model.trim();
    !document.endpoint().is_some_and(Endpoint::is_loopback)
        || known(settings, entry, state).is_external(model)
        || models::names_cloud(model)
}

/// 이 연결에서 고를 수 있는 모델
fn known(settings: &Settings, entry: &Entry, state: &StateDir) -> Known {
    let command = entry.last_good().and_then(Document::command);
    if let Some(Models::Fixed(ids)) = command.map(|command| &command.models) {
        let mut fixed = Known::default();
        fixed.ids = ids.clone();
        return fixed;
    }
    match listing(settings, entry) {
        Some(listing) => models::known(state, &listing.id, &listing.source),
        None => Known::default(),
    }
}

/// 연결 하나를 가리키는 값. 하나라도 다르면 다른 연결이다.
#[derive(Clone, PartialEq)]
pub struct Link {
    id: Option<String>,
    endpoint: Option<Endpoint>,
    command: Option<Arc<Command>>,
    model: String,
    key_ref: Option<String>,
    problem: Option<AppError>,
}

/// 설정 창에서 고친 값
pub enum Edit {
    Server {
        name: String,
        address: String,
        model: String,
    },
    Command {
        name: String,
        program: String,
        args: Vec<String>,
        model: String,
    },
}

/// 창이 주 창에 맡기는 연결 변경. 저장 단위마다 따로 확정한다.
pub enum ConnectionChange {
    /// 다른 연결을 고른다.
    Select(String),
    /// 새 파일로 넣고 고른다.
    Add {
        stem: String,
        bytes: Vec<u8>,
    },
    /// 고른 연결의 파일, 키, 받아 둔 목록을 지운다. 어느 연결인지 보고 누른 것만 지운다.
    Remove(String),
    /// 고른 연결의 파일에 적을 값
    Edit(String, Edit),
    SaveKey(CompatKey),
    DeleteKey,
    /// 망가진 키 파일을 `n`번째 이름으로 옮기고 모든 연결에서 키를 뺀다. 그 이름과 영향을 보고 확인했다.
    ResetKeys(u8),
    /// 여기로 보내거나 이 프로그램을 실행하는 데 동의했다.
    Approve(Place),
    Revoke,
}

/// 확정된 변경
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Done,
    /// 바꿨지만 이전 모델 목록을 지우지 못했다.
    ListLeft,
    /// 키 파일을 열 수 없어 지우지 않고 `n`번째 이름으로 옮겼다.
    KeySetAside(u8),
}

/// `WM_APP_CHANGE_CONNECTION`이 가리키는 값. 보내는 동안만 유효하다.
pub struct ChangeConnection {
    /// 주 창이 꺼내 간다.
    pub change: Option<ConnectionChange>,
    pub result: Result<Changed, AppError>,
    /// 끝난 뒤의 상태
    pub now: Option<Box<SyncState>>,
}

/// 돌아오기 전에 열린 창이 모두 새 상태를 받는다. 부른 창의 상태도 바뀌므로 그 뒤에는 상태를
/// 다시 읽어야 한다. 전해 받지 못한 창도 맞출 수 있게 끝난 뒤의 상태를 함께 돌려준다.
pub fn change_connection(
    controller: HWND,
    change: ConnectionChange,
) -> (Result<Changed, AppError>, Option<Box<SyncState>>) {
    let mut request = ChangeConnection {
        change: Some(change),
        result: Err(AppError::Interrupted),
        now: None,
    };
    let pointer = LPARAM(&mut request as *mut ChangeConnection as isize);
    unsafe { SendMessageW(controller, WM_APP_CHANGE_CONNECTION, WPARAM(0), pointer) };
    (request.result, request.now)
}

/// 주 창이 보내도 된다고 확인한 표시. 주 창만 만들고, 보내는 동안 연결이나 동의가 바뀌면 거둔다.
/// 창이 바뀐 상태를 전해 받지 못했어도 이것 없이는 아무것도 보낼 수 없다.
#[derive(Clone)]
pub struct Permit(Arc<AtomicBool>);

impl Permit {
    pub fn grant() -> Self {
        Self(Arc::default())
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// 창이 보내려는 요청
pub enum Outgoing {
    Question(Target),
    ModelList {
        /// 창이 알고 있는 연결의 번호
        number: u64,
        endpoint: ApprovedEndpoint,
        /// 함께 보낼 저장한 키. 입력칸의 키를 쓰거나 키가 없으면 없다.
        key_ref: Option<String>,
    },
    /// 적용된 연결의 모델 목록
    Refresh {
        listing: Listing,
        /// 창이 알고 있는 연결의 번호. 날마다 하는 갱신이면 없다.
        number: Option<u64>,
    },
    /// 설정 창의 [시험하기]
    Test(Target),
    /// 설정 창의 [로그인]. 모델 목록이나 답변은 요청하지 않는다.
    LogIn(ApprovedCommand),
}

/// `WM_APP_ASK_TO_SEND`가 가리키는 값. 보내는 동안만 유효하다.
pub struct AskToSend {
    pub window: HWND,
    /// 허락하면 주 창이 꺼내 간다.
    pub outgoing: Option<Outgoing>,
    pub permit: Option<Permit>,
    /// 거절했을 때의 지금 상태
    pub now: Option<Box<SyncState>>,
}

/// 보내기 직전에 주 창의 확인을 받는다. 주 창이 아는 상태와 하나라도 다르면 거절되고, 주 창의 지금
/// 상태가 돌아온다. 바뀐 상태를 놓친 창도 이것을 반영하면 다시 보낼 수 있다.
pub fn ask_to_send(
    controller: HWND,
    window: HWND,
    outgoing: Outgoing,
) -> Result<Permit, Option<Box<SyncState>>> {
    let mut request = AskToSend {
        window,
        outgoing: Some(outgoing),
        permit: None,
        now: None,
    };
    let pointer = LPARAM(&mut request as *mut AskToSend as isize);
    unsafe { SendMessageW(controller, WM_APP_ASK_TO_SEND, WPARAM(0), pointer) };
    request.permit.ok_or(request.now)
}

pub fn resolve_system_prompt(template: &str, target_language: &str) -> String {
    let canonical = canonical_language_name(target_language);
    if template.contains("{language}") {
        template.replace("{language}", &canonical)
    } else {
        format!("{}\nAlways respond in {canonical}.", template.trim())
    }
}

pub fn build_user_prompt(question: Option<&str>, target_language: &str) -> String {
    let trimmed = question.unwrap_or("").trim();
    if trimmed.is_empty() {
        let canonical = canonical_language_name(target_language);
        format!("Translate all text in this image into {canonical}.")
    } else {
        trimmed.to_string()
    }
}

/// 서버에 넣어 볼 항목. 같은 화면은 늘 같게 번역하고, 질문에는 서버의 기본값을 쓴다. 이 PC 밖의 서버에는
/// 온도를 보내지 않는다.
pub fn options_for(known: &Known, loopback: bool, translating: bool) -> Options {
    Options {
        no_thinking: known.tries_effort(loopback),
        steady: loopback && translating,
    }
}

/// 요청을 한 번 보내고 도착하는 대로 `emit`에 넘긴다. 작업 스레드에서만 부른다.
pub fn analyze_image_streaming(
    req: &AnalysisRequest,
    target: &Target,
    state: &StateDir,
    permit: &Permit,
    mut emit: impl FnMut(AnalysisEvent),
) -> Result<AnalysisResult, AppError> {
    let started = Instant::now();
    let mut first_token_ms = None;
    let instructions = resolve_system_prompt(&req.system_prompt_template, &req.target_language);
    let user_prompt = build_user_prompt(req.question.as_deref(), &req.target_language);
    let turns: Vec<Turn> = req
        .history
        .iter()
        .map(|turn| Turn {
            question: &turn.user_prompt,
            answer: &turn.assistant_text,
        })
        .collect();
    let mut emit = |event| {
        if matches!(event, AnalysisEvent::Text(_)) && first_token_ms.is_none() {
            first_token_ms = Some(started.elapsed().as_millis());
        }
        emit(event);
    };
    let text = match target {
        Target::Server {
            id,
            endpoint,
            model,
            key_ref,
            ..
        } => {
            let key = stored_key(state, key_ref.as_deref(), endpoint.get())?;
            if key.as_ref().is_some_and(|key| key.is_in(model)) {
                return Err(AppError::ModelHasKey);
            }
            let known = models::known(state, id, &endpoint.get().canonical());
            let current = Current {
                question: &user_prompt,
                image_base64_png: &req.image_base64_png,
            };
            let options = options_for(&known, endpoint.get().is_loopback(), req.question.is_none());
            let body = build_chat_body(model, &instructions, &turns, &current, options);
            stream_answer(endpoint, key.as_ref(), &body, &permit.0, &mut emit)
                .map_err(|e| name_local_server(e, endpoint.get()))?
        }
        Target::Command { command, .. } => {
            let asked = Asked {
                system: &instructions,
                prompt: &with_earlier(&turns, &user_prompt),
                image_base64_png: &req.image_base64_png,
            };
            command::ask(command, state, &asked, &permit.0, &mut emit)?
        }
    };

    Ok(AnalysisResult {
        text,
        user_prompt_used: user_prompt,
        provider_label: target.label(),
        first_token_ms,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

/// 프로그램은 한 번의 글만 받으므로 이전 문답을 질문 앞에 적는다.
fn with_earlier(turns: &[Turn<'_>], question: &str) -> String {
    if turns.is_empty() {
        return question.to_string();
    }
    let mut text = String::from("[Earlier in this conversation]\n");
    for turn in turns {
        text += &format!("User: {}\nAssistant: {}\n", turn.question, turn.answer);
    }
    format!("{text}\n[Current request]\n{question}")
}

/// 적용된 연결의 모델 목록을 받아 저장한다. 화면이나 질문은 보내지 않는다.
pub fn refresh_models(
    state: &StateDir,
    listing: &Listing,
    permit: &Permit,
    now: u64,
) -> Result<ModelList, AppError> {
    let mut list = match &listing.place {
        ListPlace::Server(endpoint, key_ref) => {
            let key_ref = key_ref.as_deref();
            load_models(state, endpoint, None, key_ref, key_ref, permit)?
        }
        ListPlace::Command(command) => ModelList {
            ids: command::list_models(command, state, &permit.0)?,
            ..ModelList::default()
        },
    };
    let stored = models::store(state, &listing.id, &listing.source, &list, now, &permit.0);
    list.unsaved = stored.is_err();
    Ok(list)
}

/// 보이는 콘솔 창에서 로그인한다. 상태를 확인했으면 `true`다.
pub fn log_in(state: &StateDir, command: &ApprovedCommand, permit: &Permit) -> Result<bool, AppError> {
    command::log_in(command, state, &permit.0)
}

/// 아직 적용하지 않은 주소나 저장하지 않은 키로도 물을 수 있다. `typed`는 아직 저장하지 않은 키, `key_ref`는 이
/// 요청에 쓸 저장한 키, `saved_ref`는 쓰지 않더라도 설정에 연결된 키다.
pub fn load_models(
    state: &StateDir,
    endpoint: &ApprovedEndpoint,
    typed: Option<CompatKey>,
    key_ref: Option<&str>,
    saved_ref: Option<&str>,
    permit: &Permit,
) -> Result<ModelList, AppError> {
    // 보내는 키와 다른 키가 저장돼 있어도 목록에서 함께 찾는다. 확인할 수 없으면 요청하지 않는다.
    let stored = saved_ref.map(|_| SecretStore::new(state).load());
    let stored = stored.transpose()?;
    if let Some(stored) = &stored {
        // 저장 파일이 사라지면 빈 저장소로 읽힌다. 연결된 키가 없으면 열지 못한 것과 같다.
        if stored.key_for(saved_ref, endpoint.get()) == KeyState::Missing {
            return Err(StoreError::Undecryptable.into());
        }
    }
    let key = match typed {
        Some(key) => Some(key),
        None => stored_key(state, key_ref, endpoint.get())?,
    };
    let listed = list_compat_models(endpoint, key.as_ref(), &permit.0);
    let mut models = listed.map_err(|e| name_local_server(e, endpoint.get()))?;
    if let Some(stored) = stored {
        let all = models.ids.len();
        models.ids.retain(|id| !stored.has_key_in(id));
        models.external.retain(|id| !stored.has_key_in(id));
        models.withheld |= models.ids.len() < all;
    }
    Ok(models)
}

/// 이 PC의 서버에 닿지 못했으면 다른 곳으로 보내지 않았다는 안내로 바꾼다.
fn name_local_server(error: AppError, endpoint: &Endpoint) -> AppError {
    match error {
        AppError::Transport(TransportError::Connect) if endpoint.is_loopback() => {
            AppError::LocalServer
        }
        error => error,
    }
}

/// 저장한 키를 보내기 직전에만 연다. 쓸 수 없는 키를 없는 키로 바꾸어 보내지 않는다.
fn stored_key(
    state: &StateDir,
    key_ref: Option<&str>,
    endpoint: &Endpoint,
) -> Result<Option<CompatKey>, AppError> {
    if key_ref.is_none() {
        return Ok(None);
    }
    let vault = SecretStore::new(state).load()?;
    match vault.key_for(key_ref, endpoint) {
        KeyState::None => Ok(None),
        KeyState::Ready(key) => Ok(Some(key)),
        KeyState::OtherAddress | KeyState::Missing => Err(AppError::KeyUnusable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_TRANSLATE_SYSTEM_PROMPT;

    #[test]
    fn resolves_system_prompt_language_placeholder() {
        let p = resolve_system_prompt(DEFAULT_TRANSLATE_SYSTEM_PROMPT, "일본어");
        assert!(p.contains("Japanese (日本語)"));
        assert!(!p.contains("{language}"));

        let custom_without_placeholder = "Summarize concisely in bullet points.";
        let p2 = resolve_system_prompt(custom_without_placeholder, "영어");
        assert!(p2.contains("Always respond in English."));
    }
}
