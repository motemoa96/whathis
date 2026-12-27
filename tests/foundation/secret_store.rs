//! 가짜 키의 보호 저장, 재시작, 교체, 삭제, 쓰기 실패, 암호문 훼손

use crate::foundation::config::{load_settings, Settings};
use crate::foundation::http::{normalize_endpoint, Endpoint};
use crate::foundation::secrets::*;
use crate::foundation::state::{FileIssue, StateDir, CREDENTIALS_FILE, SETTINGS_FILE};
use crate::{files_containing, while_swapping, TempDir, FAKE_KEY};
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;

const ID: &str = "local";

fn address(port: u16) -> Endpoint {
    normalize_endpoint(&format!("http://127.0.0.1:{port}/v1")).unwrap()
}

fn key(endpoint: &Endpoint, text: &str) -> CompatKey {
    CompatKey::bind(endpoint, text).unwrap().unwrap()
}

/// 디스크에 저장된 상태로만 키를 찾는다. 앱을 다시 켠 것과 같다.
fn after_restart(state: &StateDir, endpoint: &Endpoint) -> KeyState {
    let settings = load_settings(state).unwrap().settings;
    SecretStore::new(state)
        .load()
        .unwrap()
        .key_for(settings.key_refs.get(ID).map(String::as_str), endpoint)
}

#[test]
fn a_key_survives_restart_and_stays_bound_to_its_address() {
    let dir = TempDir::create();
    let (a, b) = (address(1), address(2));
    {
        let state = dir.state();
        let store = SecretStore::new(&state);
        assert_eq!(store.load().unwrap(), Vault::default());
        assert!(!dir.file(CREDENTIALS_FILE).exists());
        let mut settings = Settings::default();
        store
            .replace_key(&mut settings, ID, &key(&a, FAKE_KEY))
            .unwrap();
        assert!(settings.key_refs.contains_key(ID));
    }
    assert_eq!(
        files_containing(&dir.0, FAKE_KEY),
        [] as [std::path::PathBuf; 0]
    );

    let state = dir.state();
    assert_eq!(
        after_restart(&state, &a),
        KeyState::Ready(key(&a, FAKE_KEY))
    );
    assert_eq!(after_restart(&state, &b), KeyState::OtherAddress);
    // 경로만 달라도 다른 주소다.
    let other_path = normalize_endpoint("http://127.0.0.1:1/proxy/v1").unwrap();
    assert_eq!(after_restart(&state, &other_path), KeyState::OtherAddress);

    // 교체하면 이전 키는 저장소에 남지 않는다.
    let store = SecretStore::new(&state);
    let mut settings = load_settings(&state).unwrap().settings;
    let old_refs = settings.key_refs.clone();
    store
        .replace_key(&mut settings, ID, &key(&b, "second"))
        .unwrap();
    assert_ne!(settings.key_refs, old_refs);
    assert_eq!(
        after_restart(&state, &b),
        KeyState::Ready(key(&b, "second"))
    );
    let mut old = settings.clone();
    old.key_refs = old_refs;
    assert_eq!(
        store
            .load()
            .unwrap()
            .key_for(old.key_refs.get(ID).map(String::as_str), &a),
        KeyState::Missing
    );

    store.delete_key(&mut settings, ID).unwrap();
    assert_eq!(after_restart(&state, &b), KeyState::None);
    assert_eq!(store.load().unwrap(), Vault::default());
}

#[test]
fn typed_keys_are_checked_and_never_printed() {
    let endpoint = address(1);
    assert_eq!(CompatKey::bind(&endpoint, ""), Ok(None));
    assert_eq!(CompatKey::bind(&endpoint, "   "), Ok(None));
    for bad in ["a\r\nX-Injected: 1", "a\n", "\ta", "a\0b", "키", "a\u{7f}"] {
        assert_eq!(CompatKey::bind(&endpoint, bad), Err(InvalidKey), "{bad:?}");
    }
    let longest = "k".repeat(8 * 1024);
    let spaced = format!("  {longest}  ");
    assert!(matches!(
        CompatKey::bind(&endpoint, &spaced),
        Ok(Some(k)) if k == key(&endpoint, &longest)
    ));
    let too_long = CompatKey::bind(&endpoint, &format!("{longest}k"));
    assert_eq!(too_long, Err(InvalidKey));
    let key = key(&endpoint, FAKE_KEY);
    assert!(!format!("{key:?} {:?}", KeyState::Ready(key.clone())).contains("synthetic"));
}

