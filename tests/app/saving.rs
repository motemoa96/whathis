//! 팝업의 대화와 저장

use crate::connection_ui as card;
use crate::desk::*;
use crate::history::{save_conversation, ChatTurn, SavedFiles, TEST_CHOICE};
use crate::i18n::ui_strings;
use crate::screens::*;
use crate::server::{chunk, end_chunks, stream_head, Server};
use crate::win_util::{COPIED, WM_APP_LANGUAGE_CHANGED};
use crate::*;
use std::path::Path;
use std::sync::Mutex;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;

const COPY: i32 = 3010;
const RECAPTURE: i32 = 3011;
const AUTO_SAVE: i32 = 4014;

/// 폴더에 있는 파일 이름과 내용
fn files(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let read = |entry: std::io::Result<fs::DirEntry>| {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        (name, fs::read(entry.path()).unwrap())
    };
    let mut files: Vec<_> = entries.map(read).collect();
    files.sort();
    files
}

fn sent_turns(server: &Server) -> usize {
    let last = server.requests().pop().unwrap();
    let body: serde_json::Value = serde_json::from_slice(&last.body).unwrap();
    body["messages"].as_array().unwrap().len()
}

fn save_to(popup: HWND, path: &Path) -> String {
    TEST_CHOICE.set(Some(path.to_path_buf()));
    press(popup, POPUP_SAVE);
    TEST_CHOICE.take();
    shown(popup, STATUS)
}

/// 번역, 이어 묻기, 복사, 새 대화, 재캡처. 자동 저장이 꺼져 있으면 파일이 하나도 생기지 않는다.
#[test]
fn a_conversation_leaves_no_files_unless_it_is_saved() {
    let server = chat_server("답변");
    let desk = Desk::ready(&url(&server));
    let popup = desk.capture();
    let target = |n: usize| {
        let to = format!("{}/v1", url(&server));
        format!("보낼 곳 {to} · {MODEL} · 이 이미지와 이전 문답 {n}개를 보냅니다")
    };
    assert_eq!(shown(popup, TARGET), target(0));
    press(popup, POPUP_SAVE);
    assert_eq!(shown(popup, STATUS), "저장할 대화가 없습니다");
    assert_eq!(send(popup, ""), "답변");
    // 질문 없는 번역은 이전 문답 없이 가고, 질문을 적으면 함께 간다. 안내도 적는 대로 바뀐다.
    assert_eq!((sent_turns(&server), shown(popup, TARGET)), (2, target(0)));
    write(popup, QUESTION, "이어서");
    assert_eq!(shown(popup, TARGET), target(1));
    write(popup, QUESTION, "  ");
    assert_eq!(shown(popup, TARGET), target(0));
    send(popup, "이어서");
    assert_eq!((sent_turns(&server), shown(popup, TARGET)), (4, target(0)));
    send(popup, "");
    assert_eq!(sent_turns(&server), 2);
    write(popup, QUESTION, "또");
    assert_eq!(shown(popup, TARGET), target(3));
    write(popup, QUESTION, "");
    press(popup, COPY);
    assert_eq!(COPIED.take(), ["답변"]);

    // 새 대화는 같은 그림으로 처음부터 묻는다.
    press(popup, NEW_CHAT);
    assert_eq!(shown(popup, TARGET), target(0));
    assert_eq!(shown(popup, RESULT), ui_strings(UiLang::Ko).popup_idle_hint);
    assert_eq!(send(popup, "새 질문"), "답변");
    assert_eq!(sent_turns(&server), 2);

    press(popup, RECAPTURE);
    pump();
    assert!(!alive(popup));
    let overlay = windows_of("WhathisOverlayWindowClass");
    assert_eq!(overlay.len(), 1);
    unsafe { DestroyWindow(overlay[0]) }.unwrap();
    pump();
    let popup = desk.capture();
    assert_eq!(send(popup, ""), "답변");
    assert_eq!(sent_turns(&server), 2);
    assert!(!desk.state.history_dir().exists());
    // 잠금 파일은 열려 있어 읽지 못하므로 이름만 본다.
    let entries = fs::read_dir(desk.state.path_of("")).unwrap();
    let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["connections", "instance.lock", "settings.json"]);
    desk.quit();
}

