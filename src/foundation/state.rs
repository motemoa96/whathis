//! 사용자별 상태 폴더(%LOCALAPPDATA%\whathis)와 그 안의 고정 파일만 다룬다.
//! 설정·연결·키의 파일 접근은 모두 이 모듈을 거친다. 다른 위치는 찾지 않는다.

use std::borrow::Cow;
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_FILE_NOT_FOUND, ERROR_SHARING_VIOLATION,
    ERROR_UNABLE_TO_MOVE_REPLACEMENT_2, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL,
};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetKernelObjectSecurity, GetSecurityDescriptorControl, GetTokenInformation,
    SetKernelObjectSecurity, SetSecurityDescriptorControl, TokenUser, DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, SE_DACL_AUTO_INHERITED, SE_DACL_AUTO_INHERIT_REQ,
    TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FileDispositionInfoEx, GetFileInformationByHandle, MoveFileExW, ReplaceFileW,
    SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, CREATE_NEW, DELETE,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_NONE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, MOVEFILE_WRITE_THROUGH, READ_CONTROL, REPLACE_FILE_FLAGS, WRITE_DAC,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

pub const SETTINGS_FILE: &str = "settings.json";
pub const CREDENTIALS_FILE: &str = "credentials.bin";
const MODELS_FILE: &str = "models.json";
const LOCK_FILE: &str = "instance.lock";
/// 연결 하나에 JSON 파일 하나를 두는 폴더
pub const CONNECTIONS: &str = "connections";
/// 명령 연결을 실행하는 동안만 쓰는 폴더
const RUN: &str = "run";

/// 상태 폴더의 고정 파일 하나. 크기 상한은 읽을 때와 쓸 때 똑같이 적용한다.
pub struct StateFile {
    name: Cow<'static, str>,
    pub limit: usize,
    /// 현재 사용자만 접근할 수 있게 만든다. 아니면 기존 파일의 접근 권한을 물려준다.
    private: bool,
}

pub const SETTINGS: StateFile = StateFile {
    name: Cow::Borrowed(SETTINGS_FILE),
    limit: 1024 * 1024,
    private: false,
};
pub const CREDENTIALS: StateFile = StateFile {
    name: Cow::Borrowed(CREDENTIALS_FILE),
    limit: 4 * 1024 * 1024,
    private: true,
};
/// 마지막으로 받은 모델 목록. 지워져도 다시 받을 수 있다.
pub const MODELS: StateFile = StateFile {
    name: Cow::Borrowed(MODELS_FILE),
    limit: 4 * 1024 * 1024,
    private: false,
};

/// 연결 파일의 크기 상한
pub const CONNECTION_LIMIT: usize = 64 * 1024;

impl StateFile {
    /// `id`는 `StateDir::connections`가 돌려준 이름이거나 앱이 지은 이름이다.
    pub fn connection(id: &str) -> Self {
        Self {
            name: Cow::Owned(format!("{CONNECTIONS}\\{id}.json")),
            limit: CONNECTION_LIMIT,
            private: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateError {
    /// 사용자 폴더를 알 수 없거나 상태 폴더를 만들 수 없다.
    NoFolder,
    /// 상태 폴더가 다른 곳을 가리키는 링크다.
    Linked,
    /// 같은 프로필을 쓰는 다른 whathis가 실행 중이다.
    AnotherInstance,
    LockFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileIssue {
    Unreadable,
    /// 심볼릭 링크, 재분석 지점, 하드 링크. 지정 폴더 밖의 파일일 수 있다.
    Linked,
    TooLarge,
    /// 읽은 뒤 다른 프로그램이 내용을 바꿨다.
    Changed,
    /// 읽은 뒤 다른 프로그램이 지웠다.
    Deleted,
    /// 저장을 마치지 못했고, 제자리와 `kept_name` 이름들에 무엇이 어떤 권한으로 남았는지 확인하지 못했다.
    Unfinished,
    WriteFailed,
}

/// 다른 프로그램의 내용을 남긴 `n`번째 파일의 이름
pub fn kept_name(name: &str, n: u8) -> String {
    match n {
        1 => format!("{name}.whathis-kept"),
        n => format!("{name}.whathis-kept-{n}"),
    }
}

pub fn local_app_data() -> Result<PathBuf, StateError> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None)
            .map_err(|_| StateError::NoFolder)?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        path.map(PathBuf::from).map_err(|_| StateError::NoFolder)
    }
}

pub struct StateDir {
    path: PathBuf,
    // 프로세스가 끝날 때까지 닫지 않는다. 파일이 남아 있어도 독점 개방만 되면 다시 쓸 수 있다.
    _lock: File,
    writes: Mutex<()>,
    /// 키 저장소와 설정의 키 참조를 함께 바꾸는 작업을 한 번에 하나로 묶는다.
    pub(super) key_changes: Mutex<()>,
}

impl StateDir {
    /// 폴더를 준비하고 바로 잠근다. 설정이나 자격 파일은 이 함수가 성공한 뒤에만 읽을 수 있다.
    pub fn open(local_app_data: &Path) -> Result<Self, StateError> {
        if !local_app_data.is_absolute() {
            return Err(StateError::NoFolder);
        }
        let path = local_app_data.join("whathis");
        match fs::create_dir(&path) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(StateError::NoFolder),
            _ => {}
        }
        check_folder(&path)?;

