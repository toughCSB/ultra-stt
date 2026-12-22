//! macOS direct API keys: separate plaintext files in an owner-only app-local directory.
//! No Keychain access, implicit migration, CWD fallback or secret logging.
#![cfg(target_os = "macos")]

use anyhow::{anyhow, Result};
use std::ffi::CString;
use std::fs::{File, Metadata};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const NAME: &str = "openai-direct.json";
const GOOGLE_NAME: &str = "google-gemini.key";
const MAX_BYTES: u64 = 16 * 1024;
// Darwin fcntl.h values, deliberately scoped to macOS.
const O_NOFOLLOW: i32 = 0x0000_0100;
const O_NONBLOCK: i32 = 0x0000_0004;
const O_DIRECTORY: i32 = 0x0010_0000;
const O_CLOEXEC: i32 = 0x0100_0000;
const O_WRONLY: i32 = 1;
const O_CREAT: i32 = 0x0000_0200;
const O_EXCL: i32 = 0x0000_0800;
// Apple's Libc include/sys/acl.h: acl_type_t / acl_tag_t / entry constants.
// https://github.com/apple-oss-distributions/Libc/blob/main/include/sys/acl.h
const ACL_TYPE_EXTENDED: i32 = 0x0000_0100;
const ACL_EXTENDED_DENY: i32 = 2;
const ACL_FIRST_ENTRY: i32 = 0;
const ACL_NEXT_ENTRY: i32 = -1;
const ACL_MAX_ENTRIES: usize = 128;