/// 저장한 그림은 보낸 그림과 같고, 대화 파일은 그 그림을 가리킨다.
#[test]
fn a_saved_conversation_is_a_matching_pair() {
    let server = chat_server("답변");
    let desk = Desk::ready(&url(&server));
    let popup = desk.capture();
    send(popup, "질문 하나");
    let folder = desk.folder.0.join("고른 곳");
    fs::create_dir(&folder).unwrap();
    assert_eq!(save_to(popup, &folder.join("대화.md")), "저장됨: 대화.md");
    let saved = files(&folder);
    assert_eq!([&*saved[0].0, &*saved[1].0], ["대화.md", "대화.png"]);
    let text = String::from_utf8(saved[0].1.clone()).unwrap();
    assert!(text.contains("질문 하나") && text.contains("답변"));
    assert!(text.contains("대화.png"));
    let info = png::Decoder::new(&*saved[1].1).read_info().unwrap();
    assert_eq!((info.info().width, info.info().height), (40, 20));

    // 같은 이름으로 다시 저장하면 이 대화가 쓴 파일을 갱신한다.
    send(popup, "질문 둘");
    assert_eq!(save_to(popup, &folder.join("대화.md")), "저장됨: 대화.md");
    assert_eq!(files(&folder).len(), 2);
    assert!(fs::read_to_string(folder.join("대화.md"))
        .unwrap()
        .contains("질문 둘"));

    // 다른 대화나 사용자가 고친 파일은 덮지 않는다.
    fs::write(folder.join("대화.md"), "내가 고침").unwrap();
    assert_eq!(save_to(popup, &folder.join("대화.md")), "저장됨: 대화-2.md");
    press(popup, NEW_CHAT);
    send(popup, "");
    fs::write(folder.join("그림.png"), "다른 그림").unwrap();
    assert_eq!(save_to(popup, &folder.join("그림.md")), "저장됨: 그림-2.md");
    assert_eq!(
        fs::read(folder.join("대화.md")).unwrap(),
        "내가 고침".as_bytes()
    );
    assert_eq!(
        fs::read(folder.join("그림.png")).unwrap(),
        "다른 그림".as_bytes()
    );
    assert_eq!(files(&folder).len(), 7);

    // 쓸 수 없는 곳이면 알린다.
    let blocked = folder.join("그림.png").join("안.md");
    let expected = ui_strings(UiLang::Ko).err_history;
    assert_eq!(save_to(popup, &blocked), expected);
    desk.quit();
}

/// 잠긴 팝업에서도 저장되고, 기록에는 지금 연결이 아니라 답을 한 연결의 이름이 남는다.
#[test]
fn a_locked_popup_saves_under_the_name_that_answered() {
    let server = chat_server("답변");
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    apply(window, &url(&server), "답한-모델");
    let popup = desk.capture();
    send(popup, "질문 하나");
    apply(window, &url(&server), "바꾼-모델");
    pump_until("잠금 안내", || locked(popup));
    assert!(shown(popup, LOCK_TARGET).contains("바꾼-모델"));
    let folder = desk.folder.0.join("고른 곳");
    fs::create_dir(&folder).unwrap();
    assert_eq!(save_to(popup, &folder.join("대화.md")), "저장됨: 대화.md");
    let text = fs::read_to_string(folder.join("대화.md")).unwrap();
    println!(
        "관찰 저장한 기록의 연결 이름: {:?}",
        text.lines()
            .filter(|l| l.contains("엔진"))
            .collect::<Vec<_>>()
    );
    assert!(text.contains("질문 하나") && text.contains("답변"));
    assert!(text.contains("답한-모델") && !text.contains("바꾼-모델"));
    assert!(locked(popup) && !enabled(popup, SUBMIT));
    assert_eq!(server.requests().len(), 1);
    desk.quit();
}

