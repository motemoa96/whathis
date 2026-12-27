//! 명령 연결: 동의 전 실행 0회, 정확한 인수, 조각 답변, 취소와 시간 초과, 뒷정리, 한 번만 실행

use crate::app::start_refreshing;
use crate::connection_ui as card;
use crate::desk::*;
use crate::fake_cli::*;
use crate::foundation::error::AppError;
use crate::foundation::program::{command_line, ProgramError, READ_LATE};
use crate::notice;
use crate::screens::*;
use crate::tray::*;
use crate::*;
use serde_json::Value;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

fn ko(error: AppError) -> String {
    error.text(UiLang::Ko)
}

fn fake(mode: &str) -> (Desk, Log) {
    fake_with(mode, |_| {})
}

fn fake_with(mode: &str, edit: impl FnOnce(&mut Value)) -> (Desk, Log) {
    let (app, log) = fake_app(mode, edit);
    (Desk::from(app), log)
}

/// 동의까지 마친 팝업
fn agreed(desk: &Desk) -> HWND {
    let window = desk.settings();
    press(window, card::TEST);
    answer(true);
    pump_until("시험하기", || enabled(window, card::TEST));
    unsafe { DestroyWindow(window) }.unwrap();
    desk.capture()
}

fn cleaned(desk: &Desk) {
    pump_until("뒷정리", || is_clean(&desk.state));
}

fn strings(value: &Value) -> Vec<&str> {
    let all = value.as_array().unwrap().iter();
    all.map(|text| text.as_str().unwrap()).collect()
}

/// 확인 전에는 답변, 모델 목록, 시험하기, 로그인 어느 것도 실행하지 않는다. 확인 창에는 실행할
/// 프로그램과 인수가 그대로 나오고, 동의하면 그것만 실행한다.
#[test]
fn nothing_runs_before_consent_and_then_exactly_what_was_shown_runs() {
    let (desk, log) = fake("pieces");
    unsafe { start_refreshing(desk.controller) };
    let (popup, window) = (desk.capture(), desk.settings());
    let exe = std::env::current_exe().unwrap();
    let exe = exe.to_str().unwrap();
    let folder = log.0.to_str().unwrap();
    let line = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        command_line(exe, &args)
    };
    let shown_lines = [
        line(&[
            "fake-cli",
            "pieces",
            folder,
            "--model",
            "m1",
            "--image",
            "{image_path}",
        ]),
        line(&["fake-cli", "models", folder]),
        line(&["fake-cli", "login", folder]),
        line(&["fake-cli", "status", folder]),
    ];
    let asked = |window: HWND, button: i32| {
        press(window, button);
        let body = notice_text().expect("먼저 물어야 한다");
        for part in ["이 프로그램을 실행합니다", "외부로 전송", "약관과 요금"]
        {
            assert!(body.contains(part), "{part}: {body}");
        }
        let details = shown(notice::open_windows()[0], notice::DETAILS);
        for line in &shown_lines {
            assert!(details.contains(line), "{line}\n{details}");
        }
    };
    for button in [card::LOAD_MODELS, card::TEST, card::LOG_IN] {
        asked(window, button);
        answer(false);
        assert_eq!(shown(window, card::MESSAGE), ko(AppError::NotApproved));
    }
    asked(popup, SUBMIT);
    answer(false);
    settle();
    assert_eq!((log.count(), is_clean(&desk.state)), (0, true));

    write(popup, QUESTION, "첫 질문");
    asked(popup, SUBMIT);
    answer(true);
    pump_until("답변", || enabled(popup, SUBMIT));
    assert_eq!(shown(popup, RESULT), "첫 조각 둘째 조각");
    // 동의한 뒤에는 목록도 스스로 한 번 받는다.
    pump_until("목록", || dropdown(window, card::MODEL_LIST).len() == 2);
    assert_eq!(dropdown(window, card::MODEL_LIST), ["m1", "m2"]);
    let runs = log.runs("pieces");
    assert_eq!(
        (runs.len(), log.runs("models").len(), log.count()),
        (1, 1, 2)
    );

    // 빈 전용 폴더에서 캡처 이미지 하나만 두고 실행한다.
    let run = &runs[0];
    let cwd = PathBuf::from(run["cwd"].as_str().unwrap());
    let image = cwd.join("image.png");
    assert!(cwd.starts_with(desk.state.path_of("run")));
    assert_eq!(run["files"].as_array().unwrap().len(), 1);
    assert_eq!(run["files"][0][0], "image.png");
    let args = strings(&run["args"]);
    let expected = [
        "fake-cli",
        "pieces",
        folder,
        "--model",
        "m1",
        "--image",
        image.to_str().unwrap(),
    ];
    assert_eq!(args, expected);
    let input: Value = serde_json::from_str(run["input"].as_str().unwrap()).unwrap();
    assert_eq!(input["ask"][0], "첫 질문");
    assert!(input["system"].as_str().unwrap().contains("Korean"));
    let png = input["ask"][1].as_str().unwrap();
    assert_eq!(png.len().div_ceil(4) * 3 / 3, png.len().div_ceil(4));
    assert!(png.starts_with("iVBOR"));
    // 목록 명령에는 이미지도 질문도 넘기지 않는다.
    let list = &log.runs("models")[0];
    assert_eq!((&list["input"], &list["files"]), (&json!(""), &json!([])));
    cleaned(&desk);

    // 이어서 질문하면 이전 문답도 표준 입력으로 간다.
    assert!(send(popup, "둘째 질문").ends_with("첫 조각 둘째 조각"));
    let input = log.runs("pieces")[1]["input"].as_str().unwrap().to_string();
    let input: Value = serde_json::from_str(&input).unwrap();
    let asked = input["ask"][0].as_str().unwrap();
    for part in ["첫 질문", "첫 조각 둘째 조각", "둘째 질문"] {
        assert!(asked.contains(part), "{asked}");
    }
    assert_eq!(log.count(), 3);
    desk.quit();
}

