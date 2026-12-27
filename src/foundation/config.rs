//! settings.json과 최초 안내의 수락, 전송 동의.

use super::connections::Command;
use super::http::Endpoint;
use super::state::{FileIssue, StateDir, SETTINGS};
use crate::config::{
    is_custom_prompt, normalize_language_label, HotkeyConfig, DEFAULT_QA_SYSTEM_PROMPT,
    DEFAULT_TRANSLATE_SYSTEM_PROMPT,
};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// 최초 안내를 수락한 상태. 이 값 없이는 연결 파일을 만들거나 읽을 수 없다.
pub struct NoticeAccepted(());

const SCHEMA_VERSION: u64 = 1;
/// 최초 안내 문안이 바뀌면 올린다.
pub const NOTICE_VERSION: u32 = 3;

/// 무엇에 동의했는지
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ApprovalKind {
    /// 서버의 스킴, 호스트, 포트
    #[serde(rename = "compatible")]
    Server,
    /// 연결 파일의 내용과 찾은 실행 파일
    #[serde(rename = "command")]
    Command,
}

/// 사용자가 전송에 동의한 서버. 이 값 없이는 추론도 모델 조회도 보낼 수 없다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedEndpoint(Endpoint);

impl ApprovedEndpoint {
    pub fn get(&self) -> &Endpoint {
        &self.0
    }
}

/// 사용자가 실행에 동의한 프로그램과 인수. 이 값 없이는 어떤 명령도 실행할 수 없다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedCommand(Arc<Command>);

impl ApprovedCommand {
    pub fn get(&self) -> &Command {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Approval {
    pub kind: ApprovalKind,
    pub origin_or_registration_ref: String,
    pub notice_version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settings {
    pub target_language: String,
    pub hotkey: HotkeyConfig,
    pub right_click_hold_enabled: bool,
    pub right_click_hold_ms: u32,
    pub custom_translate_prompt: Option<String>,
    pub custom_qa_prompt: Option<String>,
    pub auto_save_history: bool,
    /// 고른 연결의 파일 이름
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// 연결마다 저장한 키의 참조. 키 원문은 보호 저장소에만 있다.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub key_refs: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_registration_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_version: Option<u32>,
    pub approved_destinations: Vec<Approval>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target_language: "한국어".to_string(),
            hotkey: HotkeyConfig::default(),
            right_click_hold_enabled: true,
            right_click_hold_ms: 600,
            custom_translate_prompt: None,
            custom_qa_prompt: None,
            auto_save_history: false,
            connection: None,
            key_refs: BTreeMap::new(),
            active_registration_ref: None,
            notice_version: None,
            approved_destinations: Vec::new(),
        }
    }
}

/// 값을 읽지 못해 기본값을 쓴 항목. 원래 값은 싣지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Warning(pub &'static str);

#[derive(Debug)]
pub struct Loaded {
    pub settings: Settings,
    pub warnings: Vec<Warning>,
    /// 연결을 고르지 않아 설정 안내가 필요하다.
    pub needs_setup: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    File(FileIssue),
    Missing,
    Corrupt,
    NewerVersion,
}

/// 파일이 없으면 연결을 고르지 않은 기본 설정이다.
pub fn load_settings(state: &StateDir) -> Result<Loaded, LoadError> {
    parse_settings(state.read(&SETTINGS).map_err(LoadError::File)?.as_deref())
}

fn parse_settings(bytes: Option<&[u8]>) -> Result<Loaded, LoadError> {
    match bytes {
        None => Ok(Loaded {
            settings: Settings::default(),
            warnings: Vec::new(),
            needs_setup: true,
        }),
        Some(bytes) => {
            let mut fields = Fields::parse(bytes)?;
            let mut settings = fields.common();
            settings.auto_save_history = fields.boolean("auto_save_history", false);
            settings.connection = fields
                .take("connection")
                .and_then(|v| fields.reference("connection", v));
            settings.key_refs = fields.key_refs();
            settings.active_registration_ref = fields
                .take("active_registration_ref")
                .and_then(|v| fields.reference("active_registration_ref", v));
            settings.notice_version = fields.number("notice_version");
            settings.approved_destinations = fields.approvals();
            Ok(Loaded {
                needs_setup: settings.connection.is_none(),
                settings,
                warnings: fields.warnings,
            })
        }
    }
}

impl Settings {
    /// 지금 파일을 읽을 수 없거나 더 새 버전이면 덮어쓰지 않는다.
    pub fn save(&self, state: &StateDir) -> Result<(), LoadError> {
        let current = state.read(&SETTINGS).map_err(LoadError::File)?;
        parse_settings(current.as_deref())?;
        #[derive(Serialize)]
        struct Versioned<'a> {
            schema_version: u64,
            #[serde(flatten)]
            settings: &'a Settings,
        }
        let bytes = serde_json::to_vec_pretty(&Versioned {
            schema_version: SCHEMA_VERSION,
            settings: self,
        })
        .map_err(|_| LoadError::Corrupt)?;
        state
            .replace(&SETTINGS, &bytes, current.as_deref())
            .map_err(LoadError::File)
    }

