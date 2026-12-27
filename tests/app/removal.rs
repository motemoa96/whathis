//! 지우거나 정리하다 실패했을 때: 안내가 실제로 남은 것과 맞고, 같은 단추를 다시 누르면 끝난다.

use crate::connection_ui as card;
use crate::desk::*;
use crate::fake_cli::*;
use crate::first_run::hold;
use crate::foundation::secrets::SecretStore;
use crate::foundation::state::CREDENTIALS_FILE;
use crate::i18n::ui_strings;
use crate::screens::*;
use crate::tray::IDM_RELOAD;
use crate::*;
use serde_json::Value;
use windows::Win32::Foundation::HWND;

const SECOND: &str = "server";
const SETTINGS: &str = "settings.json";
const MODELS: &str = "models.json";

/// 다른 프로그램이 읽고만 있다. 앱도 읽을 수는 있지만 바꾸거나 옮기거나 지우지 못한다.
pub fn hold_readable(state: &StateDir, name: &str) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let mut options = fs::OpenOptions::new();
    let path = state.path_of(name);
    options.read(true).share_mode(1).open(path).unwrap()
}

pub fn save_key(window: HWND, key: &str) {
    write(window, card::KEY, key);
    press(window, card::SAVE_KEY);
    assert_eq!(shown(window, card::KEY_STATE), "● 저장된 키 사용 중");
}

fn select(window: HWND, name: &str) {
    let names = dropdown(window, card::PROVIDER);
    let at = names.iter().position(|item| item.contains(name)).unwrap();
    choose(window, card::PROVIDER, at);
}

/// [삭제]를 누르고 확인한 뒤의 안내
pub fn remove(window: HWND) -> String {
    press(window, card::REMOVE);
    answer(true);
    settle();
    shown(window, card::MESSAGE)
}

fn stored_keys(state: &StateDir) -> usize {
    let vault = SecretStore::new(state).load().unwrap();
    let vault = serde_json::to_value(vault).unwrap();
    vault["compat_keys"].as_array().unwrap().len()
}

fn has_list(state: &StateDir, id: &str) -> bool {
    let all = fs::read(state.path_of(MODELS)).unwrap_or(b"{}".to_vec());
    let all: Value = serde_json::from_slice(&all).unwrap();
    // 삭제가 멈춘 연결에는 오늘 다시 받지 않는다는 표시만 남는다.
    let known = all.get(id);
    known.is_some_and(|known| known["ids"] != json!([]) || known["source"] != "")
}

/// 디스크에 남은 것: 키 원문, 설정의 키 참조, 모델 목록, 연결 파일
fn left(desk: &Desk) -> [bool; 4] {
    [
        stored_keys(&desk.state) > 0,
        desk.saved().key_refs.contains_key(LOCAL),
        has_list(&desk.state, LOCAL),
        desk.state.path_of(LOCAL_FILE).exists(),
    ]
}