/// 질문에 무엇이 있어도 인수는 같고, 질문은 글자 그대로 표준 입력으로만 간다.
#[test]
fn a_question_never_becomes_an_argument() {
    let (desk, log) = fake("pieces");
    let popup = agreed(&desk);
    let before = log.count();
    let nasty = [
        "\" & calc.exe & \"",
        "%PATH% ^& | > out.txt < in.txt",
        "첫 줄\r\n--model 다른 모델\r\n\"셋째\" 줄",
        "{model} {image_path} {system} {prompt} {image_base64}",
        "$(whoami) `id` 'x' \\\" \\\\ ;",
        "--dangerous -x /c",
    ];
    for question in nasty {
        press(popup, NEW_CHAT);
        assert_eq!(send(popup, question), "첫 조각 둘째 조각");
        let runs = log.runs("pieces");
        let run = runs.last().unwrap();
        let input: Value = serde_json::from_str(run["input"].as_str().unwrap()).unwrap();
        let asked = input["ask"][0].as_str().unwrap().replace("\r\n", "\n");
        assert_eq!(asked, question.replace("\r\n", "\n"));
        let args = strings(&run["args"]);
        assert_eq!(args.len(), 7);
        assert_eq!(args[..6], strings(&runs[0]["args"])[..6]);
        assert!(args[6].ends_with("image.png"));
        assert_eq!(run["files"].as_array().unwrap().len(), 1);
    }
    assert_eq!(log.count(), before + nasty.len());
    desk.quit();
}