#[test]
fn failed_writes_keep_the_previous_key() {
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    let endpoint = address(1);
    let mut settings = Settings::default();
    store
        .replace_key(&mut settings, ID, &key(&endpoint, "first"))
        .unwrap();
    let sealed = fs::read(dir.file(CREDENTIALS_FILE)).unwrap();
    let confirmed = settings.clone();

    // 보호 저장소를 쓸 수 없는 경우
    let hold = |name| {
        OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(dir.file(name))
            .unwrap()
    };
    let held = hold(CREDENTIALS_FILE);
    let failed = store.replace_key(&mut settings, ID, &key(&endpoint, FAKE_KEY));
    assert_eq!(failed, Err(StoreError::File(FileIssue::WriteFailed)));
    assert_eq!(
        store.delete_key(&mut settings, ID),
        Err(StoreError::File(FileIssue::WriteFailed))
    );
    drop(held);
    assert_eq!(settings, confirmed);
    assert_eq!(fs::read(dir.file(CREDENTIALS_FILE)).unwrap(), sealed);
    assert_eq!(
        after_restart(&state, &endpoint),
        KeyState::Ready(key(&endpoint, "first"))
    );

    // 키는 저장했지만 설정을 확정하지 못한 경우: 이전 참조를 쓰고 새 키는 정리한다.
    let before = store.load().unwrap();
    let held = hold(SETTINGS_FILE);
    let failed = store.replace_key(&mut settings, ID, &key(&endpoint, FAKE_KEY));
    assert_eq!(failed, Err(StoreError::SettingsNotSaved));
    assert_eq!(settings, confirmed);
    assert_eq!(store.load().unwrap(), before);

    // 삭제에서 설정 저장만 실패하면 빈 키로 간주하지 않고, 다시 삭제하면 풀린다.
    assert_eq!(
        store.delete_key(&mut settings, ID),
        Err(StoreError::RefLeft)
    );
    drop(held);
    assert_eq!(after_restart(&state, &endpoint), KeyState::Missing);
    store.delete_key(&mut settings, ID).unwrap();
    assert_eq!(after_restart(&state, &endpoint), KeyState::None);
    assert!(files_containing(&dir.0, FAKE_KEY).is_empty());
}

