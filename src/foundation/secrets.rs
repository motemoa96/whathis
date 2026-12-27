//! 비밀값의 수명과 보호 저장(credentials.bin). 파일에는 현재 사용자 DPAPI 암호문만 쓴다.
//! 열 수 없는 파일은 그대로 두고 잠금 오류를 낸다. 빈 저장소로 간주하거나 초기화하지 않는다.

use super::config::{LoadError, Settings};
use super::http::Endpoint;
use super::state::{FileIssue, StateDir, CREDENTIALS};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::fmt;
use std::sync::atomic::{compiler_fence, Ordering};
use std::sync::{MutexGuard, PoisonError};
use windows::core::w;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    BCryptGenRandom, BCryptHash, CryptProtectData, CryptUnprotectData, BCRYPT_SHA256_ALG_HANDLE,
    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

const VAULT_VERSION: u32 = 1;
/// 입력할 수 있는 키의 최대 바이트 수
const MAX_KEY: usize = 8 * 1024;
/// 서버가 되돌려 준 글에서 찾는 키의 최소 길이. 더 짧으면 보통 글과 우연히 겹친다.
pub(super) const MIN_SOUGHT: usize = 8;

/// 최적화로 사라지지 않게 0으로 덮는다. 복사본이나 WinHTTP 내부 버퍼까지 지우지는 못한다.
pub(crate) fn wipe<T: Copy + Default>(values: &mut [T]) {
    for value in values {
        unsafe { std::ptr::write_volatile(value, T::default()) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// 키나 토큰. `Debug`로 찍어도 내용이 나오지 않고, 버릴 때 메모리를 덮는다.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }

    fn sought(&self) -> Option<&str> {
        Some(self.expose()).filter(|key| key.len() >= MIN_SOUGHT)
    }

    fn is_in(&self, text: &str) -> bool {
        self.sought().is_some_and(|key| text.contains(key))
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[가림]")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(unsafe { self.0.as_bytes_mut() });
    }
}

/// 입력한 키가 너무 길거나 줄바꿈, 제어 문자처럼 헤더에 넣을 수 없는 문자가 있다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidKey;

/// 추론 주소 하나에 묶인 호환 서버 키. 다른 주소로는 전송 함수가 거부한다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatKey {
    bound_to: String,
    secret: Secret,
}

impl CompatKey {
    /// 공백뿐이면 키가 없는 것이다(`None`).
    pub fn bind(endpoint: &Endpoint, typed: &str) -> Result<Option<Self>, InvalidKey> {
        let typed = typed.trim_matches(' ');
        if typed.is_empty() {
            return Ok(None);
        }
        if typed.len() > MAX_KEY || !typed.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err(InvalidKey);
        }
        Ok(Some(Self {
            bound_to: endpoint.canonical(),
            secret: Secret(typed.to_string()),
        }))
    }

    /// 글에서 찾을 키 원문. 너무 짧은 키는 찾지 않는다.
    pub(super) fn sought(&self) -> Option<&str> {
        self.secret.sought()
    }

    /// 이 글에 키가 그대로 들어 있는지
    pub fn is_in(&self, text: &str) -> bool {
        self.secret.is_in(text)
    }

    /// 이 주소로 보낼 수 있는 키인지
    pub fn fits(&self, endpoint: &Endpoint) -> bool {
        self.bound_to == endpoint.canonical()
    }

    pub(super) fn bound_to(&self) -> &str {
        &self.bound_to
    }

    pub(super) fn secret(&self) -> &Secret {
        &self.secret
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredKey {
    key_ref: String,
    canonical_endpoint: String,
    api_key: Secret,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vault {
    version: u32,
    host_id: Option<String>,
    /// 공개 전 시험판이 남긴 로그인 정보. 쓰거나 지우지 않고 그대로 보존한다.
    registrations: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    signed_out_refs: Vec<serde_json::Value>,
    compat_keys: Vec<StoredKey>,
}

impl Default for Vault {
    fn default() -> Self {
        Self {
            version: VAULT_VERSION,
            host_id: None,
            registrations: Vec::new(),
            signed_out_refs: Vec::new(),
            compat_keys: Vec::new(),
        }
    }
}

/// 설정의 키 참조를 지금 주소에서 쓸 수 있는지 나타낸다.
#[derive(Debug, PartialEq, Eq)]
pub enum KeyState {
    /// 저장한 키가 없다. 인증 헤더 없이 보낼 수 있다.
    None,
    Ready(CompatKey),
    /// 다른 주소에 묶인 키다. 이 주소로 보내지 않는다.
    OtherAddress,
    /// 참조는 있는데 저장소에 키가 없다. 빈 키로 간주하지 않는다.
    Missing,
}

impl Vault {
    /// 설정이 가리키는 키만 남긴다. `without`이 가리키던 키도 지운다.
    fn keep_only(&mut self, settings: &Settings, without: Option<&str>) {
        let used = |key: &StoredKey| {
            let mut refs = settings.key_refs.iter();
            refs.any(|(id, key_ref)| Some(id.as_str()) != without && *key_ref == key.key_ref)
        };
        self.compat_keys.retain(used);
    }

    /// 저장한 키가 이 글에 그대로 들어 있는지
    pub fn has_key_in(&self, text: &str) -> bool {
        self.compat_keys.iter().any(|k| k.api_key.is_in(text))
    }

    pub fn key_for(&self, key_ref: Option<&str>, endpoint: &Endpoint) -> KeyState {
        let Some(key_ref) = key_ref else {
            return KeyState::None;
        };
        match self.compat_keys.iter().find(|k| k.key_ref == key_ref) {
            None => KeyState::Missing,
            Some(k) if k.canonical_endpoint != endpoint.canonical() => KeyState::OtherAddress,
            Some(k) => KeyState::Ready(CompatKey {
                bound_to: k.canonical_endpoint.clone(),
                secret: k.api_key.clone(),
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreError {
    File(FileIssue),
    /// 다른 Windows 계정에서 만든 파일이거나 암호문이 손상됐다.
    Undecryptable,
    /// 복호화는 됐지만 내용이 저장 형식과 다르다.
    Corrupt,
    NewerVersion,
    ProtectFailed,
    /// 키는 보호 저장소에 반영했지만 설정 파일에 확정하지 못했다.
    SettingsNotSaved,
    /// 새 키를 설정에 확정하지 못했고 저장소에서 빼지도 못했다. 쓰지 않으며 다음 교체나 삭제 때 지운다.
    NewKeyLeft,
    /// 키는 저장소에서 지웠지만 설정에서 참조를 지우지 못했다. 전송은 잠겨 있고 다시 지우면 풀린다.
    RefLeft,
    /// 새 키로 바꿨지만 이전 키를 저장소에서 지우지 못했다. 다음 교체나 삭제 때 함께 지운다.
    OldKeyLeft,
    /// 열 수 없는 저장 파일을 옆으로 옮기지 못했다. 바뀐 것이 없다.
    NotMoved,
    /// 저장 파일을 `n`번째 이름으로 옮겼지만 설정에서 참조를 지우지 못했다. 전송은 잠겨 있고 연결마다
    /// 다시 지우면 풀린다.
    MovedNotSaved(u8),
}

impl StoreError {
    /// 다시 시도해도 열리지 않는 파일인지
    pub fn is_broken(self) -> bool {
        matches!(self, StoreError::Undecryptable | StoreError::Corrupt)
    }
}

pub struct SecretStore<'a> {
    state: &'a StateDir,
}

impl<'a> SecretStore<'a> {
    pub fn new(state: &'a StateDir) -> Self {
        Self { state }
    }

    /// 파일이 아직 없을 때만 빈 저장소를 돌려준다.
    pub fn load(&self) -> Result<Vault, StoreError> {
        open_vault(self.read()?.as_deref())
    }

    fn read(&self) -> Result<Option<Vec<u8>>, StoreError> {
        self.state.read(&CREDENTIALS).map_err(StoreError::File)
    }

    /// 키 저장소를 바꾸는 작업은 이 잠금을 쥔 채로 끝까지 마친다.
    fn lock(&self) -> MutexGuard<'a, ()> {
        let lock = self.state.key_changes.lock();
        lock.unwrap_or_else(PoisonError::into_inner)
    }

    /// 읽기, 변경, 암호화, 교체를 한 번에 한 건씩 한다. 실패하면 이전 암호문이 남는다.
    pub fn update(&self, change: impl FnOnce(&mut Vault)) -> Result<(), StoreError> {
        self.update_locked(&self.lock(), change)
    }

    fn update_locked(
        &self,
        _: &MutexGuard<'_, ()>,
        change: impl FnOnce(&mut Vault),
    ) -> Result<(), StoreError> {
        let current = self.read()?;
        let mut vault = open_vault(current.as_deref())?;
        change(&mut vault);
        let plain = Plain(serde_json::to_vec(&vault).map_err(|_| StoreError::ProtectFailed)?);
        let sealed = protect(&plain)?;
        // 다시 열 수 있는 암호문인지 확인한 뒤에만 이전 파일을 바꾼다.
        if parse(&unprotect(&sealed)?)? != vault {
            return Err(StoreError::ProtectFailed);
        }
        self.state
            .replace(&CREDENTIALS, &sealed, current.as_deref())
            .map_err(StoreError::File)
    }

    /// 새 키를 먼저 보호 저장하고 설정을 확정한 다음 이전 키를 지운다.
    /// 설정을 저장하지 못하면 이전 참조를 계속 쓰고 새 키를 정리한다.
    pub fn replace_key(
        &self,
        settings: &mut Settings,
        id: &str,
        key: &CompatKey,
    ) -> Result<(), StoreError> {
        let guard = self.lock();
        let key_ref = random_ref()?;
        self.update_locked(&guard, |vault| {
            vault.compat_keys.push(StoredKey {
                key_ref: key_ref.clone(),
                canonical_endpoint: key.bound_to.clone(),
                api_key: key.secret.clone(),
            })
        })?;
        let mut next = settings.clone();
        next.key_refs.insert(id.to_string(), key_ref.clone());
        if next.save(self.state).is_err() {
            self.update_locked(&guard, |vault| {
                vault.compat_keys.retain(|k| k.key_ref != key_ref)
            })
            .map_err(|_| StoreError::NewKeyLeft)?;
            return Err(StoreError::SettingsNotSaved);
        }
        *settings = next;
        self.update_locked(&guard, |vault| vault.keep_only(settings, None))
            .map_err(|_| StoreError::OldKeyLeft)
    }

    /// 키 원문을 먼저 지운다. 설정 저장이 실패하면 참조만 남아 `KeyState::Missing`이 되고,
    /// 다시 삭제하면 풀린다.
    pub fn delete_key(&self, settings: &mut Settings, id: &str) -> Result<(), StoreError> {
        let guard = self.lock();
        self.update_locked(&guard, |vault| vault.keep_only(settings, Some(id)))?;
        self.forget_refs(settings, |other| other == id)
            .map_err(|_| StoreError::RefLeft)
    }

    /// 저장 파일이 망가져 다시 시도해도 열리지 않으면, `set_aside`로 옮길 이름의 번호를 돌려준다.
    pub fn broken_file(&self) -> Result<Option<u8>, StoreError> {
        match self.load() {
            Err(e) if e.is_broken() => {
                let n = self.state.spare_name(&CREDENTIALS);
                n.map(Some).map_err(|_| StoreError::NotMoved)
            }
            _ => Ok(None),
        }
    }

    /// 망가진 저장 파일을 암호문을 잃지 않게 `n`번째 이름으로 옮기고 모든 연결의 참조를 지운다. 모든 키를
    /// 다시 넣어야 하므로, 사용자가 그 이름과 영향을 보고 확인했을 때만 부른다.
    pub fn set_aside(&self, settings: &mut Settings, n: u8) -> Result<(), StoreError> {
        let _guard = self.lock();
        match self.load() {
            Err(e) if e.is_broken() => {}
            // 묻는 동안 열 수 있는 파일로 바뀌었다.
            Ok(_) => return Err(StoreError::File(FileIssue::Changed)),
            Err(e) => return Err(e),
        }
        let moved = self.state.set_aside(&CREDENTIALS, n);
        moved.map_err(|_| StoreError::NotMoved)?;
        self.forget_refs(settings, |_| true)
            .map_err(|_| StoreError::MovedNotSaved(n))
    }

    fn forget_refs(
        &self,
        settings: &mut Settings,
        gone: impl Fn(&str) -> bool,
    ) -> Result<(), LoadError> {
        let mut next = settings.clone();
        next.key_refs.retain(|id, _| !gone(id));
        next.save(self.state)?;
        *settings = next;
        Ok(())
    }
}

/// 복호화한 저장 내용. 버릴 때 덮는다.
struct Plain(Vec<u8>);

impl Drop for Plain {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

fn open_vault(sealed: Option<&[u8]>) -> Result<Vault, StoreError> {
    match sealed {
        None => Ok(Vault::default()),
        Some(sealed) => parse(&unprotect(sealed)?),
    }
}

fn parse(plain: &Plain) -> Result<Vault, StoreError> {
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    let header: Header = serde_json::from_slice(&plain.0).map_err(|_| StoreError::Corrupt)?;
    match header.version {
        VAULT_VERSION => serde_json::from_slice(&plain.0).map_err(|_| StoreError::Corrupt),
        newer if newer > VAULT_VERSION => Err(StoreError::NewerVersion),
        _ => Err(StoreError::Corrupt),
    }
}

fn protect(plain: &Plain) -> Result<Vec<u8>, StoreError> {
    let input = blob(&plain.0).ok_or(StoreError::ProtectFailed)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        // LOCAL_MACHINE 플래그가 없으므로 현재 사용자만 풀 수 있다.
        CryptProtectData(
            &input,
            w!("whathis"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|_| StoreError::ProtectFailed)?;
        Ok(take(output))
    }
}

fn unprotect(sealed: &[u8]) -> Result<Plain, StoreError> {
    let input = blob(sealed).ok_or(StoreError::Undecryptable)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|_| StoreError::Undecryptable)?;
        Ok(Plain(take(output)))
    }
}

fn blob(bytes: &[u8]) -> Option<CRYPT_INTEGER_BLOB> {
    Some(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).ok()?,
        pbData: bytes.as_ptr() as *mut u8,
    })
}

/// Windows가 할당한 결과를 옮기고 원래 메모리를 덮은 뒤 돌려준다.
unsafe fn take(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let raw = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
    let bytes = raw.to_vec();
    wipe(raw);
    LocalFree(HLOCAL(output.pbData as *mut c_void));
    bytes
}

/// SHA-256의 16진수 표기. 계산하지 못하면 빈 글이고, 빈 글에는 동의할 수 없다.
pub(crate) fn digest(bytes: &[u8]) -> String {
    let mut hash = [0u8; 32];
    if unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) }.is_err() {
        return String::new();
    }
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_ref() -> Result<String, StoreError> {
    let mut bytes = [0u8; 16];
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .map_err(|_| StoreError::ProtectFailed)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