/// 동의는 파일 내용에 묶인다. 파일이 바뀌면 다시 불러오지 않았어도 이전 동의로 실행하지 않는다.
#[test]
fn a_changed_file_is_asked_about_again() {
    let (desk, log) = fake("pieces");
    let popup = agreed(&desk);
    send(popup, "");
    let count = log.count();
    let changed = |extra: &str| {
        let mut file = command_file("pieces", &log);
        file["args"].as_array_mut().unwrap().push(json!(extra));
        file
    };
    write_file(&desk.state, &changed("--second"));
    press(popup, SUBMIT);
    pump_until("잠금", || locked(popup));
    settle();
    assert_eq!(log.count(), count);
    go_on(popup);
    let details = || shown(notice::open_windows()[0], notice::DETAILS);
    assert!(details().contains("--second"), "{}", details());
    answer(false);
    press(popup, SUBMIT);
    assert!(details().contains("--second"));

    // 묻는 동안 또 바뀌면 그 답으로는 실행하지 않는다.
    write_file(&desk.state, &changed("--third"));
    answer(true);
    settle();
    assert_eq!(log.count(), count);
    if locked(popup) {
        go_on(popup);
    }
    if notice_text().is_none() {
        press(popup, SUBMIT);
    }
    assert!(details().contains("--third"), "{}", details());
    answer(true);
    settle();
    if log.count() == count {
        press(popup, SUBMIT);
    }
    pump_until("답변", || enabled(popup, SUBMIT) && log.count() > count);
    let runs = log.runs("pieces");
    assert_eq!(log.count(), count + 1);
    assert!(strings(&runs.last().unwrap()["args"]).contains(&"--third"));

    // 처음 내용으로 돌아오면 그 내용에 한 동의가 남아 있다.
    write_file(&desk.state, &command_file("pieces", &log));
    let popup = desk.capture();
    assert_eq!(send(popup, ""), "첫 조각 둘째 조각");
    assert_eq!((notice_text(), log.count()), (None, count + 2));
    // 철회하면 다시 묻는다.
    let window = desk.settings();
    press(window, card::REVOKE);
    press(popup, SUBMIT);
    assert!(notice_text().is_some());
    answer(false);
    settle();
    assert_eq!(log.count(), count + 2);
    desk.quit();
}

/// 답을 기다리는 중에 닫기, 연결 바꾸기, 철회, 앱 종료를 하면 손자 프로세스까지 끝나고 이미지가
/// 지워진다.
#[test]
fn timed_every_way_of_stopping_ends_the_whole_process_tree() {
    type Stop = fn(&Desk, HWND);
    let ways: [(&str, Stop); 6] = [
        ("팝업 닫기", |_, popup| {
            unsafe { DestroyWindow(popup) }.unwrap()
        }),
        ("새 대화", |_, popup| press(popup, NEW_CHAT)),
        ("다시 캡처", |desk, _| {
            desk.capture();
        }),
        ("다른 연결", |desk, _| desk.tray(IDM_PROVIDER_BASE + 1)),
        ("철회", |desk, _| press(desk.settings(), card::REVOKE)),
        ("앱 종료", |desk, _| desk.quit()),
    ];
    for (name, stop) in ways {
        let (app, log) = fake_app("hang", |_| {});
        app.write_local(&server_file("http://127.0.0.1:9/v1", MODEL));
        let desk = Desk::from(app);
        let popup = desk.capture();
        press(popup, SUBMIT);
        answer(true);
        pump_until("조각", || shown(popup, RESULT).contains("앞부분"));
        pump_until("손자", || log.runs("sleep").len() == 1);
        assert_eq!((log.alive("hang"), log.alive("sleep")), (1, 1), "{name}");
        assert!(!is_clean(&desk.state));
        let started = Instant::now();
        stop(&desk, popup);
        let blocked = started.elapsed();
        // 앱은 끝날 때 3초까지만 기다린다.
        let limit = started + Duration::from_secs(3);
        while log.alive("hang") + log.alive("sleep") > 0 || !is_clean(&desk.state) {
            assert!(Instant::now() < limit, "{name}");
            std::thread::sleep(Duration::from_millis(5));
        }
        let gone = started.elapsed();
        assert_eq!((log.alive("hang"), log.alive("sleep")), (0, 0), "{name}");
        assert!(is_clean(&desk.state), "{name}");
        println!("관찰 {name}: 창이 {blocked:.0?} 멈춤, 모두 끝날 때까지 {gone:.0?}");
        assert_eq!(log.count(), 2, "{name}");
        if name != "앱 종료" {
            desk.quit();
        }
    }
}