        let lock_path = path.join(LOCK_FILE);
        record(&lock_path);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(FILE_SHARE_NONE.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&lock_path)
            .map_err(|e| match e.raw_os_error() {
                Some(code) if code == ERROR_SHARING_VIOLATION.0 as i32 => {
                    StateError::AnotherInstance
                }
                _ => StateError::LockFailed,
            })?;
        let state = Self {
            path,
            _lock: lock,
            writes: Mutex::new(()),
            key_changes: Mutex::new(()),
        };
        // 앱이 강제로 끝나 남은 이미지를 지운다. 잠금을 쥔 동안에는 남의 것이 있을 수 없다.
        state.clear_run_folder(&runs());
        Ok(state)
    }

    pub fn path_of(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// 대화 저장의 기본 위치. 저장할 때 만든다.
    pub fn history_dir(&self) -> PathBuf {
        self.path.join("history")
    }

    /// 연결 폴더를 준비한다. 새로 만들었으면 `true`다.
    pub fn prepare_connections(&self) -> Result<bool, FileIssue> {
        self.prepare(CONNECTIONS)
    }

    fn prepare(&self, name: &str) -> Result<bool, FileIssue> {
        let path = self.path_of(name);
        record(&path);
        let made = match fs::create_dir(&path) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
            Err(_) => return Err(FileIssue::WriteFailed),
        };
        match check_folder(&path) {
            Ok(()) => Ok(made),
            Err(StateError::Linked) => Err(FileIssue::Linked),
            Err(_) => Err(FileIssue::Unreadable),
        }
    }

    /// 연결 폴더에 있는 `.json` 파일의 이름. 확장자를 빼고 이름 순서로 돌려준다.
    pub fn connections(&self) -> Result<Vec<String>, FileIssue> {
        let path = self.path_of(CONNECTIONS);
        record(&path);
        let mut names = Vec::new();
        for entry in fs::read_dir(path).map_err(|_| FileIssue::Unreadable)? {
            let name = entry.map_err(|_| FileIssue::Unreadable)?.file_name();
            // 유니코드가 아닌 이름은 설정에 적을 수 없다.
            names.extend(name.to_str().and_then(|n| n.strip_suffix(".json")).map(String::from));
        }
        names.sort();
        Ok(names)
    }

    /// 디스크가 `expected`와 같을 때만 지운다.
    pub fn remove(&self, file: &StateFile, expected: &[u8]) -> Result<(), FileIssue> {
        let _guard = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        let _held = self.open_expected(&file.name, Some(expected))?;
        match remove_same(&self.path_of(&file.name), expected) {
            Ok(true) => Ok(()),
            Ok(false) => Err(FileIssue::Changed),
            Err(_) => Err(FileIssue::WriteFailed),
        }
    }