/// 자동 저장은 완료된 답만, 대화마다 한 쌍으로 남긴다. 늦은 조각은 새 창과 기록에 없다.
#[test]
fn auto_save_keeps_one_pair_per_conversation() {
    // 창을 떠난 뒤에 늦은 조각을 보낸다.
    let hold = Arc::new(Mutex::new(()));
    let wait = hold.clone();
    let server = Server::start(move |request, stream| {
        let late = String::from_utf8_lossy(&request.body).contains("느린");
        stream_head(stream);
        chunk(stream, &text("앞"));
        if late {
            drop(wait.lock());
            chunk(stream, &text("늦은 조각"));
        }
        chunk(stream, &format!("{}{DONE}", finish("stop")));
        end_chunks(stream);
    });
    let desk = Desk::ready(&url(&server));
    let window = desk.settings();
    press(window, AUTO_SAVE);
    press(window, SAVE);
    assert!(desk.saved().auto_save_history);
    let history = desk.state.history_dir();
    let popup = desk.capture();
    send(popup, "하나");
    send(popup, "둘");
    assert_eq!(files(&history).len(), 2);
    press(popup, NEW_CHAT);
    send(popup, "셋");
    let kept = files(&history);
    assert_eq!(kept.len(), 4);

    // 답을 기다리는 동안 새 대화, 재캡처, 창 닫기
    for leave in [NEW_CHAT, RECAPTURE, 3001] {
        let popup = desk.capture();
        write(popup, QUESTION, "느린 질문");
        let held = hold.lock().unwrap();
        press(popup, SUBMIT);
        pump_until("조각", || shown(popup, RESULT) == "앞");
        press(popup, leave);
        pump();
        for overlay in windows_of("WhathisOverlayWindowClass") {
            let _ = unsafe { DestroyWindow(overlay) };
        }
        let popup = if leave == NEW_CHAT {
            popup
        } else {
            desk.capture()
        };
        drop(held);
        std::thread::sleep(Duration::from_millis(500));
        settle();
        assert_eq!(shown(popup, RESULT), ui_strings(UiLang::Ko).popup_idle_hint);
        assert_eq!(files(&history), kept);
    }
    desk.quit();
}

#[test]
fn a_file_that_appears_first_is_never_replaced() {
    let folder = App::fresh().folder;
    let wanted = folder.0.join("v1.2.md");
    let turn = |text: &str| ChatTurn {
        user_prompt: "질문".into(),
        user_display: "질문".into(),
        assistant_text: text.into(),
        provider_label: "연결".into(),
        timestamp: "시각".into(),
    };
    let save = |files: &mut SavedFiles, wanted: &Path, text: &str| {
        let turns = [turn(text)];
        save_conversation(files, wanted, Some(b"png"), "시작", "한국어", &turns).unwrap()
    };
    let (mut one, mut two) = (SavedFiles::default(), SavedFiles::default());
    assert_eq!(save(&mut one, &wanted, "첫째"), wanted);
    assert_eq!(save(&mut two, &wanted, "둘째"), folder.0.join("v1.2-2.md"));
    assert_eq!(save(&mut one, &wanted, "첫째 이어서"), wanted);
    assert!(fs::read_to_string(&wanted).unwrap().contains("첫째 이어서"));
    // 그림 이름으로 고르면 대화 파일에 확장자를 덧붙인다.
    let odd = save(&mut one, &folder.0.join("a.png"), "셋째");
    assert!(odd.to_string_lossy().ends_with(".md"), "{odd:?}");
    assert!(odd.with_extension("png").exists());
}

fn get_title(window: HWND) -> String {
    crate::win_util::get_window_text(window)
}

/// 언어를 바꾸면 열린 창이 모두 바뀌고 다음에도 그 언어로 뜬다.
#[test]
fn a_language_change_reaches_every_open_window() {
    let desk = Desk::ready("http://127.0.0.1:9");
    let (popup, window) = (desk.capture(), desk.settings());
    for (index, lang) in [UiLang::Ko, UiLang::En, UiLang::Ja, UiLang::Zh]
        .into_iter()
        .enumerate()
    {
        desk.send(WM_APP_LANGUAGE_CHANGED, index);
        let s = ui_strings(lang);
        assert_eq!(shown(popup, NEW_CHAT), s.btn_new_chat);
        assert_eq!(shown(window, card::APPLY), s.btn_apply_address);
        assert_eq!(get_title(window), s.settings_title);
        assert!(desk
            .menu()
            .iter()
            .any(|line| line.label == s.tray_open_history));
        assert_eq!(UiLang::from_setting(&desk.saved().target_language), lang);
    }
    desk.quit();
}
