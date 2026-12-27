//! `src/foundation`의 시험: 설정 저장, 키 보호, 통신.
//! 임시 폴더와 루프백 가짜 서버만 쓴다. 실제 %LOCALAPPDATA%\whathis는 열지 않는다.

#[allow(dead_code)]
#[path = "../../src/config.rs"]
mod config;
#[allow(dead_code)]
#[path = "../../src/foundation/mod.rs"]
mod foundation;

mod connection_file;
mod network;
mod process;
mod program_text;
mod rollback;
mod secret_store;
mod server;
mod settings_file;
mod stream;

use foundation::config::{NoticeAccepted, Settings, NOTICE_VERSION};
use foundation::state::{StateDir, BEFORE_SWAP};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub const FAKE_KEY: &str = "sk-synthetic-4f1d-not-a-real-key";

/// 시험마다 새로 만들고 끝나면 지우는 폴더
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn create() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "whathis-foundation-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        );
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub fn state(&self) -> StateDir {
        StateDir::open(&self.0).unwrap()
    }

    /// 상태 폴더 안의 파일 경로
    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join("whathis").join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 앱이 새 파일을 다 쓰고 원본과 바꾸기 직전에 `action`을 실행한다. 인자는 임시 파일 경로다.
pub fn while_swapping<T>(action: impl FnMut(&Path) + 'static, run: impl FnOnce() -> T) -> T {
    BEFORE_SWAP.set(Some(Box::new(action)));
    let result = run();
    BEFORE_SWAP.set(None);
    result
}

/// 파일의 접근 권한을 디스크에 적힌 그대로 SDDL로 읽는다. 상속 표시까지 비교할 수 있다.
/// `GetNamedSecurityInfoW`는 폴더의 권한과 견주어 상속 표시를 지어내므로 쓰지 않는다.
pub fn access_text(path: &Path) -> String {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::*;
    use windows::Win32::Security::*;
    let mut buffer = [0u64; 512];
    let descriptor = PSECURITY_DESCRIPTOR(buffer.as_mut_ptr() as *mut _);
    let (mut size, mut text) = (0, PWSTR::null());
    unsafe {
        GetFileSecurityW(
            &HSTRING::from(path),
            DACL_SECURITY_INFORMATION.0,
            descriptor,
            std::mem::size_of_val(&buffer) as u32,
            &mut size,
        )
        .ok()
        .unwrap();
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            None,
        )
        .unwrap();
        let sddl = text.to_string().unwrap();
        LocalFree(HLOCAL(text.0 as *mut _));
        sddl
    }
}

/// 접근 권한을 적은 그대로 넣는다. `icacls`와 달리 폴더의 권한을 물려받지 않고, 상속을 관리한다는 표시(AI)는
/// `sddl`에 `ARAI`가 있을 때만 남긴다.
pub fn set_access(path: &Path, sddl: &str) {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::*;
    use windows::Win32::Security::*;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(sddl),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .unwrap();
        SetFileSecurityW(&HSTRING::from(path), DACL_SECURITY_INFORMATION, descriptor)
            .ok()
            .unwrap();
        LocalFree(HLOCAL(descriptor.0));
    }
}

pub fn icacls(path: &Path, change: &[&str]) {
    let output = std::process::Command::new("icacls")
        .arg(path)
        .args(change)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

pub fn accepted() -> NoticeAccepted {
    let settings = Settings {
        notice_version: Some(NOTICE_VERSION),
        ..Settings::default()
    };
    settings.notice().unwrap()
}

/// 폴더 전체에서 UTF-8, UTF-16, Base64로 적힌 표식을 찾는다.
pub fn files_containing(folder: &Path, marker: &str) -> Vec<PathBuf> {
    use base64::Engine;
    let utf16: Vec<u8> = marker.encode_utf16().flat_map(u16::to_le_bytes).collect();
    // Base64는 앞에 붙은 바이트 수에 따라 모양이 달라진다. 세 경우의 가운데 부분을 찾는다.
    let shifted = (0..3).map(|pad| {
        let bytes = [&vec![0u8; pad], marker.as_bytes()].concat();
        let text = base64::engine::general_purpose::STANDARD.encode(bytes);
        text.as_bytes()[4..text.len() - 4].to_vec()
    });
    let mut needles = vec![marker.as_bytes().to_vec(), utf16];
    needles.extend(shifted);

    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_containing(&path, marker));
        } else if let Ok(bytes) = fs::read(&path) {
            let hit = |n: &Vec<u8>| bytes.windows(n.len()).any(|w| w == n.as_slice());
            if needles.iter().any(hit) {
                found.push(path);
            }
        }
    }
    found
}

#[test]
fn marker_search_finds_every_encoding() {
    use base64::Engine;
    let dir = TempDir::create();
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("x{FAKE_KEY}y"));
    let utf16: Vec<u8> = FAKE_KEY.encode_utf16().flat_map(u16::to_le_bytes).collect();
    fs::write(dir.0.join("a"), format!("..{FAKE_KEY}..")).unwrap();
    fs::write(dir.0.join("b"), utf16).unwrap();
    fs::write(dir.0.join("c"), encoded).unwrap();
    fs::write(dir.0.join("d"), "표식 없음").unwrap();
    assert_eq!(files_containing(&dir.0, FAKE_KEY).len(), 3);
}