#[test]
fn timed_a_program_that_never_ends_is_stopped_at_its_time_limit() {
    let (desk, log) = fake_with("hang", |file| file["timeout_seconds"] = json!(5));
    let popup = desk.capture();
    press(popup, SUBMIT);
    answer(true);
    let started = Instant::now();
    pump_until("시간 초과", || enabled(popup, SUBMIT));
    let took = started.elapsed();
    let result = shown(popup, RESULT);
    println!("관찰 {took:.1?} {result:?}");
    assert!((Duration::from_secs(4)..Duration::from_secs(9)).contains(&took));
    assert!(result.contains(&ko(ProgramError::TimedOut.into())));
    assert_eq!((log.alive("hang"), log.alive("sleep")), (0, 0));
    cleaned(&desk);
    settle();
    // 실패해도 다시 실행하지 않는다.
    assert_eq!(log.runs("hang").len(), 1);
    desk.quit();
}

/// 프로그램이 알려 준 오류는 짧게 보이되 로그인 정보는 가린다. 한 번만 실행하고 다른 연결로
/// 넘어가지 않으며, 실패한 문답은 대화에 남지 않는다.
#[test]
fn a_failure_is_shown_once_without_secrets_and_never_sent_elsewhere() {
    let server = chat_server("다른 엔진");
    for (mode, expected) in [("refuse", "한도 초과"), ("fail", "실패"), ("cut", "끝까지")]
    {
        let (mut app, log) = fake_app(mode, |_| {});
        app.approve(&url(&server));
        app.write_local(&server_file(&url(&server), MODEL));
        app.settings.auto_save_history = true;
        let desk = Desk::from(app);
        let popup = desk.capture();
        press(popup, SUBMIT);
        answer(true);
        pump_until("끝", || enabled(popup, SUBMIT));
        let result = shown(popup, RESULT);
        println!("관찰 {mode}: {result:?}");
        assert!(result.contains(expected) || mode == "cut", "{result}");
        assert_ne!(result, "앞부분");
        for hidden in [FAKE_KEY, "someone", "synthetic", "\u{1b}"] {
            assert!(!result.contains(hidden), "{result}");
        }
        cleaned(&desk);
        settle();
        assert_eq!((log.count(), log.alive(mode)), (1, 0));
        assert_eq!(server.connections(), 0);
        assert!(!desk.state.history_dir().exists());
        desk.quit();
    }
}

#[test]
fn timed_other_ways_of_answering_are_read_too() {
    // 일반 글은 글자 가운데에서 끊겨 와도 깨지지 않는다.
    let (desk, log) = fake_with("text", |file| file["output"] = json!("text"));
    let popup = desk.capture();
    press(popup, SUBMIT);
    answer(true);
    pump_until("답변", || enabled(popup, SUBMIT));
    let result = shown(popup, RESULT).replace("\r\n", "\n");
    assert_eq!(result, "일반 글로 된 답변\n둘째 줄");
    assert_eq!(log.count(), 1);
    desk.quit();

    // 입력을 읽지 않고 끝나거나, 답한 뒤에도 끝나지 않는 프로그램
    for (mode, expected) in [("early", "바로 끝남"), ("linger", "첫 조각 둘째 조각")] {
        let (desk, log) = fake(mode);
        let popup = desk.capture();
        press(popup, SUBMIT);
        answer(true);
        let started = Instant::now();
        pump_until("답변", || enabled(popup, SUBMIT));
        assert_eq!(shown(popup, RESULT), expected);
        println!("관찰 {mode}: {:.0?}", started.elapsed());
        assert!(started.elapsed() < Duration::from_secs(5));
        cleaned(&desk);
        assert_eq!((log.count(), log.alive(mode)), (1, 0));
        desk.quit();
    }

    // 표준 입력에 일반 글로 넣는 프로그램
    let (desk, log) = fake_with("pieces", |file| {
        file["input"] = json!({ "text": "지시: {system}\n질문: {prompt}" });
    });
    let popup = desk.capture();
    write(popup, QUESTION, "{system} \"그대로\"");
    press(popup, SUBMIT);
    answer(true);
    pump_until("답변", || enabled(popup, SUBMIT));
    let input = log.runs("pieces")[0]["input"].as_str().unwrap().to_string();
    assert!(input.starts_with("지시: "));
    assert!(input.ends_with("질문: {system} \"그대로\"\n"), "{input}");
    desk.quit();
}

