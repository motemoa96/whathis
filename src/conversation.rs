//! 팝업 하나의 대화. 작업 스레드, 진행 상태, 완료된 문답을 맡고 창 코드는 결과를 그리기만 한다.
//!
//! 작업 스레드의 결과는 요청마다 새로 만든 채널로만 들어온다. 요청을 버리면 받는 쪽도 함께
//! 사라지므로 늦은 결과가 다른 요청이나 새 창에 섞일 수 없다.

use crate::foundation::compat::{AnalysisEvent, Progress};
use crate::foundation::config::Settings;
use crate::foundation::error::AppError;
use crate::foundation::state::StateDir;
use crate::history::{ChatTurn, LocalTimestamp, SavedFiles};
use crate::i18n::{ui_strings, UiLang};
use crate::llm::{
    analyze_image_streaming, AnalysisRequest, AnalysisResult, Connection, Permit, Target,
};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

enum Update {
    Event(AnalysisEvent),
    Done(Result<AnalysisResult, AppError>),
}

/// 화면에 반영할 변화
pub enum Change {
    /// 본문이 오기 전의 안내가 바뀌었다.
    Waiting,
    Text {
        delta: String,
        /// 이번 답변의 첫 조각이면 요청부터 걸린 시간
        first_after: Option<Duration>,
    },
    Answered {
        first_token_ms: Option<u128>,
        elapsed_ms: u128,
    },
    Failed,
}

/// 진행 중인 요청 하나. 버리면 취소된다.
struct Live {
    updates: Receiver<Update>,
    permit: Permit,
    target: Target,
    question_shown: String,
    progress: Progress,
    started: Instant,
    /// 본문 전에 받은 마지막 안내
    notice: Option<AnalysisEvent>,
    streamed: String,
    /// 받았지만 키의 앞부분일 수 있어 아직 보이지 않은 끝
    held: String,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.permit.cancel();
    }
}

/// 완성되지 않은 답변. 화면에만 보이고 다음 요청과 기록에는 들어가지 않는다.
struct Unfinished {
    partial: String,
    error: AppError,
}

#[derive(Default)]
pub struct Conversation {
    turns: Vec<ChatTurn>,
    live: Option<Live>,
    unfinished: Option<Unfinished>,
    destination: Option<String>,
    started_at: Option<LocalTimestamp>,
    pub files: SavedFiles,
}

pub struct Question {
    /// 비어 있으면 번역이다.
    pub text: String,
    /// 화면과 기록에 보일 문구
    pub shown: String,
}

impl Conversation {
    pub fn turns(&self) -> &[ChatTurn] {
        &self.turns
    }

    /// 다음 요청에 함께 보낼 문답. 질문 없는 번역에는 보내지 않는다. 앞의 잘못된 답을 모델이 따라 한다.
    pub fn earlier(&self, asks: bool, destination: &str) -> &[ChatTurn] {
        if asks && self.belongs_to(destination) {
            &self.turns
        } else {
            &[]
        }
    }

    pub fn busy(&self) -> bool {
        self.live.is_some()
    }

    /// 아무것도 묻지 않은 상태
    pub fn is_blank(&self) -> bool {
        self.turns.is_empty() && self.live.is_none() && self.unfinished.is_none()
    }

    /// 완료된 첫 답변만 있어 질문과 이름표 없이 답만 보이는 상태
    pub fn shows_one_answer(&self) -> bool {
        self.turns.len() == 1 && self.live.is_none() && self.unfinished.is_none()
    }

    /// 첫 질문 시각. 저장할 파일 이름에 쓴다.
    pub fn started_at(&self) -> Option<&LocalTimestamp> {
        self.started_at.as_ref()
    }