/// 키 파일이 망가졌으면 키가 있는 연결의 삭제는 아무것도 바꾸지 않고 멈춘다. 모든 키를 비우는 복구는
/// 영향과 파일 이름을 보고 확인한 뒤에만 하고, 키가 없는 연결은 그대로 지울 수 있다.
#[test]
fn a_broken_key_file_stops_a_removal_and_is_reset_only_after_a_warning() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    for name in ["둘째", "키 없음"] {
        press(window, card::ADD_SERVER);
        write(window, card::NAME, name);
        apply(window, &url(&server), MODEL);
        if name == "둘째" {
            save_key(window, "sk-synthetic-second-key");
        }
    }
    let refs = desk.saved().key_refs;
    assert_eq!(refs.len(), 2);
    let path = desk.state.path_of(CREDENTIALS_FILE);
    let kept = desk.state.path_of("credentials.bin.whathis-kept");
    fs::write(&path, "깨진 파일").unwrap();
    let untouched = || {
        let same = desk.saved().key_refs == refs && !kept.exists();
        same && fs::read(&path).is_ok_and(|now| now == "깨진 파일".as_bytes())
    };

    select(window, "키 없음");
    assert_eq!(remove(window), ui_strings(UiLang::Ko).removed);
    assert!(untouched());

    select(window, NAME);
    let message = remove(window);
    let seen = (untouched(), desk.state.path_of(LOCAL_FILE).exists());
    println!("관찰 삭제: 그대로인지 {seen:?}, 안내 {message:?}");
    assert_eq!(seen, (true, true));
    for part in ["지우지 않았습니다", "[키 지우기]", "[삭제]"] {
        assert!(message.contains(part), "{message}");
    }

    // 먼저 할 일인 [키 지우기]는 바꾸기 전에 영향과 이름을 보인다.
    for agreed in [false, true] {
        press(window, card::DELETE_KEY);
        let body = notice_text().expect("바꾸기 전에 물어야 한다");
        for part in ["credentials.bin.whathis-kept", "모든 연결", "키를 다시"] {
            assert!(body.contains(part), "{body}");
        }
        assert!(untouched());
        answer(agreed);
        assert_eq!(untouched(), !agreed);
    }
    assert!(desk.saved().key_refs.is_empty() && !path.exists());
    assert_eq!(fs::read(&kept).unwrap(), "깨진 파일".as_bytes());
    let message = shown(window, card::MESSAGE);
    assert!(
        message.contains("credentials.bin.whathis-kept"),
        "{message}"
    );
    assert_eq!(remove(window), ui_strings(UiLang::Ko).removed);
    assert_eq!(dropdown(window, card::PROVIDER).len(), 1);
    desk.quit();
}

/// 지우는 단계마다 파일이 사용 중이어서 멈춘다. 디스크에 남은 것이 안내와 맞고, 그대로 앱이 꺼졌다 켜져도
/// [삭제]를 다시 누르면 끝까지 지운다.
#[test]
fn a_removal_that_stops_halfway_says_what_is_left_and_can_be_finished() {
    const ALL: [bool; 4] = [true; 4];
    const NO_KEY: [bool; 4] = [false, false, true, true];
    const FILE_ONLY: [bool; 4] = [false, false, false, true];
    const NONE: [bool; 4] = [false; 4];
    let nothing = "연결을 지우지 않았습니다";
    // (키가 있는지, 사용 중인 파일, 읽을 수는 있는지, 남은 것, 안내)
    let cases = [
        (true, CREDENTIALS_FILE, true, ALL, nothing),
        (true, CREDENTIALS_FILE, false, ALL, nothing),
        (
            true,
            SETTINGS,
            true,
            [false, true, true, true],
            "키는 지웠지만 설정을",
        ),
        (
            true,
            SETTINGS,
            false,
            [false, true, true, true],
            "키는 지웠지만 설정을",
        ),
        (true, MODELS, true, NO_KEY, "키는 지웠지만 모델 목록을"),
        (true, MODELS, false, NO_KEY, "키는 지웠지만 모델 목록을"),
        (
            true,
            LOCAL_FILE,
            true,
            FILE_ONLY,
            "키와 모델 목록은 지웠지만",
        ),
        (true, LOCAL_FILE, false, ALL, nothing),
        (false, SETTINGS, true, NONE, "연결은 지웠지만"),
        (false, SETTINGS, false, NONE, "연결은 지웠지만"),
        (false, MODELS, true, NO_KEY, "모델 목록을 지우지 못해"),
        (false, MODELS, false, NO_KEY, "모델 목록을 지우지 못해"),
        (false, LOCAL_FILE, true, FILE_ONLY, "모델 목록은 지웠지만"),
        (false, LOCAL_FILE, false, NO_KEY, nothing),
    ];
    let server = chat_server("답");
    let mut wrong = Vec::new();
    for (key, name, readable, expected, said) in cases {
        for restarted in [false, true] {
            let desk = Desk::ready(&url(&server));
            let window = desk.settings();
            press(window, card::ADD_SERVER);
            select(window, NAME);
            if key {
                save_key(window, FAKE_KEY);
            }
            press(window, card::LOAD_MODELS);
            pump_until("목록", || enabled(window, card::LOAD_MODELS));
            settle();
            assert_eq!(left(&desk), [key, key, true, true]);

            let held = match readable {
                true => hold_readable(&desk.state, name),
                false => hold(&desk, name),
            };
            let message = remove(window);
            drop(held);
            let now = left(&desk);
            let fits = now == expected && message.contains(said) && message.contains("[삭제]");
            println!("관찰 키 {key} {name} 읽기 {readable}: 남은 것 {now:?} {message:?}");

            let desk = if restarted { desk.restart() } else { desk };
            let window = desk.settings();
            let last = match enabled(window, card::REMOVE) {
                true => remove(window),
                false => "[삭제]를 누를 수 없음".into(),
            };
            let settings = desk.saved();
            let finished = left(&desk) == NONE
                && last == ui_strings(UiLang::Ko).removed
                && settings.connection.as_deref() == Some(SECOND);
            println!("  다시 켬 {restarted}: 남은 것 {:?} {last:?}", left(&desk));
            if !(fits && finished) {
                wrong.push((key, name, readable, restarted, fits, finished));
            }
            desk.quit();
        }
    }
    assert!(wrong.is_empty(), "{}개 {wrong:#?}", wrong.len());
}

