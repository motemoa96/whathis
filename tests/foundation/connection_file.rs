//! 연결 파일: 구분, 링크 차단, 생성 경쟁, 부분 편집, 오류 주입, 전송 잠금

use crate::foundation::config::{load_settings, ApprovalKind, Settings, NOTICE_VERSION};
use crate::foundation::connections::{Connections, Document, Draft, FileError, FileProblem, Input};
use crate::foundation::connections::{Models, ModelsFormat, Output};
use crate::foundation::http::AddressError;
use crate::foundation::state::AFTER_CHECK;
use crate::foundation::state::{FileIssue, StateDir, StateError, SETTINGS_FILE};
use crate::{
    accepted, access_text, files_containing, icacls, set_access, while_swapping, TempDir, FAKE_KEY,
};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::time::Instant;

const URL: &str = "http://127.0.0.1:11434/v1";
const FILE: &str = "connections\\local.json";
const TEMP: &str = "connections\\local.json.whathis-tmp";

fn server(address: &str, model: &str) -> String {
    json!({ "name": "서버", "type": "server", "address": address, "model": model }).to_string()
}

fn edit<'a>(address: &'a str, model: &'a str) -> Draft<'a> {
    Draft::Server {
        name: "서버",
        address,
        model,
    }
}

/// 연결 폴더를 미리 만들어 두면 첫 연결을 만들지 않는다.
fn with_file(dir: &TempDir, contents: impl AsRef<[u8]>) -> (StateDir, PathBuf) {
    let state = dir.state();
    state.prepare_connections().unwrap();
    fs::write(dir.file(FILE), contents).unwrap();
    (state, dir.file(FILE))
}

fn start(state: &StateDir) -> Connections {
    let (all, first) = Connections::start(state, &accepted(), "첫 연결");
    assert_eq!(first, None);
    all
}

/// 지금 쓸 수 있는 (주소, 모델) 또는 그 이유
fn usable(all: &Connections) -> Result<(String, String), FileError> {
    let document = all.get("local").unwrap().usable()?;
    Ok((document.address().to_string(), document.model.clone()))
}

fn pair(address: &str, model: &str) -> Result<(String, String), FileError> {
    Ok((address.to_string(), model.to_string()))
}

#[test]
fn missing_empty_unreadable_and_linked_files_are_told_apart() {
    let dir = TempDir::create();
    let (state, path) = with_file(&dir, server(URL, "m"));
    let notice = accepted();
    let mut all = start(&state);
    assert_eq!(usable(&all), pair(URL, "m"));
    let mut read = || {
        all.reload(&state, &notice);
        all.get("local").map(|entry| entry.usable().map(|_| ()))
    };
    let file = |issue| Some(Err(FileError::from(FileProblem::File(issue))));

    fs::write(&path, "").unwrap();
    let empty = read().unwrap().unwrap_err();
    assert_eq!((empty.line, empty.problem), (Some(1), FileProblem::Syntax));

    // 다른 프로그램이 공유 없이 열어 둔 파일은 "없음"이 아니라 "읽을 수 없음"이다.
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert_eq!(read(), file(FileIssue::Unreadable));
    drop(held);
    fs::remove_file(&path).unwrap();
    assert_eq!(read(), None);

    fs::create_dir(&path).unwrap();
    assert_eq!(read(), file(FileIssue::Unreadable));
    fs::remove_dir(&path).unwrap();

    // 폴더 밖 파일을 가리키는 하드 링크, 심볼릭 링크, 정션
    let outside = dir.0.join("outside.json");
    let marker = server(URL, "밖");
    fs::write(&outside, &marker).unwrap();
    let mut blocked = |kind: &str| {
        assert_eq!(read(), file(FileIssue::Linked), "{kind} 읽기");
        let mut all = start(&state);
        let saved = all.save(&state, &notice, "local", &edit(URL, "새"));
        assert_eq!(saved, Err(FileProblem::Locked.into()), "{kind} 저장");
        let removed = all.remove(&state, &notice, "local");
        assert_eq!(removed, Err(FileIssue::Linked.into()), "{kind} 삭제");
        assert_eq!(fs::read_to_string(&outside).unwrap(), marker, "{kind} 원본");
    };
    fs::hard_link(&outside, &path).unwrap();
    blocked("하드 링크");
    fs::remove_file(&path).unwrap();
    match std::os::windows::fs::symlink_file(&outside, &path) {
        Ok(()) => {
            blocked("심볼릭 링크");
            fs::remove_file(&path).unwrap();
        }
        Err(e) => println!("미실시: 심볼릭 링크를 만들 권한이 없음 ({e})"),
    }
    junction(&dir.0, &path);
    blocked("정션");
    fs::remove_dir(&path).unwrap();
}

fn junction(target: &Path, link: &Path) {
    let done = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .args([link, target])
        .output()
        .unwrap();
    assert!(done.status.success());
}