#[test]
fn damaged_ciphertext_locks_and_is_left_untouched() {
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    let endpoint = address(1);
    let mut settings = Settings::default();
    store
        .replace_key(&mut settings, ID, &key(&endpoint, FAKE_KEY))
        .unwrap();
    let path = dir.file(CREDENTIALS_FILE);
    let sealed = fs::read(&path).unwrap();

    let mut flipped = sealed.clone();
    let middle = flipped.len() - 20;
    flipped[middle] ^= 1;
    let plain_json = br#"{"version":1,"host_id":null,"registrations":[],"compat_keys":[]}"#;
    let damaged = [
        flipped,
        sealed[..sealed.len() / 2].to_vec(),
        Vec::new(),
        plain_json.to_vec(),
    ];
    for bytes in damaged {
        fs::write(&path, &bytes).unwrap();
        assert_eq!(store.load(), Err(StoreError::Undecryptable));
        let replaced = store.replace_key(&mut settings, ID, &key(&endpoint, "new"));
        assert_eq!(replaced, Err(StoreError::Undecryptable));
        assert_eq!(
            store.delete_key(&mut settings, ID),
            Err(StoreError::Undecryptable)
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    let held = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert_eq!(store.load(), Err(StoreError::File(FileIssue::Unreadable)));
    drop(held);
    fs::write(&path, &sealed).unwrap();
    assert_eq!(
        after_restart(&state, &endpoint),
        KeyState::Ready(key(&endpoint, FAKE_KEY))
    );
}

/// 새 키를 확정하지 못했는데 저장소에서 빼지도 못하면 그대로 알리고, 다음에 바꾸거나 지울 때 함께 지운다.
#[test]
fn a_new_key_that_could_not_be_taken_back_is_reported_and_removed_later() {
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    let endpoint = address(1);
    let mut settings = Settings::default();
    store
        .replace_key(&mut settings, ID, &key(&endpoint, "first"))
        .unwrap();
    let confirmed = settings.clone();
    let [secrets, saved] = [CREDENTIALS_FILE, SETTINGS_FILE].map(|name| dir.file(name));
    fn hold(path: &std::path::Path) -> fs::File {
        let mut options = OpenOptions::new();
        options.read(true).share_mode(1).open(path).unwrap()
    }
    let held = hold(&saved);
    // 새 키를 저장한 뒤, 설정을 저장하는 동안 다른 프로그램이 키 파일을 열었다.
    let opened = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = opened.clone();
    let replaced = while_swapping(
        move |temp| {
            if temp.to_string_lossy().contains(SETTINGS_FILE) {
                *slot.borrow_mut() = Some(hold(&secrets));
            }
        },
        || store.replace_key(&mut settings, ID, &key(&endpoint, FAKE_KEY)),
    );
    opened.take();
    drop(held);
    assert_eq!(replaced, Err(StoreError::NewKeyLeft));
    assert_eq!(settings, confirmed);
    let first = KeyState::Ready(key(&endpoint, "first"));
    assert_eq!(after_restart(&state, &endpoint), first);
    let has_new = || store.load().unwrap().has_key_in(FAKE_KEY);
    assert!(has_new());
    store.delete_key(&mut settings, ID).unwrap();
    assert!(!has_new());
}

/// 열 수 없는 파일만, 미리 알려 준 이름으로 옮긴다. 열 수 있거나 잠깐 못 읽거나 더 새로운 파일은 옮기지
/// 않는다.
#[test]
fn only_a_broken_store_is_set_aside() {
    let kept = |n| crate::foundation::state::kept_name(CREDENTIALS_FILE, n);
    let endpoint = address(1);
    let newer = dpapi(br#"{"version":2}"#, 0);
    let corrupt = dpapi(b"not json", 0);
    for (bytes, expected) in [
        (None, Err(StoreError::File(FileIssue::Changed))),
        (Some(newer), Err(StoreError::NewerVersion)),
        (Some(corrupt), Ok(())),
        (Some(b"broken".to_vec()), Ok(())),
    ] {
        let dir = TempDir::create();
        let state = dir.state();
        let store = SecretStore::new(&state);
        let mut settings = Settings::default();
        store
            .replace_key(&mut settings, ID, &key(&endpoint, FAKE_KEY))
            .unwrap();
        let path = dir.file(CREDENTIALS_FILE);
        if let Some(bytes) = &bytes {
            fs::write(&path, bytes).unwrap();
        }
        let before = fs::read(&path).unwrap();
        // 읽지 못하는 동안에는 그대로 둔다.
        let mut options = OpenOptions::new();
        let held = options.read(true).share_mode(0).open(&path).unwrap();
        assert_eq!(store.broken_file(), Ok(None));
        assert_eq!(
            store.set_aside(&mut settings, 1),
            Err(StoreError::File(FileIssue::Unreadable))
        );
        drop(held);
        let moved = expected.is_ok();
        assert_eq!(store.broken_file(), Ok(moved.then_some(1)));
        assert_eq!(store.set_aside(&mut settings, 1), expected);
        assert_eq!(settings.key_refs.is_empty(), moved);
        assert_eq!(dir.file(&kept(1)).exists(), moved);
        if moved {
            assert!(!path.exists());
            assert_eq!(fs::read(dir.file(&kept(1))).unwrap(), before);
            assert_eq!(after_restart(&state, &endpoint), KeyState::None);
        }
    }

    // 남길 이름이 모두 찼으면 옮기지 않는다.
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    let mut settings = Settings::default();
    fs::write(dir.file(CREDENTIALS_FILE), "broken").unwrap();
    for n in 1..100 {
        fs::write(dir.file(&kept(n)), "").unwrap();
    }
    assert_eq!(store.broken_file(), Err(StoreError::NotMoved));
    let refused = store.set_aside(&mut settings, 1);
    assert_eq!(refused, Err(StoreError::NotMoved));
    assert_eq!(fs::read(dir.file(CREDENTIALS_FILE)).unwrap(), b"broken");
}

/// 내용은 올바르게 암호화됐지만 형식이 다르거나 더 새로운 저장소
#[test]
fn unknown_vault_contents_are_not_reset() {
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    for (json, expected) in [
        (r#"{"version":2,"anything":true}"#, StoreError::NewerVersion),
        (r#"{"version":0}"#, StoreError::Corrupt),
        (r#"{"version":1}"#, StoreError::Corrupt),
        (
            r#"{"version":1,"host_id":null,"registrations":[],"compat_keys":[],"more":1}"#,
            StoreError::Corrupt,
        ),
        ("not json", StoreError::Corrupt),
    ] {
        let sealed = dpapi(json.as_bytes(), 0);
        fs::write(dir.file(CREDENTIALS_FILE), &sealed).unwrap();
        assert_eq!(store.load(), Err(expected), "{json}");
        assert_eq!(store.update(|_| {}), Err(expected));
        assert_eq!(fs::read(dir.file(CREDENTIALS_FILE)).unwrap(), sealed);
    }

    // 공개 전 시험판이 저장한 로그인 등록은 키를 바꿔도 그대로 남는다.
    let registration = r#"{"ref":"r1","refresh_token":"synthetic"}"#;
    let json = format!(
        r#"{{"version":1,"host_id":"h","registrations":[{registration}],"compat_keys":[]}}"#
    );
    fs::write(dir.file(CREDENTIALS_FILE), dpapi(json.as_bytes(), 0)).unwrap();
    let mut settings = Settings::default();
    store
        .replace_key(&mut settings, ID, &key(&address(1), "k"))
        .unwrap();
    store.delete_key(&mut settings, ID).unwrap();
    let kept = serde_json::to_value(store.load().unwrap()).unwrap();
    assert_eq!(
        kept,
        serde_json::from_str::<serde_json::Value>(&json).unwrap()
    );
}

/// 다른 Windows 계정을 만들지 않고 할 수 있는 확인이다. 암호문이 PC 전체 범위가 아니라 사용자
/// 범위로 만들어졌는지와, 파일 접근 권한이 현재 사용자 한 명뿐인지를 본다.
#[test]
fn ciphertext_is_user_scoped_and_the_file_is_private() {
    let dir = TempDir::create();
    let state = dir.state();
    let mut settings = Settings::default();
    let key = key(&address(1), FAKE_KEY);
    SecretStore::new(&state)
        .replace_key(&mut settings, ID, &key)
        .unwrap();

    // 문서화되지 않은 위치라서, 두 범위로 직접 만든 암호문과 비교해 값의 의미를 먼저 확인한다.
    let flags = |sealed: &[u8]| u32::from_le_bytes(sealed[40..44].try_into().unwrap());
    const LOCAL_MACHINE: u32 = 4;
    assert_eq!(
        flags(&dpapi(b"x", LOCAL_MACHINE)) & LOCAL_MACHINE,
        LOCAL_MACHINE
    );
    assert_eq!(flags(&dpapi(b"x", 0)) & LOCAL_MACHINE, 0);
    let path = dir.file(CREDENTIALS_FILE);
    assert_eq!(flags(&fs::read(&path).unwrap()) & LOCAL_MACHINE, 0);

    let user = format!("{}\\{}", env("USERDOMAIN"), env("USERNAME"));
    let listed = std::process::Command::new("icacls")
        .arg(&path)
        .output()
        .unwrap()
        .stdout;
    let listed = String::from_utf8_lossy(&listed).to_lowercase();
    assert_eq!(listed.matches(":(").count(), 1, "권한 항목은 하나여야 한다");
    assert!(listed.contains(&format!("{}:(f)", user.to_lowercase())));
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap()
}

pub fn dpapi(plain: &[u8], flags: u32) -> Vec<u8> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&input, None, None, None, None, flags, &mut output).unwrap();
        let sealed = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(HLOCAL(output.pbData as *mut _));
        sealed
    }
}

/// 저장소가 상한에 가까우면 새 키를 더하기 전에 거절하고 이전 키를 계속 쓴다.
#[test]
fn a_full_store_refuses_a_new_key_and_keeps_the_old_one() {
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    let endpoint = address(1);
    let path = dir.file(CREDENTIALS_FILE);
    let mut settings = Settings::default();
    store
        .replace_key(&mut settings, ID, &key(&endpoint, "first"))
        .unwrap();
    let mut vault = serde_json::to_value(store.load().unwrap()).unwrap();
    let limit = 4 * 1024 * 1024;
    vault["registrations"] = serde_json::json!(["r".repeat(limit - 2000)]);
    let sealed = dpapi(vault.to_string().as_bytes(), 0);
    assert!((limit - 2000..=limit).contains(&sealed.len()));
    fs::write(&path, &sealed).unwrap();

    let confirmed = settings.clone();
    let long = "k".repeat(8 * 1024);
    let refused = store.replace_key(&mut settings, ID, &key(&endpoint, &long));
    assert_eq!(refused, Err(StoreError::File(FileIssue::TooLarge)));
    assert_eq!(settings, confirmed);
    assert_eq!(fs::read(&path).unwrap(), sealed);
    assert_eq!(
        after_restart(&state, &endpoint),
        KeyState::Ready(key(&endpoint, "first"))
    );
}

/// 저장소 객체가 따로여도 키 추가, 설정 확정, 이전 키 정리는 한 묶음으로 끝난다.
#[test]
fn simultaneous_key_changes_never_lose_the_confirmed_key() {
    let dir = TempDir::create();
    let state = dir.state();
    let endpoint = address(1);
    let started = std::time::Instant::now();
    SecretStore::new(&state)
        .replace_key(&mut Settings::default(), ID, &key(&endpoint, "0"))
        .unwrap();
    // 한쪽 시작을 교체 한 번에 걸리는 시간의 0~1배만큼 늦춰 여러 순서를 만든다.
    let rounds = 60;
    let step = started.elapsed() / rounds;
    for round in 0..rounds {
        let settings = load_settings(&state).unwrap().settings;
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for (name, delay) in [("a", 0), ("b", round)] {
                let (mut settings, state, barrier) = (settings.clone(), &state, &barrier);
                let key = key(&endpoint, name);
                scope.spawn(move || {
                    barrier.wait();
                    std::thread::sleep(step * delay);
                    let store = SecretStore::new(state);
                    store.replace_key(&mut settings, ID, &key).unwrap();
                });
            }
        });
        let found = after_restart(&state, &endpoint);
        assert!(matches!(found, KeyState::Ready(_)), "{round}: {found:?}");
    }
}

/// 새 키는 확정했는데 이전 키 정리만 실패하면 실패한 저장으로 알리지 않는다.
#[test]
fn a_failed_cleanup_is_told_apart_from_a_failed_save() {
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    let endpoint = address(1);
    let mut settings = Settings::default();
    store
        .replace_key(&mut settings, ID, &key(&endpoint, "first"))
        .unwrap();

    // 새 키 저장, 설정 확정, 이전 키 정리 순서로 세 번 바꾼다. 세 번째만 막는다.
    let path = dir.file(CREDENTIALS_FILE);
    let (mut swaps, mut held) = (0, Vec::new());
    let block_third = move |_: &std::path::Path| {
        swaps += 1;
        if swaps == 3 {
            // 읽기만 함께 허용하므로 바꾸지 못한다. 저장이 끝나면 닫힌다.
            let open = OpenOptions::new().read(true).share_mode(1).open(&path);
            held.push(open.unwrap());
        }
    };
    let result = while_swapping(block_third, || {
        store.replace_key(&mut settings, ID, &key(&endpoint, "second"))
    });
    assert_eq!(result, Err(StoreError::OldKeyLeft));
    let second = KeyState::Ready(key(&endpoint, "second"));
    assert_eq!(after_restart(&state, &endpoint), second);
    let count = || {
        let vault = serde_json::to_value(store.load().unwrap()).unwrap();
        vault["compat_keys"].as_array().unwrap().len()
    };
    assert_eq!(count(), 2);
    store
        .replace_key(&mut settings, ID, &key(&endpoint, "second"))
        .unwrap();
    assert_eq!(count(), 1);
}

/// 연결마다 키가 따로 있다. 하나를 바꾸거나 지워도 다른 연결의 키는 그대로다.
#[test]
fn each_connection_keeps_its_own_key() {
    let dir = TempDir::create();
    let state = dir.state();
    let store = SecretStore::new(&state);
    let (a, b) = (address(1), address(2));
    let mut settings = Settings::default();
    store.replace_key(&mut settings, ID, &key(&a, "a")).unwrap();
    store.replace_key(&mut settings, "b", &key(&b, "b")).unwrap();
    store.replace_key(&mut settings, ID, &key(&a, "a2")).unwrap();
    let find = |settings: &Settings, id: &str, endpoint: &Endpoint| {
        let key_ref = settings.key_refs.get(id).map(String::as_str);
        store.load().unwrap().key_for(key_ref, endpoint)
    };
    assert_eq!(find(&settings, ID, &a), KeyState::Ready(key(&a, "a2")));
    assert_eq!(find(&settings, "b", &b), KeyState::Ready(key(&b, "b")));
    // 다른 연결의 주소로는 열리지 않는다.
    assert_eq!(find(&settings, "b", &a), KeyState::OtherAddress);
    store.delete_key(&mut settings, ID).unwrap();
    assert_eq!(find(&settings, ID, &a), KeyState::None);
    assert_eq!(find(&settings, "b", &b), KeyState::Ready(key(&b, "b")));
    let left = serde_json::to_value(store.load().unwrap()).unwrap();
    assert_eq!(left["compat_keys"].as_array().unwrap().len(), 1);
}