extern "C" {
    fn open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn openat(fd: i32, path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn mkdirat(fd: i32, path: *const std::ffi::c_char, mode: u16) -> i32;
    fn renameat(
        from_fd: i32,
        from: *const std::ffi::c_char,
        to_fd: i32,
        to: *const std::ffi::c_char,
    ) -> i32;
    fn unlinkat(fd: i32, path: *const std::ffi::c_char, flags: i32) -> i32;
    fn geteuid() -> u32;
    fn __error() -> *mut i32;
    fn acl_get_fd_np(fd: i32, acl_type: i32) -> *mut std::ffi::c_void;
    fn acl_valid(acl: *mut std::ffi::c_void) -> i32;
    fn acl_get_entry(
        acl: *mut std::ffi::c_void,
        entry_id: i32,
        entry: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn acl_get_tag_type(entry: *mut std::ffi::c_void, tag: *mut i32) -> i32;
    fn acl_free(object: *mut std::ffi::c_void) -> i32;
}

static STORE: OnceLock<Mutex<LocalStore>> = OnceLock::new();

fn failure() -> anyhow::Error {
    anyhow!("local OpenAI credential store unavailable or unsafe")
}

fn c_name(value: &std::ffi::OsStr) -> Result<CString> {
    CString::new(value.as_bytes()).map_err(|_| failure())
}

fn file_from_fd(fd: i32) -> Result<File> {
    if fd < 0 {
        Err(failure())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}

fn identity(meta: &Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

/// Only empty or deny-only extended ACLs are accepted. Even an inherit-only
/// allow entry can expose a later temp file, so its flags do not exempt it.
fn validate_acl(file: &File) -> Result<()> {
    // Do not mistake a stale ENOENT from an earlier open for "no ACL".
    unsafe { *__error() = 0 };
    let pointer = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if pointer.is_null() {
        // Darwin reports an absent extended ACL as NULL/ENOENT on an open,
        // metadata-validated FD (confirmed by the native Mac probe). Other
        // retrieval failures must remain fail-closed, including ENOTSUP.
        return if std::io::Error::last_os_error().raw_os_error() == Some(2) {
            Ok(())
        } else {
            Err(failure())
        };
    }
    struct Acl(*mut std::ffi::c_void);
    impl Drop for Acl {
        fn drop(&mut self) {
            unsafe { acl_free(self.0) };
        }
    }
    let acl = Acl(pointer);
    if unsafe { acl_valid(acl.0) } != 0 {
        return Err(failure());
    }
    let mut entry_id = ACL_FIRST_ENTRY;
    for _ in 0..=ACL_MAX_ENTRIES {
        let mut entry = std::ptr::null_mut();
        if unsafe { acl_get_entry(acl.0, entry_id, &mut entry) } != 0 {
            // Darwin's validated ACL iterator signals exhaustion with EINVAL,
            // not POSIX's 0. See Libc/posix1e/acl_entry.c:acl_get_entry.
            return if std::io::Error::last_os_error().raw_os_error() == Some(22) {
                Ok(())
            } else {
                Err(failure())
            };
        }
        let mut tag = 0;
        if entry.is_null()
            || unsafe { acl_get_tag_type(entry, &mut tag) } != 0
            || tag != ACL_EXTENDED_DENY
        {
            return Err(failure());
        }
        entry_id = ACL_NEXT_ENTRY;
    }
    Err(failure())
}

fn validate_directory(file: &File) -> Result<()> {
    let meta = file.metadata().map_err(|_| failure())?;
    if !meta.is_dir() || meta.uid() != unsafe { geteuid() } || meta.mode() & 0o7777 != 0o700 {
        return Err(failure());
    }
    validate_acl(file)
}

fn validate_file(file: &File) -> Result<Metadata> {
    let meta = file.metadata().map_err(|_| failure())?;
    if !meta.is_file()
        || meta.uid() != unsafe { geteuid() }
        || meta.nlink() != 1
        || meta.mode() & 0o7777 != 0o600
        || meta.len() > MAX_BYTES
    {
        return Err(failure());
    }
    validate_acl(file)?;
    Ok(meta)
}

/// Walk every ancestor by descriptor. Only the final owned directory is created;
/// existing profile parents are opened without changing any permissions.
fn open_root(path: &Path, create: bool) -> Result<File> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::RootDir | Component::Normal(_)))
    {
        return Err(failure());
    }
    let names: Vec<_> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    if names.is_empty() {
        return Err(failure());
    }
    let slash = CString::new("/").expect("fixed name");
    let mut directory =
        file_from_fd(unsafe { open(slash.as_ptr(), O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC) })?;
    for (index, name) in names.iter().enumerate() {
        let name = c_name(name)?;
        let final_component = index + 1 == names.len();
        let mut fd = unsafe {
            openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC,
            )
        };
        if fd < 0
            && create
            && final_component
            && std::io::Error::last_os_error().raw_os_error() == Some(2)
        {
            if unsafe { mkdirat(directory.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
                return Err(failure());
            }
            fd = unsafe {
                openat(
                    directory.as_raw_fd(),
                    name.as_ptr(),
                    O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC,
                )
            };
        }
        directory = file_from_fd(fd)?;
    }
    validate_directory(&directory)?;
    Ok(directory)
}

struct LocalStore {
    root: PathBuf,
    directory: File,
}

impl LocalStore {
    fn new(root: PathBuf) -> Result<Self> {
        let directory = open_root(&root, true)?;
        let store = Self { root, directory };
        // Reject unsafe existing entries before the store can mutate anything.
        store.open_existing()?;
        Ok(store)
    }

    fn check_root(&self) -> Result<()> {
        validate_directory(&self.directory)?;
        let named = open_root(&self.root, false)?;
        if identity(&named.metadata().map_err(|_| failure())?)
            != identity(&self.directory.metadata().map_err(|_| failure())?)
        {
            return Err(failure());
        }
        Ok(())
    }

    fn open_existing(&self) -> Result<Option<File>> {
        self.open_named(NAME)
    }

    fn open_named(&self, filename: &'static str) -> Result<Option<File>> {
        self.check_root()?;
        let name = CString::new(filename).expect("fixed name");
        let fd = unsafe {
            openat(
                self.directory.as_raw_fd(),
                name.as_ptr(),
                O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC,
            )
        };
        if fd < 0 {
            return if std::io::Error::last_os_error().raw_os_error() == Some(2) {
                Ok(None)
            } else {
                Err(failure())
            };
        }
        let file = file_from_fd(fd)?;
        validate_file(&file)?;
        Ok(Some(file))
    }

    fn read_bytes(&self, filename: &'static str) -> Result<Option<Vec<u8>>> {
        let Some(file) = self.open_named(filename)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| failure())?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(failure());
        }
        Ok(Some(bytes))
    }

    fn get(&self) -> Result<Option<String>> {
        let Some(bytes) = self.read_bytes(NAME)? else {
            return Ok(None);
        };
        let encoded = String::from_utf8(bytes).map_err(|_| failure())?;
        crate::credentials::validate_local_openai_payload(&encoded)?;
        Ok(Some(encoded))
    }

    fn unchanged(&self, previous: Option<&File>) -> Result<()> {
        let current = self.open_existing()?;
        let previous = previous
            .map(validate_file)
            .transpose()?
            .map(|m| identity(&m));
        let current = current
            .as_ref()
            .map(validate_file)
            .transpose()?
            .map(|m| identity(&m));
        if current != previous {
            return Err(failure());
        }
        Ok(())
    }

    fn set(&self, encoded: &str) -> Result<()> {
        if encoded.len() as u64 > MAX_BYTES {
            return Err(failure());
        }
        crate::credentials::validate_local_openai_payload(encoded)?;
        let previous = self.open_existing()?;
        let temp = CString::new(format!(".openai-direct-{}.tmp", uuid::Uuid::new_v4()))
            .expect("UUID name");
        let fd = unsafe {
            openat(
                self.directory.as_raw_fd(),
                temp.as_ptr(),
                O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC,
                0o600_u32,
            )
        };
        let mut file = file_from_fd(fd)?;
        let result = (|| {
            validate_file(&file)?;
            file.write_all(encoded.as_bytes()).map_err(|_| failure())?;
            file.sync_all().map_err(|_| failure())?;
            self.unchanged(previous.as_ref())?;
            let name = CString::new(NAME).expect("fixed name");
            if unsafe {
                renameat(
                    self.directory.as_raw_fd(),
                    temp.as_ptr(),
                    self.directory.as_raw_fd(),
                    name.as_ptr(),
                )
            } != 0
            {
                return Err(failure());
            }
            self.directory.sync_all().map_err(|_| failure())?;
            Ok(())
        })();
        if result.is_err() {
            unsafe { unlinkat(self.directory.as_raw_fd(), temp.as_ptr(), 0) };
        }
        result
    }

    fn remove(&self) -> Result<()> {
        let Some(previous) = self.open_existing()? else {
            return Ok(());
        };
        self.unchanged(Some(&previous))?;
        let name = CString::new(NAME).expect("fixed name");
        if unsafe { unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err(failure());
        }
        self.directory.sync_all().map_err(|_| failure())
    }
}