    /// 프로그램 하나를 실행할 빈 폴더를 만든다. 버리면 안의 파일과 함께 지워진다.
    pub fn run_folder(&self) -> Result<RunFolder, FileIssue> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut runs = runs();
        self.prepare(RUN)?;
        let run = self.path_of(RUN);
        sweep(&run, &runs);
        loop {
            let path = run.join(NEXT.fetch_add(1, Ordering::SeqCst).to_string());
            match fs::create_dir(&path) {
                Ok(()) => {
                    runs.push(path.clone());
                    return Ok(RunFolder(path));
                }
                // 아직 지우지 못한 폴더의 이름이다.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(FileIssue::WriteFailed),
            }
        }
    }

    /// 실행 폴더가 모두 지워질 때까지 기다리고, 전에 지우지 못한 것도 한 번 더 지워 본다. 앱이 끝날 때
    /// 부른다.
    pub fn finish_runs(&self, limit: Duration) {
        let limit = Instant::now() + limit;
        loop {
            let runs = runs();
            let busy = runs.iter().any(|path| path.starts_with(&self.path));
            if !busy || Instant::now() >= limit {
                return self.clear_run_folder(&runs);
            }
            drop(runs);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn clear_run_folder(&self, used: &[PathBuf]) {
        let run = self.path_of(RUN);
        // 링크이면 따라가지 않고 링크만 지운다.
        if check_folder(&run).is_ok() {
            sweep(&run, used);
        }
        // 못 지운 것이 있으면 폴더도 남는다.
        let _ = fs::remove_dir(&run);
    }

    /// 파일이 없을 때만 `None`이다. 읽지 못한 것과 없는 것을 구분한다.
    pub fn read(&self, file: &StateFile) -> Result<Option<Vec<u8>>, FileIssue> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        match self.open_plain(&file.name, share.0)? {
            Some(opened) => read_limited(&opened, file.limit).map(Some),
            None => Ok(None),
        }
    }

    /// 없을 때만 만든다. 이미 있으면 건드리지 않고 `false`를 돌려준다.
    pub fn create(&self, file: &StateFile, bytes: &[u8]) -> Result<bool, FileIssue> {
        match self.replace(file, bytes, None) {
            Ok(()) => Ok(true),
            Err(FileIssue::Changed) => Ok(false),
            Err(issue) => Err(issue),
        }
    }

    /// 전용 임시 파일에 다 쓰고 한 번에 바꾼다. 실패하면 원본은 그대로 남는다.
    /// `expected`는 앞서 읽은 내용이다. 디스크가 그와 다르면 쓰지 않는다. `None`은 없던 파일이다.
    pub fn replace(
        &self,
        file: &StateFile,
        bytes: &[u8],
        expected: Option<&[u8]>,
    ) -> Result<(), FileIssue> {
        // 다시 읽지 못할 크기는 쓰지 않는다.
        if bytes.len() > file.limit {
            return Err(FileIssue::TooLarge);
        }
        let _guard = self.writes.lock().unwrap_or_else(PoisonError::into_inner);
        let original = self.open_expected(&file.name, expected)?;
        if let Some(original) = &original {
            let attributes = information(original)
                .map_err(|_| FileIssue::Unreadable)?
                .dwFileAttributes;
            if attributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
                return Err(FileIssue::WriteFailed);
            }
        }

        let temp = self.path_of(&format!("{}.whathis-tmp", file.name));
        record(&temp);
        match fs::remove_file(&temp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(FileIssue::WriteFailed),
            _ => {}
        }
        let result = self.write_and_swap(file, bytes, expected, original.as_ref(), &temp);
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    fn write_and_swap(
        &self,
        file: &StateFile,
        bytes: &[u8],
        expected: Option<&[u8]>,
        original: Option<&File>,
        temp: &Path,
    ) -> Result<(), FileIssue> {
        let access_from = original.filter(|_| !file.private);
        let write = || {
            let mut written = create_new(temp, file.private)?;
            if let Some(original) = access_from {
                copy_access(original, &written)?;
            }
            written.write_all(bytes)?;
            written.sync_all()?;
            before_swap(temp);
            match access_from {
                Some(original) if access_text(original)? != access_text(&written)? => {
                    Err(io::ErrorKind::PermissionDenied.into())
                }
                _ => Ok(()),
            }
        };
        write().map_err(|_: io::Error| FileIssue::WriteFailed)?;

        // 임시 파일을 쓰는 동안 편집기가 원본을 다른 파일로 바꿔 놓았을 수 있다.
        let current = self.open_expected(&file.name, expected)?;
        if let (Some(original), Some(current)) = (original, &current) {
            let id = |f| {
                information(f)
                    .map_err(|_| FileIssue::Unreadable)
                    .map(file_id)
            };
            if id(original)? != id(current)? {
                return Err(FileIssue::Changed);
            }
        }
        let target = self.path_of(&file.name);
        after_check(&target);
        match expected {
            // 앱만 쓰는 파일이다. 새로 만든 파일의 좁은 접근 권한을 그대로 둔다.
            Some(_) if file.private => {
                return fs::rename(temp, target).map_err(|_| FileIssue::WriteFailed)
            }
            Some(expected) => return self.swap(&file.name, temp, bytes, expected),
            None => {}
        }
        // 교체 플래그가 없으므로 그 사이 생긴 파일을 덮지 않는다.
        unsafe {
            MoveFileExW(
                &HSTRING::from(temp),
                &HSTRING::from(target.as_path()),
                MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(
            |e| match io::Error::from_raw_os_error(e.code().0 & 0xFFFF).kind() {
                io::ErrorKind::AlreadyExists => FileIssue::Changed,
                _ => FileIssue::WriteFailed,
            },
        )
    }

    /// 임시 파일을 제자리에 넣고, 실제로 밀려난 파일이 `expected`인지 확인한다. 마지막 확인과
    /// 교체 사이에 편집기가 저장했으면 밀려난 것은 편집본이므로 제자리에 되돌린다.
    fn swap(
        &self,
        name: &str,
        temp: &Path,
        bytes: &[u8],
        expected: &[u8],
    ) -> Result<(), FileIssue> {
        let target = self.path_of(name);
        let access = Access::of(temp).map_err(|_| FileIssue::WriteFailed)?;
        let kept = self.reserve(name)?;
        exchange(&target, temp, &kept).inspect_err(|issue| {
            if *issue != FileIssue::Unfinished {
                let _ = remove_same(&kept, b"");
            }
        })?;
        let same_access = access.put_back().is_ok();
        after_swap(&target);
        let unedited = same(&kept, expected);
        if same_access && unedited == Ok(true) {
            let _ = remove_same(&kept, expected);
            return Ok(());
        }
        let back = self.go_back(name, &kept, bytes);
        Err(match unedited {
            Ok(true) if back => FileIssue::WriteFailed,
            Ok(false) if back => FileIssue::Changed,
            _ => FileIssue::Unfinished,
        })
    }

    /// 밀려난 파일 `kept`를 제자리에 되돌리고 앱의 새 내용 `bytes`를 지운다. 다 하고 확인까지 했을 때만 `true`다.
    /// 이름만 바꾸므로 내용과 접근 권한이 그대로 돌아오고, 원본을 읽던 핸들에 막히지 않는다. 있는 파일은 덮지
    /// 않으며, 앱의 새 내용이라고 확인하지 못한 파일은 비키지도 지우지도 않는다.
    fn go_back(&self, name: &str, kept: &Path, bytes: &[u8]) -> bool {
        let target = self.path_of(name);
        if same(&target, bytes) != Ok(true) {
            return false;
        }
        let Ok((_, ours)) = self.unused(name) else {
            return false;
        };
        if move_file("aside", &target, &ours).is_err() {
            return false;
        }
        let back = move_file("back", kept, &target).is_ok();
        if !back {
            let _ = move_file("undo", &ours, &target);
        }
        remove_same(&ours, bytes) == Ok(true) && back
    }

    /// 밀려날 파일을 받을 이름을 빈 파일로 먼저 차지한다. `ReplaceFileW`는 그 이름에 있는 파일을 묻지 않고 덮는다.
    fn reserve(&self, name: &str) -> Result<PathBuf, FileIssue> {
        for n in 1..100 {
            let path = self.path_of(&kept_name(name, n));
            record(&path);
            match create_new(&path, false) {
                Ok(_) => return Ok(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => break,
            }
        }
        Err(FileIssue::WriteFailed)
    }

    /// `set_aside`가 쓸 수 있는 이름의 번호
    pub fn spare_name(&self, file: &StateFile) -> Result<u8, FileIssue> {
        self.unused(&file.name).map(|(n, _)| n)
    }

    /// 열 수 없는 파일을 지우지 않고 같은 폴더의 `n`번째 `kept_name`으로 옮긴다. 있는 파일은 덮지 않는다.
    pub fn set_aside(&self, file: &StateFile, n: u8) -> Result<(), FileIssue> {
        let kept = self.path_of(&kept_name(&file.name, n));
        let target = self.path_of(&file.name);
        record(&target);
        record(&kept);
        let [from, to] = [target, kept].map(|path| HSTRING::from(path.as_path()));
        unsafe { MoveFileExW(&from, &to, MOVEFILE_WRITE_THROUGH) }
            .map_err(|_| FileIssue::WriteFailed)
    }

    /// 파일을 옮겨 둘 빈 이름. 옮길 때 다시 막으므로 그새 생긴 파일도 덮지 않는다.
    fn unused(&self, name: &str) -> Result<(u8, PathBuf), FileIssue> {
        (1..100)
            .map(|n| (n, self.path_of(&kept_name(name, n))))
            .find(|(_, path)| matches!(path.try_exists(), Ok(false)))
            .ok_or(FileIssue::WriteFailed)
    }

    /// 디스크가 `expected`와 같을 때만 연다. 연 동안은 다른 프로그램이 이 파일에 쓰지 못한다.
    fn open_expected(
        &self,
        name: &str,
        expected: Option<&[u8]>,
    ) -> Result<Option<File>, FileIssue> {
        let opened = self.open_plain(name, (FILE_SHARE_READ | FILE_SHARE_DELETE).0)?;
        match (&opened, expected) {
            (None, None) => {}
            (Some(_), None) => return Err(FileIssue::Changed),
            (None, Some(_)) => return Err(FileIssue::Deleted),
            (Some(file), Some(expected)) => {
                if !matches(file, expected)? {
                    return Err(FileIssue::Changed);
                }
            }
        }
        Ok(opened)
    }

    /// 링크를 따라가지 않고 연다. 검사한 핸들로 그대로 읽어야 검사와 사용이 어긋나지 않는다.
    fn open_plain(&self, name: &str, share: u32) -> Result<Option<File>, FileIssue> {
        let path = self.path_of(name);
        record(&path);
        let file = match OpenOptions::new()
            .read(true)
            .share_mode(share)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(&path)
        {
            Ok(file) => file,
            Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => return Ok(None),
            Err(_) => return Err(FileIssue::Unreadable),
        };
        let info = information(&file).map_err(|_| FileIssue::Unreadable)?;
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(FileIssue::Linked);
        }
        if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            return Err(FileIssue::Unreadable);
        }
        if info.nNumberOfLinks > 1 {
            return Err(FileIssue::Linked);
        }
        Ok(Some(file))
    }
}

/// 지금 쓰고 있는 실행 폴더. 만들고 지우는 동안 쥐고 있는다.
fn runs() -> MutexGuard<'static, Vec<PathBuf>> {
    static RUNS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    RUNS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `run` 안에서 쓰고 있지 않은 것을 한 번씩 지워 본다. 다른 프로그램이 쓰고 있어 못 지운 것은 다음에 다시
/// 한다: 앱을 켤 때, 명령을 실행하기 전과 후, 앱을 끝낼 때.
fn sweep(run: &Path, used: &[PathBuf]) {
    let entries = fs::read_dir(run).into_iter().flatten().flatten();
    for entry in entries {
        let path = entry.path();
        if used.contains(&path) {
            continue;
        }
        // 링크는 폴더로 치지 않으므로 가리키는 곳은 건드리지 않는다.
        let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !folder || !holds_a_file_in_use(&path) {
            let _ = fs::remove_dir_all(&path).or_else(|_| fs::remove_file(&path));
        }
    }
}

/// 폴더 바로 안의 파일을 지워 보고, 쓰는 중이라 남은 것이 있는지 본다. `remove_dir_all`은 그런 파일마다
/// 양보하며 여러 번 다시 해 보므로, PC가 바쁘면 폴더 하나에 1초 넘게 걸린다.
fn holds_a_file_in_use(folder: &Path) -> bool {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let files = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()));
    let left = files.filter(|file| fs::remove_file(file.path()).is_err());
    left.count() > 0
}

