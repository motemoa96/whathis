//! 명령 출력의 한도(16MiB): 같은 내용이면 어떻게 나뉘어 와도 결과가 같다.

use crate::desk::*;
use crate::fake_cli::*;
use crate::foundation::http::TransportError;
use crate::screens::*;
use crate::*;
use serde_json::Value;
use std::io::Write;
use std::sync::Mutex;

const LIMIT: usize = 16 * 1024 * 1024;
const LAST: &str = "처음과 끝";

/// `size-<형식>-<끝 줄까지의 크기>-<나눌 곳>`대로 쓴다. 나눌 곳에서 잠시 쉬므로 앱은 두 번에 걸쳐 받는다.
pub fn write_sized(mode: &str) {
    let parts: Vec<&str> = mode.split('-').collect();
    let (kind, total): (_, usize) = (parts[1], parts[2].parse().unwrap());
    let cut: usize = parts[3].parse().unwrap();
    let mut data = sized(kind, total);
    assert_eq!(data.len(), total);
    if kind == "extra" {
        data.extend(filler(64 * 1024));
    }
    let (first, rest) = data.split_at(cut.min(data.len()));
    let mut out = std::io::stdout().lock();
    // 앱이 읽기를 멈추면 파이프가 닫혀 쓰지 못한다.
    let _ = out.write_all(first).and_then(|()| out.flush());
    if !rest.is_empty() {
        std::thread::sleep(Duration::from_millis(100));
        let _ = out.write_all(rest).and_then(|()| out.flush());
    }
}

/// 답변과 상관없는 줄로 정확히 `length`바이트를 채운다.
fn filler(length: usize) -> Vec<u8> {
    let line = |length: usize| format!("{{\"log\":\"{}\"}}\n", "x".repeat(length - 11));
    let mut out = line(8192).repeat(length / 8192 - 1).into_bytes();
    out.extend(line(length - out.len()).into_bytes());
    out
}

fn sized(kind: &str, total: usize) -> Vec<u8> {
    if kind == "bad" {
        return [&b"\xFF"[..], "가나".as_bytes()].concat();
    }
    if kind == "text" {
        // 줄바꿈 문자(CR)는 답변에 들어가지 않으므로 답변의 한도(4MiB)에 걸리지 않는다.
        let (a, b) = LAST.split_at("처음".len());
        let padding = "\r".repeat(total - LAST.len());
        return format!("{a}{padding}{b}").into_bytes();
    }
    let piece = |text: &str| json!({ "type": "piece", "body": { "text": text } });
    let result = json!({ "type": "result", "ok": true, "result": LAST });
    let end = match kind {
        "piece" => format!("{}\n", piece("과 끝")),
        "done" => format!("{result}\n{}\n", json!({ "type": "done" })),
        "noeol" => result.to_string(),
        _ => format!("{result}\n"),
    };
    let mut out = format!("{}\n", piece("처음")).into_bytes();
    out.extend(filler(total - out.len() - end.len()));
    out.extend(end.into_bytes());
    out
}

fn format_of(kind: &str, file: &mut Value) {
    match kind {
        "text" | "bad" => file["output"] = json!("text"),
        "piece" => file["output"] = json!({ "piece": file["output"]["piece"] }),
        "done" => {
            file["output"]["done"] = json!([{ "when": { "/type": "done" }, "text": "/type" }]);
        }
        _ => {}
    }
}

/// 한 번 물은 결과. 답변이거나 한도 초과다.
fn ask(kind: &str, total: usize, cut: usize) -> Result<String, String> {
    let mode = format!("size-{kind}-{total}-{cut}");
    let (mut app, _log) = fake_app(&mode, |file| format_of(kind, file));
    app.reload();
    let entry = app.connections.as_ref().unwrap().get(FAKE).unwrap();
    let program = entry.last_good().unwrap().command().unwrap().clone();
    app.settings.approve_command(&program);
    app.run("질문");
    let answer = app.answers().first().map(|text| text.to_string());
    answer.ok_or_else(|| app.view())
}

#[test]
fn the_output_limit_does_not_depend_on_how_the_output_arrives() {
    let mut cases = Vec::new();
    for kind in ["answer", "done", "piece", "noeol", "text", "extra"] {
        for total in [LIMIT - 1, LIMIT, LIMIT + 1, LIMIT + 8] {
            // 나누지 않음, 앞부분, 한도 앞뒤, 끝 줄의 가운데, 마지막 바이트 앞
            for cut in [
                usize::MAX,
                5,
                LIMIT - 1,
                LIMIT,
                LIMIT + 1,
                total - 20,
                total - 1,
            ] {
                cases.push((kind, total, cut));
            }
        }
    }
    let count = cases.len();
    let (cases, wrong) = (Mutex::new(cases), Mutex::new(Vec::new()));
    let too_large = TransportError::TooLarge.text(UiLang::Ko);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| loop {
                let Some((kind, total, cut)) = cases.lock().unwrap().pop() else {
                    return;
                };
                let seen = ask(kind, total, cut);
                let fits = match &seen {
                    Ok(answer) => total <= LIMIT && answer == LAST,
                    Err(view) => total > LIMIT && view.contains(&too_large),
                };
                if !fits {
                    let over = total as i64 - LIMIT as i64;
                    wrong.lock().unwrap().push((kind, over, cut, seen));
                }
            });
        }
    });
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort_by_key(|one| (one.0, one.1, one.2));
    println!("관찰 {count}가지 가운데 {}가지가 다름", wrong.len());
    for one in &wrong {
        println!("  {one:?}");
    }
    assert!(wrong.is_empty());
}

/// 잘못된 바이트 뒤에서 글자 가운데가 끊겨도 그 글자는 온전하다.
#[test]
fn a_character_split_after_a_bad_byte_is_kept() {
    for cut in 1..=7 {
        assert_eq!(ask("bad", 7, cut).as_deref(), Ok("\u{FFFD}가나"), "{cut}");
    }
}

/// 끝 줄까지 온전히 받았어도 한도를 넘었으면 저장하지 않고 다음 질문에 넣지 않는다.
#[test]
fn a_whole_answer_over_the_limit_is_not_saved() {
    for kind in ["answer", "done"] {
        let mode = format!("size-{kind}-{}-{}", LIMIT + 8, usize::MAX);
        let (mut app, log) = fake_app(&mode, |file| format_of(kind, file));
        app.settings.auto_save_history = true;
        let desk = Desk::from(app);
        let popup = desk.capture();
        write(popup, QUESTION, "첫 질문");
        press(popup, SUBMIT);
        answer(true);
        pump_until("끝", || enabled(popup, SUBMIT));
        let result = shown(popup, RESULT);
        pump_until("뒷정리", || is_clean(&desk.state));
        settle();
        let saved = desk.state.history_dir().exists();
        send(popup, "둘째 질문");
        let input: Value =
            serde_json::from_str(log.runs(&mode)[1]["input"].as_str().unwrap()).unwrap();
        println!(
            "관찰 {kind}: {result:?} 저장 {saved} 다음 질문 {}",
            input["ask"][0]
        );
        assert!(
            result.contains(&TransportError::TooLarge.text(UiLang::Ko)),
            "{result}"
        );
        assert_eq!((saved, log.alive(&mode)), (false, 0));
        assert_eq!(input["ask"][0], "둘째 질문");
        desk.quit();
    }
}
