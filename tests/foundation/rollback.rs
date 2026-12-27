//! 파일을 바꾼 뒤 한 단계가 실패했을 때: 제자리의 내용과 권한, 따로 남은 파일, 돌려준 까닭이 서로 맞아야 한다.

use crate::foundation::config::{load_settings, LoadError, Settings};
use crate::foundation::connections::{Connections, Draft, FileProblem};
use crate::foundation::state::{kept_name, FileIssue, StateDir, SETTINGS_FILE};
use crate::foundation::state::{AFTER_CHECK, AFTER_SWAP, FAULTS};
use crate::{accepted, access_text, icacls, set_access, TempDir};
use serde_json::json;
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

// SY는 시스템, AU는 로그인한 사용자, WD는 Everyone이다.
const RIGHTS: &str = "(A;OICI;FA;;;SY)(A;OICI;FA;;;AU)(A;OICI;FR;;;WD)";
const NARROWED: &str = "D:ARAI(A;;FA;;;SY)(A;;FA;;;AU)";
const MOVED: &str = "D:ARAI(A;ID;FA;;;SY)(A;ID;FA;;;AU)";

/// 파일에 적는 값. 연결 파일에는 모델 이름, 설정 파일에는 누르는 시간으로 넣는다.
const OLD: u32 = 700;
const EDIT: u32 = 800;
const LATER: u32 = 900;
const NEW: u32 = 1000;
/// 위의 어느 것도 아닌 내용
const OTHER: u32 = 0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum File {
    Settings,
    Connection,
}

impl File {
    fn name(self) -> &'static str {
        match self {
            File::Settings => SETTINGS_FILE,
            File::Connection => "connections\\local.json",
        }
    }

    fn text(self, value: u32) -> String {
        match self {
            File::Settings => json!({ "right_click_hold_ms": value }),
            File::Connection => {
                let model = value.to_string();
                json!({ "name": "서버", "type": "server", "address": "http://127.0.0.1:9/v1", "model": model })
            }
        }
        .to_string()
    }

    fn save(self, state: &StateDir, value: u32) -> Result<(), FileIssue> {
        if self == File::Settings {
            let mut settings = Settings::default();
            settings.right_click_hold_ms = value;
            return settings.save(state).map_err(|e| match e {
                LoadError::File(issue) => issue,
                e => panic!("{e:?}"),
            });
        }
        let mut all = Connections::start(state, &accepted(), "연결").0;
        let model = value.to_string();
        let draft = Draft::Server {
            name: "서버",
            address: "http://127.0.0.1:9/v1",
            model: &model,
        };
        let saved = all.save(state, &accepted(), "local", &draft);
        let saved = saved.map_err(|e| match e.problem {
            FileProblem::File(issue) => issue,
            e => panic!("{e:?}"),
        });
        // 디스크가 앱이 아는 것과 다를 수 있으면 다시 불러올 때까지 보내지 않는다.
        let usable = all.get("local").unwrap().usable().is_ok();
        assert_eq!(
            usable,
            matches!(saved, Ok(()) | Err(FileIssue::WriteFailed))
        );
        saved
    }

    /// 앱을 다시 켜면 쓰는 값
    fn read(self, state: &StateDir) -> u32 {
        match self {
            File::Settings => load_settings(state).unwrap().settings.right_click_hold_ms,
            File::Connection => {
                let all = Connections::start(state, &accepted(), "연결").0;
                let document = all.get("local").unwrap().usable().unwrap();
                document.model.parse().unwrap()
            }
        }
    }
}

struct Case {
    /// 바꾸기 직전에 다른 프로그램이 저장한다.
    edited: bool,
    after: After,
    faults: &'static [&'static str],
    issue: Option<FileIssue>,
    /// 제자리에 남는 값. 파일이 없으면 `None`
    there: Option<u32>,
    /// 따로 남는 (번호, 값)
    kept: &'static [(u8, u32)],
}

/// 앱이 바꾼 직후 다른 프로그램이 하는 일
#[derive(Clone, Copy, Debug, PartialEq)]
enum After {
    Nothing,
    Saves,
    /// 파일을 열어 둔 채 내용을 잠근다. 다시 열 수는 있지만 읽으면 오류가 난다.
    Locks,
    /// 제자리의 파일이 아니라 밀려난 파일을 잠근다.
    LocksKept,
}