/// 명령 연결 한 번이 쓰는 폴더
pub struct RunFolder(PathBuf);

impl RunFolder {
    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, FileIssue> {
        let path = self.0.join(name);
        fs::write(&path, bytes).map_err(|_| FileIssue::WriteFailed)?;
        Ok(path)
    }
}

impl Drop for RunFolder {
    fn drop(&mut self) {
        // 방금 끝낸 프로그램이 파일을 아직 놓지 않았을 수 있다. 그래도 못 지우면 `sweep`이 지운다.
        let limit = Instant::now() + Duration::from_secs(3);
        while fs::remove_dir_all(&self.0).is_err() && self.0.exists() && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut runs = runs();
        runs.retain(|path| *path != self.0);
        if let Some(run) = self.0.parent() {
            sweep(run, &runs);
        }
    }
}

/// 다른 곳을 가리키는 링크가 아닌 보통 폴더인지 본다.
fn check_folder(path: &Path) -> Result<(), StateError> {
    let folder = OpenOptions::new()
        .read(true)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
        .and_then(|f| information(&f))
        .map_err(|_| StateError::NoFolder)?;
    if folder.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(StateError::Linked);
    }
    if folder.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
        return Err(StateError::NoFolder);
    }
    Ok(())
}

/// `new`를 `target` 자리에 넣고 원래 있던 파일을 앱이 차지해 둔 이름 `old`로 옮긴다. `Unfinished`가 아닌 실패이면
/// `target`은 그대로다.
fn exchange(target: &Path, new: &Path, old: &Path) -> Result<(), FileIssue> {
    let replace = || {
        half_done(target, old)?;
        let [target, new, old] = [target, new, old].map(HSTRING::from);
        unsafe { ReplaceFileW(&target, &new, &old, REPLACE_FILE_FLAGS(0), None, None) }
    };
    replace().map_err(|e| {
        let is = |code: windows::Win32::Foundation::WIN32_ERROR| e.code() == code.to_hresult();
        if is(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) {
            // 원래 파일을 옮긴 뒤 새 파일을 넣지 못했다. 제자리에 돌려놓는다.
            let _ = move_file("half-back", old, target);
            return FileIssue::Unfinished;
        }
        if is(ERROR_FILE_NOT_FOUND) {
            return FileIssue::Deleted;
        }
        FileIssue::WriteFailed
    })
}

