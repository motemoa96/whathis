//! 연결마다 마지막으로 받은 모델 목록과 갱신한 때(models.json). 없어지거나 손상되면 다시 받는다.

use super::compat::ModelList;
use super::state::{FileIssue, StateDir, StateFile, MODELS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DAY: u64 = 24 * 60 * 60;

/// 1970년부터 센 초. UTC라서 시간대와 서머타임에 흔들리지 않는다.
pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

/// UTC 날짜의 번호
pub fn day_of(seconds: u64) -> u64 {
    seconds / DAY
}

/// 다음 UTC 00:00:00까지 남은 시간
pub fn until_next_day(seconds: u64) -> Duration {
    Duration::from_secs(DAY - seconds % DAY)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    /// 어디서 받은 목록인지. 주소나 프로그램이 바뀌면 달라진다.
    source: String,
    pub ids: Vec<String>,
    /// 이 PC의 서버가 다른 곳으로 보내 처리하는 모델
    pub external: Vec<String>,
    /// 생각 기능을 끄는 항목을 알아듣는 서버인지
    pub takes_effort: bool,
    /// 마지막으로 받은 때
    pub refreshed: Option<u64>,
    /// 자동 갱신을 마지막으로 시도한 UTC 날짜. 실패해도 그날은 다시 하지 않는다.
    tried: Option<u64>,
}

impl Known {
    /// 삭제가 멈춘 연결에 남긴 표시. 목록과 받은 곳은 지웠고 시도한 날짜만 있다.
    fn is_mark(&self) -> bool {
        self.source.is_empty() && self.ids.is_empty()
    }

    pub fn is_external(&self, model: &str) -> bool {
        lists(&self.external, model)
    }

    /// 생각 기능을 끄는 항목을 넣어 볼지. 목록을 받은 적이 없는 이 PC의 서버는 알아듣는지 모르므로 넣어
    /// 보고, 거절하면 빼고 다시 보낸다.
    pub fn tries_effort(&self, loopback: bool) -> bool {
        self.takes_effort || loopback && self.refreshed.is_none()
    }

    /// 오늘 자동으로 갱신해야 하는지. 직접 갱신했으면 다음 날까지 기다린다.
    pub fn is_due(&self, now: u64) -> bool {
        let today = day_of(now);
        let done = |day: Option<u64>| day == Some(today);
        !done(self.tried) && !done(self.refreshed.map(day_of))
    }
}

pub fn lists(ids: &[String], model: &str) -> bool {
    ids.iter().any(|id| same_model(id, model))
}

/// 태그를 적지 않은 이름은 `latest`와 같다.
fn same_model(a: &str, b: &str) -> bool {
    let plain = |name: &str| name.strip_suffix(":latest").unwrap_or(name).to_string();
    plain(a) == plain(b)
}

/// Ollama가 클라우드에서 돌리는 모델의 이름인지. 태그가 `cloud`이거나 `-cloud`로 끝난다.
pub fn names_cloud(model: &str) -> bool {
    let tag = model.rsplit_once(':').map(|(_, tag)| tag.trim());
    let tag = tag.unwrap_or_default().to_ascii_lowercase();
    tag == "cloud" || tag.ends_with("-cloud") && !tag.contains('/')
}

type All = BTreeMap<String, Known>;

fn read(state: &StateDir) -> All {
    let bytes = state.read(&MODELS).ok().flatten().unwrap_or_default();
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// 이 연결에서 마지막으로 받은 목록. 다른 주소나 프로그램에서 받은 것이면 없는 것이다.
pub fn known(state: &StateDir, id: &str, source: &str) -> Known {
    let found = read(state)
        .remove(id)
        .filter(|known| known.source == source || known.is_mark());
    found.unwrap_or_default()
}

/// `change`가 `false`를 돌려주면 바꿀 것이 없는 것이다. 손상된 파일은 그래도 새로 쓴다.
fn change(state: &StateDir, change: impl FnOnce(&mut All) -> bool) -> Result<(), FileIssue> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let before = state.read(&MODELS)?;
    let read = before.as_deref().map(serde_json::from_slice::<All>);
    let damaged = matches!(read, Some(Err(_)));
    let mut all = read.and_then(Result::ok).unwrap_or_default();
    if !change(&mut all) && !damaged {
        return Ok(());
    }
    let bytes = serde_json::to_vec(&all).map_err(|_| FileIssue::WriteFailed)?;
    state.replace(&MODELS, &bytes, before.as_deref())
}

fn entry<'a>(all: &'a mut All, id: &str, source: &str) -> &'a mut Known {
    let known = all.entry(id.to_string()).or_default();
    if known.source != source {
        *known = Known {
            source: source.to_string(),
            ..Known::default()
        };
    }
    known
}

/// 요청하기 전에 적는다. 도중에 앱이 끝나도 그날 다시 시도하지 않는다.
pub fn note_try(state: &StateDir, id: &str, source: &str, now: u64) -> Result<(), FileIssue> {
    change(state, |all| {
        entry(all, id, source).tried = Some(day_of(now));
        true
    })
}

/// 취소된 요청의 목록은 적지 않는다. 취소하고 `forget`한 뒤에는 늦게 온 목록이 되살아나지 않는다.
pub fn store(
    state: &StateDir,
    id: &str,
    source: &str,
    list: &ModelList,
    now: u64,
    cancel: &AtomicBool,
) -> Result<(), FileIssue> {
    change(state, |all| {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        let known = entry(all, id, source);
        known.ids = list.ids.clone();
        known.external = list.external.clone();
        known.takes_effort = list.takes_effort;
        known.refreshed = Some(now);
        true
    })
}

/// 삭제가 멈춘 연결의 표시는 남긴다.
pub fn forget(state: &StateDir, id: &str) -> Result<(), FileIssue> {
    change(state, |all| {
        let listed = all.get(id).is_some_and(|known| !known.is_mark());
        listed && all.remove(id).is_some()
    })
}

/// 연결을 지우기 전에 목록을 지우고 오늘 시도했다는 표시만 남긴다. 연결을 끝내 지우지 못해도 그날은 스스로
/// 다시 받지 않는다. 연결까지 지웠으면 `clear_marks`가 표시를 지운다.
pub fn leave_mark(state: &StateDir, id: &str, now: u64) -> Result<(), FileIssue> {
    let mark = Known {
        tried: Some(day_of(now)),
        ..Known::default()
    };
    change(state, |all| {
        all.insert(id.to_string(), mark.clone()) != Some(mark)
    })
}

/// 연결 파일이 없는 표시를 지운다. 이번에 못 지우면 다음에 지운다.
pub fn clear_marks(state: &StateDir) {
    let is_left = |id: &str, known: &Known| {
        known.is_mark() && matches!(state.read(&StateFile::connection(id)), Ok(None))
    };
    if read(state).iter().any(|(id, known)| is_left(id, known)) {
        let _ = change(state, |all| {
            all.retain(|id, known| !is_left(id, known));
            true
        });
    }
}