const fn case(
    (edited, after): (bool, After),
    faults: &'static [&'static str],
    issue: Option<FileIssue>,
    there: Option<u32>,
    kept: &'static [(u8, u32)],
) -> Case {
    Case {
        edited,
        after,
        faults,
        issue,
        there,
        kept,
    }
}

const ALONE: (bool, After) = (false, After::Nothing);
const EDITED: (bool, After) = (true, After::Nothing);
const UNFINISHED: Option<FileIssue> = Some(FileIssue::Unfinished);

/// `access`는 권한 복구, `aside`와 `back`은 되돌리는 두 이름 바꾸기, `undo`는 그것을 무르는 이름 바꾸기,
/// `half`와 `half-back`은 `ReplaceFileW`가 가운데에서 멈췄을 때, `taken`은 비켜 둘 이름을 빼앗겼을 때다.
#[rustfmt::skip]
const CASES: [Case; 20] = [
    case(ALONE, &[], None, Some(NEW), &[]),
    case(ALONE, &["access"], Some(FileIssue::WriteFailed), Some(OLD), &[]),
    case(ALONE, &["access", "aside"], UNFINISHED, Some(NEW), &[(1, OLD)]),
    case(ALONE, &["access", "taken"], UNFINISHED, Some(NEW), &[(1, OLD), (2, OTHER)]),
    case(ALONE, &["access", "back"], UNFINISHED, Some(NEW), &[(1, OLD)]),
    case(ALONE, &["access", "back", "undo"], UNFINISHED, None, &[(1, OLD)]),
    case(ALONE, &["half"], UNFINISHED, Some(OLD), &[]),
    case(ALONE, &["half", "half-back"], UNFINISHED, None, &[(1, OLD)]),
    case(EDITED, &[], Some(FileIssue::Changed), Some(EDIT), &[]),
    case(EDITED, &["access"], Some(FileIssue::Changed), Some(EDIT), &[]),
    case(EDITED, &["aside"], UNFINISHED, Some(NEW), &[(1, EDIT)]),
    case(EDITED, &["taken"], UNFINISHED, Some(NEW), &[(1, EDIT), (2, OTHER)]),
    case(EDITED, &["access", "back"], UNFINISHED, Some(NEW), &[(1, EDIT)]),
    case(EDITED, &["back", "undo"], UNFINISHED, None, &[(1, EDIT)]),
    case((false, After::Saves), &["access"], UNFINISHED, Some(LATER), &[(1, OLD)]),
    case((true, After::Saves), &[], UNFINISHED, Some(LATER), &[(1, EDIT)]),
    case((false, After::Locks), &["access"], UNFINISHED, Some(NEW), &[(1, OLD)]),
    case((true, After::Locks), &[], UNFINISHED, Some(NEW), &[(1, EDIT)]),
    case((false, After::LocksKept), &[], UNFINISHED, Some(OLD), &[]),
    case((true, After::LocksKept), &[], UNFINISHED, Some(EDIT), &[]),
];