/// 같은 폴더에서 이름을 바꾼다. 있는 파일은 덮지 않는다. `step`은 시험이 실패시킬 자리의 이름이다.
fn move_file(step: &str, from: &Path, to: &Path) -> io::Result<()> {
    record(to);
    fault(step, to)?;
    unsafe {
        MoveFileExW(
            &HSTRING::from(from),
            &HSTRING::from(to),
            MOVEFILE_WRITE_THROUGH,
        )
    }?;
    Ok(())
}

/// 파일의 내용이 `bytes`인지. 끝까지 읽지 못하면 같은지도 다른지도 모르는 것이다.
fn same(path: &Path, bytes: &[u8]) -> Result<bool, FileIssue> {
    let file = File::open(path).map_err(|_| FileIssue::Unreadable)?;
    matches(&file, bytes)
}

fn matches(file: &File, bytes: &[u8]) -> Result<bool, FileIssue> {
    match read_limited(file, bytes.len()) {
        Ok(now) => Ok(now == bytes),
        Err(FileIssue::TooLarge) => Ok(false),
        Err(issue) => Err(issue),
    }
}

/// 내용이 `bytes`일 때만 지우고, 지웠는지 돌려준다. 확인한 핸들로 지우므로 그새 같은 이름에 들어온 파일은 지우지
/// 않는다.
fn remove_same(path: &Path, bytes: &[u8]) -> Result<bool, FileIssue> {
    let file = OpenOptions::new()
        .access_mode(GENERIC_READ.0 | DELETE.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|_| FileIssue::Unreadable)?;
    if !matches(&file, bytes)? {
        return Ok(false);
    }
    // 다른 핸들이 열려 있어도 이름이 바로 비게 한다.
    let flags = [
        FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    ];
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(flags.iter().fold(0, |all, flag| all | flag.0)),
    };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfoEx,
            &info as *const _ as *const c_void,
            std::mem::size_of_val(&info) as u32,
        )
    }
    .map_err(|_| FileIssue::WriteFailed)?;
    Ok(true)
}

