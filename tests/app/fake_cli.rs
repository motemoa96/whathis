//! 가짜 CLI. 첫 인수가 `fake-cli`이면 이 시험 실행 파일이 시험 대신 프로그램 노릇을 하고 끝난다.
//! 실제 회사의 CLI는 시험에서 실행하지 않는다.

use crate::foundation::program::READ_LATE;
use crate::foundation::state::CONNECTIONS;
use crate::*;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

/// `main`보다 먼저 불리는 자리
#[used]
#[link_section = ".CRT$XCU"]
static START: extern "C" fn() = start;

extern "C" fn start() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("fake-cli") {
        let code = act(&args);
        let _ = std::io::stdout().flush();
        std::process::exit(code);
    }
}

fn put(line: Value) {
    println!("{line}");
    let _ = std::io::stdout().flush();
}

/// 받은 것을 남긴다. 다 쓴 뒤에 이름을 바꾸므로 읽는 쪽은 온전한 파일만 본다.
fn log(folder: &Path, mode: &str, args: &[String], input: &str) {
    let cwd = std::env::current_dir().unwrap();
    let files = fs::read_dir(&cwd).unwrap().map(|entry| {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        json!([name, entry.metadata().unwrap().len()])
    });
    let files: Vec<Value> = files.collect();
    let pid = std::process::id();
    let seen = json!({ "pid": pid, "args": args, "cwd": cwd, "files": files, "input": input });
    let draft = folder.join(format!("{pid}.tmp"));
    fs::write(&draft, seen.to_string()).unwrap();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let name = format!("{}-{pid}.{mode}", at.unwrap().as_nanos());
    fs::rename(draft, folder.join(name)).unwrap();
}

fn act(args: &[String]) -> i32 {
    let (mode, folder) = (args[1].as_str(), Path::new(&args[2]));
    let reads = !matches!(mode, "early" | "sleep" | "login" | "status");
    let mut input = String::new();
    if reads {
        std::io::stdin().read_to_string(&mut input).unwrap();
    }
    log(folder, mode, args, &input);
    let piece = |text: &str| put(json!({ "type": "piece", "body": { "text": text } }));
    let result = |text: &str| put(json!({ "type": "result", "ok": true, "result": text }));
    let forever = || std::thread::sleep(Duration::from_secs(60));
    match mode {
        "pieces" | "linger" => {
            println!("준비하는 중... {{");
            put(json!({ "type": "started" }));
            piece("첫 조각 ");
            std::thread::sleep(Duration::from_millis(60));
            piece("둘째 조각");
            result("첫 조각 둘째 조각");
            if mode == "linger" {
                forever();
            }
        }
        // 화면을 읽기 전에 끝나는 프로그램. 큰 이미지를 넘기는 쪽이 멈추면 안 된다.
        "early" => result("바로 끝남"),
        "text" => {
            let text = "일반 글로 된 답변\r\n둘째 줄".as_bytes();
            // 글자 가운데에서 끊어 보낸다.
            for part in [&text[..4], &text[4..]] {
                std::io::stdout().write_all(part).unwrap();
                std::io::stdout().flush().unwrap();
                std::thread::sleep(Duration::from_millis(60));
            }
        }
        "refuse" => {
            put(json!({
                "type": "error",
                "message": format!("한도 초과 token={FAKE_KEY} 계정 someone@example.com"),
            }));
            forever();
        }
        "fail" => {
            piece("앞부분");
            eprintln!("\u{1b}[31m실패\u{1b}[0m: Authorization: Bearer {FAKE_KEY}");
            return 3;
        }
        "cut" => piece("앞부분"),
        // 답과 상관없는 줄이 한도(16MiB)를 넘는다.
        "flood" => {
            piece("앞부분");
            let line = format!("{}\n", json!({ "type": "log", "text": "x".repeat(1000) }));
            // 앱이 읽기를 멈추면 파이프가 닫혀 쓰지 못한다.
            let _ = std::io::stdout().write_all(line.repeat(17 * 1024).as_bytes());
            forever();
        }
        sized if sized.starts_with("size-") => crate::limit::write_sized(sized),
        "flood-errors" => {
            let line = format!("{}\n", "x".repeat(1000));
            std::io::stderr().write_all(line.repeat(17 * 1024).as_bytes()).unwrap();
            result("답");
        }
        "hang" => {
            // 손자까지 만든다. 둘 다 앱이 끝내야 한다.
            leave_child(folder);
            piece("앞부분");
            forever();
        }
        "sleep" => forever(),
        "models" => put(json!({ "models": [
            { "id": "m1", "shown": true }, { "id": "숨김", "shown": false },
            { "id": "m2", "shown": true }, { "id": "--bad", "shown": true },
            { "id": "두 낱말", "shown": true }, { "id": "m1", "shown": true },
        ] })),
        // 앱이 출력을 늦게 읽는 동안 끝난다.
        "models-late" => put(json!({ "models": [{ "id": READ_LATE, "shown": true }] })),
        // 손자가 출력을 쥐고 남는다.
        "models-left" => {
            put(json!({ "models": [{ "id": "m1", "shown": true }] }));
            leave_child(folder);
        }
        "lines" => print!("목록을 받는 중...\r\nl1\t첫 모델\r\nl2\r\n\r\nl1\r\n"),
        "models-fail" => {
            eprintln!("목록 없음");
            return 1;
        }
        "login" => fs::write(folder.join("signed-in"), "").unwrap(),
        "status" => {
            println!("someone@example.com");
            return i32::from(!folder.join("signed-in").exists());
        }
        other => panic!("{other}"),
    }
    0
}