/// 시험할 파일을 만들고, `case`대로 한 번 저장한 뒤 어긋난 것을 모은다.
fn check(file: File, folder: &str, given: &str, case: &Case) -> Vec<String> {
    let dir = TempDir::create();
    let state = dir.state();
    state.prepare_connections().unwrap();
    let path = dir.file(file.name());
    let user = format!("{}:F", std::env::var("USERNAME").unwrap());
    set_access(path.parent().unwrap(), &format!("{folder}{RIGHTS}"));
    let put = |path: &Path, value: u32, given: &str| {
        fs::write(path, file.text(value)).unwrap();
        match given {
            "상속" => {}
            "끊음" => icacls(path, &["/inheritance:r", "/grant:r", &user]),
            "좁힘" => set_access(path, NARROWED),
            _ => set_access(path, MOVED),
        }
        access_text(path)
    };
    let mut rights = vec![(OLD, put(&path, OLD, given))];
    // 편집기의 파일은 원본과 다른 권한을 가진다. 앱은 그것을 바꾸지 않아야 한다.
    let other = if given == "좁힘" {
        "끊음"
    } else {
        "좁힘"
    };
    let editor = |value: u32| -> (PathBuf, String) {
        let theirs = dir.0.join(format!("editor-{value}"));
        let access = put(&theirs, value, other);
        (theirs, access)
    };
    let lock = Rc::new(RefCell::new(None));
    if matches!(case.after, After::Locks | After::LocksKept) {
        let (slot, kept) = (lock.clone(), dir.file(&kept_name(file.name(), 1)));
        let displaced = case.after == After::LocksKept;
        AFTER_SWAP.set(Some(Box::new(move |target| {
            let held = fs::File::open(if displaced { &kept } else { target }).unwrap();
            held.try_lock().unwrap();
            slot.replace(Some(held));
        })));
    }
    for (slot, wanted, value) in [
        (&AFTER_CHECK, case.edited, EDIT),
        (&AFTER_SWAP, case.after == After::Saves, LATER),
    ] {
        if wanted {
            let (theirs, access) = editor(value);
            rights.push((value, access));
            slot.set(Some(Box::new(move |target| {
                fs::rename(&theirs, target).unwrap();
            })));
        }
    }
    FAULTS.set(case.faults.to_vec());
    let issue = file.save(&state, NEW).err();
    FAULTS.take();
    (AFTER_CHECK.take(), AFTER_SWAP.take());
    lock.take();

    let mut wrong = Vec::new();
    let mut expect = |what: &str, seen: String, expected: String| {
        if seen != expected {
            wrong.push(format!("{what}: {seen}, 맞는 값 {expected}"));
        }
    };
    expect("까닭", format!("{issue:?}"), format!("{:?}", case.issue));
    let there = path.exists().then(|| file.read(&state));
    expect("제자리", format!("{there:?}"), format!("{:?}", case.there));
    let kept: Vec<_> = (1..=9)
        .map(|n| (n, dir.file(&kept_name(file.name(), n))))
        .filter(|(_, path)| path.exists())
        .collect();
    let value = |path: &Path| {
        let text = fs::read_to_string(path).unwrap();
        [OLD, EDIT, LATER, NEW]
            .into_iter()
            .find(|v| text == file.text(*v))
            .unwrap_or(OTHER)
    };
    let seen: Vec<_> = kept.iter().map(|(n, path)| (*n, value(path))).collect();
    expect("따로 남음", format!("{seen:?}"), format!("{:?}", case.kept));
    // 앱의 새 내용이 아닌 파일은 어디에 있든 처음 권한 그대로다.
    let mut files: Vec<_> = kept.iter().map(|(_, p)| (value(p), p.clone())).collect();
    files.extend(there.map(|v| (v, path.clone())));
    for (value, path) in files {
        if let Some((_, before)) = rights.iter().find(|(v, _)| *v == value) {
            expect("권한", access_text(&path), before.clone());
        }
    }
    let temp = dir.file(&format!("{}.whathis-tmp", file.name()));
    expect("임시 파일", temp.exists().to_string(), "false".into());

    // 안내대로 파일을 제자리에 두고 다시 저장하면 끝난다.
    if !path.exists() {
        fs::rename(&kept.first().expect("남은 파일").1, &path).unwrap();
    }
    let before = access_text(&path);
    expect(
        "다시 저장",
        format!("{:?}", file.save(&state, NEW + 1)),
        "Ok(())".into(),
    );
    expect(
        "다시 읽음",
        file.read(&state).to_string(),
        (NEW + 1).to_string(),
    );
    expect("다시 저장한 권한", access_text(&path), before);
    wrong
}

#[test]
fn a_step_that_fails_leaves_what_the_message_says() {
    let mut wrong = Vec::new();
    for file in [File::Settings, File::Connection] {
        for folder in ["D:", "D:ARAI"] {
            for given in ["상속", "끊음", "좁힘", "옮겨 옴"] {
                for case in &CASES {
                    let found = check(file, folder, given, case);
                    if !found.is_empty() {
                        let (edits, faults) = ((case.edited, case.after), case.faults);
                        println!(
                            "관찰 {file:?} {folder} {given} {edits:?} {faults:?}\n  {}",
                            found.join("\n  ")
                        );
                        wrong.push((file, folder, given, edits, faults));
                    }
                }
            }
        }
    }
    let all = CASES.len() * 16;
    println!("관찰 {all}건 중 어긋남 {}건", wrong.len());
    assert!(wrong.is_empty());
}