fn information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
    Ok(info)
}

/// 볼륨과 파일 번호. 이름이 같아도 다른 파일이면 다르다.
fn file_id(info: BY_HANDLE_FILE_INFORMATION) -> [u32; 3] {
    [
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ]
}

/// 제자리에 넣을 파일의 접근 권한. `ReplaceFileW`는 넣는 파일에 폴더의 권한을 다시 물려주므로, 상속받지 않고
/// 좁혀 둔 파일이 폴더만큼 열릴 수 있다. 바꾸기 전에 읽어 두었다가 바꾼 뒤 같은 핸들로 되돌린다.
struct Access {
    file: File,
    descriptor: Vec<u64>,
    text: String,
}

impl Access {
    fn of(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .access_mode(READ_CONTROL.0 | WRITE_DAC.0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(path)?;
        let (descriptor, text) = (access_of(&file)?, access_text(&file)?);
        Ok(Self {
            file,
            descriptor,
            text,
        })
    }

    fn put_back(self) -> io::Result<()> {
        fault("access", Path::new(""))?;
        set_access(self.descriptor, &self.file)?;
        if access_text(&self.file)? != self.text {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

/// 사용자가 원본에 준 접근 권한을 새 파일에 그대로 옮긴다.
fn copy_access(from: &File, to: &File) -> io::Result<()> {
    set_access(access_of(from)?, to)
}

fn set_access(mut descriptor: Vec<u64>, to: &File) -> io::Result<()> {
    let descriptor = PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr() as *mut c_void);
    let (mut control, mut revision) = (0, 0);
    unsafe {
        GetSecurityDescriptorControl(descriptor, &mut control, &mut revision)?;
        if control & SE_DACL_AUTO_INHERITED.0 != 0 {
            // 이 요청이 없으면 Windows가 상속으로 받은 권한이라는 표시를 지운다.
            let keep = SE_DACL_AUTO_INHERIT_REQ;
            SetSecurityDescriptorControl(descriptor, keep, keep)?;
        }
        let to = HANDLE(to.as_raw_handle());
        SetKernelObjectSecurity(to, DACL_SECURITY_INFORMATION, descriptor)?;
    }
    Ok(())
}

/// 접근 권한만 담은 보안 설명자. 정렬을 맞추려고 u64로 담는다.
fn access_of(file: &File) -> io::Result<Vec<u64>> {
    let handle = HANDLE(file.as_raw_handle());
    let mut size = 0;
    let mut buffer = vec![0u64; 64];
    loop {
        let room = std::mem::size_of_val(&buffer[..]) as u32;
        let result = unsafe {
            GetKernelObjectSecurity(
                handle,
                DACL_SECURITY_INFORMATION.0,
                PSECURITY_DESCRIPTOR(buffer.as_mut_ptr() as *mut c_void),
                room,
                &mut size,
            )
        };
        match result {
            Err(_) if size > room => buffer.resize(size.div_ceil(8) as usize, 0),
            result => return result.map(|()| buffer).map_err(Into::into),
        }
    }
}

/// 접근 권한을 비교할 수 있는 글(SDDL)로 바꾼다. 상속 여부와 항목 순서까지 들어 있다.
fn access_text(file: &File) -> io::Result<String> {
    let mut descriptor = access_of(file)?;
    let mut text = PWSTR::null();
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr() as *mut c_void),
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            None,
        )?;
        let sddl = text.to_string();
        LocalFree(HLOCAL(text.0 as *mut c_void));
        sddl.map_err(|_| io::ErrorKind::InvalidData.into())
    }
}