/// 출력을 읽는 스레드가 밀려도, 손자 프로세스가 출력을 쥐고 남아도 마지막 출력까지 받는다.
#[test]
fn the_last_output_is_not_lost_when_the_program_ends() {
    for (mode, id) in [("models-late", READ_LATE), ("models-left", "m1")] {
        let (desk, log) = fake_with("pieces", |file| file["models"]["args"][1] = json!(mode));
        let window = desk.settings();
        press(window, card::LOAD_MODELS);
        answer(true);
        pump_until("목록", || enabled(window, card::LOAD_MODELS));
        let message = shown(window, card::MESSAGE);
        let list = dropdown(window, card::MODEL_LIST);
        assert_eq!(list, [id], "{mode}: {message}");
        assert_eq!((log.runs(mode).len(), log.alive("sleep")), (1, 0), "{mode}");
        cleaned(&desk);
        desk.quit();
    }
}

/// 보내기를 잇달아 눌러도 한 번만 실행한다.
#[test]
fn pressing_again_while_waiting_runs_nothing_more() {
    let (desk, log) = fake("pieces");
    let popup = agreed(&desk);
    let before = log.count();
    for _ in 0..5 {
        press(popup, SUBMIT);
    }
    pump_until("답변", || enabled(popup, SUBMIT));
    settle();
    assert_eq!(log.count(), before + 1);
    desk.quit();
}

/// 찾을 수 없거나 `.exe`가 아닌 프로그램은 실행하지 않는다. 셸을 거치는 배치 파일도 마찬가지다.
#[test]
fn only_an_exe_that_exists_is_run() {
    let not_found = ko(ProgramError::NotFound.into());
    for program in [
        "없는-프로그램",
        "batch.cmd",
        "C:\\없음\\x.exe",
        ".\\x.exe",
        "x/y",
    ] {
        let (app, log) = fake_app("pieces", |_| {});
        let mut file = command_file("pieces", &log);
        let batch = app.folder.0.join("batch.cmd");
        let mark = app.folder.0.join("batch-ran");
        fs::write(&batch, format!("echo x > \"{}\"", mark.display())).unwrap();
        file["program"] = match program {
            "batch.cmd" => json!(batch),
            program => json!(program),
        };
        write_file(&app.state, &file);
        let desk = Desk::from(app);
        let (popup, window) = (desk.capture(), desk.settings());
        assert_eq!(shown(window, card::STATUS), not_found, "{program}");
        press(popup, SUBMIT);
        assert_eq!(shown(popup, RESULT), not_found, "{program}");
        for button in [card::LOAD_MODELS, card::TEST, card::LOG_IN] {
            press(window, button);
            assert_eq!(shown(window, card::MESSAGE), not_found, "{program}");
        }
        settle();
        assert_eq!((notice_text(), log.count()), (None, 0));
        assert!(!mark.exists());
        desk.quit();
    }
}

/// 앱이 강제로 끝나 남은 이미지는 다음에 켤 때 지운다.
#[test]
fn an_image_left_by_a_crash_is_removed_at_the_next_start() {
    let (desk, _) = fake("pieces");
    let left = desk.state.path_of("run").join("7");
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("image.png"), "남은 이미지").unwrap();
    let desk = desk.restart();
    assert!(is_clean(&desk.state));
    desk.quit();
}
