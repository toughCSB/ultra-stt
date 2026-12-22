use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use tauri::Manager;

const MAX_PCM: usize = 24 * 1024 * 1024;
const MAX_STORAGE: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 20;
const SUCCESS_SUFFIX: &str = "success.json";
const PENDING_SUFFIX: &str = "pending.json";
const FAILED_SUFFIX: &str = "failed.json";
const POLICY_FILE: &str = "success-recording-policy.json";

/// The policy is kept in the archive's app-data directory, never in the CWD.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SuccessRecordingPolicy {
    Off,
    Recent5OneHour,
    #[default]
    Recent20Day24,
}

impl SuccessRecordingPolicy {
    fn limits(self) -> Option<(usize, i64)> {
        match self {
            Self::Off => None,
            Self::Recent5OneHour => Some((5, 60 * 60)),
            Self::Recent20Day24 => Some((20, 24 * 60 * 60)),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SuccessMetadata {
    version: u8,
    completed_at: i64,
    expires_at: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PendingMetadata {
    version: u8,
    started_at: i64,
    expires_at: i64,
}

#[derive(Clone)]
pub struct RecordingArchive {
    root: PathBuf,
    active: Arc<Mutex<HashSet<String>>>,
    policy_gate: Arc<Mutex<()>>,
    #[cfg(windows)]
    acl_migrated: Arc<Mutex<bool>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedRecording {
    pub id: String,
    pub created_at: String,
    pub duration_seconds: u64,
    pub transcript: String,
    pub active: bool,
    pub success: bool,
    pub expires_at: Option<String>,
    pub status: &'static str,
}

struct Lease {
    id: String,
    archive: RecordingArchive,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.archive
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.id);
        if let Err(error) = self.archive.cleanup_released(&self.id) {
            tracing::warn!("Could not clean released recording: {error}");
        }
    }
}

pub struct RecordingJournal {
    archive: RecordingArchive,
    lease: Lease,
    file: Option<File>,
    bytes: usize,
    checkpoint_bytes: usize,
    discarded: bool,
}

fn failure(message: &str) -> io::Error {
    io::Error::other(message)
}

fn private_file(path: &Path, create_new: bool) -> io::Result<File> {
    if !create_new
        && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        return Err(failure("Recovery file cannot be a symbolic link"));
    }
    let mut options = OpenOptions::new();
    options.write(true);
    if create_new {
        options.create_new(true);
    } else {
        options.create(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
        #[cfg(target_os = "linux")]
        options.custom_flags(0o400000); // O_NOFOLLOW
        #[cfg(target_os = "macos")]
        options.custom_flags(0x100); // O_NOFOLLOW
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        options.access_mode(0x4000_0000 | 0x0002_0000 | 0x0004_0000); // GENERIC_WRITE | READ_CONTROL | WRITE_DAC
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(failure("Recovery file is not regular"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata()?.nlink() != 1 {
            return Err(failure("Recovery files cannot be hard links"));
        }
    }
    #[cfg(windows)]
    windows_private_acl::secure_open_file(&file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    if !create_new {
        file.set_len(0)?;
    }
    Ok(file)
}

fn private_read(path: &Path, max_bytes: u64) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err(failure("Invalid recovery file"));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0o400000);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x100);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata()?.nlink() != 1 {
            return Err(failure("Recovery files cannot be hard links"));
        }
    }
    #[cfg(windows)]
    windows_private_acl::inspect_open_file(&file)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > max_bytes {
        return Err(failure("Invalid recovery file"));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(failure("Recovery file too large"));
    }
    Ok(bytes)
}

#[cfg(windows)]
mod windows_private_acl {
    use super::{failure, File, Path};
    use std::{
        ffi::OsStr,
        io, mem,
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
            },
            GetSecurityDescriptorDacl, GetTokenInformation, TokenUser, ACL,
            DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        },
        Storage::FileSystem::{
            CreateDirectoryW, CreateFileW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            OPEN_EXISTING,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;

    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    struct PrivateAcl {
        descriptor: PSECURITY_DESCRIPTOR,
        dacl: *mut ACL,
    }

    impl Drop for PrivateAcl {
        fn drop(&mut self) {
            unsafe { LocalFree(self.descriptor) };
        }
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn sid_string(sid: windows_sys::Win32::Security::PSID) -> io::Result<String> {
        let mut sid_text = ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(sid, &mut sid_text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0usize;
        while len < 256 && unsafe { *sid_text.add(len) } != 0 {
            len += 1;
        }
        let result = if len == 256 {
            Err(failure("Current user SID is too long"))
        } else {
            String::from_utf16(unsafe { std::slice::from_raw_parts(sid_text, len) })
                .map_err(io::Error::other)
        };
        unsafe { LocalFree(sid_text.cast()) };
        result
    }

    fn owner_sid_string() -> io::Result<String> {
        let mut token: HANDLE = ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = Handle(token);
        let mut bytes = 0u32;
        unsafe { GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &mut bytes) };
        if bytes < mem::size_of::<TOKEN_USER>() as u32 || bytes > 4096 {
            return Err(failure("Invalid current user token"));
        }
        // usize storage guarantees TOKEN_USER alignment; the SID pointer refers into this buffer.
        let mut buffer = vec![0usize; (bytes as usize).div_ceil(mem::size_of::<usize>())];
        if unsafe {
            GetTokenInformation(
                token.0,
                TokenUser,
                buffer.as_mut_ptr().cast(),
                bytes,
                &mut bytes,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let sid = unsafe { (*(buffer.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        sid_string(sid)
    }

    impl PrivateAcl {
        fn new() -> io::Result<Self> {
            let sid = owner_sid_string()?;
            // Protected DACL with one inheritable full-control ACE for this process user.
            let sddl = wide(OsStr::new(&format!("D:P(A;OICI;FA;;;{sid})")));
            let mut descriptor = ptr::null_mut();
            if unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    ptr::null_mut(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut present = 0;
            let mut dacl = ptr::null_mut();
            let mut defaulted = 0;
            if unsafe {
                GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted)
            } == 0
                || present == 0
                || dacl.is_null()
            {
                unsafe { LocalFree(descriptor) };
                return Err(failure("Could not build private archive DACL"));
            }
            Ok(Self { descriptor, dacl })
        }

        fn apply(&self, handle: HANDLE) -> io::Result<()> {
            let code = unsafe {
                SetSecurityInfo(
                    handle,
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    self.dacl,
                    ptr::null_mut(),
                )
            };
            if code == 0 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(code as i32))
            }
        }
    }

    fn inspect(handle: HANDLE, directory: bool) -> io::Result<()> {
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { mem::zeroed() };
        if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(failure("Archive path cannot be a reparse point"));
        }
        if (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory {
            return Err(failure("Invalid archive path type"));
        }
        if !directory && info.nNumberOfLinks != 1 {
            return Err(failure("Archive files cannot be hard links"));
        }
        Ok(())
    }

    fn open(path: &Path, directory: bool) -> io::Result<Handle> {
        let path = wide(path.as_os_str());
        let flags = FILE_FLAG_OPEN_REPARSE_POINT
            | if directory {
                FILE_FLAG_BACKUP_SEMANTICS
            } else {
                0
            };
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                MAXIMUM_ALLOWED,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                flags,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let handle = Handle(handle);
        inspect(handle.0, directory)?;
        Ok(handle)
    }

    pub(super) fn secure_root(path: &Path) -> io::Result<()> {
        let acl = PrivateAcl::new()?;
        let path_wide = wide(path.as_os_str());
        let attributes = SECURITY_ATTRIBUTES {
            nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: acl.descriptor,
            bInheritHandle: 0,
        };
        if unsafe { CreateDirectoryW(path_wide.as_ptr(), &attributes) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_ALREADY_EXISTS as i32) {
                return Err(error);
            }
        }
        let handle = open(path, true)?;
        acl.apply(handle.0)
    }

    pub(super) fn inspect_open_file(file: &File) -> io::Result<()> {
        inspect(file.as_raw_handle(), false)
    }

    pub(super) fn secure_open_file(file: &File) -> io::Result<()> {
        inspect_open_file(file)?;
        PrivateAcl::new()?.apply(file.as_raw_handle())
    }

    pub(super) fn secure_existing_file(path: &Path) -> io::Result<()> {
        let handle = open(path, false)?;
        PrivateAcl::new()?.apply(handle.0)
    }

    #[cfg(test)]
    pub(super) fn assert_owner_only(path: &Path, directory: bool) -> io::Result<()> {
        use windows_sys::Win32::Security::{
            Authorization::GetSecurityInfo, GetAce, GetSecurityDescriptorControl,
            ACCESS_ALLOWED_ACE, SE_DACL_PROTECTED,
        };
        use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
        let handle = open(path, directory)?;
        let mut descriptor = ptr::null_mut();
        let mut dacl = ptr::null_mut();
        let code = unsafe {
            GetSecurityInfo(
                handle.0,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let result = (|| {
            let mut control = 0u16;
            let mut revision = 0u32;
            if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            if control & SE_DACL_PROTECTED == 0
                || dacl.is_null()
                || unsafe { (*dacl).AceCount } != 1
            {
                return Err(failure("Archive DACL is not protected owner-only"));
            }
            let mut ace = ptr::null_mut();
            if unsafe { GetAce(dacl, 0, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let ace = unsafe { &*(ace.cast::<ACCESS_ALLOWED_ACE>()) };
            if ace.Header.AceType != 0 || ace.Mask & FILE_ALL_ACCESS != FILE_ALL_ACCESS {
                return Err(failure("Archive owner does not have full control"));
            }
            let ace_sid = ptr::addr_of!(ace.SidStart).cast_mut().cast();
            if sid_string(ace_sid)? != owner_sid_string()? {
                return Err(failure("Archive DACL grants a different principal"));
            }
            Ok(())
        })();
        unsafe { LocalFree(descriptor) };
        result
    }

    #[cfg(test)]
    pub(super) fn dacl_sddl(path: &Path, directory: bool) -> io::Result<String> {
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo,
        };
        let handle = open(path, directory)?;
        let mut descriptor = ptr::null_mut();
        let code = unsafe {
            GetSecurityInfo(
                handle.0,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let mut text = ptr::null_mut();
        let mut len = 0;
        let result = if unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                &mut len,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            String::from_utf16(unsafe { std::slice::from_raw_parts(text, len as usize) })
                .map_err(io::Error::other)
        };
        if !text.is_null() {
            unsafe { LocalFree(text.cast()) };
        }
        unsafe { LocalFree(descriptor) };
        result
    }
}

impl RecordingArchive {
    pub fn new(root: PathBuf) -> Self {
        #[cfg(windows)]
        let root = root
            .parent()
            .zip(root.file_name())
            .and_then(|(parent, name)| {
                fs::canonicalize(parent)
                    .ok()
                    .map(|parent| parent.join(name))
            })
            .unwrap_or(root);
        let archive = Self {
            root,
            active: Arc::new(Mutex::new(HashSet::new())),
            policy_gate: Arc::new(Mutex::new(())),
            #[cfg(windows)]
            acl_migrated: Arc::new(Mutex::new(false)),
        };
        if let Err(error) = archive.cleanup() {
            tracing::warn!("Could not clean expired successful recordings at startup: {error}");
        }
        archive
    }

    /// The host can call this from a 60-second app-lifetime timer.
    pub fn cleanup(&self) -> io::Result<()> {
        self.prepare()?;
        self.cleanup_success()
    }

    fn prepare(&self) -> io::Result<()> {
        if !self.root.is_absolute() {
            return Err(failure("Recovery directory must be absolute"));
        }
        #[cfg(not(windows))]
        fs::create_dir_all(&self.root)?;
        #[cfg(windows)]
        windows_private_acl::secure_root(&self.root)?;
        if fs::symlink_metadata(&self.root)?.file_type().is_symlink() {
            return Err(failure("Recovery directory cannot be a symbolic link"));
        }
        let parent = self
            .root
            .parent()
            .ok_or_else(|| failure("Invalid recovery root"))?;
        let name = self
            .root
            .file_name()
            .ok_or_else(|| failure("Invalid recovery root"))?;
        if fs::canonicalize(&self.root)? != fs::canonicalize(parent)?.join(name) {
            return Err(failure("Recovery directory resolved outside its parent"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700))?;
        }
        #[cfg(windows)]
        {
            let mut migrated = self
                .acl_migrated
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if !*migrated {
                for item in fs::read_dir(&self.root)? {
                    let item = item?;
                    let name = item.file_name();
                    let Some(name) = name.to_str() else { continue };
                    let id = name
                        .strip_suffix(".wav")
                        .or_else(|| name.strip_suffix(".txt"))
                        .or_else(|| name.strip_suffix(".success.json"))
                        .or_else(|| name.strip_suffix(".pending.json"))
                        .or_else(|| name.strip_suffix(".failed.json"));
                    if name == POLICY_FILE || id.is_some_and(|id| self.path(id, "wav").is_ok()) {
                        windows_private_acl::secure_existing_file(&item.path())?;
                    }
                }
                *migrated = true;
            }
        }
        Ok(())
    }

    fn path(&self, id: &str, extension: &str) -> io::Result<PathBuf> {
        let parsed =
            uuid::Uuid::parse_str(id).map_err(|_| failure("Invalid recording identifier"))?;
        if parsed.to_string() != id {
            return Err(failure("Invalid recording identifier"));
        }
        Ok(self.root.join(format!("{id}.{extension}")))
    }

    fn claim(&self, id: &str) -> io::Result<Lease> {
        self.path(id, "wav")?;
        if !self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(id.to_string())
        {
            return Err(failure("This recording is still in use"));
        }
        Ok(Lease {
            id: id.to_string(),
            archive: self.clone(),
        })
    }

    pub fn begin(&self) -> io::Result<RecordingJournal> {
        self.prepare()?;
        self.cleanup_success()?;
        // A full store never blocks recording: the oldest saved recordings make room.
        loop {
            let entries = self.entries()?;
            let bytes = fs::read_dir(&self.root)?.try_fold(0u64, |total, entry| {
                Ok::<_, io::Error>(total.saturating_add(entry?.metadata()?.len()))
            })?;
            if entries.len() < MAX_ENTRIES && bytes.saturating_add(MAX_PCM as u64) <= MAX_STORAGE {
                break;
            }
            // `entries` is newest first; recordings still in use are never removed.
            let Some(oldest) = entries
                .iter()
                .rev()
                .find(|entry| (entry.success || entry.status == "pending") && !entry.active)
                .or_else(|| entries.iter().rev().find(|entry| !entry.active))
            else {
                return Err(failure(
                    "Recovery storage is full of recordings still in use.",
                ));
            };
            tracing::info!("Recovery storage full; removing the oldest saved recording");
            self.delete(&oldest.id)?;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let lease = self.claim(&id)?;
        let mut file = private_file(&self.path(&id, "wav")?, true)?;
        file.write_all(&crate::stt::whisper_compat::WhisperCompatProvider::build_wav(&[], 16000))?;
        Ok(RecordingJournal {
            archive: self.clone(),
            lease,
            file: Some(file),
            bytes: 0,
            checkpoint_bytes: 0,
            discarded: false,
        })
    }

    pub fn entries(&self) -> io::Result<Vec<ArchivedRecording>> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        self.prepare()?;
        self.cleanup_success()?;
        self.raw_entries()
    }

    fn raw_entries(&self) -> io::Result<Vec<ArchivedRecording>> {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut result = Vec::new();
        for item in fs::read_dir(&self.root)? {
            let item = item?;
            let path = item.path();
            if path.extension().and_then(|value| value.to_str()) != Some("wav")
                || !item.file_type()?.is_file()
            {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|value| value.to_str()) else {
                continue;
            };
            if self.path(id, "wav").is_err() {
                continue;
            }
            let metadata = item.metadata()?;
            let success = self.success_metadata(id)?;
            let pending = if success.is_some() {
                None
            } else {
                self.pending_metadata(id)?
            };
            let text_path = self.path(id, "txt")?;
            let transcript = match fs::symlink_metadata(&text_path) {
                Ok(metadata) if metadata.is_file() && metadata.len() <= 1024 * 1024 => {
                    String::from_utf8(private_read(&text_path, 1024 * 1024)?)
                        .map_err(io::Error::other)?
                }
                _ => String::new(),
            };
            let created: chrono::DateTime<chrono::Utc> =
                metadata.created().or_else(|_| metadata.modified())?.into();
            result.push(ArchivedRecording {
                id: id.to_string(),
                created_at: created.to_rfc3339(),
                duration_seconds: metadata.len().saturating_sub(44) / 32000,
                transcript,
                active: active.contains(id),
                success: success.is_some(),
                expires_at: success
                    .as_ref()
                    .map(|value| value.expires_at)
                    .or_else(|| pending.as_ref().map(|value| value.expires_at))
                    .and_then(|expiry| {
                        chrono::DateTime::<chrono::Utc>::from_timestamp(expiry, 0)
                            .map(|time| time.to_rfc3339())
                    }),
                status: if success.is_some() {
                    "successful"
                } else if pending.is_some() {
                    "pending"
                } else if active.contains(id) {
                    "active"
                } else {
                    "failed"
                },
            });
        }
        result.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        Ok(result)
    }

    fn read_pcm(&self, id: &str) -> io::Result<Vec<u8>> {
        let path = self.path(id, "wav")?;
        let success = self.success_metadata(id)?;
        let pending = if success.is_none() {
            self.pending_metadata(id)?
        } else {
            None
        };
        let bounded = success
            .as_ref()
            .map(|record| (record.completed_at, record.expires_at))
            .or_else(|| {
                pending
                    .as_ref()
                    .map(|record| (record.started_at, record.expires_at))
            });
        if let Some((start, expiry)) = bounded {
            let now = chrono::Utc::now().timestamp();
            let policy = self.success_policy()?;
            if expiry <= now
                || start > now.saturating_add(300)
                || policy
                    .limits()
                    .is_none_or(|(_, ttl)| start.saturating_add(ttl) <= now)
            {
                return Err(failure("Successful recording has expired"));
            }
        }
        let metadata = fs::symlink_metadata(&path)?;
        if !metadata.is_file() || !(46..=MAX_PCM as u64 + 44).contains(&metadata.len()) {
            return Err(failure("Invalid recovery audio size"));
        }
        let wav = private_read(&path, MAX_PCM as u64 + 44)?;
        let expected = crate::stt::whisper_compat::WhisperCompatProvider::build_wav(&[], 16000);
        if wav[..4] != expected[..4] || wav[8..40] != expected[8..40] {
            return Err(failure("Invalid recovery audio format"));
        }
        let complete_end = wav.len() - (wav.len() - 44) % 2;
        Ok(wav[44..complete_end].to_vec())
    }

    fn save_transcript(&self, id: &str, text: &str) -> io::Result<()> {
        if text.len() > 1024 * 1024 {
            return Err(failure("Recovery transcript is too large"));
        }
        let mut file = private_file(&self.path(id, "txt")?, false)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    }

    fn delete_files(&self, id: &str) -> io::Result<()> {
        for extension in ["wav", "txt", SUCCESS_SUFFIX, PENDING_SUFFIX, FAILED_SUFFIX] {
            match fs::remove_file(self.path(id, extension)?) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn delete(&self, id: &str) -> io::Result<()> {
        self.prepare()?;
        let _lease = self.claim(id)?;
        self.delete_files(id)
    }

    fn policy_path(&self) -> PathBuf {
        self.root.join(POLICY_FILE)
    }

    pub fn success_policy(&self) -> io::Result<SuccessRecordingPolicy> {
        let _gate = self
            .policy_gate
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.read_success_policy_unlocked()
    }

    fn read_success_policy_unlocked(&self) -> io::Result<SuccessRecordingPolicy> {
        self.prepare()?;
        let path = self.policy_path();
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                Ok(SuccessRecordingPolicy::default())
            }
            Err(error) => Err(error),
            Ok(metadata) if metadata.is_file() && metadata.len() <= 128 => {
                serde_json::from_slice(&private_read(&path, 128)?).map_err(io::Error::other)
            }
            Ok(_) => Err(failure("Invalid success recording policy file")),
        }
    }

    pub fn set_success_policy(&self, policy: SuccessRecordingPolicy) -> io::Result<()> {
        {
            let _gate = self
                .policy_gate
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            self.prepare()?;
            let mut file = private_file(&self.policy_path(), false)?;
            serde_json::to_writer(&mut file, &policy)?;
            file.sync_all()?;
        }
        self.cleanup_success()
    }

    fn success_metadata(&self, id: &str) -> io::Result<Option<SuccessMetadata>> {
        let path = self.path(id, SUCCESS_SUFFIX)?;
        let metadata = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        if !metadata.is_file() || metadata.len() > 256 {
            return Err(failure("Invalid success recording metadata"));
        }
        let record: SuccessMetadata = serde_json::from_slice(&private_read(&path, 256)?)?;
        if record.version != 1
            || record.completed_at <= 0
            || record.expires_at <= record.completed_at
            || record.expires_at - record.completed_at > 24 * 60 * 60
            || chrono::DateTime::<chrono::Utc>::from_timestamp(record.expires_at, 0).is_none()
        {
            return Err(failure("Invalid success recording expiry"));
        }
        Ok(Some(record))
    }

    fn pending_metadata(&self, id: &str) -> io::Result<Option<PendingMetadata>> {
        let path = self.path(id, PENDING_SUFFIX)?;
        let metadata = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        if !metadata.is_file() || metadata.len() > 256 {
            return Err(failure("Invalid pending recording metadata"));
        }
        let record: PendingMetadata = serde_json::from_slice(&private_read(&path, 256)?)?;
        if record.version != 1
            || record.started_at <= 0
            || record.expires_at <= record.started_at
            || record.expires_at - record.started_at > 24 * 60 * 60
            || chrono::DateTime::<chrono::Utc>::from_timestamp(record.expires_at, 0).is_none()
        {
            return Err(failure("Invalid pending recording expiry"));
        }
        Ok(Some(record))
    }

    fn cleanup_success(&self) -> io::Result<()> {
        let policy = match self.success_policy() {
            Ok(policy) => policy,
            Err(error) => {
                tracing::warn!(
                    "Invalid success recording policy; removing retained successes: {error}"
                );
                SuccessRecordingPolicy::Off
            }
        };
        let now = chrono::Utc::now().timestamp();
        let mut bounded = Vec::new();
        let mut ids = HashSet::new();
        for item in fs::read_dir(&self.root)? {
            let item = item?;
            let name = item.file_name();
            if let Some(name) = name.to_str() {
                let id = name
                    .strip_suffix(".success.json")
                    .or_else(|| name.strip_suffix(".pending.json"));
                if let Some(id) = id.filter(|id| self.path(id, "wav").is_ok()) {
                    ids.insert(id.to_string());
                }
            }
        }
        for id in ids {
            let active = self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&id);
            let success = self.success_metadata(&id);
            let pending = self.pending_metadata(&id);
            let failed_marker = fs::symlink_metadata(self.path(&id, FAILED_SUFFIX)?).is_ok();
            let state = match (&success, &pending) {
                (Ok(Some(record)), _) => Some((record.completed_at, record.expires_at)),
                (Ok(None), Ok(Some(record))) if !failed_marker => {
                    Some((record.started_at, record.expires_at))
                }
                _ => None,
            };
            let invalid = state.is_none();
            let should_delete = invalid
                || state.is_some_and(|(start, expiry)| {
                    policy == SuccessRecordingPolicy::Off
                        || expiry <= now
                        || start > now.saturating_add(300)
                        || policy
                            .limits()
                            .is_some_and(|(_, ttl)| start.saturating_add(ttl) <= now)
                });
            if should_delete {
                if active {
                    continue;
                }
                if invalid {
                    tracing::warn!(
                        "Invalid bounded recording metadata for {id}; removing recording"
                    );
                }
                self.delete(&id)?;
            } else if let Some((start, _)) = state {
                if success.as_ref().is_ok_and(Option::is_some)
                    && pending.as_ref().is_ok_and(Option::is_some)
                {
                    // Success was made durable before removal of its older pending marker.
                    fs::remove_file(self.path(&id, PENDING_SUFFIX)?)?;
                }
                bounded.push((id, start, active));
            }
        }
        if let Some((limit, _)) = policy.limits() {
            bounded.sort_by_key(|(_, started_at, _)| *started_at);
            let mut excess = bounded.len().saturating_sub(limit);
            for (id, _, active) in bounded {
                if excess == 0 {
                    break;
                }
                if !active {
                    self.delete(&id)?;
                    excess -= 1;
                }
            }
        }
        Ok(())
    }

    fn cleanup_released(&self, id: &str) -> io::Result<()> {
        let success = self.success_metadata(id)?;
        let pending = self.pending_metadata(id)?;
        if success.is_none() && pending.is_none() {
            return Ok(());
        }
        let policy = self.success_policy().unwrap_or(SuccessRecordingPolicy::Off);
        let now = chrono::Utc::now().timestamp();
        let (start, expiry) = success
            .as_ref()
            .map(|record| (record.completed_at, record.expires_at))
            .or_else(|| {
                pending
                    .as_ref()
                    .map(|record| (record.started_at, record.expires_at))
            })
            .ok_or_else(|| failure("Missing bounded recording metadata"))?;
        if policy == SuccessRecordingPolicy::Off
            || expiry <= now
            || start > now.saturating_add(300)
            || policy
                .limits()
                .is_some_and(|(_, ttl)| start.saturating_add(ttl) <= now)
        {
            self.delete(id)?;
        }
        Ok(())
    }
}

impl RecordingJournal {
    /// Durable privacy marker before any output can be delivered. A crash leaves a bounded
    /// uncertain entry; an explicit output failure converts it to a failure journal.
    pub fn mark_pending_output(&self) -> io::Result<()> {
        if self.discarded {
            return Err(failure("Recording was cancelled"));
        }
        self.archive.prepare()?;
        if self.archive.pending_metadata(&self.lease.id)?.is_some() {
            return Ok(());
        }
        let ttl = self
            .archive
            .success_policy()?
            .limits()
            .map(|(_, ttl)| ttl)
            .unwrap_or(24 * 60 * 60);
        let started_at = chrono::Utc::now().timestamp();
        let record = PendingMetadata {
            version: 1,
            started_at,
            expires_at: started_at + ttl,
        };
        let path = self.archive.path(&self.lease.id, PENDING_SUFFIX)?;
        let result = (|| {
            let mut file = private_file(&path, true)?;
            serde_json::to_writer(&mut file, &record)?;
            file.sync_all()
        })();
        if result.is_err() {
            if let Err(error) = fs::remove_file(&path) {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!("Could not remove incomplete pending marker: {error}");
                }
            }
        }
        result
    }

    /// A known failed output keeps the original audio under the existing recovery policy.
    pub fn clear_pending_failed(&self) -> io::Result<()> {
        if self.discarded {
            return Ok(());
        }
        if self.archive.pending_metadata(&self.lease.id)?.is_none() {
            return Ok(());
        }
        fs::rename(
            self.archive.path(&self.lease.id, PENDING_SUFFIX)?,
            self.archive.path(&self.lease.id, FAILED_SUFFIX)?,
        )
    }

    /// Called only after the pipeline has confirmed insertion or copy.
    pub fn mark_success(&mut self) -> io::Result<()> {
        if self.discarded {
            return Err(failure("Recording was cancelled"));
        }
        if let Err(error) = self.finish_audio() {
            if let Err(cleanup_error) = self.discard() {
                tracing::error!(
                    "Could not discard successful recording after checkpoint error: {cleanup_error}"
                );
            }
            return Err(error);
        }
        // Serialize the policy read and success-sidecar write against a concurrent Off setter.
        let result = (|| {
            let _gate = self
                .archive
                .policy_gate
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let policy = self.archive.read_success_policy_unlocked()?;
            let Some((_, ttl)) = policy.limits() else {
                return Ok(false);
            };
            let completed_at = chrono::Utc::now().timestamp();
            let record = SuccessMetadata {
                version: 1,
                completed_at,
                expires_at: completed_at + ttl,
            };
            let path = self.archive.path(&self.lease.id, SUCCESS_SUFFIX)?;
            let mut file = private_file(&path, true)?;
            serde_json::to_writer(&mut file, &record)?;
            file.sync_all()?;
            match fs::remove_file(self.archive.path(&self.lease.id, PENDING_SUFFIX)?) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            Ok(true)
        })();
        let retained = match result {
            Ok(retained) => retained,
            Err(error) => {
                if let Err(cleanup_error) = self.discard() {
                    tracing::error!(
                        "Could not discard successful recording after metadata error: {cleanup_error}"
                    );
                }
                return Err(error);
            }
        };
        if !retained {
            return self.discard();
        }
        if let Err(error) = self.archive.cleanup_success() {
            // A confirmed recording without durable expiry must never remain saved.
            if let Err(cleanup_error) = self.discard() {
                tracing::error!(
                    "Could not discard successful recording after metadata error: {cleanup_error}"
                );
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn append(&mut self, pcm: &[u8]) -> io::Result<()> {
        if self.discarded {
            return Err(failure("Recording was cancelled"));
        }
        if self.bytes.saturating_add(pcm.len()) > MAX_PCM || !pcm.len().is_multiple_of(2) {
            return Err(failure("Recovery PCM limit exceeded"));
        }
        self.file
            .as_mut()
            .ok_or_else(|| failure("Recording already stopped"))?
            .write_all(pcm)?;
        self.bytes += pcm.len();
        if self.bytes - self.checkpoint_bytes >= 32_000 {
            self.checkpoint()?;
        }
        Ok(())
    }

    fn checkpoint(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            file.seek(SeekFrom::Start(4))?;
            file.write_all(&(self.bytes as u32 + 36).to_le_bytes())?;
            file.seek(SeekFrom::Start(40))?;
            file.write_all(&(self.bytes as u32).to_le_bytes())?;
            file.seek(SeekFrom::End(0))?;
            file.sync_data()?;
            self.checkpoint_bytes = self.bytes;
        }
        Ok(())
    }

    pub fn finish_audio(&mut self) -> io::Result<()> {
        self.checkpoint()?;
        self.file = None;
        Ok(())
    }

    pub fn save_transcript(&self, text: &str) -> io::Result<()> {
        if self.discarded {
            return Ok(());
        }
        self.archive.save_transcript(&self.lease.id, text)
    }

    pub fn discard(&mut self) -> io::Result<()> {
        self.file = None;
        self.discarded = true;
        self.archive.delete_files(&self.lease.id)
    }
}

impl Drop for RecordingJournal {
    fn drop(&mut self) {
        if let Err(error) = self.finish_audio() {
            tracing::error!("Recovery audio checkpoint failed: {error}");
        }
        if !self.discarded {
            if let Err(error) = self.clear_pending_failed() {
                tracing::error!("Could not preserve unfinished recording as failed: {error}");
            }
        }
    }
}

#[tauri::command]
pub fn list_recording_archives(
    window: tauri::WebviewWindow,
    store: tauri::State<'_, RecordingArchive>,
) -> Result<Vec<ArchivedRecording>, String> {
    require_main_window(&window)?;
    store.entries().map_err(|error| error.to_string())
}

fn require_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("Only the main window can access recording archives".into())
    }
}

#[tauri::command]
pub fn get_success_recording_policy(
    window: tauri::WebviewWindow,
    store: tauri::State<'_, RecordingArchive>,
) -> Result<SuccessRecordingPolicy, String> {
    require_main_window(&window)?;
    store.success_policy().map_err(|error| error.to_string())
}

#[tauri::command]
pub fn set_success_recording_policy(
    window: tauri::WebviewWindow,
    store: tauri::State<'_, RecordingArchive>,
    policy: SuccessRecordingPolicy,
) -> Result<(), String> {
    require_main_window(&window)?;
    store
        .set_success_policy(policy)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn delete_recording_archive(
    window: tauri::WebviewWindow,
    store: tauri::State<'_, RecordingArchive>,
    id: String,
) -> Result<(), String> {
    require_main_window(&window)?;
    store.delete(&id).map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn copy_recording_transcript(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    id: String,
) -> Result<(), String> {
    require_main_window(&window)?;
    use tauri_plugin_clipboard_manager::ClipboardExt;
    let store = app.state::<RecordingArchive>();
    let entry = store
        .entries()
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|entry| entry.id == id && !entry.transcript.is_empty())
        .ok_or("No saved transcript")?;
    app.clipboard()
        .write_text(entry.transcript)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn open_recording_archive_folder(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    require_main_window(&window)?;
    use tauri_plugin_opener::OpenerExt;
    let store = app.state::<RecordingArchive>();
    store.cleanup().map_err(|error| error.to_string())?;
    app.opener()
        .open_path(store.root.to_string_lossy(), None::<&str>)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn retry_recording_archive(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    id: String,
    allow_external: Option<bool>,
) -> Result<String, String> {
    require_main_window(&window)?;
    let store = app.state::<RecordingArchive>().inner().clone();
    let config = app
        .state::<crate::storage::ConfigManager>()
        .load()
        .await
        .map_err(|error| error.to_string())?
        .effective_engine_config();
    validate_retry_destination(&config, allow_external)?;
    if config.stt_provider != crate::stt::config::CUSTOM_WHISPER_PROVIDER
        && config.stt_provider != crate::engine_profile::OPENAI_CREDENTIAL
        && config.stt_provider != crate::stt::gemini_live::MODEL
    {
        return Err("Retry requires a local engine, Gemini Live or GPT Transcribe. The original WAV remains available in the recovery folder.".into());
    }
    let token_store = app.state::<crate::SessionTokenStore>();
    let crate::stt::setup::SttSetup {
        stt_config,
        custom_whisper,
    } = crate::stt::setup::resolve_stt_setup(
        &config,
        &crate::stt::setup::AppSttSecrets(&token_store),
        None,
        chrono::Utc::now().timestamp(),
    )
    .map_err(|error| match error {
        crate::stt::setup::SttSetupError::SecretUnavailable(error) => error.to_string(),
        crate::stt::setup::SttSetupError::MissingApiKey => {
            "STT API key is not configured. Please set it in Settings -> Speech Recognition."
                .to_string()
        }
        crate::stt::setup::SttSetupError::InvalidCustomWhisper(message) => message,
    })?;
    let mut provider = crate::stt::create_provider(
        &config.stt_provider,
        custom_whisper,
        Some(app.state::<reqwest::Client>().inner().clone()),
    )
    .map_err(|error| error.to_string())?;
    let options = (config.stt_custom_preset == crate::stt::config::ULTRA_REMOTE_STT_PRESET)
        .then_some(crate::stt::RemotePolishOptions {
            style: config.polish_style,
            enabled: false,
        });
    transcribe_saved_audio(&store, &id, provider.as_mut(), &stt_config, options).await
}

fn validate_retry_destination(
    config: &crate::storage::AppConfig,
    allow_external: Option<bool>,
) -> Result<(), String> {
    if config.stt_provider == crate::stt::gemini_live::MODEL && allow_external != Some(true) {
        return Err(
            "Confirm sending this saved recording to Google; API usage charges may apply".into(),
        );
    }
    if config.stt_provider == crate::engine_profile::OPENAI_CREDENTIAL
        && allow_external != Some(true)
    {
        return Err(
            "Confirm sending this saved recording to OpenAI; API usage charges may apply".into(),
        );
    }
    Ok(())
}

async fn transcribe_saved_audio(
    store: &RecordingArchive,
    id: &str,
    provider: &mut dyn crate::stt::SttProvider,
    config: &crate::stt::SttConfig,
    options: Option<crate::stt::RemotePolishOptions>,
) -> Result<String, String> {
    store.cleanup().map_err(|error| error.to_string())?;
    let _lease = store.claim(id).map_err(|error| error.to_string())?;
    let pcm = store.read_pcm(id).map_err(|error| error.to_string())?;
    let work = async {
        provider.connect(config).await?;
        if let Some(options) = options {
            provider.set_remote_polish(&options);
        }
        provider.send_audio(&pcm).await?;
        provider.disconnect().await
    };
    let budget = crate::stt::processing_budget::finalize(
        crate::stt::processing_budget::pcm_seconds(pcm.len(), 16000),
    );
    let text = tokio::time::timeout(budget, work)
        .await
        .map_err(|_| "Transcription timed out; original audio is preserved".to_string())?
        .map_err(|error| error.to_string())?
        .filter(|text| !text.trim().is_empty())
        .ok_or("No speech recognized; original audio is preserved")?;
    store
        .save_transcript(id, &text)
        .map_err(|error| error.to_string())?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_audio_requires_explicit_consent_for_openai_only() {
        let mut config = crate::storage::AppConfig::default();
        assert!(validate_retry_destination(&config, None).is_ok());
        config.engine_mode = crate::engine_profile::OPENAI_ENGINE.into();
        let config = config.effective_engine_config();
        assert!(validate_retry_destination(&config, None).is_err());
        assert!(validate_retry_destination(&config, Some(false)).is_err());
        assert!(validate_retry_destination(&config, Some(true)).is_ok());
    }

    struct RetryProvider {
        fail: bool,
        received: Vec<u8>,
        options: Option<crate::stt::RemotePolishOptions>,
    }

    #[async_trait::async_trait]
    impl crate::stt::SttProvider for RetryProvider {
        async fn connect(
            &mut self,
            _: &crate::stt::SttConfig,
        ) -> Result<(), crate::error::AppError> {
            Ok(())
        }
        async fn send_audio(&mut self, pcm: &[u8]) -> Result<(), crate::error::AppError> {
            self.received.extend_from_slice(pcm);
            Ok(())
        }
        async fn recv_transcript(
            &mut self,
        ) -> Result<Option<crate::stt::TranscriptEvent>, crate::error::AppError> {
            Ok(None)
        }
        async fn disconnect(&mut self) -> Result<Option<String>, crate::error::AppError> {
            if self.fail {
                Err(crate::error::AppError::Config("server unavailable".into()))
            } else {
                Ok(Some("재전사한 원문".into()))
            }
        }
        fn set_remote_polish(&mut self, options: &crate::stt::RemotePolishOptions) {
            self.options = Some(options.clone());
        }
        fn name(&self) -> &str {
            "recovery-test"
        }
    }

    #[tokio::test]
    async fn failed_retry_preserves_audio_and_text_then_success_keeps_audio_until_explicit_delete()
    {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 2, 3, 4]).unwrap();
        journal.save_transcript("기존 원문").unwrap();
        drop(journal);
        let mut provider = RetryProvider {
            fail: true,
            received: vec![],
            options: None,
        };
        let config = crate::stt::SttConfig::default();
        assert!(
            transcribe_saved_audio(&store, &id, &mut provider, &config, None)
                .await
                .is_err()
        );
        assert_eq!(store.read_pcm(&id).unwrap(), vec![1, 2, 3, 4]);
        let entries = store.entries().unwrap();
        assert_eq!(entries[0].transcript, "기존 원문");
        assert!(!entries[0].active);
        provider.fail = false;
        provider.received.clear();
        let options = crate::stt::RemotePolishOptions {
            style: "minimal".into(),
            enabled: false,
        };
        assert_eq!(
            transcribe_saved_audio(&store, &id, &mut provider, &config, Some(options))
                .await
                .unwrap(),
            "재전사한 원문"
        );
        assert_eq!(provider.received, vec![1, 2, 3, 4]);
        assert!(!provider.options.unwrap().enabled);
        assert_eq!(store.entries().unwrap()[0].transcript, "재전사한 원문");
        assert_eq!(store.read_pcm(&id).unwrap(), vec![1, 2, 3, 4]);
        store.delete(&id).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    fn archive() -> RecordingArchive {
        RecordingArchive::new(
            std::env::temp_dir().join(format!("ultra-stt-recovery-test-{}", uuid::Uuid::new_v4())),
        )
    }

    #[test]
    fn ten_minute_audio_survives_failure_and_app_restart_with_exact_bytes() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        let chunk: Vec<u8> = (0..32000).map(|index| (index % 253) as u8).collect();
        for _ in 0..600 {
            journal.append(&chunk).unwrap();
        }
        assert!(store.delete(&id).is_err());
        journal.finish_audio().unwrap();
        journal
            .save_transcript("전사 후 다듬기 실패에도 이 원문을 보존")
            .unwrap();
        drop(journal);
        let restarted = RecordingArchive::new(store.root.clone());
        let audio = restarted.read_pcm(&id).unwrap();
        assert_eq!(audio, chunk.repeat(600));
        let entries = restarted.entries().unwrap();
        assert_eq!(entries[0].duration_seconds, 600);
        assert!(!entries[0].active);
        assert_eq!(
            entries[0].transcript,
            "전사 후 다듬기 실패에도 이 원문을 보존"
        );
        restarted.delete(&id).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn success_or_explicit_cancel_removes_only_the_owned_recording() {
        let store = archive();
        let mut first = store.begin().unwrap();
        let mut second = store.begin().unwrap();
        first.append(&[1, 0]).unwrap();
        second.append(&[2, 0]).unwrap();
        first.discard().unwrap();
        assert!(first.append(&[3, 0]).is_err());
        first.save_transcript("late result").unwrap();
        assert_eq!(store.entries().unwrap().len(), 1);
        second.discard().unwrap();
        drop(first);
        drop(second);
        assert!(store.entries().unwrap().is_empty());
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn successful_audio_is_marked_with_expiry_and_survives_restart() {
        let store = archive();
        assert_eq!(
            store.success_policy().unwrap(),
            SuccessRecordingPolicy::Recent20Day24
        );
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0, 2, 0]).unwrap();
        journal.save_transcript("partial STT text").unwrap();
        journal.mark_success().unwrap();
        drop(journal);
        let metadata = store.success_metadata(&id).unwrap().unwrap();
        assert_eq!(metadata.expires_at - metadata.completed_at, 24 * 60 * 60);
        let restarted = RecordingArchive::new(store.root.clone());
        let entries = restarted.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].success);
        assert_eq!(entries[0].status, "successful");
        assert!(entries[0].expires_at.is_some());
        assert_eq!(entries[0].transcript, "partial STT text");
        assert_eq!(restarted.read_pcm(&id).unwrap(), vec![1, 0, 2, 0]);
        restarted.delete(&id).unwrap();
        assert!(!restarted.path(&id, SUCCESS_SUFFIX).unwrap().exists());
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn interrupted_output_transition_stays_bounded_after_restart() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0]).unwrap();
        journal.mark_pending_output().unwrap();
        journal.finish_audio().unwrap();
        // Simulates an abrupt process exit: no RecordingJournal::drop runs.
        std::mem::forget(journal);
        let restarted = RecordingArchive::new(store.root.clone());
        let entries = restarted.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, "pending");
        assert!(entries[0].expires_at.is_some());
        restarted
            .set_success_policy(SuccessRecordingPolicy::Off)
            .unwrap();
        assert!(!restarted.path(&id, "wav").unwrap().exists());
        fs::remove_file(restarted.policy_path()).unwrap();
        fs::remove_dir(&restarted.root).unwrap();
    }

    #[test]
    fn normal_early_failure_converts_pending_to_unbounded_recovery() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[2, 0]).unwrap();
        journal.mark_pending_output().unwrap();
        // An early STT/capture error drops the journal without a polish outcome.
        drop(journal);
        let restarted = RecordingArchive::new(store.root.clone());
        assert!(!restarted.path(&id, PENDING_SUFFIX).unwrap().exists());
        assert!(restarted.path(&id, FAILED_SUFFIX).unwrap().exists());
        assert_eq!(restarted.entries().unwrap()[0].status, "failed");
        restarted
            .set_success_policy(SuccessRecordingPolicy::Off)
            .unwrap();
        assert_eq!(restarted.read_pcm(&id).unwrap(), vec![2, 0]);
        restarted.delete(&id).unwrap();
        fs::remove_file(restarted.policy_path()).unwrap();
        fs::remove_dir(&restarted.root).unwrap();
    }

    #[test]
    fn successful_transition_removes_older_pending_marker() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[3, 0]).unwrap();
        journal.mark_pending_output().unwrap();
        journal.mark_success().unwrap();
        drop(journal);
        assert!(!store.path(&id, PENDING_SUFFIX).unwrap().exists());
        assert!(store.path(&id, SUCCESS_SUFFIX).unwrap().exists());
        store.delete(&id).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn policy_off_explicitly_removes_only_successful_audio() {
        let store = archive();
        let mut success = store.begin().unwrap();
        let success_id = success.lease.id.clone();
        success.append(&[1, 0]).unwrap();
        success.mark_success().unwrap();
        drop(success);
        let mut failed = store.begin().unwrap();
        let failed_id = failed.lease.id.clone();
        failed.append(&[2, 0]).unwrap();
        drop(failed);
        store
            .set_success_policy(SuccessRecordingPolicy::Off)
            .unwrap();
        let restarted = RecordingArchive::new(store.root.clone());
        assert_eq!(
            restarted.success_policy().unwrap(),
            SuccessRecordingPolicy::Off
        );
        assert!(!restarted.path(&success_id, "wav").unwrap().exists());
        assert_eq!(restarted.read_pcm(&failed_id).unwrap(), vec![2, 0]);
        restarted.delete(&failed_id).unwrap();
        fs::remove_file(restarted.policy_path()).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn expired_and_corrupt_success_metadata_fail_closed_without_touching_legacy_failure() {
        let store = archive();
        let mut success = store.begin().unwrap();
        let expired_id = success.lease.id.clone();
        success.append(&[1, 0]).unwrap();
        success.mark_success().unwrap();
        drop(success);
        let record = SuccessMetadata {
            version: 1,
            completed_at: 1,
            expires_at: 2,
        };
        let mut sidecar =
            private_file(&store.path(&expired_id, SUCCESS_SUFFIX).unwrap(), false).unwrap();
        serde_json::to_writer(&mut sidecar, &record).unwrap();
        drop(sidecar);

        let mut corrupt = store.begin().unwrap();
        let corrupt_id = corrupt.lease.id.clone();
        corrupt.append(&[2, 0]).unwrap();
        corrupt.mark_success().unwrap();
        drop(corrupt);
        fs::write(store.path(&corrupt_id, SUCCESS_SUFFIX).unwrap(), b"broken").unwrap();

        let mut failed = store.begin().unwrap();
        let failed_id = failed.lease.id.clone();
        failed.append(&[3, 0]).unwrap();
        drop(failed);
        let restarted = RecordingArchive::new(store.root.clone());
        let entries = restarted.entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, failed_id);
        assert!(!entries[0].success);
        assert!(!store.path(&expired_id, "wav").unwrap().exists());
        assert!(!store.path(&corrupt_id, "wav").unwrap().exists());
        restarted.delete(&failed_id).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn active_success_is_not_cleaned_until_lease_is_released() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0]).unwrap();
        journal.mark_success().unwrap();
        store
            .set_success_policy(SuccessRecordingPolicy::Off)
            .unwrap();
        assert!(store.path(&id, "wav").unwrap().exists());
        assert!(store.read_pcm(&id).is_err());
        assert!(store.delete(&id).is_err());
        drop(journal);
        // Lease release itself must perform the Off cleanup, without a list/timer call.
        assert!(!store.path(&id, "wav").unwrap().exists());
        assert!(store.entries().unwrap().is_empty());
        fs::remove_file(store.policy_path()).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn concurrent_cleanup_and_success_marking_finish_without_deleting_active_audio() {
        use std::sync::{mpsc, Barrier};
        use std::time::Duration;

        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0]).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let (sender, receiver) = mpsc::channel();

        let marker_barrier = barrier.clone();
        let marker_sender = sender.clone();
        let marker = std::thread::spawn(move || {
            marker_barrier.wait();
            marker_sender.send(journal.mark_success()).unwrap();
        });
        let cleaner_store = store.clone();
        let cleaner = std::thread::spawn(move || {
            barrier.wait();
            let result = (0..20).try_for_each(|_| cleaner_store.cleanup());
            sender.send(result).unwrap();
        });
        assert!(receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .is_ok());
        assert!(receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .is_ok());
        marker.join().unwrap();
        cleaner.join().unwrap();
        assert_eq!(store.read_pcm(&id).unwrap(), vec![1, 0]);
        store.delete(&id).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn off_setter_and_success_marker_serialize_and_leave_no_audio_after_lease_drop() {
        use std::sync::Barrier;

        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[4, 0]).unwrap();
        journal.mark_pending_output().unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let marker_barrier = barrier.clone();
        let marker = std::thread::spawn(move || {
            marker_barrier.wait();
            journal.mark_success().unwrap();
        });
        let setter_store = store.clone();
        let setter = std::thread::spawn(move || {
            barrier.wait();
            setter_store
                .set_success_policy(SuccessRecordingPolicy::Off)
                .unwrap();
        });
        marker.join().unwrap();
        setter.join().unwrap();
        assert_eq!(store.success_policy().unwrap(), SuccessRecordingPolicy::Off);
        assert!(!store.path(&id, "wav").unwrap().exists());
        fs::remove_file(store.policy_path()).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn success_capacity_evicts_success_before_failed_recording() {
        let store = archive();
        let mut failed = store.begin().unwrap();
        let failed_id = failed.lease.id.clone();
        failed.append(&[3, 0]).unwrap();
        drop(failed);
        for _ in 0..MAX_ENTRIES - 1 {
            let mut journal = store.begin().unwrap();
            journal.append(&[1, 0]).unwrap();
            journal.mark_success().unwrap();
        }
        let mut next = store.begin().unwrap();
        next.append(&[2, 0]).unwrap();
        drop(next);
        let entries = store.entries().unwrap();
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert!(entries.iter().any(|entry| entry.id == failed_id));
        for entry in entries {
            store.delete(&entry.id).unwrap();
        }
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn recent_five_policy_keeps_only_five_successes() {
        let store = archive();
        store
            .set_success_policy(SuccessRecordingPolicy::Recent5OneHour)
            .unwrap();
        for _ in 0..6 {
            let mut journal = store.begin().unwrap();
            journal.append(&[1, 0]).unwrap();
            journal.mark_success().unwrap();
        }
        let entries = store.entries().unwrap();
        assert_eq!(entries.len(), 5);
        assert!(entries.iter().all(|entry| entry.success));
        for entry in &entries {
            let metadata = store.success_metadata(&entry.id).unwrap().unwrap();
            assert_eq!(metadata.expires_at - metadata.completed_at, 60 * 60);
        }
        for entry in entries {
            store.delete(&entry.id).unwrap();
        }
        fs::remove_file(store.policy_path()).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_new_archive_and_files_have_owner_only_dacl_without_changing_parent() {
        let parent =
            std::env::temp_dir().join(format!("ultra-stt-acl-parent-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&parent).unwrap();
        let before = windows_private_acl::dacl_sddl(&parent, true).unwrap();
        let store = RecordingArchive::new(parent.join("recording-recovery"));
        windows_private_acl::assert_owner_only(&store.root, true).unwrap();
        store
            .set_success_policy(SuccessRecordingPolicy::Recent5OneHour)
            .unwrap();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0]).unwrap();
        journal.save_transcript("private").unwrap();
        journal.mark_pending_output().unwrap();
        windows_private_acl::assert_owner_only(&store.path(&id, PENDING_SUFFIX).unwrap(), false)
            .unwrap();
        journal.mark_success().unwrap();
        drop(journal);
        for path in [
            store.path(&id, "wav").unwrap(),
            store.path(&id, "txt").unwrap(),
            store.path(&id, SUCCESS_SUFFIX).unwrap(),
            store.policy_path(),
        ] {
            windows_private_acl::assert_owner_only(&path, false).unwrap();
        }
        assert_eq!(
            windows_private_acl::dacl_sddl(&parent, true).unwrap(),
            before
        );
        store.delete(&id).unwrap();
        fs::remove_file(store.policy_path()).unwrap();
        fs::remove_dir(&store.root).unwrap();
        fs::remove_dir(parent).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_existing_archive_files_are_migrated_without_changing_unknown_file() {
        let parent =
            std::env::temp_dir().join(format!("ultra-stt-acl-migrate-{}", uuid::Uuid::new_v4()));
        let root = parent.join("recording-recovery");
        fs::create_dir_all(&root).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let wav = root.join(format!("{id}.wav"));
        let txt = root.join(format!("{id}.txt"));
        let unknown = root.join("user-note.bin");
        fs::write(
            &wav,
            crate::stt::whisper_compat::WhisperCompatProvider::build_wav(&[1, 0], 16000),
        )
        .unwrap();
        fs::write(&txt, b"existing").unwrap();
        fs::write(&unknown, b"leave alone").unwrap();
        let unknown_acl = windows_private_acl::dacl_sddl(&unknown, false).unwrap();
        let parent_acl = windows_private_acl::dacl_sddl(&parent, true).unwrap();
        let store = RecordingArchive::new(root);
        windows_private_acl::assert_owner_only(&store.root, true).unwrap();
        windows_private_acl::assert_owner_only(&wav, false).unwrap();
        windows_private_acl::assert_owner_only(&txt, false).unwrap();
        assert_eq!(
            windows_private_acl::dacl_sddl(&unknown, false).unwrap(),
            unknown_acl
        );
        assert_eq!(
            windows_private_acl::dacl_sddl(&parent, true).unwrap(),
            parent_acl
        );
        store.delete(&id).unwrap();
        fs::remove_file(unknown).unwrap();
        fs::remove_dir(&store.root).unwrap();
        fs::remove_dir(parent).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_archive_root_reparse_point_is_rejected_without_touching_target_acl() {
        use std::os::windows::fs::symlink_dir;
        let parent =
            std::env::temp_dir().join(format!("ultra-stt-acl-link-{}", uuid::Uuid::new_v4()));
        let target = parent.join("target");
        let link = parent.join("recording-recovery");
        fs::create_dir_all(&target).unwrap();
        let target_acl = windows_private_acl::dacl_sddl(&target, true).unwrap();
        if symlink_dir(&target, &link).is_err() {
            fs::remove_dir(target).unwrap();
            fs::remove_dir(parent).unwrap();
            return; // Symlink creation needs Developer Mode or a privilege on this host.
        }
        let store = RecordingArchive::new(link.clone());
        assert!(store.begin().is_err());
        assert_eq!(
            windows_private_acl::dacl_sddl(&target, true).unwrap(),
            target_acl
        );
        fs::remove_dir(link).unwrap();
        fs::remove_dir(target).unwrap();
        fs::remove_dir(parent).unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn hardlinked_archive_file_is_not_truncated_chmodded_or_read() {
        let store = archive();
        let outside =
            std::env::temp_dir().join(format!("ultra-stt-hardlink-{}", uuid::Uuid::new_v4()));
        fs::write(&outside, b"outside content").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&outside, fs::Permissions::from_mode(0o644)).unwrap();
        }
        #[cfg(windows)]
        let outside_acl = windows_private_acl::dacl_sddl(&outside, false).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let inside = store.path(&id, "txt").unwrap();
        fs::hard_link(&outside, &inside).unwrap();
        assert!(private_file(&inside, false).is_err());
        assert!(private_read(&inside, 1024).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"outside content");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
                0o644
            );
        }
        fs::remove_file(inside).unwrap();
        #[cfg(windows)]
        assert_eq!(
            windows_private_acl::dacl_sddl(&outside, false).unwrap(),
            outside_acl
        );
        fs::remove_file(outside).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn restart_after_large_clock_rollback_discards_future_dated_success() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0]).unwrap();
        journal.mark_success().unwrap();
        drop(journal);
        let future = chrono::Utc::now().timestamp() + 3600;
        let record = SuccessMetadata {
            version: 1,
            completed_at: future,
            expires_at: future + 3600,
        };
        let mut file = private_file(&store.path(&id, SUCCESS_SUFFIX).unwrap(), false).unwrap();
        serde_json::to_writer(&mut file, &record).unwrap();
        drop(file);
        let restarted = RecordingArchive::new(store.root.clone());
        assert!(restarted.entries().unwrap().is_empty());
        assert!(!restarted.path(&id, "wav").unwrap().exists());
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn expired_success_cannot_be_read_before_cleanup() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0]).unwrap();
        journal.mark_success().unwrap();
        drop(journal);
        let record = SuccessMetadata {
            version: 1,
            completed_at: 1,
            expires_at: 2,
        };
        let mut file = private_file(&store.path(&id, SUCCESS_SUFFIX).unwrap(), false).unwrap();
        serde_json::to_writer(&mut file, &record).unwrap();
        drop(file);
        assert!(store.path(&id, "wav").unwrap().exists());
        assert!(store.read_pcm(&id).is_err());
        store.cleanup().unwrap();
        assert!(!store.path(&id, "wav").unwrap().exists());
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn corrupt_policy_fails_closed_for_success_but_keeps_legacy_failure() {
        let store = archive();
        let mut success = store.begin().unwrap();
        let success_id = success.lease.id.clone();
        success.append(&[1, 0]).unwrap();
        success.mark_success().unwrap();
        drop(success);
        let mut failed = store.begin().unwrap();
        let failed_id = failed.lease.id.clone();
        failed.append(&[2, 0]).unwrap();
        drop(failed);
        fs::write(store.policy_path(), b"invalid policy").unwrap();
        let restarted = RecordingArchive::new(store.root.clone());
        assert!(restarted.success_policy().is_err());
        assert!(!restarted.path(&success_id, "wav").unwrap().exists());
        assert_eq!(restarted.read_pcm(&failed_id).unwrap(), vec![2, 0]);
        restarted.delete(&failed_id).unwrap();
        fs::remove_file(store.policy_path()).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn success_sidecar_symlink_does_not_follow_target() {
        use std::os::unix::fs::symlink;
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0]).unwrap();
        journal.mark_success().unwrap();
        drop(journal);
        let outside = std::env::temp_dir().join(format!("outside-{}", uuid::Uuid::new_v4()));
        fs::write(&outside, b"untouched").unwrap();
        let sidecar = store.path(&id, SUCCESS_SUFFIX).unwrap();
        fs::remove_file(&sidecar).unwrap();
        symlink(&outside, &sidecar).unwrap();
        assert!(store.entries().unwrap().is_empty());
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
        fs::remove_file(outside).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn recovery_rejects_path_traversal_and_double_retry() {
        let store = archive();
        assert!(store.path("../settings", "wav").is_err());
        let mut journal = store.begin().unwrap();
        assert!(store.claim(&journal.lease.id).is_err());
        journal.discard().unwrap();
        drop(journal);
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn full_store_removes_the_oldest_saved_recording_and_keeps_recording() {
        let store = archive();
        for _ in 0..MAX_ENTRIES {
            let mut journal = store.begin().unwrap();
            journal.append(&[1, 0]).unwrap();
        }
        let before = store.entries().unwrap();
        let oldest = before.last().unwrap().id.clone();

        let mut journal = store.begin().unwrap();
        journal.append(&[2, 0]).unwrap();
        let newest = journal.lease.id.clone();
        drop(journal);

        let entries = store.entries().unwrap();
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert!(entries.iter().all(|entry| entry.id != oldest));
        assert_eq!(store.read_pcm(&newest).unwrap(), vec![2, 0]);
        for entry in entries {
            store.delete(&entry.id).unwrap();
        }
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn incomplete_header_after_interruption_uses_actual_audio_bytes() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        journal.append(&[1, 0, 2, 0]).unwrap();
        assert_eq!(store.read_pcm(&journal.lease.id).unwrap(), vec![1, 0, 2, 0]);
        journal.discard().unwrap();
        drop(journal);
        fs::remove_dir(&store.root).unwrap();
    }

    #[test]
    fn interrupted_final_sample_preserves_all_complete_pcm_samples() {
        let store = archive();
        let mut journal = store.begin().unwrap();
        let id = journal.lease.id.clone();
        journal.append(&[1, 0, 2, 0]).unwrap();
        drop(journal);
        OpenOptions::new()
            .append(true)
            .open(store.path(&id, "wav").unwrap())
            .unwrap()
            .write_all(&[3])
            .unwrap();
        assert_eq!(store.read_pcm(&id).unwrap(), vec![1, 0, 2, 0]);
        store.delete(&id).unwrap();
        fs::remove_dir(&store.root).unwrap();
    }
}
