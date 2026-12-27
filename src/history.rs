use crate::win_util::{open_in_explorer, to_wide};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

#[derive(Debug, Clone)]
pub struct LocalTimestamp {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

impl LocalTimestamp {
    pub fn now() -> Self {
        let st = unsafe { GetLocalTime() };
        Self {
            year: st.wYear,
            month: st.wMonth,
            day: st.wDay,
            hour: st.wHour,
            minute: st.wMinute,
            second: st.wSecond,
        }
    }

    /// Safe filename stem, e.g. `2026-12-20_15-31-27`.
    pub fn filename_stem(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    pub fn display_string(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    pub fn short_time(&self) -> String {
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }
}

#[derive(Clone)]
pub struct ChatTurn {
    /// Display text for the user's message (`"자동 번역"` or the exact question).
    pub user_display: String,
    /// Actual prompt sent to the model for this turn.
    pub user_prompt: String,
    pub assistant_text: String,
    pub provider_label: String,
    pub timestamp: String,
}

pub fn format_markdown(
    started_at: &str,
    language: &str,
    image_filename: Option<&str>,
    turns: &[ChatTurn],
) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Whathis 대화 기록 ({started_at})\n\n"));
    out.push_str(&format!("- **언어**: {language}\n"));
    if let Some(first) = turns.first() {
        out.push_str(&format!("- **시작 엔진**: {}\n", first.provider_label));
    }
    out.push('\n');

    if let Some(img_name) = image_filename {
        out.push_str(&format!("![캡처 이미지](./{img_name})\n\n"));
    }

    out.push_str("---\n\n");
    for (idx, turn) in turns.iter().enumerate() {
        out.push_str(&format!(
            "### {} · {} ({})\n\n",
            idx + 1,
            turn.user_display,
            turn.timestamp
        ));
        out.push_str(&format!("> 엔진: `{}`\n\n", turn.provider_label));
        out.push_str(turn.assistant_text.trim());
        out.push_str("\n\n");
    }

    out
}

/// 대화 하나가 저장된 파일들. 대화를 새로 시작하면 함께 비운다.
#[derive(Default)]
pub struct SavedFiles {
    /// 자동 저장이 갱신하는 파일
    pub auto: Option<PathBuf>,
    /// 경로와 마지막으로 쓴 내용
    written: Vec<(PathBuf, String)>,
}

/// Markdown과 PNG를 같은 이름의 쌍으로 저장하고 실제로 쓴 Markdown 경로를 돌려준다.
/// 이 대화가 전에 쓴 파일만 갱신한다. 그 밖의 파일이 있으면 덮지 않고 새 이름을 쓴다.
pub fn save_conversation(
    files: &mut SavedFiles,
    wanted: &Path,
    image_png: Option<&[u8]>,
    started_at: &str,
    language: &str,
    turns: &[ChatTurn],
) -> io::Result<PathBuf> {
    let markdown = |path: &Path| {
        let image = path.with_extension("png");
        let image = image.file_name().map(|name| name.to_string_lossy());
        let image = image.as_deref().filter(|_| image_png.is_some());
        format_markdown(started_at, language, image, turns)
    };
    if let Some((path, last)) = files.written.iter_mut().find(|(path, _)| path == wanted) {
        // 그새 사용자가 고치거나 옮긴 파일은 이 대화의 것으로 보지 않는다. 그림도 짝이 맞아야 한다.
        let image_kept = image_png.is_none_or(|png| {
            fs::read(path.with_extension("png")).is_ok_and(|now| now == png)
        });
        if image_kept && fs::read_to_string(&*path).is_ok_and(|now| now == *last) {
            let text = markdown(path);
            overwrite(path, &text)?;
            *last = text;
            return Ok(path.clone());
        }
    }
    if let Some(folder) = wanted.parent() {
        fs::create_dir_all(folder)?;
    }
    let (path, created) = create_pair(wanted, image_png.is_some())?;
    let text = markdown(&path);
    let contents = [text.as_bytes(), image_png.unwrap_or_default()];
    let written = created
        .iter()
        .zip(contents)
        .try_for_each(|((_, file), bytes)| (&*file).write_all(bytes));
    if let Err(e) = written {
        for (path, file) in created {
            drop(file);
            let _ = fs::remove_file(path);
        }
        return Err(e);
    }
    files.written.push((path.clone(), text));
    Ok(path)
}

/// 두 이름이 모두 비어 있을 때까지 번호를 올려 가며 함께 만든다.
fn create_pair(wanted: &Path, with_image: bool) -> io::Result<(PathBuf, Vec<(PathBuf, File)>)> {
    let is_png = |e: &std::ffi::OsStr| e.eq_ignore_ascii_case("png");
    let mut wanted = wanted.to_path_buf();
    if wanted.extension().is_some_and(is_png) {
        // PNG와 이름이 겹치지 않게 한다.
        wanted.as_mut_os_string().push(".md");
    }
    let stem = wanted.file_stem().unwrap_or_default().to_os_string();
    let extension = wanted.extension().map(|e| e.to_os_string());
    for n in 1..1000 {
        let mut path = wanted.clone();
        if n > 1 {
            let mut name = stem.clone();
            name.push(format!("-{n}"));
            path.set_file_name(name);
            // 이름에 점이 있어도 확장자를 덧붙이기만 한다.
            if let Some(extension) = &extension {
                path.as_mut_os_string().push(".");
                path.as_mut_os_string().push(extension);
            }
        }
        let mut created: Vec<(PathBuf, File)> = Vec::new();
        let image = with_image.then(|| path.with_extension("png"));
        let taken = [Some(path.clone()), image]
            .into_iter()
            .flatten()
            .find_map(|path| match File::create_new(&path) {
                Ok(file) => {
                    created.push((path, file));
                    None
                }
                Err(e) => Some(e),
            });
        let Some(error) = taken else {
            return Ok((path, created));
        };
        for (path, file) in created {
            drop(file);
            let _ = fs::remove_file(path);
        }
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// 새 내용을 다 쓴 뒤에 바꾼다. 실패하면 이전에 저장한 내용이 남는다.
fn overwrite(path: &Path, text: &str) -> io::Result<()> {
    let mut temp = path.to_path_buf();
    temp.as_mut_os_string().push(".whathis-tmp");
    let mut file = File::create_new(&temp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 기록 폴더를 없으면 만들고 탐색기로 연다.
pub fn open_history_folder(dir: &Path) -> bool {
    let _ = fs::create_dir_all(dir);
    open_in_explorer(dir)
}

// 시험에서는 저장 창을 띄우지 않고 고른 경로만 정한다.
#[cfg(test)]
thread_local! {
    pub static TEST_CHOICE: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Opens the native Windows Save File dialog pre-populated with `default_stem.md`
/// inside `default_dir` so the user can edit the filename before saving.
pub fn show_save_markdown_dialog(
    owner: HWND,
    default_dir: &Path,
    default_stem: &str,
    lang: crate::i18n::UiLang,
) -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = TEST_CHOICE.take() {
        return Some(path);
    }
    let s = crate::i18n::ui_strings(lang);
    let _ = fs::create_dir_all(default_dir);

    let mut file_buf = vec![0u16; 1024];
    let default_name = format!("{default_stem}.md");
    for (i, ch) in default_name.encode_utf16().take(file_buf.len() - 1).enumerate() {
        file_buf[i] = ch;
    }

    let initial_dir_w = to_wide(&default_dir.to_string_lossy());
    // 평문으로 남는다는 안내를 저장 위치를 고르는 창에 함께 보인다.
    let title_w = to_wide(&format!("{} · {}", s.save_dialog_title, s.save_note));
    let def_ext_w = to_wide("md");
    let filter_str = format!("{}\0*.md\0{}\0*.*\0\0", s.save_filter_md, s.save_filter_all);
    let mut filter_w: Vec<u16> = filter_str.encode_utf16().collect();

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter_w.as_mut_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrInitialDir: PCWSTR(initial_dir_w.as_ptr()),
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        // 이미 있는 파일은 덮지 않고 새 이름을 쓰므로 덮어쓸지 묻지 않는다.
        Flags: OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        lpstrDefExt: PCWSTR(def_ext_w.as_ptr()),
        ..Default::default()
    };

    let ok = unsafe { GetSaveFileNameW(&mut ofn).as_bool() };
    if !ok {
        return None;
    }
    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let chosen = String::from_utf16_lossy(&file_buf[..end]);
    if chosen.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(chosen))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamp_and_markdown_cleanly() {
        let ts = LocalTimestamp {
            year: 2026,
            month: 12,
            day: 20,
            hour: 15,
            minute: 31,
            second: 7,
        };
        assert_eq!(ts.filename_stem(), "2026-12-20_15-31-07");
        assert_eq!(ts.display_string(), "2026-12-20 15:31:07");

        let turns = vec![
            ChatTurn {
                user_display: "자동 번역".to_string(),
                user_prompt: "Translate...".to_string(),
                assistant_text: "얼마나 걸리나요?".to_string(),
                provider_label: "OpenAI 호환 (모델-가)".to_string(),
                timestamp: "15:31:07".to_string(),
            },
            ChatTurn {
                user_display: "이 표현을 더 정중하게 바꾸면?".to_string(),
                user_prompt: "이 표현을 더 정중하게 바꾸면?".to_string(),
                assistant_text: "얼마나 소요될까요?".to_string(),
                provider_label: "OpenAI 호환 (모델-나)".to_string(),
                timestamp: "15:31:20".to_string(),
            },
        ];
        let md = format_markdown(
            "2026-12-20 15:31:07",
            "한국어",
            Some("2026-12-20_15-31-07.png"),
            &turns,
        );
        assert!(md.contains("![캡처 이미지](./2026-12-20_15-31-07.png)"));
        assert!(md.contains("얼마나 걸리나요?"));
        assert!(md.contains("얼마나 소요될까요?"));
        assert!(md.contains("모델-나"));
    }
}