    /// 작업 스레드에서 요청 한 건을 시작한다. `wake`는 `poll`할 것이 생길 때마다 불린다.
    /// `Permit`은 주 창이 이 전송을 허락한 표시다.
    /// 이미 진행 중이면 아무것도 하지 않고 `false`를 돌려준다.
    pub fn ask(
        &mut self,
        question: Question,
        settings: &Settings,
        (target, permit): (Target, Permit),
        state: Arc<StateDir>,
        image_base64_png: impl FnOnce() -> Option<String> + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> bool {
        if self.busy() {
            return false;
        }
        self.leave_unless(&target.destination());
        self.unfinished = None;
        self.destination = Some(target.destination());
        self.started_at.get_or_insert_with(LocalTimestamp::now);

        let text = question.text.trim().to_string();
        let template = if text.is_empty() {
            settings.translate_prompt()
        } else {
            settings.qa_prompt()
        };
        let mut request = AnalysisRequest {
            image_base64_png: String::new(),
            target_language: settings.target_language.clone(),
            system_prompt_template: template.to_string(),
            history: self
                .earlier(!text.is_empty(), &target.destination())
                .to_vec(),
            question: (!text.is_empty()).then_some(text),
        };

        let (sender, updates) = channel();
        self.live = Some(Live {
            updates,
            permit: permit.clone(),
            progress: Progress::new(target.is_loopback()),
            target: target.clone(),
            question_shown: question.shown,
            started: Instant::now(),
            notice: None,
            streamed: String::new(),
            held: String::new(),
        });
        let work = move || {
            let result = match image_base64_png() {
                Some(image) => {
                    request.image_base64_png = image;
                    analyze_image_streaming(&request, &target, &state, &permit, |event| {
                        if sender.send(Update::Event(event)).is_ok() {
                            wake();
                        }
                    })
                }
                None => Err(AppError::Image),
            };
            if sender.send(Update::Done(result)).is_ok() {
                wake();
            }
        };
        // 스레드를 만들지 못하면 채널이 끊겨 다음 `poll`이 실패로 끝낸다.
        let _ = std::thread::Builder::new().spawn(work);
        true
    }

    /// 보낼 수 없는 이유를 결과 칸에 보인다. 요청은 시작하지 않는다.
    pub fn refuse(&mut self, error: AppError) {
        self.unfinished = Some(Unfinished {
            partial: String::new(),
            error,
        });
    }

    /// 도착한 결과를 반영한다. 신호를 놓쳐도 되도록 타이머에서도 부른다.
    pub fn poll(&mut self) -> Vec<Change> {
        let mut changes = Vec::new();
        let Some(live) = &mut self.live else {
            return changes;
        };
        let result = loop {
            match live.updates.try_recv() {
                Ok(Update::Event(event)) => live.show(event, &mut changes),
                Ok(Update::Done(result)) => break result,
                Err(TryRecvError::Disconnected) => break Err(AppError::Interrupted),
                Err(TryRecvError::Empty) => {
                    if let Some(hint) = live.progress.tick(live.started.elapsed()) {
                        live.notice = Some(hint);
                        changes.push(Change::Waiting);
                    }
                    return changes;
                }
            }
        };
        changes.push(self.finish(result));
        changes
    }

    fn finish(&mut self, result: Result<AnalysisResult, AppError>) -> Change {
        let Some(mut live) = self.live.take() else {
            return Change::Failed;
        };
        match result {
            Ok(answer) => {
                self.turns.push(ChatTurn {
                    user_display: std::mem::take(&mut live.question_shown),
                    user_prompt: answer.user_prompt_used,
                    assistant_text: answer.text,
                    provider_label: answer.provider_label,
                    timestamp: LocalTimestamp::now().short_time(),
                });
                Change::Answered {
                    first_token_ms: answer.first_token_ms,
                    elapsed_ms: answer.elapsed_ms,
                }
            }
            Err(error) => {
                self.unfinished = Some(Unfinished {
                    partial: live.take_partial(),
                    error,
                });
                Change::Failed
            }
        }
    }

    /// 화면에 남은 문답이 이 주소로 갈 수 있는지
    fn belongs_to(&self, destination: &str) -> bool {
        self.destination.as_deref() == Some(destination)
    }

    /// 연결이 바뀌었을 때 부른다. 이전 연결로 가던 요청을 취소했으면 `true`다. 이미 받은 답은
    /// 복사하고 저장할 수 있게 남긴다.
    pub fn connection_changed(&mut self, connection: &Connection) -> bool {
        let next = connection.as_ref().ok();
        let cancelled = self.live.take_if(|live| next != Some(&live.target));
        let stopped = cancelled.is_some();
        if let Some(mut live) = cancelled {
            self.unfinished = Some(Unfinished {
                partial: live.take_partial(),
                error: AppError::Superseded,
            });
        }
        stopped
    }

    /// 다른 주소와 나눈 대화를 비운다. 진행 중인 요청도 취소된다.
    fn leave_unless(&mut self, destination: &str) {
        if self.destination.is_some() && !self.belongs_to(destination) {
            *self = Self::default();
        }
    }

    /// 결과 칸에 보일 전체 내용
    pub fn view(&self, lang: UiLang) -> String {
        let s = ui_strings(lang);
        let mut parts: Vec<String> = Vec::new();
        let alone = self.shows_one_answer();
        for turn in &self.turns {
            if !alone {
                parts.push(format!("[{}] {}", s.user_me, turn.user_display));
            }
            parts.push(if alone {
                turn.assistant_text.clone()
            } else {
                format!("[{}] {}", turn.provider_label, turn.assistant_text)
            });
        }
        if let Some(live) = &self.live {
            let text = match (&live.notice, live.streamed.as_str()) {
                (Some(AnalysisEvent::LoadingHint), "") => s.popup_loading,
                (Some(AnalysisEvent::Thinking), "") => s.popup_thinking,
                (_, "") => s.popup_analyzing,
                (_, streamed) => streamed,
            };
            parts.push(if self.turns.is_empty() {
                text.to_string()
            } else {
                format!("[{}] {text}", live.target.label())
            });
        }
        if let Some(Unfinished { partial, error }) = &self.unfinished {
            parts.push(if !partial.is_empty() {
                format!("{partial}\n\n[{}] {}", s.popup_incomplete, error.text(lang))
            } else if self.turns.is_empty() {
                error.text(lang)
            } else {
                format!("[{}] {}", s.popup_failed, error.text(lang))
            });
        }
        let mut out = String::new();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                // 질문과 그 답변은 붙여 보이고 문답 사이는 한 줄 띄운다.
                let answer = !alone && i < self.turns.len() * 2 && i % 2 == 1;
                out.push_str(if answer { "\n" } else { "\n\n" });
            }
            out.push_str(part);
        }
        out
    }
}

impl Live {
    /// 끊긴 답변. 아직 보이지 않은 끝도 잃지 않는다.
    fn take_partial(&mut self) -> String {
        std::mem::take(&mut self.streamed) + &self.held
    }

    fn show(&mut self, event: AnalysisEvent, changes: &mut Vec<Change>) {
        if !self.progress.accept(&event) {
            return;
        }
        let piece = match event {
            AnalysisEvent::Text(piece) => piece,
            AnalysisEvent::Held(rest) => return self.held = rest,
            notice => {
                self.notice = Some(notice);
                return changes.push(Change::Waiting);
            }
        };
        self.held.clear();
        let first_after = self.streamed.is_empty().then(|| self.started.elapsed());
        self.streamed.push_str(&piece);
        match changes.last_mut() {
            Some(Change::Text { delta, .. }) => delta.push_str(&piece),
            _ => changes.push(Change::Text {
                delta: piece,
                first_after,
            }),
        }
    }
}