    pub fn notice(&self) -> Option<NoticeAccepted> {
        (self.notice_version == Some(NOTICE_VERSION)).then_some(NoticeAccepted(()))
    }

    /// 지금 안내로 이 서버(스킴, 호스트, 포트)에 보내는 데 동의했을 때만 값이 있다.
    pub fn approved(&self, endpoint: &Endpoint) -> Option<ApprovedEndpoint> {
        self.is_approved(ApprovalKind::Server, &endpoint.origin())
            .then(|| ApprovedEndpoint(endpoint.clone()))
    }

    /// 지금 안내로 이 내용 그대로 실행하는 데 동의했을 때만 값이 있다.
    pub fn approved_command(&self, command: &Arc<Command>) -> Option<ApprovedCommand> {
        self.is_approved(ApprovalKind::Command, &command.mark)
            .then(|| ApprovedCommand(command.clone()))
    }

    fn is_approved(&self, kind: ApprovalKind, place: &str) -> bool {
        let agreed = |a: &Approval| {
            a.kind == kind
                && a.notice_version == NOTICE_VERSION
                && a.origin_or_registration_ref == place
        };
        self.notice().is_some() && !place.is_empty() && self.approved_destinations.iter().any(agreed)
    }

    /// 이 서버(스킴, 호스트, 포트)로 보내는 데 동의했다고 적는다. 이전 고지판의 동의는 지운다.
    pub fn approve(&mut self, endpoint: &Endpoint) {
        self.agree(ApprovalKind::Server, endpoint.origin());
    }

    /// 이 내용 그대로 실행하는 데 동의했다고 적는다.
    pub fn approve_command(&mut self, command: &Command) {
        self.agree(ApprovalKind::Command, command.mark.clone());
    }

    fn agree(&mut self, kind: ApprovalKind, place: String) {
        self.approved_destinations
            .retain(|a| a.kind != kind || a.origin_or_registration_ref != place);
        self.approved_destinations.push(Approval {
            kind,
            origin_or_registration_ref: place,
            notice_version: NOTICE_VERSION,
        });
    }

    pub fn translate_prompt(&self) -> &str {
        let custom = self.custom_translate_prompt.as_deref();
        custom.unwrap_or(DEFAULT_TRANSLATE_SYSTEM_PROMPT)
    }

    pub fn qa_prompt(&self) -> &str {
        let custom = self.custom_qa_prompt.as_deref();
        custom.unwrap_or(DEFAULT_QA_SYSTEM_PROMPT)
    }
}

/// 사용자가 대화 상자에서 직접 고른 파일만 읽는다.
pub fn read_chosen(path: &Path, limit: usize) -> Result<Vec<u8>, LoadError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    match std::fs::File::open(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(LoadError::Missing),
        opened => opened
            .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| LoadError::File(FileIssue::Unreadable))?,
    };
    if bytes.len() > limit {
        return Err(LoadError::File(FileIssue::TooLarge));
    }
    Ok(bytes)
}

/// 항목을 하나씩 따로 읽는다. 한 항목이 잘못돼도 다른 항목은 그대로 남는다.
struct Fields {
    map: Map<String, Value>,
    warnings: Vec<Warning>,
}