fn read_limited(file: &File, limit: usize) -> Result<Vec<u8>, FileIssue> {
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FileIssue::Unreadable)?;
    if bytes.len() > limit {
        return Err(FileIssue::TooLarge);
    }
    Ok(bytes)
}

fn create_new(path: &Path, private: bool) -> io::Result<File> {
    if !private {
        return OpenOptions::new()
            .write(true)
            .access_mode(GENERIC_WRITE.0 | READ_CONTROL.0 | WRITE_DAC.0)
            .create_new(true)
            .open(path);
    }
    unsafe {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // 상속을 끊고(P) 현재 사용자에게만 모든 권한을 준다.
        let sddl = HSTRING::from(format!("D:P(A;;FA;;;{})", current_user_sid()?));
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &sddl,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let created = CreateFileW(
            &HSTRING::from(path),
            GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            Some(&attributes),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        );
        LocalFree(HLOCAL(descriptor.0));
        Ok(File::from_raw_handle(created?.0))
    }
}

fn current_user_sid() -> io::Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        // TOKEN_USER 뒤에 가변 길이 SID가 붙는다. 정렬을 맞추려고 u64 배열을 쓴다.
        let mut buffer = [0u64; 32];
        let mut size = 0;
        let result = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut c_void),
            std::mem::size_of_val(&buffer) as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        result?;
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text.to_string();
        LocalFree(HLOCAL(text.0 as *mut c_void));
        sid.map_err(|_| io::ErrorKind::InvalidData.into())
    }
}