#[test]
fn state_folders_that_point_elsewhere_are_refused() {
    let dir = TempDir::create();
    let elsewhere = dir.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    junction(&elsewhere, &dir.0.join("whathis"));
    assert_eq!(StateDir::open(&dir.0).err(), Some(StateError::Linked));
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    fs::remove_dir(dir.0.join("whathis")).unwrap();

    let relative = StateDir::open(Path::new("relative"));
    assert_eq!(relative.err(), Some(StateError::NoFolder));

    // 연결 폴더와 실행 폴더도 다른 곳을 가리키면 읽지도 쓰지도 않는다.
    fs::write(elsewhere.join("local.json"), server(URL, "밖")).unwrap();
    let state = dir.state();
    junction(&elsewhere, &dir.file("connections"));
    let mut all = start(&state);
    assert_eq!(all.entries().len(), 0);
    let added = all.add(&state, &accepted(), "new", server(URL, "m").into_bytes());
    assert_eq!(added, Err(FileIssue::Linked.into()));
    junction(&elsewhere, &dir.file("run"));
    assert_eq!(state.run_folder().err(), Some(FileIssue::Linked));
    drop(state);
    // 남은 실행 폴더를 치울 때도 링크를 따라가 지우지 않는다.
    dir.state();
    assert!(!dir.file("run").exists());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);
    fs::create_dir(dir.file("run")).unwrap();
    junction(&elsewhere, &dir.file("run\\1"));
    dir.state();
    assert!(!dir.file("run").exists());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);
    fs::remove_dir(dir.file("connections")).unwrap();
}

#[test]
fn the_first_run_makes_one_local_server_and_later_runs_do_not() {
    let dir = TempDir::create();
    let state = dir.state();
    let notice = accepted();
    let (mut all, first) = Connections::start(&state, &notice, "로컬 LLM");
    assert_eq!(first, Some("local"));
    let entry = &all.entries()[0];
    assert_eq!((all.entries().len(), entry.name()), (1, "로컬 LLM"));
    assert_eq!(usable(&all), pair(URL, ""));
    // 사용자가 모두 지웠으면 다시 만들지 않는다.
    all.remove(&state, &notice, "local").unwrap();
    assert!(all.entries().is_empty() && !dir.file(FILE).exists());
    assert!(start(&state).entries().is_empty());
}

#[test]
fn creation_never_overwrites_a_file_that_appeared_meanwhile() {
    let dir = TempDir::create();
    let state = dir.state();
    let notice = accepted();
    state.prepare_connections().unwrap();
    let path = dir.file(FILE);
    let ours_text = server(URL, "앱");
    let add = || {
        let mut all = Connections::default();
        all.add(&state, &notice, "local", ours_text.clone().into_bytes())
    };
    // 앱이 확인하고 확정하는 사이에 끼어들도록, 생성에 걸리는 시간의 0~2배만큼 시작을 늦춘다.
    let started = Instant::now();
    assert_eq!(add().as_deref(), Ok("local"));
    let step = started.elapsed() / 20;
    fs::remove_file(&path).unwrap();
    let (mut ours, mut theirs) = (0, 0);
    for round in 0..80 {
        let barrier = Barrier::new(2);
        let (id, wrote) = std::thread::scope(|s| {
            let other = s.spawn(|| {
                barrier.wait();
                let started = Instant::now();
                while started.elapsed() < step * (round % 40) {
                    std::hint::spin_loop();
                }
                let file = OpenOptions::new().write(true).create_new(true).open(&path);
                file.and_then(|mut f| std::io::Write::write_all(&mut f, b"user\n"))
                    .is_ok()
            });
            barrier.wait();
            (add(), other.join().unwrap())
        });
        let now = fs::read_to_string(&path).unwrap();
        if wrote {
            assert_eq!(now, "user\n");
            let second = dir.file("connections\\local-2.json");
            match id {
                Ok(id) => {
                    assert_eq!(id, "local-2");
                    assert_eq!(fs::read_to_string(&second).unwrap(), ours_text);
                    fs::remove_file(second).unwrap();
                }
                // 상대가 아직 쓰고 있으면 만들지 않는다.
                Err(issue) => {
                    assert_eq!(issue, FileIssue::Unreadable.into());
                    assert!(!second.exists());
                }
            }
            theirs += 1;
        } else {
            assert_eq!((now, id.as_deref()), (ours_text.clone(), Ok("local")));
            ours += 1;
        }
        fs::remove_file(&path).unwrap();
    }
    println!("앱이 먼저 만든 횟수 {ours}, 다른 프로그램이 먼저 만든 횟수 {theirs}");
    assert!(
        ours > 0 && theirs > 0,
        "양쪽 순서가 모두 나와야 경쟁 시험이다"
    );
}

/// 가상의 프로그램. 규격의 모든 항목이 들어 있다.
fn full_command() -> Value {
    json!({
        "name": "예시",
        "type": "command",
        "program": "example-ai",
        "args": ["ask", "--model", "{model}", "--image", "{image_path}", "-"],
        "model": "fast",
        "input": { "json": { "say": [{ "role": "system", "text": "{system}" }, "{prompt}"], "n": 3 } },
        "output": {
            "piece": [{ "when": { "/type": "delta" }, "text": "/delta/text" }],
            "answer": [{ "when": { "/type": "result", "/ok": true }, "text": "/result" }],
            "done": [{ "when": { "/type": "end" } }],
            "error": [{ "when": { "/type": "error" }, "text": "/message" }]
        },
        "models": { "args": ["models"], "items": "/models", "when": { "/shown": true }, "id": "/id" },
        "login": ["login"],
        "status": ["login", "status"],
        "timeout_seconds": 90
    })
}

fn parse(value: &Value) -> Result<Document, FileError> {
    Document::parse(value.to_string().into_bytes())
}