pub fn initialize(root: PathBuf) -> Result<()> {
    if let Some(store) = STORE.get() {
        let store = store.lock().map_err(|_| failure())?;
        return if store.root == root {
            store.check_root()
        } else {
            Err(failure())
        };
    }
    let store = LocalStore::new(root)?;
    STORE.set(Mutex::new(store)).map_err(|_| failure())
}

fn with_store<T>(operation: impl FnOnce(&LocalStore) -> Result<T>) -> Result<T> {
    let store = STORE
        .get()
        .ok_or_else(failure)?
        .lock()
        .map_err(|_| failure())?;
    operation(&store)
}

/// The Google key is provisioned separately. OpenAI operations must never modify it.
pub(crate) fn google_key_bytes() -> Result<Option<Vec<u8>>> {
    with_store(|store| store.read_bytes(GOOGLE_NAME))
}

pub fn get_encoded() -> Result<Option<String>> {
    with_store(LocalStore::get)
}
pub fn set_encoded(encoded: &str) -> Result<()> {
    with_store(|store| store.set(encoded))
}
pub fn remove() -> Result<()> {
    with_store(LocalStore::remove)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn fixture() -> PathBuf {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("mac-openai-key-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        root
    }
    fn payload(value: &str) -> String {
        serde_json::json!({"version":1,"secretKind":"apiKey","value":value,"updatedAt":"2026-11-18T00:00:00Z"}).to_string()
    }

    #[test]
    fn google_key_is_independent_and_requires_private_regular_file() {
        let profile = fixture();
        let root = profile.join("private-credentials");
        let store = LocalStore::new(root.clone()).unwrap();
        let path = root.join(GOOGLE_NAME);
        let sample = b"synthetic-google-credential";
        store.set(&payload("openai-fixture")).unwrap();
        assert!(store.read_bytes(GOOGLE_NAME).unwrap().is_none());
        std::fs::write(&path, sample).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(store.read_bytes(GOOGLE_NAME).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(store.get().unwrap(), Some(payload("openai-fixture")));
        store.remove().unwrap();
        assert_eq!(store.read_bytes(GOOGLE_NAME).unwrap().unwrap(), sample);
        let outside = profile.join("outside");
        std::fs::rename(&path, &outside).unwrap();
        symlink(&outside, path).unwrap();
        assert!(store.read_bytes(GOOGLE_NAME).is_err());
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn no_extended_acl_on_open_directory_and_file_is_accepted() {
        let profile = fixture();
        let root = profile.join("private-credentials");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        chmod_acl(&root, "-N", None);
        let store = LocalStore::new(root.clone()).unwrap();
        validate_directory(&store.directory).unwrap();
        store.set(&payload("synthetic-no-acl")).unwrap();
        let path = root.join(NAME);
        chmod_acl(&path, "-N", None);
        let file = store.open_existing().unwrap().unwrap();
        validate_file(&file).unwrap();
        assert_eq!(store.get().unwrap(), Some(payload("synthetic-no-acl")));
        store.set(&payload("synthetic-replaced")).unwrap();
        store.remove().unwrap();
        assert!(store.get().unwrap().is_none());
        std::fs::remove_dir_all(profile).unwrap();
    }

    fn chmod_acl(path: &Path, operation: &str, entry: Option<&str>) {
        let mut command = std::process::Command::new("/bin/chmod");
        command.arg(operation);
        if let Some(entry) = entry {
            command.arg(entry);
        }
        assert!(
            command.arg(path).status().unwrap().success(),
            "ACL fixture setup failed"
        );
    }

    fn acl_lines(path: &Path) -> Vec<String> {
        let output = std::process::Command::new("/bin/ls")
            .arg("-lde")
            .arg(path)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn inheritable_parent_allow_acl_blocks_init_before_any_secret_write() {
        let profile = fixture();
        chmod_acl(
            &profile,
            "+a",
            Some("everyone allow read,search,file_inherit,directory_inherit"),
        );
        let parent_acl = acl_lines(&profile);
        let parent_mode = std::fs::metadata(&profile).unwrap().mode();
        assert!(!parent_acl.is_empty());
        let root = profile.join("private-credentials");
        assert!(LocalStore::new(root.clone()).is_err());
        assert_eq!(std::fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        assert!(!acl_lines(&root).is_empty());
        assert!(!root.join(NAME).exists());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        assert_eq!(acl_lines(&profile), parent_acl);
        assert_eq!(std::fs::metadata(&profile).unwrap().mode(), parent_mode);

        // An inherited ACL on a 0600 newly created temp must fail validation
        // before any payload bytes are written, independently of root validation.
        use std::os::unix::fs::OpenOptionsExt;
        let temp = root.join("synthetic-empty-temp");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .unwrap();
        assert_eq!(file.metadata().unwrap().mode() & 0o777, 0o600);
        assert!(!acl_lines(&temp).is_empty());
        assert!(validate_file(&file).is_err());
        assert_eq!(file.metadata().unwrap().len(), 0);
        drop(file);
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn existing_file_allow_acl_blocks_read_save_and_delete_without_changing_bytes() {
        let profile = fixture();
        let root = profile.join("private-credentials");
        let store = LocalStore::new(root.clone()).unwrap();
        let original = payload("synthetic-not-a-real-key");
        store.set(&original).unwrap();
        let path = root.join(NAME);
        chmod_acl(&path, "+a", Some("everyone allow read"));
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert!(store.get().is_err());
        assert!(store.set(&payload("synthetic-replacement")).is_err());
        assert!(store.remove().is_err());
        assert!(LocalStore::new(root.clone()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original.as_bytes());
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn inherit_only_allow_is_rejected_but_deny_only_acl_is_accepted() {
        let profile = fixture();
        let root = profile.join("private-credentials");
        let store = LocalStore::new(root.clone()).unwrap();
        chmod_acl(
            &root,
            "+a",
            Some("everyone allow read,search,file_inherit,directory_inherit,only_inherit"),
        );
        assert_eq!(std::fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        assert!(store.set(&payload("synthetic-not-written")).is_err());
        assert!(store.get().is_err());
        assert!(store.remove().is_err());
        assert!(LocalStore::new(root.clone()).is_err());
        assert!(!root.join(NAME).exists());
        chmod_acl(&root, "-N", None);
        chmod_acl(&root, "+a", Some("everyone deny delete"));
        assert!(validate_directory(&store.directory).is_ok());
        let reopened = LocalStore::new(root.clone()).unwrap();
        reopened.set(&payload("synthetic-value")).unwrap();
        let path = root.join(NAME);
        chmod_acl(&path, "+a", Some("everyone deny delete"));
        assert_eq!(reopened.get().unwrap(), Some(payload("synthetic-value")));
        chmod_acl(&path, "-N", None);
        chmod_acl(&root, "-N", None);
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn private_permissions_atomic_rewrite_and_delete() {
        let profile = fixture();
        std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o755)).unwrap();
        let root = profile.join("private-credentials");
        let store = LocalStore::new(root.clone()).unwrap();
        assert!(store.get().unwrap().is_none());
        store.set(&payload("fixture-one")).unwrap();
        let inode = std::fs::metadata(root.join(NAME)).unwrap().ino();
        store.set(&payload("fixture-two")).unwrap();
        assert_ne!(std::fs::metadata(root.join(NAME)).unwrap().ino(), inode);
        assert_eq!(store.get().unwrap(), Some(payload("fixture-two")));
        assert_eq!(std::fs::metadata(&profile).unwrap().mode() & 0o777, 0o755);
        assert_eq!(std::fs::metadata(&root).unwrap().mode() & 0o777, 0o700);
        assert_eq!(
            std::fs::metadata(root.join(NAME)).unwrap().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        store.remove().unwrap();
        assert!(store.get().unwrap().is_none());
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn malformed_payload_is_not_a_raw_key_and_explicit_save_can_replace() {
        let profile = fixture();
        let root = profile.join("private-credentials");
        let store = LocalStore::new(root.clone()).unwrap();
        store.set(&payload("fixture-original")).unwrap();
        std::fs::write(root.join(NAME), b"not-json").unwrap();
        assert!(store.get().is_err());
        assert_eq!(std::fs::read(root.join(NAME)).unwrap(), b"not-json");
        assert!(store.set("not-json").is_err());
        store.set(&payload("fixture-replaced")).unwrap();
        assert_eq!(store.get().unwrap(), Some(payload("fixture-replaced")));
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn rejects_traversal_symlink_hardlink_and_public_file_without_mutation() {
        let profile = fixture();
        assert!(LocalStore::new(PathBuf::from("relative/private-credentials")).is_err());
        assert!(LocalStore::new(profile.join("../private-credentials")).is_err());
        let root = profile.join("private-credentials");
        let store = LocalStore::new(root.clone()).unwrap();
        store.set(&payload("fixture-original")).unwrap();
        let outside = profile.join("outside");
        std::fs::rename(root.join(NAME), &outside).unwrap();
        symlink(&outside, root.join(NAME)).unwrap();
        assert!(store.get().is_err());
        assert!(store.set(&payload("fixture-other")).is_err());
        assert!(store.remove().is_err());
        std::fs::remove_file(root.join(NAME)).unwrap();
        std::fs::hard_link(&outside, root.join(NAME)).unwrap();
        assert!(store.get().is_err());
        assert!(store.set(&payload("fixture-other")).is_err());
        assert!(store.remove().is_err());
        std::fs::remove_file(root.join(NAME)).unwrap();
        std::fs::rename(&outside, root.join(NAME)).unwrap();
        std::fs::set_permissions(root.join(NAME), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(store.get().is_err());
        assert!(store.set(&payload("fixture-other")).is_err());
        assert!(store.remove().is_err());
        std::fs::set_permissions(root.join(NAME), std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(store.get().unwrap(), Some(payload("fixture-original")));
        let alias = profile.join("alias");
        symlink(&root, &alias).unwrap();
        assert!(LocalStore::new(alias).is_err());
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn rejects_oversize_non_file_and_replaced_root() {
        let profile = fixture();
        let root = profile.join("private-credentials");
        let store = LocalStore::new(root.clone()).unwrap();
        store.set(&payload("fixture-original")).unwrap();
        std::fs::write(root.join(NAME), vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        assert!(store.get().is_err());
        assert!(store.set(&payload("fixture-replacement")).is_err());
        assert!(store.remove().is_err());
        assert_eq!(
            std::fs::metadata(root.join(NAME)).unwrap().len(),
            MAX_BYTES + 1
        );
        std::fs::remove_file(root.join(NAME)).unwrap();
        std::fs::create_dir(root.join(NAME)).unwrap();
        assert!(store.get().is_err());
        assert!(store.set(&payload("fixture-replacement")).is_err());
        assert!(store.remove().is_err());
        std::fs::remove_dir(root.join(NAME)).unwrap();
        let moved = profile.join("moved");
        std::fs::rename(&root, &moved).unwrap();
        symlink(&moved, &root).unwrap();
        assert!(store.set(&payload("fixture-replacement")).is_err());
        assert!(store.get().is_err());
        assert!(store.remove().is_err());
        assert_eq!(std::fs::read_dir(&moved).unwrap().count(), 0);
        std::fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn nonowned_metadata_fails_the_owner_check() {
        // No chown or administrator privilege: system files supply real foreign UID metadata.
        let file = File::open("/etc/passwd").unwrap();
        let meta = file.metadata().unwrap();
        if meta.uid() != unsafe { geteuid() } {
            assert!(validate_file(&file).is_err());
        }
    }
}
