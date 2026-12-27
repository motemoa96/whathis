//! 소스가 지켜야 하는 것: 특정 회사나 모델의 이름을 두지 않고, 프로그램 실행과 환경 읽기는 정한 곳에서만 한다.

use std::fs;
use std::path::{Path, PathBuf};

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else {
            found.push(path);
        }
    }
}

#[test]
fn no_company_names_and_no_programs_started_elsewhere() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![root.join("Cargo.toml")];
    sources(&root.join("src"), &mut files);
    assert!(files.len() > 15);
    let banned = [
        // 회사와 모델의 이름, 전용 주소
        "gemini",
        "googleapis",
        "anthropic",
        "claude",
        "antigravity",
        "codex",
        "gemma",
        "api/chat",
        "api/tags",
        "api/generate",
        "11434/api",
        "agy",
        "dangerously",
        // 자식 프로세스, 임시 파일, 환경과 주변 폴더 탐색
        "std::process",
        "command::new",
        "creationflags",
        "createprocess",
        "temp_dir",
        "env::var",
        "split_paths",
        "current_dir",
        "current_exe",
        "prewarm",
        "standby",
        "local_llm",
        "cli_keep",
    ];
    // 이 PC의 서버가 Ollama인지 묻는 곳과, 연결 파일에 적힌 프로그램을 실행하는 곳은 하나씩뿐이다.
    let allowed = [
        ("http.rs", "api/tags"),
        ("program.rs", "createprocess"),
        ("program.rs", "env::var"),
        ("program.rs", "split_paths"),
    ];
    for path in files {
        // 합성 이미지는 글이 아니다.
        let Ok(source) = String::from_utf8(fs::read(&path).unwrap()) else {
            assert_eq!(path.extension().unwrap(), "png");
            continue;
        };
        let source = source.to_lowercase();
        let file = path.file_name().unwrap().to_str().unwrap();
        for word in banned {
            let allowed = allowed.contains(&(file, word));
            assert_eq!(source.contains(word), allowed, "{}: {word}", path.display());
        }
        // 이름을 적어도 되는 곳은 확인한 근거를 적은 주석과 그것을 묻는 함수뿐이다.
        let ollama = source.lines().filter(|l| l.contains("ollama"));
        for line in ollama {
            let fine = line.trim().starts_with("//") || line.contains("ask_ollama(endpoint");
            assert!(fine, "{}: {line}", path.display());
        }
    }
}