#[cfg(not(test))]
fn record(_: &Path) {}

/// 시험에서 이 프로세스가 접근한 경로를 순서대로 남긴다.
#[cfg(test)]
pub static ACCESSED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[cfg(test)]
fn record(path: &Path) {
    ACCESSED.lock().unwrap().push(path.to_path_buf());
}

#[cfg(not(test))]
fn fault(_: &str, _: &Path) -> io::Result<()> {
    Ok(())
}
#[cfg(not(test))]
fn half_done(_: &Path, _: &Path) -> windows::core::Result<()> {
    Ok(())
}
#[cfg(not(test))]
fn before_swap(_: &Path) {}
#[cfg(not(test))]
fn after_check(_: &Path) {}
#[cfg(not(test))]
fn after_swap(_: &Path) {}

#[cfg(test)]
type SwapHook = Box<dyn FnMut(&Path)>;
#[cfg(test)]
type HookSlot = std::cell::RefCell<Option<SwapHook>>;

// 시험에서 저장 중간에 끼어드는 자리.
#[cfg(test)]
thread_local! {
    /// 임시 파일을 다 쓴 뒤 원본을 다시 확인하기 전. 인자는 임시 파일 경로다.
    pub static BEFORE_SWAP: HookSlot = const { std::cell::RefCell::new(None) };
    /// 원본을 다시 확인한 뒤 교체하기 직전. 인자는 원본 경로다.
    pub static AFTER_CHECK: HookSlot = const { std::cell::RefCell::new(None) };
    /// 교체한 뒤 밀려난 파일을 확인하기 전. 인자는 원본 경로다.
    pub static AFTER_SWAP: HookSlot = const { std::cell::RefCell::new(None) };
    /// 실패시킬 자리들
    pub static FAULTS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `taken`은 비켜 둘 이름 `to`를 고른 직후 다른 프로그램이 그 이름으로 파일을 만든 경우다.
#[cfg(test)]
fn fault(step: &str, to: &Path) -> io::Result<()> {
    let failing = |step| FAULTS.with_borrow(|steps| steps.contains(&step));
    if step == "aside" && failing("taken") {
        fs::write(to, "다른 프로그램의 파일").unwrap();
    }
    match failing(step) {
        true => Err(io::ErrorKind::PermissionDenied.into()),
        false => Ok(()),
    }
}

/// `ReplaceFileW`가 원래 파일을 옮긴 뒤 새 파일을 넣지 못한 경우를 만든다.
#[cfg(test)]
fn half_done(target: &Path, old: &Path) -> windows::core::Result<()> {
    if fault("half", old).is_err() {
        fs::rename(target, old).unwrap();
        return Err(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2.to_hresult().into());
    }
    Ok(())
}

#[cfg(test)]
fn run_hook(slot: &'static std::thread::LocalKey<HookSlot>, path: &Path) {
    // 끼어든 코드가 다시 저장해도 되도록 꺼내서 부른다.
    let hook = slot.take();
    if let Some(mut hook) = hook {
        hook(path);
        slot.set(Some(hook));
    }
}

#[cfg(test)]
fn before_swap(temp: &Path) {
    run_hook(&BEFORE_SWAP, temp);
}

#[cfg(test)]
fn after_check(target: &Path) {
    run_hook(&AFTER_CHECK, target);
}

#[cfg(test)]
fn after_swap(target: &Path) {
    run_hook(&AFTER_SWAP, target);
}