/// 표준 출력을 물려받고 오래 도는 자식을 남긴다.
fn leave_child(folder: &Path) {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["fake-cli", "sleep"])
        .arg(folder)
        .spawn();
    child.unwrap();
}

/// 가짜 CLI가 남긴 기록
#[derive(Clone)]
pub struct Log(pub PathBuf);

impl Log {
    /// 이 방식으로 실행한 기록. 실행한 순서다.
    pub fn runs(&self, mode: &str) -> Vec<Value> {
        let entries = fs::read_dir(&self.0).unwrap();
        let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
        paths.retain(|path| path.extension().is_some_and(|e| e == mode));
        paths.sort();
        let read = |path| serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        paths.into_iter().map(read).collect()
    }

    /// 어떤 방식으로든 실행한 횟수
    pub fn count(&self) -> usize {
        let entries = fs::read_dir(&self.0).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name());
        names.filter(|n| n.to_string_lossy().contains('-')).count()
    }

    /// 이 방식으로 실행한 프로세스 가운데 아직 살아 있는 것
    pub fn alive(&self, mode: &str) -> usize {
        let runs = self.runs(mode);
        let pids = runs.iter().map(|run| run["pid"].as_u64().unwrap());
        pids.filter(|pid| is_running(*pid as u32)).count()
    }
}

fn is_running(pid: u32) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let waited = WaitForSingleObject(process, 0);
        let _ = CloseHandle(process);
        waited == WAIT_TIMEOUT
    }
}

/// 가짜 CLI를 부르는 연결 파일
pub fn command_file(mode: &str, log: &Log) -> Value {
    let exe = std::env::current_exe().unwrap();
    let log = log.0.to_str().unwrap();
    json!({
        "name": "가짜 CLI",
        "type": "command",
        "program": exe,
        "args": ["fake-cli", mode, log, "--model", "{model}", "--image", "{image_path}"],
        "model": "m1",
        "input": { "json": { "system": "{system}", "ask": ["{prompt}", "{image_base64}"] } },
        "output": {
            "piece": [{ "when": { "/type": "piece" }, "text": "/body/text" }],
            "answer": [{ "when": { "/type": "result", "/ok": true }, "text": "/result" }],
            "error": [{ "when": { "/type": "error" }, "text": "/message" }],
        },
        "models": {
            "args": ["fake-cli", "models", log],
            "items": "/models", "when": { "/shown": true }, "id": "/id",
        },
        "login": ["fake-cli", "login", log],
        "status": ["fake-cli", "status", log],
        "timeout_seconds": 60,
    })
}

pub const FAKE: &str = "fake";

/// 안내를 확인하고 가짜 CLI 연결을 골랐다. 실행에는 아직 동의하지 않았다.
pub fn fake_app(mode: &str, edit: impl FnOnce(&mut Value)) -> (App, Log) {
    let mut app = App::fresh();
    let log = Log(app.folder.0.join("log"));
    fs::create_dir(&log.0).unwrap();
    app.settings.notice_version = Some(NOTICE_VERSION);
    app.settings.connection = Some(FAKE.into());
    app.state.prepare_connections().unwrap();
    let mut file = command_file(mode, &log);
    edit(&mut file);
    write_file(&app.state, &file);
    (app, log)
}

pub fn write_file(state: &StateDir, file: &Value) {
    let path = state.path_of(CONNECTIONS).join(format!("{FAKE}.json"));
    fs::write(path, file.to_string()).unwrap();
}

/// 실행 폴더가 비었는지. 캡처한 이미지가 남아 있으면 안 된다.
pub fn is_clean(state: &StateDir) -> bool {
    let folder = state.path_of("run");
    !folder.exists() || fs::read_dir(folder).unwrap().count() == 0
}
