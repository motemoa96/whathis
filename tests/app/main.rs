//! 앱 전체의 시험: 주 창과 팝업이 쓰는 대화 모듈부터 실제 WinHTTP, 루프백 가짜 서버까지 한 번에 지난다.
//! 임시 폴더만 쓴다. 실제 %LOCALAPPDATA%\whathis와 실제 서버는 건드리지 않는다.

#[allow(dead_code)]
#[path = "../../src/app.rs"]
mod app;
#[allow(dead_code)]
#[path = "../../src/capture.rs"]
mod capture;
#[allow(dead_code)]
#[path = "../../src/config.rs"]
mod config;
#[allow(dead_code)]
#[path = "../../src/connection_ui.rs"]
mod connection_ui;
#[allow(dead_code)]
#[path = "../../src/conversation.rs"]
mod conversation;
#[allow(dead_code)]
#[path = "../../src/foundation/mod.rs"]
mod foundation;
#[allow(dead_code)]
#[path = "../../src/history.rs"]
mod history;
#[allow(dead_code)]
#[path = "../../src/i18n.rs"]
mod i18n;
#[allow(dead_code)]
#[path = "../../src/language.rs"]
mod language;
#[allow(dead_code)]
#[path = "../../src/llm.rs"]
mod llm;
#[allow(dead_code)]
#[path = "../../src/messages.rs"]
mod messages;
#[allow(dead_code)]
#[path = "../../src/notice.rs"]
mod notice;
#[allow(dead_code)]
#[path = "../../src/overlay.rs"]
mod overlay;
#[allow(dead_code)]
#[path = "../../src/popup.rs"]
mod popup;
#[allow(dead_code)]
#[path = "../foundation/server.rs"]
mod server;
#[allow(dead_code)]
#[path = "../../src/settings_ui.rs"]
mod settings_ui;
#[allow(dead_code)]
#[path = "../../src/tray.rs"]
mod tray;
#[allow(dead_code)]
#[path = "../../src/win_util.rs"]
mod win_util;
#[allow(dead_code)]
#[path = "../../src/wrapped_text.rs"]
mod wrapped_text;

mod answers;
mod bound;
mod cancel;
mod cards;
mod commands;
mod connect;
mod desk;
mod effort;
mod engines;
mod fake_cli;
mod first_run;
mod fitting;
mod icons;
mod input;
mod layout;
mod leftovers;
mod limit;
mod leaks;
mod lock;
mod ollama;
mod pictures;
mod real;
mod refresh;
mod removal;
mod requests;
mod saving;
mod screens;
mod source_rules;
mod submit;
mod switching;
mod wrapping;

use conversation::{Change, Conversation, Question};
use foundation::config::{Approval, ApprovalKind, Settings, NOTICE_VERSION};
use foundation::connections::Connections;
use foundation::http::normalize_endpoint;
use foundation::state::StateDir;
use i18n::UiLang;
use llm::{connection, Connection, SyncState};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const FAKE_KEY: &str = "sk-synthetic-7c2e-not-a-real-key";
/// 첫 실행에서 만드는 연결과 그 파일
pub const LOCAL: &str = "local";
pub const LOCAL_FILE: &str = "connections\\local.json";
pub const MODEL: &str = "모의-비전";
pub const IMAGE: &str = "U1lOVEhFVElD";
pub const DONE: &str = "data: [DONE]\n\n";

pub fn data(value: serde_json::Value) -> String {
    format!("data: {value}\n\n")
}

pub fn delta(value: serde_json::Value) -> String {
    data(json!({ "choices": [{ "index": 0, "delta": value, "finish_reason": null }] }))
}

pub fn text(content: &str) -> String {
    delta(json!({ "content": content }))
}

pub fn finish(reason: &str) -> String {
    data(json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }] }))
}

pub const NAME: &str = "로컬 LLM";

/// 서버 연결 파일의 내용
pub fn server_file(address: &str, model: &str) -> String {
    let file = json!({ "name": NAME, "type": "server", "address": address, "model": model });
    serde_json::to_string_pretty(&file).unwrap() + "\n"
}

