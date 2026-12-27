//! 따로 띄운 프로세스로 확인하는 항목: 파일 격리와 상태 폴더 독점

use crate::foundation::config::*;
use crate::foundation::connections::Connections;
use crate::foundation::secrets::SecretStore;
use crate::foundation::state::{local_app_data, StateDir, StateError, ACCESSED};
use crate::TempDir;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const ROLE: &str = "WHATHIS_TEST_CHILD";
const FOLDER: &str = "WHATHIS_TEST_FOLDER";

/// 자식 프로세스의 시작점. 환경변수 없이 돌면 아무것도 하지 않는다.
#[test]
fn child_entry() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let folder = PathBuf::from(std::env::var(FOLDER).unwrap());
    match role.as_str() {
        "isolation" => isolation_child(&folder),
        "instance" => instance_child(&folder),
        other => panic!("{other}"),
    }
}

fn child(exe: &Path, role: &str, folder: &Path) -> Command {
    let mut command = Command::new(exe);
    command
        .args([
            "process::child_entry",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ROLE, role)
        .env(FOLDER, folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    command
}

fn report(line: &str) {
    println!("\n@{line}");
    std::io::stdout().flush().unwrap();
}

fn report_accesses(stage: &str) {
    for path in ACCESSED.lock().unwrap().drain(..) {
        report(&format!("{stage} {}", path.display()));
    }
}

fn isolation_child(folder: &Path) {
    let state = StateDir::open(folder).unwrap();
    let settings = load_settings(&state).unwrap().settings;
    assert!(settings.notice().is_none());
    report_accesses("고지전");
    let settings = Settings {
        notice_version: Some(NOTICE_VERSION),
        ..settings
    };
    settings.save(&state).unwrap();
    SecretStore::new(&state).load().unwrap();
    let (all, _) = Connections::start(&state, &settings.notice().unwrap(), "첫 연결");
    report_accesses("고지후");
    let read = all.get("fixed").unwrap().usable().ok().unwrap();
    report(&format!("주소 {}", read.endpoint().unwrap().canonical()));
    report(&format!("모델 {}", read.model));
    report(&format!("연결 {}", all.entries().len()));
}

#[test]
fn only_the_fixed_folder_is_read_whatever_surrounds_the_process() {
    let dir = TempDir::create();
    let fixed = dir.0.join("LocalAppData");
    let [cwd, exe_dir, project] = ["cwd", "exe", "project"].map(|n| dir.0.join(n));
    let decoy = |place: &str| {
        let address = format!("https://{place}.decoy.invalid/v1");
        connection(&address, &format!("{place}-decoy"))
    };
    for folder in [&cwd, &exe_dir, &project] {
        let place = folder.file_name().unwrap().to_str().unwrap();
        for sub in ["", "whathis"] {
            fs::create_dir_all(folder.join(sub)).unwrap();
            let env = format!("OPENAI_BASE_URL=https://{place}.decoy.invalid/v1\n");
            fs::write(folder.join(sub).join(".env"), env).unwrap();
            let connections = folder.join(sub).join("connections");
            fs::create_dir(&connections).unwrap();
            for name in ["fixed.json", "local.json", "decoy.json"] {
                fs::write(connections.join(name), decoy(place)).unwrap();
            }
            let json = format!("{{\"target_language\":\"ja\",\"local_model\":\"{place}-decoy\"}}");
            fs::write(folder.join(sub).join("settings.json"), json).unwrap();
        }
    }
    fs::create_dir_all(fixed.join("whathis").join("connections")).unwrap();
    // 상태 폴더에 .env가 있어도 열지 않는다.
    let env = "OPENAI_BASE_URL=https://env.decoy.invalid/v1\nOPENAI_MODEL=env-decoy\n";
    fs::write(fixed.join("whathis").join(".env"), env).unwrap();
    let file = fixed.join("whathis\\connections\\fixed.json");
    let written = connection("http://127.0.0.1:9/v1", "fixed");
    fs::write(&file, &written).unwrap();
    let exe = exe_dir.join("whathis-test.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();

    let output = child(&exe, "isolation", &fixed)
        .current_dir(&cwd)
        .env("CARGO_MANIFEST_DIR", &project)
        .env("LOCALAPPDATA", &cwd)
        .env("APPDATA", &cwd)
        .env("OPENAI_BASE_URL", "https://process.decoy.invalid/v1")
        .env("OPENAI_MODEL", "process-decoy")
        .env("OPENAI_API_KEY", "process-decoy")
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    assert!(!text.contains("decoy"), "{text}");
    let lines: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix('@')).collect();
    assert!(
        lines.contains(&"주소 http://127.0.0.1:9/v1/chat/completions"),
        "{text}"
    );
    assert!(lines.contains(&"모델 fixed") && lines.contains(&"연결 1"));

    let accessed = |stage: &str| -> Vec<String> {
        let prefix = format!("{stage} {}\\", fixed.join("whathis").display());
        let all = lines.iter().filter(|l| l.starts_with(stage));
        all.map(|l| {
            l.strip_prefix(&prefix)
                .expect("고정 폴더 밖 접근")
                .to_string()
        })
        .collect()
    };
    assert_eq!(accessed("고지전"), ["instance.lock", "settings.json"]);
    let mut after = accessed("고지후");
    after.sort();
    after.dedup();
    assert_eq!(
        after,
        [
            "connections",
            "connections\\fixed.json",
            "credentials.bin",
            "settings.json",
            "settings.json.whathis-tmp"
        ]
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), written);
}

fn connection(address: &str, model: &str) -> String {
    let file = serde_json::json!({
        "name": "연결", "type": "server", "address": address, "model": model,
    });
    file.to_string()
}

/// 위 시험의 접근 기록이 빠짐없으려면 `src/foundation`의 파일 접근이 한 곳에 모여 있어야 한다.
#[test]
fn foundation_code_opens_files_in_one_place_only() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/foundation");
    let mut checked = 0;
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let source = fs::read_to_string(&path).unwrap();
        for banned in [
            "current_dir",
            "current_exe",
            "env::var",
            "env!(",
            "set_var",
            "println!",
            "dbg!",
        ] {
            // 연결 파일에 이름만 적은 프로그램을 찾을 때 PATH 하나만 읽는다.
            let path_only = banned == "env::var" && path.ends_with("program.rs");
            let found = source.matches(banned).count();
            assert_eq!(found, usize::from(path_only), "{}: {banned}", path.display());
            assert!(!path_only || source.contains("env::var_os(\"PATH\")"));
        }
        if path.ends_with("state.rs") {
            continue;
        }
        // 사용자가 대화 상자에서 직접 고른 파일을 여는 read_chosen 한 곳과 자식의 파이프만 예외다.
        let opens = source.matches("File::open").count() + source.matches("fs::").count();
        let pipes = source.matches("std::fs::File::from(").count();
        let opens = opens - pipes;
        assert_eq!(pipes, if path.ends_with("program.rs") { 2 } else { 0 });
        let expected = if path.ends_with("config.rs") { 2 } else { 0 };
        assert_eq!(opens, expected, "{}", path.display());
        checked += 1;
    }
    assert_eq!(checked, 10);
    // 실제 위치는 계산만 확인하고 열지 않는다.
    assert!(local_app_data().unwrap().is_absolute());
}

