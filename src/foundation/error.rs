//! 요청이 실패한 이유. 서버가 보낸 본문, 요청 번호, 키는 싣지 않는다.

use super::compat::AnswerError;
use super::config::LoadError;
use super::connections::FileError;
use super::http::{StreamError, TransportError};
use super::program::ProgramError;
use super::secrets::{InvalidKey, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppError {
    // 설정. 요청을 보내지 않았다.
    NotSelected,
    /// 연결 파일을 쓸 수 없다.
    File(FileError),
    AddressOrModel,
    /// 명령 연결에 프로그램이나 모델이 없다.
    ProgramOrModel,
    // 동의. 요청을 보내지 않았다.
    NoticeNeeded,
    NotApproved,
    // 저장. 요청을 보내지 않았다.
    KeyStore(StoreError),
    /// 저장한 키가 다른 주소의 것이거나 사라졌다. 키 없이 보내지 않는다.
    KeyUnusable,
    /// 주소는 바꿨지만 이전 주소의 키를 떼어 내지 못했다. 전송은 잠긴 상태다.
    KeyNotDetached,
    /// 모델 ID에 키가 들어 있다. 파일에 적거나 서버로 보내지 않는다.
    ModelHasKey,
    KeyEmpty,
    KeyInvalid,
    /// 적용하지 않은 주소가 있어 키를 어느 주소에 묶을지 정할 수 없다.
    AddressNotApplied,
    SettingsFile(LoadError),
    /// 이번 실행에서는 철회했지만 파일에 남기지 못했다.
    RevokeNotSaved,
    Image,
    // 인증, 권한, 한도
    Unauthorized,
    Forbidden,
    RateLimited,
    TooLarge,
    // 형식
    BadRequest,
    NotFound,
    NoImageInput,
    OptionRefused,
    NotStreaming,
    Answer(AnswerError),
    // 전송
    Server,
    Status(u16),
    Transport(TransportError),
    /// 명령 연결의 프로그램
    Program(ProgramError),
    /// 이 PC의 서버에 연결하지 못했다.
    LocalServer,
    // 모델 목록
    NoModelList,
    ModelListRefused,
    // 연결 삭제
    /// 까닭이 있어 지우지 않았다. 바뀐 것이 없다.
    NotRemoved(Box<AppError>),
    /// 지우다 멈췄다. 다시 지우면 이어서 한다.
    HalfRemoved(HalfRemoved),
    // 중단
    Superseded,
    Interrupted,
}

/// 연결을 지우다 멈춘 곳. 앞의 것은 이미 지웠고 뒤의 것은 남아 있다. `key`는 이번에 키를 지웠는지다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HalfRemoved {
    /// 키 원문은 지웠지만 설정을 저장하지 못했다.
    AtSettings,
    AtModels {
        key: bool,
    },
    AtFile {
        key: bool,
    },
    /// 다 지웠지만 다음에 쓸 연결을 저장하지 못했다.
    AtSelection,
}

impl From<FileError> for AppError {
    fn from(issue: FileError) -> Self {
        AppError::File(issue)
    }
}

impl From<ProgramError> for AppError {
    fn from(e: ProgramError) -> Self {
        AppError::Program(e)
    }
}

impl From<StoreError> for AppError {
    fn from(e: StoreError) -> Self {
        AppError::KeyStore(e)
    }
}

impl From<LoadError> for AppError {
    fn from(e: LoadError) -> Self {
        AppError::SettingsFile(e)
    }
}

impl From<InvalidKey> for AppError {
    fn from(_: InvalidKey) -> Self {
        AppError::KeyInvalid
    }
}

impl From<TransportError> for AppError {
    fn from(e: TransportError) -> Self {
        AppError::Transport(e)
    }
}

impl From<AnswerError> for AppError {
    fn from(e: AnswerError) -> Self {
        match e {
            AnswerError::Stream(StreamError::Transport(e)) => AppError::Transport(e),
            e => AppError::Answer(e),
        }
    }
}