impl Fields {
    fn parse(bytes: &[u8]) -> Result<Self, LoadError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let map: Map<String, Value> =
            serde_json::from_slice(bytes).map_err(|_| LoadError::Corrupt)?;
        match map.get("schema_version").map(Value::as_u64) {
            None | Some(Some(SCHEMA_VERSION)) => {}
            Some(Some(newer)) if newer > SCHEMA_VERSION => return Err(LoadError::NewerVersion),
            Some(_) => return Err(LoadError::Corrupt),
        }
        Ok(Self {
            map,
            warnings: Vec::new(),
        })
    }

    /// 없는 항목과 null은 같다.
    fn take(&mut self, name: &str) -> Option<Value> {
        self.map.remove(name).filter(|v| !v.is_null())
    }

    fn warn<T>(&mut self, name: &'static str) -> Option<T> {
        self.warnings.push(Warning(name));
        None
    }

    fn boolean(&mut self, name: &'static str, default: bool) -> bool {
        match self.take(name) {
            None => default,
            Some(Value::Bool(value)) => value,
            Some(_) => self.warn(name).unwrap_or(default),
        }
    }

    fn number(&mut self, name: &'static str) -> Option<u32> {
        let value = self.take(name)?;
        match value.as_u64().and_then(|n| u32::try_from(n).ok()) {
            None => self.warn(name),
            number => number,
        }
    }

    fn reference(&mut self, name: &'static str, value: Value) -> Option<String> {
        match value {
            Value::Null => None,
            Value::String(text) if !text.is_empty() => Some(text),
            _ => self.warn(name),
        }
    }

    /// 연결과 동의, 자동 저장을 뺀 항목. 범위를 벗어난 값은 보정한다.
    fn common(&mut self) -> Settings {
        let defaults = Settings::default();
        let target_language = match self.take("target_language") {
            Some(Value::String(label)) => normalize_language_label(&label),
            Some(_) => self
                .warn("target_language")
                .unwrap_or(defaults.target_language),
            None => defaults.target_language,
        };
        let hotkey = match self.take("hotkey") {
            None => defaults.hotkey,
            Some(value) => hotkey(&value)
                .or_else(|| self.warn("hotkey"))
                .unwrap_or(defaults.hotkey),
        };
        Settings {
            target_language,
            hotkey,
            right_click_hold_enabled: self.boolean("right_click_hold_enabled", true),
            right_click_hold_ms: self
                .number("right_click_hold_ms")
                .unwrap_or(defaults.right_click_hold_ms)
                .clamp(200, 3000),
            custom_translate_prompt: self
                .prompt("custom_translate_prompt", DEFAULT_TRANSLATE_SYSTEM_PROMPT),
            custom_qa_prompt: self.prompt("custom_qa_prompt", DEFAULT_QA_SYSTEM_PROMPT),
            ..Settings::default()
        }
    }

    fn prompt(&mut self, name: &'static str, default: &str) -> Option<String> {
        match self.take(name)? {
            Value::String(text) => is_custom_prompt(&text, default).then_some(text),
            _ => self.warn(name),
        }
    }

    fn key_refs(&mut self) -> BTreeMap<String, String> {
        let mut key_refs = BTreeMap::new();
        match self.take("key_refs") {
            None => {}
            Some(Value::Object(map)) => {
                for (id, value) in map {
                    key_refs.extend(self.reference("key_refs", value).map(|key_ref| (id, key_ref)));
                }
            }
            Some(_) => self.warn("key_refs").unwrap_or_default(),
        }
        key_refs
    }

    fn approvals(&mut self) -> Vec<Approval> {
        let entries = match self.take("approved_destinations") {
            None => return Vec::new(),
            Some(Value::Array(entries)) => entries,
            Some(_) => {
                return self.warn("approved_destinations").unwrap_or_default();
            }
        };
        let mut approvals = Vec::new();
        for entry in &entries {
            // 공개 전 시험판에만 있던 로그인 연결의 동의다. 알리지 않고 버린다.
            if entry["kind"] == "chatgpt" {
                continue;
            }
            let approval = || {
                Some(Approval {
                    kind: match entry["kind"].as_str()? {
                        "compatible" => ApprovalKind::Server,
                        "command" => ApprovalKind::Command,
                        _ => return None,
                    },
                    origin_or_registration_ref: entry["origin_or_registration_ref"]
                        .as_str()?
                        .to_string(),
                    notice_version: u32::try_from(entry["notice_version"].as_u64()?).ok()?,
                })
            };
            approvals.extend(approval().or_else(|| self.warn("approved_destinations")));
        }
        approvals
    }
}

/// 단축키는 조합 전체가 하나의 값이다. 일부만 살리면 다른 키 조합이 된다.
fn hotkey(value: &Value) -> Option<HotkeyConfig> {
    let modifier = |name: &str| match value.get(name) {
        None => Some(false),
        Some(flag) => flag.as_bool(),
    };
    Some(HotkeyConfig {
        ctrl: modifier("ctrl")?,
        alt: modifier("alt")?,
        shift: modifier("shift")?,
        win: modifier("win")?,
        vk: u32::try_from(value.get("vk")?.as_u64()?)
            .ok()
            .filter(|vk| *vk != 0)?,
    })
}