/// 모델 칸에 키가 든 연결은 키를 먼저 지우면 그 글을 알아볼 수 없게 된다. 아무것도 지우지 않고 먼저 할 일을
/// 알린다.
#[test]
fn a_connection_whose_model_holds_the_key_is_removed_after_the_model_is_fixed() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    desk.edit_local(&url(&server), &format!("vision-{FAKE_KEY}"));
    desk.tray(IDM_RELOAD);
    let message = remove(window);
    println!("관찰 {message:?}, 남은 것 {:?}", left(&desk));
    assert_eq!(left(&desk), [true, true, false, true]);
    let order = "모델 ID를 바꾸고 [적용]을 누른 뒤 [삭제]를 다시 누르세요";
    assert!(message.contains(order), "{message}");
    apply(window, &url(&server), MODEL);
    assert_eq!(remove(window), ui_strings(UiLang::Ko).removed);
    assert_eq!(left(&desk), [false; 4]);
    desk.quit();
}

/// [키 지우기]와 [키 저장]도 남은 것을 그대로 알린다.
#[test]
fn a_key_change_that_leaves_something_behind_says_so() {
    let server = chat_server("답");
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    save_key(window, FAKE_KEY);
    let load = || {
        press(window, card::LOAD_MODELS);
        pump_until("목록", || enabled(window, card::LOAD_MODELS));
        settle();
        shown(window, card::MESSAGE)
    };
    load();
    let held = hold_readable(&desk.state, SETTINGS);
    press(window, card::DELETE_KEY);
    drop(held);
    assert_eq!(stored_keys(&desk.state), 0);
    let message = shown(window, card::MESSAGE);
    println!("관찰 설정 사용 중: {message:?}");
    assert!(message.contains("키는 지웠지만"), "{message}");
    assert!(message.contains("[키 지우기]"), "{message}");
    press(window, card::DELETE_KEY);
    assert!(desk.saved().key_refs.is_empty());

    load();
    for button in [card::SAVE_KEY, card::DELETE_KEY] {
        write(window, card::KEY, FAKE_KEY);
        let held = hold_readable(&desk.state, MODELS);
        press(window, button);
        drop(held);
        let message = shown(window, card::MESSAGE);
        println!("관찰 목록 사용 중: {message:?}");
        assert!(has_list(&desk.state, LOCAL));
        assert!(
            message.contains("모델 목록은 지우지 못했습니다"),
            "{message}"
        );
        assert_eq!(desk.saved().key_refs.is_empty(), button == card::DELETE_KEY);
        write(window, card::KEY, "");
    }

    // 받은 목록을 저장하지 못한 것도 알린다.
    let held = hold_readable(&desk.state, MODELS);
    let message = load();
    drop(held);
    println!("관찰 받은 목록을 저장 못 함: {message:?}");
    assert!(message.contains("저장하지 못"), "{message}");
    assert_eq!(dropdown(window, card::MODEL_LIST).len(), 2);
    assert_eq!(
        load(),
        ui_strings(UiLang::Ko).models_loaded.replace("{n}", "2")
    );
    desk.quit();
}

