//! 명령줄의 따옴표, 프로그램 찾기, 화면에 보일 오류

use crate::foundation::program::{command_line, find_program, shown_error, split_args};
use crate::{TempDir, FAKE_KEY};
use std::fs;

/// 화면에 보이고 다시 나눈 인수는 적은 그대로다. 나누는 규칙은 Windows의 것이다.
#[test]
fn arguments_survive_being_joined_and_split() {
    let cases: [&[&str]; 9] = [
        &[],
        &[""],
        &["a", "b c", "d  e"],
        &["\"", "\\\"", "a\"b", "\"a b\""],
        &["C:\\a b\\", "C:\\a\\", "\\\\", "\\\\ "],
        &["--model=가 나", "{image_path}", "%PATH%", "&calc", "|", "^"],
        &["", "", "x"],
        &["a\\\\\"b", "\\", "end\\ \\"],
        &["'한 낱말 아님'", "`", "$(x)"],
    ];
    for args in cases {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let line = command_line("x", &args);
        assert_eq!(split_args(line.strip_prefix('x').unwrap()), args, "{line}");
    }
    assert_eq!(split_args(" a\r\n b \"c d\" "), ["a", "b", "c d"]);
    assert_eq!(command_line("C:\\a b\\x.exe", &[]), "\"C:\\a b\\x.exe\"");
}

#[test]
fn only_exe_files_in_named_places_are_found() {
    let dir = TempDir::create();
    let file = |name: &str| {
        let path = dir.0.join(name);
        fs::write(&path, "").unwrap();
        path
    };
    let (exe, upper) = (file("a.exe"), file("B.EXE"));
    for found in [&exe, &upper] {
        assert_eq!(find_program(found.to_str().unwrap()).as_ref(), Some(found));
    }
    fs::create_dir(dir.0.join("folder.exe")).unwrap();
    for refused in ["a.cmd", "a.bat", "a.ps1", "a.com", "a"] {
        file(refused);
        assert_eq!(find_program(dir.0.join(refused).to_str().unwrap()), None);
    }
    for refused in ["folder.exe", "none.exe"] {
        assert_eq!(find_program(dir.0.join(refused).to_str().unwrap()), None);
    }
    // 이름만 적으면 PATH에서 찾는다. 지금 폴더를 뜻하는 상대 경로는 찾지 않는다.
    assert!(find_program("cmd").unwrap().is_absolute());
    assert!(find_program("cmd.exe").is_some());
    for refused in [
        "",
        "cmd.com",
        ".\\cmd.exe",
        "System32/cmd.exe",
        "c:cmd.exe",
        "none-such",
    ] {
        assert_eq!(find_program(refused), None, "{refused}");
    }
}

#[test]
fn shown_errors_are_short_and_hide_credentials() {
    for (said, shown) in [
        ("  Rate limit\r\n reached.  ", "Rate limit reached."),
        ("\u{1b}[31mbad\u{1b}[0m\u{7} news", "bad news"),
        (
            "모델 example-7b-instruct 없음",
            "모델 example-7b-instruct 없음",
        ),
        ("Error 429: try after 12:30", "Error 429: try after 12:30"),
        ("signed in as a.b@example.com", "signed in as [***]"),
        ("token=abc rest", "token=[***] rest"),
        (
            "{\"api_key\":\"short\",\"n\":1}",
            "{\"api_key\":\"[***]\",\"n\":1}",
        ),
        ("Authorization: Bearer abc", "Authorization: [***] [***]"),
        (
            "https://x.invalid/cb?code=12&state=1",
            "https://x.invalid/cb?code=[***]&state=1",
        ),
        ("eyJhbGciOi.x", "[***]"),
        ("0123456789abcdef0123", "[***]"),
        ("", ""),
    ] {
        assert_eq!(shown_error(said), shown, "{said}");
    }
    let said = format!("invalid key {FAKE_KEY}");
    assert_eq!(shown_error(&said), "invalid key [***]");
    let long = shown_error(&"말 ".repeat(5000));
    assert_eq!(long.chars().count(), 201);
}