#[test]
fn parses_every_part_of_the_documented_format() {
    let read = parse(&full_command()).unwrap_or_else(|e| panic!("{e:?}"));
    let command = read.command().unwrap();
    assert_eq!((&*read.name, &*command.model), ("예시", "fast"));
    assert_eq!(command.program, "example-ai");
    let args = ["ask", "--model", "fast", "--image", "{image_path}", "-"];
    assert_eq!(command.answer_args(), args);
    assert!(command.needs_model() && command.exe.is_none());
    assert_eq!(command.timeout.as_secs(), 90);
    assert_eq!(command.login.as_deref(), Some(&["login".to_string()][..]));
    assert_eq!(command.status.as_ref().unwrap().len(), 2);
    assert!(matches!(&command.input, Input::Json(json) if json["n"] == 3));

    let Output::Lines(lines) = &command.output else {
        panic!("줄로 읽어야 한다");
    };
    let line = json!({ "type": "delta", "delta": { "text": "조각" } });
    assert_eq!(lines.piece[0].read(&line), Some("조각"));
    assert_eq!(lines.answer[0].read(&line), None);
    // 조건이 모두 맞아야 하고, 글이 없으면 빈 글이다.
    let result = |ok: bool| json!({ "type": "result", "ok": ok, "result": "끝" });
    assert_eq!(lines.answer[0].read(&result(true)), Some("끝"));
    assert_eq!(lines.answer[0].read(&result(false)), None);
    assert_eq!(lines.done[0].read(&json!({ "type": "end" })), Some(""));
    assert_eq!(lines.error[0].read(&json!({ "type": "error" })), Some(""));
    let Models::Ask { args, format } = &command.models else {
        panic!("명령으로 물어야 한다");
    };
    assert_eq!(args, &["models"]);
    assert!(matches!(format, ModelsFormat::Json { items, .. } if items == "/models"));

    // 적지 않은 항목의 기본값
    let small = json!({
        "name": "작은 것", "type": "command", "program": "x", "args": ["{image_path}"],
    });
    let read = parse(&small).unwrap_or_else(|e| panic!("{e:?}"));
    let command = read.command().unwrap();
    assert_eq!(command.output, Output::Text);
    assert_eq!(command.models, Models::None);
    assert_eq!(command.timeout.as_secs(), 120);
    assert!(command.login.is_none() && command.status.is_none() && !command.needs_model());
    assert!(matches!(&command.input, Input::Text(text) if text == "{system}\n\n{prompt}"));
    for (models, expected) in [
        (
            json!({ "list": ["a", "b"] }),
            Models::Fixed(vec!["a".into(), "b".into()]),
        ),
        (
            json!({ "args": ["ls"] }),
            Models::Ask {
                args: vec!["ls".into()],
                format: ModelsFormat::Lines,
            },
        ),
    ] {
        let mut value = small.clone();
        value["models"] = models;
        let read = parse(&value).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(read.command().unwrap().models, expected);
    }

    // 편집기가 붙인 BOM과 줄 끝은 상관없다.
    let text = format!("\u{feff}{}", server(URL, "m").replace(',', ",\r\n"));
    let read = Document::parse(text.into_bytes()).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!((read.address(), &*read.model), (URL, "m"));
}

/// 창에서 고친 항목만 바뀌고 나머지 항목은 그대로다. 고친 것이 없으면 글자 하나도 바꾸지 않는다.
#[test]
fn editing_one_value_leaves_every_other_value_alone() {
    let dir = TempDir::create();
    let notice = accepted();
    let before = full_command();
    let written = before.to_string();
    let (state, path) = with_file(&dir, &written);
    let args: Vec<String> = ["ask", "--model", "{model}", "--image", "{image_path}", "-"]
        .map(String::from)
        .into();
    let other_args = vec!["새 인수 \"따옴표\"".to_string(), "{image_path}".to_string()];
    let draft = |name, program, args, model| Draft::Command {
        name,
        program,
        args,
        model,
    };
    let mut all = start(&state);
    let mut save = |draft: Draft| {
        all.save(&state, &notice, "local", &draft).unwrap();
        fs::read_to_string(&path).unwrap()
    };
    assert_eq!(save(draft("예시", "example-ai", &args, "fast")), written);
    let mut expected = before.clone();
    for (item, value, edited) in [
        (
            "name",
            json!("새 이름"),
            draft("새 이름", "example-ai", &args, "fast"),
        ),
        (
            "program",
            json!("other-ai"),
            draft("새 이름", "other-ai", &args, "fast"),
        ),
        (
            "args",
            json!(other_args),
            draft("새 이름", "other-ai", &other_args, "fast"),
        ),
        (
            "model",
            json!("m:새 것"),
            draft("새 이름", "other-ai", &other_args, "m:새 것"),
        ),
    ] {
        expected[item] = value;
        let now: Value = serde_json::from_str(&save(edited)).unwrap();
        assert_eq!(now, expected, "{item}");
    }

    // 서버 연결도 같다. 없던 항목을 빈 값으로 만들지 않는다.
    let text = format!("{{\"type\":\"server\",\n \"address\":\"{URL}\" , \"name\":\"서버\"}}");
    fs::write(&path, &text).unwrap();
    let mut all = start(&state);
    all.save(&state, &notice, "local", &edit(URL, "")).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    all.save(&state, &notice, "local", &edit(URL, "m")).unwrap();
    let now: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        now,
        serde_json::from_str::<Value>(&server(URL, "m")).unwrap()
    );
    // 다른 종류의 값으로는 저장하지 않는다.
    let wrong = all.save(&state, &notice, "local", &draft("a", "b", &args, "c"));
    assert!(wrong.is_err());
    assert_eq!(usable(&all), pair(URL, "m"));
}