fn instance_child(folder: &Path) {
    match StateDir::open(folder) {
        Ok(state) => {
            SecretStore::new(&state).load().unwrap();
            report_accesses("접근");
            report("실행");
            // 부모가 끝내라고 할 때까지 잠금을 쥐고 있는다.
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        Err(error) => {
            report_accesses("접근");
            report(&format!("종료 {error:?}"));
        }
    }
}

/// "실행"이나 "종료"가 나올 때까지 읽는다.
fn wait_for_report(child: &mut Child) -> Vec<String> {
    let mut lines = Vec::new();
    // 파이프를 계속 열어 두어야 자식이 나중에 쓰다가 실패하지 않는다.
    let reader = BufReader::new(child.stdout.as_mut().unwrap());
    for line in reader.lines() {
        let line = line.unwrap();
        if let Some(text) = line.strip_prefix('@') {
            lines.push(text.replace('\\', "/"));
            if text == "실행" || text.starts_with("종료") {
                break;
            }
        }
    }
    lines
}

#[test]
fn a_second_process_stops_before_reading_credentials() {
    let dir = TempDir::create();
    let exe = std::env::current_exe().unwrap();
    let start = || child(&exe, "instance", &dir.0).spawn().unwrap();
    let base = dir
        .0
        .join("whathis")
        .display()
        .to_string()
        .replace('\\', "/");
    let running = [
        format!("접근 {base}/instance.lock"),
        format!("접근 {base}/credentials.bin"),
        "실행".to_string(),
    ];

    let mut first = start();
    assert_eq!(wait_for_report(&mut first), running);
    let mut second = start();
    let refused = [
        running[0].clone(),
        format!("종료 {:?}", StateError::AnotherInstance),
    ];
    assert_eq!(wait_for_report(&mut second), refused);
    second.wait().unwrap();

    // 정상 종료와 강제 종료 모두 잠금 파일은 남지만 다음 실행을 막지 않는다.
    writeln!(first.stdin.take().unwrap()).unwrap();
    first.wait().unwrap();
    assert!(dir.file("instance.lock").exists());
    let mut third = start();
    assert_eq!(wait_for_report(&mut third), running);
    third.kill().unwrap();
    third.wait().unwrap();
    assert!(dir.file("instance.lock").exists());
    let state = StateDir::open(&dir.0).unwrap();

    // 같은 프로세스 안에서도 두 번 열 수 없다. 다른 이유의 실패는 다른 오류다.
    assert_eq!(
        StateDir::open(&dir.0).err(),
        Some(StateError::AnotherInstance)
    );
    drop(state);
    fs::remove_file(dir.file("instance.lock")).unwrap();
    fs::create_dir(dir.file("instance.lock")).unwrap();
    assert_eq!(StateDir::open(&dir.0).err(), Some(StateError::LockFailed));
}

/// 강제로 끝나 남은 그림이 켤 때 사용 중이었으면, 앱을 끝낼 때 다시 지운다. 아직 돌고 있는 실행의 폴더는
/// 지우지 않는다.
#[test]
fn a_leftover_image_in_use_at_startup_is_removed_at_exit() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = TempDir::create();
    let left = dir.file("run").join("7");
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("image.png"), "남은 그림").unwrap();
    let mut options = fs::OpenOptions::new();
    let options = options.read(true).share_mode(1);
    let held = options.open(left.join("image.png")).unwrap();
    let state = dir.state();
    assert!(left.exists());
    state.finish_runs(Duration::ZERO);
    assert!(left.exists());
    drop(held);
    let running = state.run_folder().unwrap();
    assert!(!left.exists());
    running.write("image.png", b"x").unwrap();
    state.finish_runs(Duration::ZERO);
    assert!(running.path().join("image.png").exists());
    drop(running);
    fs::create_dir_all(&left).unwrap();
    state.finish_runs(Duration::from_secs(3));
    assert!(!dir.file("run").exists());
}