pub struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        // 끝나 가는 작업 스레드가 잠금 파일을 아직 쥐고 있을 수 있다.
        let limit = Instant::now() + Duration::from_secs(3);
        while fs::remove_dir_all(&self.0).is_err() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// 창을 뺀 앱. 설정과 연결 파일을 실제 경로로 읽고 팝업과 같은 순서로 대화 모듈을 부른다.
pub struct App {
    pub state: Arc<StateDir>,
    pub settings: Settings,
    pub connections: Option<Connections>,
    pub conversation: Conversation,
    pub wakes: Arc<AtomicUsize>,
    pub folder: TempDir,
}

impl App {
    /// 설정 파일이 없는 첫 실행
    pub fn fresh() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "whathis-app-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        let folder = std::env::temp_dir().join(name);
        fs::create_dir(&folder).unwrap();
        Self {
            state: Arc::new(StateDir::open(&folder).unwrap()),
            settings: Settings::default(),
            connections: None,
            conversation: Conversation::default(),
            wakes: Arc::default(),
            folder: TempDir(folder),
        }
    }

    /// 안내를 확인하고 이 주소로 보내는 데 동의한 상태
    pub fn ready(address: &str) -> Self {
        let mut app = Self::fresh();
        app.settings.connection = Some(LOCAL.into());
        app.settings.notice_version = Some(NOTICE_VERSION);
        app.approve(address);
        app.use_address(address, MODEL);
        app
    }

    pub fn approve(&mut self, address: &str) {
        self.settings.approved_destinations.push(Approval {
            kind: ApprovalKind::Server,
            origin_or_registration_ref: normalize_endpoint(address).unwrap().origin(),
            notice_version: NOTICE_VERSION,
        });
    }

    pub fn write_local(&self, contents: &str) {
        self.state.prepare_connections().unwrap();
        fs::write(self.state.path_of(LOCAL_FILE), contents).unwrap();
    }

    /// 편집기로 연결 파일을 고치고 '다시 불러오기'를 누른 것과 같다.
    pub fn use_address(&mut self, address: &str, model: &str) {
        self.write_local(&server_file(address, model));
        self.reload();
    }

    pub fn reload(&mut self) {
        let notice = self.settings.notice().unwrap();
        match &mut self.connections {
            Some(connections) => connections.reload(&self.state, &notice),
            None => {
                let (connections, _) = Connections::start(&self.state, &notice, NAME);
                self.connections = Some(connections);
            }
        }
        self.conversation.connection_changed(&self.connection());
    }

    pub fn connection(&self) -> Connection {
        connection(&self.settings, self.connections.as_ref())
    }

    pub fn sync_state(&self) -> SyncState {
        SyncState::read(&self.settings, self.connections.as_ref(), &self.state)
    }

    /// 보내기 버튼. 보낼 수 없으면 이유만 보인다.
    pub fn submit(&mut self, question: &str) {
        match self.connection() {
            Err(e) => self.conversation.refuse(e),
            Ok(target) => {
                let wakes = self.wakes.clone();
                let started = self.conversation.ask(
                    Question {
                        text: question.into(),
                        shown: format!("보임:{question}"),
                    },
                    &self.settings,
                    (target, llm::Permit::grant()),
                    self.state.clone(),
                    || Some(IMAGE.into()),
                    move || {
                        wakes.fetch_add(1, Ordering::SeqCst);
                    },
                );
                assert!(started);
            }
        }
    }

    /// 조건이 맞을 때까지 화면 스레드처럼 결과를 거둔다.
    pub fn poll_until(&mut self, done: impl Fn(&Self) -> bool) -> Vec<Change> {
        let limit = Instant::now() + Duration::from_secs(40);
        let mut changes = Vec::new();
        while !done(self) {
            assert!(Instant::now() < limit, "40초 안에 끝나지 않음");
            changes.extend(self.conversation.poll());
            std::thread::sleep(Duration::from_millis(1));
        }
        changes
    }

    pub fn run(&mut self, question: &str) -> Vec<Change> {
        self.submit(question);
        self.poll_until(|app| !app.conversation.busy())
    }

    pub fn view(&self) -> String {
        self.conversation.view(UiLang::Ko)
    }

    pub fn answers(&self) -> Vec<&str> {
        let turns = self.conversation.turns().iter();
        turns.map(|t| t.assistant_text.as_str()).collect()
    }
}