#[test]
fn bad_files_report_only_line_and_safe_item_names() {
    use FileProblem::*;
    let dir = TempDir::create();
    let key = FAKE_KEY;
    let (state, path) = with_file(&dir, "{}");
    let command = |item: &str, value: serde_json::Value| {
        let mut all = full_command();
        all[item] = value;
        all.to_string()
    };
    let served = |address: &str| server(address, "m");
    let secret = |name: &str| served(URL).replacen('{', &format!("{{\"{name}\":\"{key}\","), 1);
    let cases: Vec<(String, Option<usize>, Option<&str>, FileProblem)> = vec![
        (key.to_string(), Some(1), None, Syntax),
        (format!("{{\n\"name\": {key}\n}}"), Some(2), None, Syntax),
        (format!("[\"{key}\"]"), Some(1), None, Syntax),
        (secret("OPENAI_API_KEY"), None, None, Credential),
        (secret("key"), None, None, Credential),
        (secret("My_Token"), None, None, Credential),
        (secret("DB_PASSWORD"), None, None, Credential),
        (secret("CLIENT_SECRET"), None, None, Credential),
        (secret("apiKey"), None, None, Credential),
        (secret(key), None, None, Unknown),
        (
            json!({ "name": key }).to_string(),
            None,
            Some("type"),
            Value,
        ),
        (
            json!({ "name": "a", "type": key }).to_string(),
            None,
            Some("type"),
            Value,
        ),
        (command("name", json!("")), None, Some("name"), Value),
        (command("name", json!(["a"])), None, Some("name"), Value),
        (command("model", json!("-x")), None, Some("model"), Value),
        (command("model", json!("a\nb")), None, Some("model"), Value),
        (
            command("program", json!("a\"b")),
            None,
            Some("program"),
            Value,
        ),
        (command("args", json!("one")), None, Some("args"), Value),
        (command("args", json!(["a", 3])), None, Some("args"), Value),
        (command("args", json!(["a\0"])), None, Some("args"), Value),
        (command("args", json!(["x"])), None, Some("args"), NoImage),
        (
            command("args", json!(["{image_path}", "{prompt}"])),
            None,
            Some("args"),
            QuestionInArgs,
        ),
        (
            command("args", json!(["{image_path}", "--s={system}"])),
            None,
            Some("args"),
            QuestionInArgs,
        ),
        (
            command("login", json!(["{image_base64}"])),
            None,
            Some("login"),
            QuestionInArgs,
        ),
        (
            command("models", json!({ "args": ["{prompt}"] })),
            None,
            Some("models"),
            QuestionInArgs,
        ),
        (
            command("input", json!({ "text": "{system}" })),
            None,
            Some("input"),
            NoQuestion,
        ),
        (
            command("input", json!({ "text": "{prompt}", "json": 1 })),
            None,
            Some("input"),
            Value,
        ),
        (
            command("input", json!({ key: "{prompt}" })),
            None,
            Some("input"),
            Unknown,
        ),
        (
            command("output", json!("html")),
            None,
            Some("output"),
            Value,
        ),
        (command("output", json!({})), None, Some("output"), Value),
        (
            command("output", json!({ "done": [{ "when": {} }] })),
            None,
            Some("output"),
            Value,
        ),
        (
            command("output", json!({ "piece": [{ "text": "no-slash" }] })),
            None,
            Some("output"),
            Value,
        ),
        (
            command("output", json!({ "piece": [{ "when": { "x": 1 } }] })),
            None,
            Some("output"),
            Value,
        ),
        (
            command("models", json!({ "args": ["a"], "id": "/id" })),
            None,
            Some("models"),
            Value,
        ),
        (
            command("models", json!({ "list": [], "args": [] })),
            None,
            Some("models"),
            Value,
        ),
        (
            command("timeout_seconds", json!(4)),
            None,
            Some("timeout_seconds"),
            Value,
        ),
        (
            command("timeout_seconds", json!("90")),
            None,
            Some("timeout_seconds"),
            Value,
        ),
        (
            served(&format!("http://u:{key}@127.0.0.1/v1")),
            None,
            Some("address"),
            Address(AddressError::Invalid),
        ),
        (
            served(&format!("http://192.0.2.1/{key}/v1")),
            None,
            Some("address"),
            Address(AddressError::RemoteHttp),
        ),
    ];
    for (text, line, item, expected) in &cases {
        fs::write(&path, text).unwrap();
        let mut all = start(&state);
        let got = usable(&all).expect_err(text);
        assert_eq!(
            (got.line, got.item, got.problem),
            (*line, *item, *expected),
            "{text}"
        );
        let shown = format!("{got:?}");
        let folder = dir.0.to_string_lossy().into_owned();
        for hidden in [key, "My_Token", "DB_", "CLIENT", "192.0.2.1", &folder] {
            assert!(!shown.contains(hidden), "{shown}");
        }
        // 가져오기도 같은 이유로 거절하고 아무것도 만들지 않는다.
        let added = all.add(&state, &accepted(), "new", text.clone().into_bytes());
        assert_eq!(added, Err(got));
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(&path).unwrap(), *text);
        assert_eq!(
            files_containing(&dir.0, key).len(),
            usize::from(text.contains(key))
        );
    }

    let mut broken = server(URL, "a").into_bytes();
    broken.extend([0xC3, 0x28, b'\n']);
    fs::write(&path, &broken).unwrap();
    assert_eq!(usable(&start(&state)), Err(NotUtf8.into()));
    fs::write(&path, vec![b' '; 64 * 1024 + 1]).unwrap();
    assert_eq!(usable(&start(&state)), Err(FileIssue::TooLarge.into()));
}