/// 출력이 한도를 넘어 잘린 답은 완료로 다루지 않는다. 화면에만 미완료로 남고 저장하거나 다음 질문에 넣지
/// 않으며, 프로그램과 그림도 정리한다. 표준 오류는 아무리 길어도 답에 영향이 없다.
#[test]
fn an_answer_cut_at_the_output_limit_is_not_a_finished_answer() {
    let (mut app, log) = fake_app("flood", |file| {
        file["output"] = json!({ "piece": file["output"]["piece"] });
    });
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
    let seen = (log.alive("flood"), saved);
    println!("관찰 {result:?}, (살아 있는 프로그램, 자동 저장) {seen:?}");
    assert!(result.contains("앞부분"), "{result}");
    let unfinished = ui_strings(UiLang::Ko).popup_incomplete;
    let too_large = foundation::http::TransportError::TooLarge.text(UiLang::Ko);
    assert!(
        result.contains(unfinished) && result.contains(&too_large),
        "{result}"
    );
    assert_eq!(seen, (0, false));

    send(popup, "둘째 질문");
    let input = log.runs("flood")[1]["input"].as_str().unwrap().to_string();
    let input: Value = serde_json::from_str(&input).unwrap();
    assert_eq!(input["ask"][0], "둘째 질문");
    assert_eq!(log.count(), 2);
    desk.quit();

    let (app, _log) = fake_app("flood-errors", |_| {});
    let desk = Desk::from(app);
    let popup = desk.capture();
    press(popup, SUBMIT);
    answer(true);
    pump_until("끝", || enabled(popup, SUBMIT));
    assert_eq!(shown(popup, RESULT), "답");
    desk.quit();
}

/// 켤 때 다른 프로그램이 쓰고 있어 남은 그림은 다음 명령을 실행할 때 지운다. 남은 폴더가 있어도 명령은
/// 실행된다.
#[test]
fn an_image_in_use_at_startup_is_removed_when_a_command_runs() {
    let (app, log) = fake_app("pieces", |_| {});
    let desk = Desk::from(app);
    let run = desk.state.path_of("run");
    for n in 1..=60 {
        let folder = run.join(n.to_string());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("image.png"), "남은 그림").unwrap();
    }
    let held: Vec<_> = (1..=30)
        .map(|n| hold_readable(&desk.state, &format!("run\\{n}\\image.png")))
        .collect();
    let desk = desk.restart();
    let count = || fs::read_dir(&run).map_or(0, |all| all.count());
    println!("관찰 켠 뒤 남은 폴더 {}", count());
    assert_eq!(count(), 30, "쓰고 있지 않은 것은 켤 때 지운다");

    let popup = desk.capture();
    press(popup, SUBMIT);
    answer(true);
    pump_until("끝", || enabled(popup, SUBMIT));
    let result = shown(popup, RESULT);
    pump_until("뒷정리", || count() <= 30);
    settle();
    println!("관찰 쓰는 동안: {result:?}, 남은 폴더 {}", count());
    assert_eq!((result.as_str(), count()), ("첫 조각 둘째 조각", 30));
    drop(held);
    assert!(send(popup, "").ends_with("첫 조각 둘째 조각"));
    pump_until("뒷정리", || count() == 0);
    settle();
    assert_eq!(count(), 0);
    assert_eq!(log.runs("pieces").len(), 2);
    desk.quit();
}