#[test]
fn values_that_cannot_be_written_are_refused_before_touching_the_file() {
    let dir = TempDir::create();
    let before = server(URL, "m");
    let (state, path) = with_file(&dir, &before);
    let notice = accepted();
    let mut all = start(&state);
    for (address, model) in [
        (URL, "a\nb"),
        (URL, "a\tb\r"),
        (URL, "a\0"),
        ("http://192.0.2.1/v1", "m"),
        ("ftp://127.0.0.1", "m"),
        ("http://127.0.0.1:1/v1\n", "m"),
    ] {
        let issue = all.save(&state, &notice, "local", &edit(address, model));
        let problem = issue.expect_err("거절해야 한다").problem;
        let expected = match problem {
            FileProblem::Value => true,
            FileProblem::Address(_) => address != URL,
            _ => false,
        };
        assert!(expected, "{address:?} {model:?} {problem:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert_eq!(usable(&all), pair(URL, "m"));
    }
    // JSON에서 뜻이 있는 글자는 값 그대로 돌아온다.
    for model in ["\"a\"", "it's", "a #b", "a\\b", "{\"x\":1}", " 앞뒤 공백 "] {
        all.save(&state, &notice, "local", &edit(URL, model))
            .unwrap();
        assert_eq!(usable(&start(&state)), pair(URL, model));
    }
}

#[test]
fn outside_edits_deletion_and_write_failures_keep_what_is_on_disk() {
    let dir = TempDir::create();
    let before = server(URL, "m");
    let (state, path) = with_file(&dir, &before);
    let notice = accepted();
    let save = |change: &dyn Fn()| {
        fs::write(&path, &before).unwrap();
        let mut all = start(&state);
        change();
        let saved = all.save(&state, &notice, "local", &edit(URL, "new"));
        (saved.err(), usable(&all).is_ok())
    };

    // 같은 길이, 더 긴 내용, 더 짧은 내용으로 바뀐 경우
    for outside in [
        before.replace("\"m\"", "\"x\""),
        format!("{before}\n"),
        String::new(),
    ] {
        let seen = save(&|| fs::write(&path, &outside).unwrap());
        assert_eq!(seen, (Some(FileIssue::Changed.into()), false));
        assert_eq!(fs::read_to_string(&path).unwrap(), outside);
    }
    let seen = save(&|| fs::remove_file(&path).unwrap());
    assert_eq!(seen, (Some(FileIssue::Deleted.into()), false));
    assert!(!path.exists());

    // 쓰기 실패는 초안만 거절한다. 파일과 활성값은 그대로라 계속 보낼 수 있다.
    let failed = (Some(FileIssue::WriteFailed.into()), true);
    // 읽기만 허용하고 삭제·교체는 막은 채 열어 둔 파일
    let held = std::cell::RefCell::new(None);
    let hold = || {
        let mut options = OpenOptions::new();
        *held.borrow_mut() = Some(options.read(true).share_mode(1).open(&path).unwrap());
    };
    assert_eq!(save(&hold), failed);
    held.take();
    // 읽기 전용 파일
    let read_only = |on: bool| {
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(on);
        fs::set_permissions(&path, permissions).unwrap();
    };
    assert_eq!(save(&|| read_only(true)), failed);
    read_only(false);
    // 임시 파일 자리를 다른 것이 차지한 경우
    let temp = dir.file(TEMP);
    assert_eq!(save(&|| fs::create_dir(&temp).unwrap()), failed);
    fs::remove_dir(&temp).unwrap();

    assert_eq!(fs::read_to_string(&path).unwrap(), before);
    assert_eq!(save(&|| {}), (None, true));
    assert_eq!(usable(&start(&state)), pair(URL, "new"));
    assert!(!temp.exists());

    // 읽은 뒤 바뀐 파일은 지우지도 않는다. 지운 파일은 이미 지워진 것이다.
    let mut all = start(&state);
    let held = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let removed = all.remove(&state, &notice, "local");
    assert_eq!(removed, Err(FileIssue::WriteFailed.into()));
    drop(held);
    assert!(path.exists() && all.get("local").is_some());
    fs::remove_file(&path).unwrap();
    assert_eq!(all.remove(&state, &notice, "local"), Ok(()));
}

#[test]
fn a_bad_reload_blocks_sending_until_a_good_one() {
    let dir = TempDir::create();
    let good = server(URL, "m");
    let (state, path) = with_file(&dir, &good);
    let notice = accepted();
    let mut all = start(&state);
    assert!(all.is_fresh(&state, "local"));

    // 다시 읽기 전에 바뀐 파일로는 보내지 않는다. 내용이 같으면 상관없다.
    fs::write(&path, format!("{good}\n")).unwrap();
    assert!(!all.is_fresh(&state, "local"));
    all.reload(&state, &notice);
    assert!(all.is_fresh(&state, "local") && usable(&all).is_ok());

    // 잘못된 파일: 이전 값과 새 값 모두 막는다. 화면에는 이전 값이 남는다.
    let bad = good.replacen('{', &format!("{{\"api_key\":\"{FAKE_KEY}\","), 1);
    fs::write(&path, &bad).unwrap();
    all.reload(&state, &notice);
    let credential = Err(FileProblem::Credential.into());
    assert_eq!(usable(&all), credential);
    assert!(!all.is_fresh(&state, "local"));
    let entry = all.get("local").unwrap();
    assert_eq!(entry.last_good().unwrap().model, "m");
    let refused = all.save(&state, &notice, "local", &edit(URL, "ui"));
    assert_eq!(refused, Err(FileProblem::Locked.into()));
    assert_eq!(fs::read_to_string(&path).unwrap(), bad);

    // 정상 재로드로 풀린다.
    fs::write(&path, &good).unwrap();
    all.reload(&state, &notice);
    assert_eq!(usable(&all), pair(URL, "m"));

    // 초안만 거절된 저장은 활성값을 유지하고, 외부 변경과 부딪히면 잠근다.
    let unsafe_draft = edit("http://192.0.2.1", "ui");
    all.save(&state, &notice, "local", &unsafe_draft)
        .unwrap_err();
    assert!(usable(&all).is_ok());
    fs::write(&path, format!("{good}  ")).unwrap();
    let conflict = all.save(&state, &notice, "local", &edit(URL, "ui"));
    assert_eq!(conflict, Err(FileIssue::Changed.into()));
    assert!(usable(&all).is_err());
    all.reload(&state, &notice);
    all.save(&state, &notice, "local", &edit(URL, "ui"))
        .unwrap();
    assert_eq!(usable(&all), pair(URL, "ui"));

    // 연결 폴더를 통째로 못 읽으면 어느 연결로도 보내지 않는다.
    let (folder, moved) = (dir.file("connections"), dir.file("moved"));
    fs::rename(&folder, &moved).unwrap();
    fs::write(&folder, "파일").unwrap();
    all.reload(&state, &notice);
    assert!(usable(&all).is_err());
}

#[test]
fn settings_cannot_change_the_address_model_or_program() {
    let dir = TempDir::create();
    let (state, _) = with_file(&dir, server(URL, "m"));
    let json = json!({
        "schema_version": 1, "connection": "local", "notice_version": NOTICE_VERSION,
        "address": "https://decoy.invalid/v1", "model": "decoy", "program": "decoy.exe",
        "connections": { "local": { "address": "https://decoy.invalid/v1", "model": "decoy" } },
        "compatible": { "base_url": "https://decoy.invalid/v1", "model": "decoy" },
    });
    fs::write(dir.file(SETTINGS_FILE), json.to_string()).unwrap();
    let loaded = load_settings(&state).unwrap();
    assert!(!format!("{loaded:?}").contains("decoy"));
    assert_eq!(usable(&start(&state)), pair(URL, "m"));
    loaded.settings.save(&state).unwrap();
    let saved = fs::read_to_string(dir.file(SETTINGS_FILE)).unwrap();
    assert!(!saved.contains("decoy"));
}

/// 다시 읽지 못할 크기로는 저장하지 않는다. 원본과 활성값이 그대로 남는다.
#[test]
fn a_save_that_would_exceed_the_limit_changes_nothing() {
    let dir = TempDir::create();
    let notice = accepted();
    let mut full = full_command();
    let room = |value: &Value| 65_536 - serde_json::to_vec_pretty(value).unwrap().len() - 1;
    full["login"] = json!([""]);
    full["login"] = json!(["x".repeat(room(&full))]);
    let text = serde_json::to_string_pretty(&full).unwrap() + "\n";
    assert_eq!(text.len(), 65_536);
    let (state, path) = with_file(&dir, &text);
    let mut all = start(&state);
    let args: Vec<String> = serde_json::from_value(full["args"].clone()).unwrap();
    let mut save = |model| {
        let draft = Draft::Command {
            name: "예시",
            program: "example-ai",
            args: &args,
            model,
        };
        let saved = all.save(&state, &notice, "local", &draft);
        (saved, all.get("local").unwrap().usable().is_ok())
    };
    let refused = save("faster");
    assert_eq!(refused, (Err(FileIssue::TooLarge.into()), true));
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(!dir.file(TEMP).exists());

    // 상한과 같은 크기는 저장되고 다시 읽힌다.
    assert_eq!(save("slow"), (Ok(()), true));
    assert_eq!(fs::read(&path).unwrap().len(), 65_536);
    assert_eq!(usable(&start(&state)), pair("", "slow"));
}

#[test]
fn saving_keeps_the_access_rights_the_user_chose() {
    let dir = TempDir::create();
    let (state, path) = with_file(&dir, "{}");
    let notice = accepted();
    let user = std::env::var("USERNAME").unwrap();
    let only_me = format!("{user}:F");
    let save = |model: &str| {
        let mut all = start(&state);
        all.save(&state, &notice, "local", &edit(URL, model))
    };

    // 상속만 받은 파일, 권한을 더한 파일, 상속을 끊고 줄인 파일. S-1-1-0은 Everyone이다.
    let changes: [&[&str]; 4] = [
        &[],
        &["/grant", "*S-1-1-0:R"],
        &["/deny", "*S-1-1-0:(X)"],
        &["/inheritance:r", "/grant:r", &only_me],
    ];
    let mut seen = Vec::new();
    for (round, change) in changes.into_iter().enumerate() {
        fs::remove_file(&path).unwrap();
        fs::write(&path, server(URL, "m")).unwrap();
        if !change.is_empty() {
            icacls(&path, change);
        }
        let before = access_text(&path);
        save(&format!("m{round}")).unwrap();
        assert_eq!(access_text(&path), before, "{change:?}");
        seen.push(before);
    }
    seen.dedup();
    assert_eq!(seen.len(), 4, "네 경우의 권한이 서로 달라야 한다");

    // 권한을 똑같이 옮기지 못하면 저장하지 않는다.
    let (before, rights) = (fs::read(&path).unwrap(), access_text(&path));
    let widen = |temp: &Path| icacls(temp, &["/grant", "*S-1-1-0:R"]);
    let refused = while_swapping(widen, || save("lost"));
    assert_eq!(refused, Err(FileIssue::WriteFailed.into()));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(access_text(&path), rights);
    assert!(!dir.file(TEMP).exists());
}

/// 폴더와 다른 권한을 가진 파일도 저장한 뒤 권한이 그대로다. Windows의 파일 교체는 폴더의 권한을 다시 물려주므로,
/// 그대로 두면 사용자가 좁힌 파일이 다시 열리고 나중에 폴더를 좁혀도 파일은 열린 채 남는다.
#[test]
fn saving_never_takes_rights_from_the_folder_again() {
    // SY는 시스템, AU는 로그인한 사용자, WD는 Everyone이다. AI는 Windows가 상속을 관리한다는 표시다.
    const RIGHTS: &str = "(A;OICI;FA;;;SY)(A;OICI;FA;;;AU)(A;OICI;FR;;;WD)";
    const NARROWED: &str = "(A;;FA;;;SY)(A;;FA;;;AU)";
    let user = format!("{}:F", std::env::var("USERNAME").unwrap());
    let raw = |sddl: String| move |path: &Path| set_access(path, &sddl);
    type Change<'a> = Box<dyn Fn(&Path) + 'a>;
    let changes: [(&str, Change); 9] = [
        ("그대로", Box::new(|_| {})),
        (
            "더함",
            Box::new(|path| icacls(path, &["/grant", "*S-1-1-0:F"])),
        ),
        (
            "막음",
            Box::new(|path| icacls(path, &["/deny", "*S-1-1-0:(X)"])),
        ),
        (
            "상속 끊음",
            Box::new(|path| icacls(path, &["/inheritance:r", "/grant:r", &user])),
        ),
        ("좁힘", Box::new(raw(format!("D:ARAI{NARROWED}")))),
        ("좁힘, 표시 없음", Box::new(raw(format!("D:{NARROWED}")))),
        (
            "좁힘, 상속 끊음, 표시 없음",
            Box::new(raw(format!("D:P{NARROWED}"))),
        ),
        // 권한이 다른 폴더에서 만든 파일을 옮겨 온 모양
        (
            "옮겨 옴",
            Box::new(raw(format!("D:ARAI{}", NARROWED.replace(";;FA", ";ID;FA")))),
        ),
        // 러너에서 실패한 모양: 폴더와 같은 권한이 상속 표시 없이 적혀 있다.
        (
            "폴더와 같음",
            Box::new(raw(format!("D:ARAI{}", RIGHTS.replace("OICI", "")))),
        ),
    ];
    let (mut wrong, mut opened) = (Vec::new(), Vec::new());
    for marks in ["D:", "D:ARAI"] {
        let dir = TempDir::create();
        let (state, path) = with_file(&dir, "{}");
        let (folder, notice) = (dir.file("connections"), accepted());
        set_access(&folder, &format!("{marks}{RIGHTS}"));
        let save = |model: &str| {
            let mut all = start(&state);
            all.save(&state, &notice, "local", &edit(URL, model))
        };
        let renew = |path: &Path| {
            let _ = fs::remove_file(path);
            fs::write(path, server(URL, "m")).unwrap();
        };
        for (name, change) in &changes {
            renew(&path);
            change(&path);
            let before = access_text(&path);
            let after = ["m1", "m2", "m3"].map(|model| {
                save(model).unwrap();
                access_text(&path)
            });
            println!("관찰 폴더 {marks} {name}\n  전 {before}\n  후 {after:#?}");
            if after.iter().any(|now| *now != before) {
                wrong.push((marks, *name));
            }
            if !before.contains(";WD)") && after.iter().any(|now| now.contains(";WD)")) {
                opened.push((marks, *name));
            }
        }

        // 마지막 확인 뒤에 편집기가 저장해 되돌릴 때도 편집기 파일의 권한을 지킨다.
        renew(&path);
        let theirs = dir.0.join("editor.tmp");
        fs::write(&theirs, "사용자 편집").unwrap();
        set_access(&theirs, &format!("D:ARAI{NARROWED}"));
        let (before, target) = (access_text(&theirs), path.clone());
        AFTER_CHECK.set(Some(Box::new(move |_| {
            fs::rename(&theirs, &target).unwrap();
        })));
        let refused = save("mine");
        AFTER_CHECK.take();
        assert_eq!(refused, Err(FileIssue::Changed.into()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "사용자 편집");
        let after = access_text(&path);
        println!("관찰 폴더 {marks} 되돌린 편집본\n  전 {before}\n  후 {after}");
        if after != before {
            wrong.push((marks, "되돌림"));
        }

        // 저장한 파일도 폴더를 좁히면 저장한 적 없는 파일과 똑같이 좁아진다.
        let other = folder.join("other.txt");
        renew(&path);
        renew(&other);
        save("last").unwrap();
        let only_me = user.replace(":F", ":(OI)(CI)F");
        icacls(&folder, &["/inheritance:r"]);
        icacls(&folder, &["/remove", "*S-1-1-0", "/grant", &only_me]);
        let (saved, untouched) = (access_text(&path), access_text(&other));
        println!(
            "관찰 폴더 {marks} 폴더를 좁힌 뒤\n  저장한 파일 {saved}\n  다른 파일 {untouched}"
        );
        assert!(!untouched.contains(";WD)"), "{untouched}");
        if saved != untouched {
            wrong.push((marks, "폴더를 좁힘"));
        }
    }
    println!("관찰 달라짐 {wrong:?}\n관찰 Everyone에게 열림 {opened:?}");
    assert!(wrong.is_empty() && opened.is_empty());
}

/// 앱이 확인한 뒤 바꾸기 직전에 편집기가 저장한 경우
#[test]
fn an_edit_made_during_the_save_is_kept() {
    let dir = TempDir::create();
    let text = server(URL, "A");
    let (state, path) = with_file(&dir, &text);
    let notice = accepted();
    // 내용까지 같아도 다른 파일이면 사용자가 새로 저장한 것이다.
    for (edited, expected) in [
        (Some("사용자 편집\n".to_string()), FileIssue::Changed),
        (Some(text.clone()), FileIssue::Changed),
        (None, FileIssue::Deleted),
    ] {
        fs::write(&path, &text).unwrap();
        let mut all = start(&state);
        let (target, other, content) = (path.clone(), dir.0.join("editor.tmp"), edited.clone());
        let editor = move |_: &Path| match &content {
            Some(content) => {
                fs::write(&other, content).unwrap();
                fs::rename(&other, &target).unwrap();
            }
            None => fs::remove_file(&target).unwrap(),
        };
        let draft = edit(URL, "B");
        let saved = while_swapping(editor, || all.save(&state, &notice, "local", &draft));
        assert_eq!(saved, Err(expected.into()));
        assert_eq!(fs::read_to_string(&path).ok(), edited);
        assert!(!dir.file(TEMP).exists());
    }
}

/// 실행 동의는 파일 내용과 찾은 프로그램에 묶인다. 한 글자만 달라도 다시 물어야 한다.
#[test]
fn an_approval_covers_only_the_exact_file_and_program() {
    let dir = TempDir::create();
    let program = |name: &str| {
        let path = dir.0.join(name);
        fs::write(&path, "").unwrap();
        path.to_string_lossy().into_owned()
    };
    let text = |program: &str, model: &str| {
        let mut all = full_command();
        all["program"] = json!(program);
        all["model"] = json!(model);
        all.to_string()
    };
    let read = |text: String| {
        let read = Document::parse(text.into_bytes()).unwrap_or_else(|e| panic!("{e:?}"));
        read.command().unwrap().clone()
    };
    let (a, b) = (program("a.exe"), program("b.exe"));
    let first = read(text(&a, "fast"));
    assert!(first.exe.is_some());
    let mut settings = Settings {
        notice_version: Some(NOTICE_VERSION),
        ..Settings::default()
    };
    assert!(settings.approved_command(&first).is_none());
    settings.approve_command(&first);
    assert!(settings.approved_command(&first).is_some());
    let same = read(text(&a, "fast"));
    assert!(settings.approved_command(&same).is_some());
    for other in [
        text(&b, "fast"),
        text(&a, "slow"),
        text(&a, "fast") + " ",
        text(&a, "fast").replace("\"ask\"", "\"act\""),
    ] {
        let other = read(other);
        assert!(settings.approved_command(&other).is_none());
    }
    // 같은 파일이라도 프로그램이 사라졌다가 다른 곳에서 찾아지면 다른 것이다.
    fs::remove_file(&a).unwrap();
    assert!(settings.approved_command(&read(text(&a, "fast"))).is_none());
    // 서버에 한 동의나 이전 안내에 한 동의는 실행 동의가 아니다.
    let mut wrong = settings.clone();
    wrong.approved_destinations[0].kind = ApprovalKind::Server;
    assert!(wrong.approved_command(&first).is_none());
    let mut wrong = settings.clone();
    wrong.approved_destinations[0].notice_version = NOTICE_VERSION - 1;
    assert!(wrong.approved_command(&first).is_none());
    settings.notice_version = None;
    assert!(settings.approved_command(&first).is_none());
}

/// 문서의 예시가 규격과 어긋나지 않는다.
#[test]
fn the_documented_examples_are_valid() {
    let text = include_str!("../../docs/connections.md");
    let mut examples = 0;
    for block in text.split("```json").skip(1) {
        let json = block.split("```").next().unwrap();
        let document = Document::parse(json.as_bytes().to_vec());
        assert!(document.is_ok(), "{:?} {json}", document.err());
        examples += 1;
    }
    assert_eq!(examples, 2);
}
