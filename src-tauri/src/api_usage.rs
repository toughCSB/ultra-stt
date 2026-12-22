//! Private, bounded aggregate accounting for desktop HTTP API calls.
//! The host must initialize this module with an absolute profile data directory.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const FILE_NAME: &str = "api-usage.json";
const DIRECTORY_NAME: &str = "api-usage";
const MAX_FILE_BYTES: u64 = 64 * 1024;
const PRICING_VERSION: &str = "2026-11-17";
const LEGACY_PRICING_VERSION: &str = "unknown";
const MAX_NORMAL_ROWS: usize = 126;
// Four overflow slots cover both stages across current and legacy pricing.
const MAX_ROWS: usize = MAX_NORMAL_ROWS + 4;
static STORE: OnceLock<Mutex<Store>> = OnceLock::new();

fn legacy_pricing_version() -> String {
    LEGACY_PRICING_VERSION.into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ApiUsageRow {
    pub stage: String,
    pub model: String,
    pub requested_tier: String,
    pub applied_tier: String,
    #[serde(default = "legacy_pricing_version")]
    pub pricing_version: String,
    pub attempts: u64,
    pub observed_usage: u64,
    pub unknown_usage: u64,
    pub priced_attempts: u64,
    pub unpriced_attempts: u64,
    pub errors: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_seconds: f64,
    /// Known USD subtotal; null if no attempt has a verifiable cost.
    pub estimated_cost: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ApiUsageSummary {
    pub rows: Vec<ApiUsageRow>,
    pub rate_catalog_status: String,
    /// True while the in-memory aggregate has not been saved successfully.
    pub persistence_warning: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DiskData {
    version: u8,
    rows: Vec<ApiUsageRow>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ObservedUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: u64,
    pub cache_split_known: bool,
    pub duration_seconds: f64,
    pub duration_reported: bool,
    pub cache_write: bool,
}

fn safe_model(value: &str) -> &'static str {
    match value {
        "gpt-6.1-sol" => "gpt-6.1-sol",
        "gpt-6.1-terra" => "gpt-6.1-terra",
        "gpt-6-luna" => "gpt-6-luna",
        "gpt-transcribe" => "gpt-transcribe",
        "gemini-transcribe-live-1" => "gemini-transcribe-live-1",
        "whisper-1" => "whisper-1",
        "other" => "other",
        _ => "unknown",
    }
}

fn safe_tier(value: &str) -> &'static str {
    match value {
        "default" => "default",
        "priority" => "priority",
        "fast" => "fast",
        "flex" => "flex",
        "auto" => "auto",
        "scale" => "scale",
        "ultrafast" => "ultrafast",
        _ => "unknown",
    }
}

fn valid_pricing_version(value: &str) -> bool {
    // Keep historical dates here when introducing a later catalog version.
    matches!(value, "2026-11-17" | LEGACY_PRICING_VERSION)
}

fn usage_path(profile_root: &Path) -> PathBuf {
    profile_root.join(DIRECTORY_NAME).join(FILE_NAME)
}

fn normalize_profile_root(root: PathBuf) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        // macOS system aliases /tmp and /var are root-owned symlinks. Accept
        // only their exact canonical system targets; other links still fail.
        for (alias, target) in [("/tmp", "/private/tmp"), ("/var", "/private/var")] {
            let alias = Path::new(alias);
            if let Ok(suffix) = root.strip_prefix(alias) {
                let system_alias = fs::symlink_metadata(alias)
                    .is_ok_and(|meta| meta.file_type().is_symlink())
                    && fs::canonicalize(alias).is_ok_and(|path| path == Path::new(target));
                if system_alias {
                    return Path::new(target).join(suffix);
                }
            }
        }
    }
    root
}

fn count(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

/// OpenAI Responses usage is considered observed only with both token totals.
pub fn response_usage(value: &Value) -> Option<ObservedUsage> {
    let usage = value.get("usage")?;
    let input_tokens = count(usage, "input_tokens")?;
    let details = usage.get("input_tokens_details");
    let cached = details.and_then(|v| count(v, "cached_tokens"));
    let cached_input_tokens = cached.unwrap_or(0);
    if cached_input_tokens > input_tokens {
        return None;
    }
    Some(ObservedUsage {
        input_tokens,
        output_tokens: count(usage, "output_tokens")?,
        cached_input_tokens,
        cache_split_known: cached.is_some(),
        duration_seconds: 0.0,
        duration_reported: false,
        cache_write: details
            .and_then(|v| v.get("cache_write_tokens"))
            .is_some_and(|value| value.as_u64().is_none_or(|count| count > 0)),
    })
}

/// Transcription APIs can report token or duration usage. No usage is inferred
/// from the uploaded audio length or from an absent field.
pub fn transcription_usage(value: &Value) -> Option<ObservedUsage> {
    let usage = value.get("usage")?;
    if let (Some(input_tokens), Some(output_tokens)) =
        (count(usage, "input_tokens"), count(usage, "output_tokens"))
    {
        return Some(ObservedUsage {
            input_tokens,
            output_tokens,
            ..ObservedUsage::default()
        });
    }
    if usage.get("type").and_then(Value::as_str) != Some("duration") {
        return None;
    }
    let duration = usage.get("seconds").and_then(Value::as_f64)?;
    if !duration.is_finite() || duration < 0.0 {
        return None;
    }
    Some(ObservedUsage {
        duration_seconds: duration,
        duration_reported: true,
        ..ObservedUsage::default()
    })
}

pub fn applied_tier(value: &Value) -> &str {
    value
        .get("service_tier")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
}

pub fn response_model_matches(value: &Value, requested: &str) -> bool {
    value
        .get("model")
        .is_none_or(|actual| actual.as_str() == Some(requested))
}

pub fn response_model_matches_required(value: &Value, requested: &str) -> bool {
    value.get("model").and_then(Value::as_str) == Some(requested)
}

/// Prices verified in qa/implementation-20261117/PRICING-EVIDENCE.md.
/// These estimates only cover short-context text and observed duration usage.
pub fn priced_cost(stage: &str, model: &str, applied: &str, usage: ObservedUsage) -> Option<f64> {
    if usage.cache_write || usage.cached_input_tokens > usage.input_tokens {
        return None;
    }
    if stage == "stt"
        && matches!(model, "gpt-transcribe" | "gemini-transcribe-live-1")
        && usage.duration_reported
        && usage.input_tokens == 0
        && usage.output_tokens == 0
    {
        let rate = if model == "gemini-transcribe-live-1" {
            0.0064
        } else {
            0.0045
        };
        let result = usage.duration_seconds / 60.0 * rate;
        return result.is_finite().then_some(result);
    }
    let multiplier = match applied {
        "default" => 1.0,
        "priority" => 2.0,
        "flex" => 0.5,
        _ => return None,
    };
    if stage != "polish"
        || !usage.cache_split_known
        || usage.duration_reported
        || usage.duration_seconds != 0.0
        || usage.input_tokens > 272_000
    {
        return None;
    }
    let rate = match model {
        "gpt-6.1-sol" => (2.0, 0.10, 10.0),
        "gpt-6.1-terra" => (1.0, 0.05, 5.0),
        "gpt-6-luna" => (0.10, 0.01, 0.50),
        _ => return None,
    };
    let uncached = usage.input_tokens - usage.cached_input_tokens;
    let result = (uncached as f64 * rate.0
        + usage.cached_input_tokens as f64 * rate.1
        + usage.output_tokens as f64 * rate.2)
        / 1_000_000.0
        * multiplier;
    result.is_finite().then_some(result)
}

fn check_components(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage path must be absolute",
        ));
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                #[cfg(windows)]
                let reparse = {
                    use std::os::windows::fs::MetadataExt;
                    meta.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let reparse = false;
                if meta.file_type().is_symlink() || reparse {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "usage path is a link",
                    ));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn private_directory(path: &Path) -> io::Result<()> {
    check_components(path)?;
    fs::create_dir_all(path)?;
    check_components(path)?;
    #[cfg(windows)]
    private_file(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(windows)]
fn private_file(path: &Path) -> io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: isize, desired_access: u32, token: *mut isize) -> i32;
        fn GetTokenInformation(
            token: isize,
            class: u32,
            info: *mut c_void,
            len: u32,
            returned: *mut u32,
        ) -> i32;
        fn ConvertSidToStringSidW(sid: *mut c_void, result: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl: *const u16,
            revision: u32,
            descriptor: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
        fn SetFileSecurityW(path: *const u16, info: u32, descriptor: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn CloseHandle(handle: isize) -> i32;
        fn LocalFree(pointer: isize) -> isize;
    }
    let mut token = 0isize;
    if unsafe { OpenProcessToken(GetCurrentProcess(), 0x0008, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let sid_result = (|| {
        let mut len = 0u32;
        unsafe { GetTokenInformation(token, 1, std::ptr::null_mut(), 0, &mut len) };
        if len == 0 || len > 4096 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid token size",
            ));
        }
        let mut buffer = vec![0u8; len as usize];
        if unsafe { GetTokenInformation(token, 1, buffer.as_mut_ptr().cast(), len, &mut len) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // TOKEN_USER starts with SID_AND_ATTRIBUTES; its first member is SID*.
        let sid = unsafe { std::ptr::read_unaligned(buffer.as_ptr() as *const *mut c_void) };
        let mut sid_text: *mut u16 = std::ptr::null_mut();
        if sid.is_null() || unsafe { ConvertSidToStringSidW(sid, &mut sid_text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let sid_string = unsafe {
            let mut size = 0usize;
            while size < 256 && *sid_text.add(size) != 0 {
                size += 1;
            }
            if size == 256 {
                Err(io::Error::new(io::ErrorKind::InvalidData, "SID too long"))
            } else {
                String::from_utf16(std::slice::from_raw_parts(sid_text, size))
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid SID"))
            }
        };
        unsafe { LocalFree(sid_text as isize) };
        let sid_string = sid_string?;
        if !sid_string.starts_with("S-1-")
            || !sid_string
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'S' || b == b'-')
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid SID"));
        }
        Ok(sid_string)
    })();
    unsafe { CloseHandle(token) };
    let sid = sid_result?;
    let sddl: Vec<u16> = format!("D:P(A;;FA;;;{sid})(A;;FA;;;SY)")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut descriptor: *mut c_void = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION:
    // replace inherited access instead of relying on the SDDL marker alone.
    let ok = unsafe { SetFileSecurityW(wide.as_ptr(), 4 | 0x8000_0000, descriptor) };
    let error = io::Error::last_os_error();
    unsafe { LocalFree(descriptor as isize) };
    if ok == 0 {
        Err(error)
    } else {
        Ok(())
    }
}

#[cfg(unix)]
fn private_file(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

struct Store {
    path: PathBuf,
    data: DiskData,
    load_error: bool,
    persistence_warning: bool,
}

impl Store {
    fn open(profile_root: PathBuf) -> io::Result<Self> {
        let profile_root = normalize_profile_root(profile_root);
        check_components(&profile_root)?;
        let legacy_path = profile_root.join(FILE_NAME);
        let legacy_present = match fs::symlink_metadata(&legacy_path) {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        let directory = profile_root.join(DIRECTORY_NAME);
        private_directory(&directory)?;
        let path = usage_path(&profile_root);
        check_components(&path)?;
        let data = match OpenOptions::new().read(true).open(&path) {
            Ok(file) => {
                private_file(&path)?;
                if file.metadata()?.len() > MAX_FILE_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "usage file too large",
                    ));
                }
                let mut bytes = Vec::new();
                file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_FILE_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "usage file too large",
                    ));
                }
                let data: DiskData = serde_json::from_slice(&bytes).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid usage file")
                })?;
                if data.version != 1 || data.rows.len() > MAX_ROWS || !valid_rows(&data.rows) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid usage data",
                    ));
                }
                data
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && legacy_present => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "legacy usage file needs explicit review",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => DiskData {
                version: 1,
                rows: vec![],
            },
            Err(e) => return Err(e),
        };
        Ok(Self {
            path,
            data,
            load_error: false,
            persistence_warning: false,
        })
    }

    fn persist(&self) -> io::Result<()> {
        check_components(&self.path)?;
        let bytes = serde_json::to_vec(&self.data)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid usage data"))?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "usage file too large",
            ));
        }
        let parent = self.path.parent().expect("absolute usage path has parent");
        private_directory(parent)?;
        let temp = parent.join(format!(".api-usage-{}.tmp", uuid::Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        if let Err(error) = private_file(&temp) {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(&temp, &self.path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    #[allow(clippy::too_many_arguments)] // One bounded event's explicit metadata and outcome.
    fn record(
        &mut self,
        stage: &str,
        model: &str,
        requested: &str,
        applied: &str,
        usage: Option<ObservedUsage>,
        error: bool,
        verified_provider: bool,
    ) {
        if self.load_error {
            return;
        }
        let stage = if stage == "stt" { "stt" } else { "polish" };
        let model = safe_model(model).to_string();
        let requested = safe_tier(requested).to_string();
        let applied = safe_tier(applied).to_string();
        let pricing_version = PRICING_VERSION.to_string();
        let index = self.data.rows.iter().position(|r| {
            r.stage == stage
                && r.model == model
                && r.requested_tier == requested
                && r.applied_tier == applied
                && r.pricing_version == pricing_version
        });
        let normal_rows = self.data.rows.iter().filter(|r| r.model != "other").count();
        let (model, requested, applied) = if index.is_none() && normal_rows >= MAX_NORMAL_ROWS {
            (
                "other".to_string(),
                "unknown".to_string(),
                "unknown".to_string(),
            )
        } else {
            (model, requested, applied)
        };
        let index = self.data.rows.iter().position(|r| {
            r.stage == stage
                && r.model == model
                && r.requested_tier == requested
                && r.applied_tier == applied
                && r.pricing_version == pricing_version
        });
        if index.is_none() && self.data.rows.len() >= MAX_ROWS {
            // A legacy fully populated file may have no room for an overflow row.
            self.persistence_warning = true;
            return;
        }
        let row = if let Some(index) = index {
            &mut self.data.rows[index]
        } else {
            self.data.rows.push(ApiUsageRow {
                stage: stage.into(),
                model,
                requested_tier: requested,
                applied_tier: applied,
                pricing_version,
                ..ApiUsageRow::default()
            });
            self.data.rows.last_mut().expect("just pushed")
        };
        row.attempts = row.attempts.saturating_add(1);
        if error {
            row.errors = row.errors.saturating_add(1);
        }
        let cost = usage
            .filter(|_| verified_provider)
            .and_then(|usage| priced_cost(stage, &row.model, &row.applied_tier, usage));
        if let Some(usage) = usage {
            row.observed_usage = row.observed_usage.saturating_add(1);
            row.input_tokens = row.input_tokens.saturating_add(usage.input_tokens);
            row.output_tokens = row.output_tokens.saturating_add(usage.output_tokens);
            let duration = row.duration_seconds + usage.duration_seconds;
            if duration.is_finite() {
                row.duration_seconds = duration;
            }
        } else {
            row.unknown_usage = row.unknown_usage.saturating_add(1);
        }
        let cost = cost.filter(|cost| (row.estimated_cost.unwrap_or(0.0) + cost).is_finite());
        if let Some(cost) = cost {
            row.priced_attempts = row.priced_attempts.saturating_add(1);
            row.estimated_cost = Some(row.estimated_cost.unwrap_or(0.0) + cost);
        } else {
            row.unpriced_attempts = row.unpriced_attempts.saturating_add(1);
        }
        // A later successful full snapshot also persists earlier in-memory increments.
        // I/O failure remains nonfatal to the voice pipeline, but visible to the UI.
        self.persistence_warning = self.persist().is_err();
    }

    fn summary(&self) -> ApiUsageSummary {
        ApiUsageSummary {
            rows: self.data.rows.clone(),
            rate_catalog_status: PRICING_VERSION.into(),
            persistence_warning: self.persistence_warning,
        }
    }

    fn reset(&mut self) -> io::Result<()> {
        let original = std::mem::take(&mut self.data.rows);
        if let Err(e) = self.persist() {
            self.data.rows = original;
            self.persistence_warning = true;
            return Err(e);
        }
        self.load_error = false;
        self.persistence_warning = false;
        Ok(())
    }
}

fn valid_rows(rows: &[ApiUsageRow]) -> bool {
    let mut keys = std::collections::HashSet::new();
    rows.iter().filter(|r| r.model != "other").count() <= MAX_NORMAL_ROWS
        && rows.iter().all(|r| {
            (r.stage == "stt" || r.stage == "polish")
                && safe_model(&r.model) == r.model
                && safe_tier(&r.requested_tier) == r.requested_tier
                && safe_tier(&r.applied_tier) == r.applied_tier
                && valid_pricing_version(&r.pricing_version)
                && r.duration_seconds.is_finite()
                && r.duration_seconds >= 0.0
                && r.attempts == r.observed_usage.saturating_add(r.unknown_usage)
                && r.attempts == r.priced_attempts.saturating_add(r.unpriced_attempts)
                && r.errors <= r.attempts
                && r.estimated_cost.is_some() == (r.priced_attempts > 0)
                && r.estimated_cost
                    .is_none_or(|cost| cost.is_finite() && cost >= 0.0)
                && (r.model != "other"
                    || (r.requested_tier == "unknown" && r.applied_tier == "unknown"))
                && keys.insert((
                    &r.stage,
                    &r.model,
                    &r.requested_tier,
                    &r.applied_tier,
                    &r.pricing_version,
                ))
        })
}

pub fn initialize(root: PathBuf) -> Result<(), String> {
    if STORE.get().is_some() {
        return Ok(());
    }
    // profile_store_path may return a relative path. Never resolve it against CWD.
    let root = normalize_profile_root(root);
    let candidate = crate::storage::profile_store_path(&format!("{DIRECTORY_NAME}/{FILE_NAME}"));
    let resolved = if candidate.is_absolute() {
        normalize_profile_root(candidate)
    } else {
        root.join(candidate)
    };
    if resolved != usage_path(&root) {
        return Err("usage profile root mismatch".into());
    }
    let store = match Store::open(root.clone()) {
        Ok(store) => store,
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            // Keep the unreadable file untouched until an explicit main-window reset.
            let path = usage_path(&root);
            check_components(&path).map_err(|e| e.to_string())?;
            let store = Store {
                path,
                data: DiskData {
                    version: 1,
                    rows: vec![],
                },
                load_error: true,
                persistence_warning: false,
            };
            STORE
                .set(Mutex::new(store))
                .map_err(|_| "usage store already initialized".to_string())?;
            return Err("usage file needs explicit reset".into());
        }
        Err(error) => return Err(error.to_string()),
    };
    STORE
        .set(Mutex::new(store))
        .map_err(|_| "usage store already initialized".to_string())
}

pub fn record(
    stage: &str,
    model: &str,
    requested_tier: &str,
    applied_tier: &str,
    usage: Option<ObservedUsage>,
    error: bool,
    verified_provider: bool,
) {
    if let Some(store) = STORE.get() {
        if let Ok(mut store) = store.lock() {
            store.record(
                stage,
                model,
                requested_tier,
                applied_tier,
                usage,
                error,
                verified_provider,
            );
        }
    }
}

/// Counts a started official POST even when its async future is cancelled.
/// `finish` emits the observed outcome once; an armed guard emits unknown/error
/// on drop. Construct immediately before `send()` for official endpoints only.
pub struct ApiUsageAttempt {
    stage: &'static str,
    model: String,
    requested_tier: String,
    verified_provider: bool,
    armed: bool,
    #[cfg(test)]
    event_probe: Option<std::sync::Arc<Mutex<Vec<(bool, bool)>>>>,
}

impl ApiUsageAttempt {
    pub fn new(
        stage: &'static str,
        model: &str,
        requested_tier: &str,
        verified_provider: bool,
    ) -> Self {
        Self {
            stage,
            model: safe_model(model).into(),
            requested_tier: safe_tier(requested_tier).into(),
            verified_provider,
            armed: true,
            #[cfg(test)]
            event_probe: None,
        }
    }

    pub fn finish(
        &mut self,
        applied_tier: &str,
        usage: Option<ObservedUsage>,
        error: bool,
        model_verified: bool,
    ) {
        if self.armed {
            self.armed = false;
            self.emit(
                applied_tier,
                usage,
                error,
                self.verified_provider && model_verified,
            );
        }
    }

    fn emit(
        &self,
        applied_tier: &str,
        usage: Option<ObservedUsage>,
        error: bool,
        verified_provider: bool,
    ) {
        #[cfg(test)]
        if let Some(probe) = &self.event_probe {
            probe.lock().unwrap().push((usage.is_some(), error));
            return;
        }
        record(
            self.stage,
            &self.model,
            &self.requested_tier,
            applied_tier,
            usage,
            error,
            verified_provider,
        );
    }
}

impl Drop for ApiUsageAttempt {
    fn drop(&mut self) {
        if self.armed {
            self.armed = false;
            self.emit("unknown", None, true, false);
        }
    }
}

pub fn summary() -> Result<ApiUsageSummary, String> {
    STORE
        .get()
        .ok_or("usage store is not initialized".to_string())?
        .lock()
        .map_err(|_| "usage store unavailable".to_string())
        .and_then(|store| {
            if store.load_error {
                Err("usage file needs explicit reset".into())
            } else {
                Ok(store.summary())
            }
        })
}

pub fn reset() -> Result<(), String> {
    STORE
        .get()
        .ok_or("usage store is not initialized".to_string())?
        .lock()
        .map_err(|_| "usage store unavailable".to_string())?
        .reset()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attempt_guard_records_cancelled_drop_once_and_disarms_after_finish() {
        let events = std::sync::Arc::new(Mutex::new(Vec::new()));
        let mut cancelled = ApiUsageAttempt::new("polish", "gpt-6-luna", "priority", true);
        cancelled.event_probe = Some(events.clone());
        drop(cancelled);
        assert_eq!(*events.lock().unwrap(), vec![(false, true)]);

        let mut completed = ApiUsageAttempt::new("stt", "gpt-transcribe", "unknown", true);
        completed.event_probe = Some(events.clone());
        completed.finish("unknown", Some(ObservedUsage::default()), false, true);
        completed.finish("unknown", None, true, false);
        drop(completed);
        assert_eq!(*events.lock().unwrap(), vec![(false, true), (true, false)]);
    }

    fn temp_root() -> PathBuf {
        #[cfg(target_os = "macos")]
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        #[cfg(not(target_os = "macos"))]
        let base = std::env::temp_dir();
        base.join(format!("ultra-api-usage-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn parses_observed_tokens_duration_and_missing_usage() {
        let response = json!({"usage":{"input_tokens":100,"output_tokens":20,
            "input_tokens_details":{"cached_tokens":40,"cache_write_tokens":0}},"service_tier":"priority"});
        let usage = response_usage(&response).unwrap();
        assert_eq!(usage.input_tokens, 100);
        assert_eq!(usage.cached_input_tokens, 40);
        assert_eq!(applied_tier(&response), "priority");
        assert_eq!(response_usage(&json!({"usage":null})), None);
        assert_eq!(response_usage(&json!({"usage":{"input_tokens":100}})), None);
        let no_split =
            response_usage(&json!({"usage":{"input_tokens":100,"output_tokens":2}})).unwrap();
        assert!(!no_split.cache_split_known);
        assert_eq!(
            priced_cost("polish", "gpt-6-luna", "default", no_split),
            None
        );
        assert_eq!(
            response_usage(
                &json!({"status":"incomplete","usage":{"input_tokens":2,"output_tokens":1}})
            )
            .unwrap()
            .output_tokens,
            1
        );
        assert_eq!(response_usage(&json!({"error":{"message":"rejected"},"usage":{"input_tokens":2,"output_tokens":0}})).unwrap().input_tokens, 2);
        assert_eq!(applied_tier(&json!({"service_tier":null})), "unknown");
        assert!(response_model_matches(
            &json!({"model":"gpt-6-luna"}),
            "gpt-6-luna"
        ));
        assert!(!response_model_matches(
            &json!({"model":"gpt-6-luna-2026"}),
            "gpt-6-luna"
        ));
        assert!(!response_model_matches(
            &json!({"model":null}),
            "gpt-6-luna"
        ));
        assert!(!response_model_matches_required(&json!({}), "gpt-6-luna"));
        assert!(response_model_matches_required(
            &json!({"model":"gpt-6-luna"}),
            "gpt-6-luna"
        ));
        assert!(!response_model_matches_required(
            &json!({"model":"gpt-6-luna-snapshot"}),
            "gpt-6-luna"
        ));
        assert_eq!(
            transcription_usage(&json!({"usage":{"type":"duration","seconds":12.5}}))
                .unwrap()
                .duration_seconds,
            12.5
        );
        assert_eq!(
            transcription_usage(&json!({"usage":{"type":"duration","seconds":-2}})),
            None
        );
        assert_eq!(
            transcription_usage(&json!({"usage":{"seconds":12.5}})),
            None
        );
        assert_eq!(
            transcription_usage(&json!({"usage":{"input_tokens":3,"output_tokens":0}}))
                .unwrap()
                .input_tokens,
            3
        );
    }

    #[test]
    fn prices_only_verified_short_context_and_duration() {
        let usage = ObservedUsage {
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            cached_input_tokens: 0,
            ..ObservedUsage::default()
        };
        // Pricing boundary excludes this request; no short-context undercharge.
        assert_eq!(priced_cost("polish", "gpt-6.1-sol", "default", usage), None);
        let small = ObservedUsage {
            input_tokens: 100,
            output_tokens: 50,
            cached_input_tokens: 40,
            cache_split_known: true,
            ..ObservedUsage::default()
        };
        let standard = priced_cost("polish", "gpt-6.1-sol", "default", small).unwrap();
        assert!((standard - 0.000624).abs() < 1e-12);
        assert!(
            (priced_cost("polish", "gpt-6.1-sol", "priority", small).unwrap() - standard * 2.0)
                .abs()
                < 1e-12
        );
        assert!(
            (priced_cost("polish", "gpt-6.1-sol", "flex", small).unwrap() - standard * 0.5).abs()
                < 1e-12
        );
        assert_eq!(priced_cost("polish", "gpt-6.1-sol", "auto", small), None);
        assert_eq!(priced_cost("polish", "gpt-6.1-sol", "fast", small), None);
        assert_eq!(
            priced_cost(
                "polish",
                "gpt-6.1-sol",
                "default",
                ObservedUsage {
                    cache_split_known: false,
                    ..small
                }
            ),
            None
        );
        assert_eq!(priced_cost("polish", "third-party", "default", small), None);
        let write = ObservedUsage {
            cache_write: true,
            ..small
        };
        assert_eq!(priced_cost("polish", "gpt-6.1-sol", "default", write), None);
        let duration = ObservedUsage {
            duration_seconds: 60.0,
            duration_reported: true,
            ..ObservedUsage::default()
        };
        assert_eq!(
            priced_cost("stt", "gpt-transcribe", "default", duration),
            Some(0.0045)
        );
        assert_eq!(
            priced_cost("stt", "gpt-transcribe", "unknown", duration),
            Some(0.0045)
        );
        assert_eq!(priced_cost("stt", "gpt-transcribe", "default", small), None);
    }

    #[test]
    fn store_keeps_unknown_separate_resets_and_reopens() {
        let root = temp_root();
        let mut store = Store::open(root.clone()).unwrap();
        let known = ObservedUsage {
            input_tokens: 100,
            output_tokens: 50,
            cache_split_known: true,
            ..ObservedUsage::default()
        };
        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "default",
            Some(known),
            false,
            true,
        );
        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "default",
            None,
            true,
            true,
        );
        let row = &store.summary().rows[0];
        assert_eq!(
            (
                row.attempts,
                row.observed_usage,
                row.unknown_usage,
                row.errors
            ),
            (2, 1, 1, 1)
        );
        assert_eq!((row.priced_attempts, row.unpriced_attempts), (1, 1));
        assert_eq!(row.pricing_version, PRICING_VERSION);
        assert!(row.estimated_cost.unwrap() > 0.0);
        let mut reopened = Store::open(root.clone()).unwrap();
        assert_eq!(reopened.summary().rows[0], *row);
        reopened.reset().unwrap();
        assert!(Store::open(root.clone()).unwrap().summary().rows.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_oversize_file_symlink_and_unsafe_labels() {
        let root = temp_root();
        fs::create_dir_all(root.join(DIRECTORY_NAME)).unwrap();
        fs::write(usage_path(&root), vec![b'x'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(Store::open(root.clone()).is_err());
        fs::remove_file(usage_path(&root)).unwrap();
        let mut store = Store::open(root.clone()).unwrap();
        store.record(
            "stt",
            "https://secret.example/key",
            "unknown",
            "unknown",
            None,
            true,
            false,
        );
        assert_eq!(store.summary().rows[0].model, "unknown");
        assert_eq!(safe_tier("https://secret.example"), "unknown");
        assert_eq!(safe_model("gpt-6-luna-preview"), "unknown");
        fs::remove_dir_all(root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let root = temp_root();
            fs::create_dir_all(root.join(DIRECTORY_NAME)).unwrap();
            symlink(std::env::temp_dir(), usage_path(&root)).unwrap();
            assert!(Store::open(root.clone()).is_err());
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn limits_row_count_with_stage_overflow() {
        let root = temp_root();
        let mut store = Store::open(root.clone()).unwrap();
        for i in 0..140 {
            store.record(
                "polish",
                &format!("model{i}"),
                "default",
                "unknown",
                None,
                false,
                false,
            );
        }
        assert!(store.summary().rows.len() <= MAX_ROWS);
        assert_eq!(
            store.summary().rows.iter().map(|r| r.attempts).sum::<u64>(),
            140
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_rows_keep_saved_cost_and_new_attempts_use_a_new_version_key() {
        let root = temp_root();
        let mut store = Store::open(root.clone()).unwrap();
        let usage = ObservedUsage {
            input_tokens: 100,
            output_tokens: 50,
            cache_split_known: true,
            ..ObservedUsage::default()
        };
        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "default",
            Some(usage),
            false,
            true,
        );
        let old_cost = store.summary().rows[0].estimated_cost;
        let path = usage_path(&root);
        let mut disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        disk["rows"][0]
            .as_object_mut()
            .unwrap()
            .remove("pricingVersion");
        fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();

        let mut reopened = Store::open(root.clone()).unwrap();
        assert_eq!(
            reopened.summary().rows[0].pricing_version,
            LEGACY_PRICING_VERSION
        );
        reopened.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "default",
            Some(usage),
            false,
            true,
        );
        let rows = Store::open(root.clone()).unwrap().summary().rows;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].pricing_version, LEGACY_PRICING_VERSION);
        assert_eq!(rows[0].estimated_cost, old_cost);
        assert_eq!(rows[0].attempts, 1);
        assert_eq!(rows[1].pricing_version, PRICING_VERSION);
        assert_eq!(rows[1].attempts, 1);

        disk = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        disk["rows"][0]["pricingVersion"] = json!("2026-11-18");
        fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();
        assert!(Store::open(root.clone()).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn corrupt_file_requires_explicit_reset_and_recovers() {
        let root = temp_root();
        fs::create_dir_all(root.join(DIRECTORY_NAME)).unwrap();
        let path = usage_path(&root);
        fs::write(&path, b"not-json").unwrap();
        assert!(Store::open(root.clone()).is_err());
        let mut recovery = Store {
            path: path.clone(),
            data: DiskData {
                version: 1,
                rows: vec![],
            },
            load_error: true,
            persistence_warning: false,
        };
        recovery.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "default",
            None,
            true,
            true,
        );
        assert_eq!(fs::read(&path).unwrap(), b"not-json");
        recovery.reset().unwrap();
        assert!(!recovery.load_error);
        assert!(Store::open(root.clone()).unwrap().summary().rows.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_profile_root_file_is_preserved_and_not_silently_ignored() {
        let root = temp_root();
        fs::create_dir_all(&root).unwrap();
        let old_path = root.join(FILE_NAME);
        fs::write(&old_path, b"old usage remains here").unwrap();
        let error = Store::open(root.clone()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&old_path).unwrap(), b"old usage remains here");
        assert!(!usage_path(&root).exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_persist_warns_without_breaking_record_and_reset_clears_it() {
        let root = temp_root();
        let mut store = Store::open(root.clone()).unwrap();
        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "unknown",
            None,
            true,
            true,
        );
        assert!(!store.summary().persistence_warning);
        let path = usage_path(&root);
        let backup = root.join(DIRECTORY_NAME).join("api-usage-test-backup.json");
        fs::rename(&path, &backup).unwrap();
        fs::create_dir(&path).unwrap(); // rename of the new snapshot must fail

        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "unknown",
            None,
            true,
            true,
        );
        let in_memory = store.summary();
        assert_eq!(in_memory.rows[0].attempts, 2);
        assert_eq!(in_memory.rows[0].unknown_usage, 2);
        assert!(in_memory.persistence_warning);

        fs::remove_dir(&path).unwrap();
        fs::rename(&backup, &path).unwrap();
        let durable = Store::open(root.clone()).unwrap().summary();
        assert_eq!(durable.rows[0].attempts, 1);
        assert!(!durable.persistence_warning);

        store.reset().unwrap();
        assert!(!store.summary().persistence_warning);
        assert!(Store::open(root.clone()).unwrap().summary().rows.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_acl_is_private_under_a_permissive_profile_parent() {
        use std::process::Command;

        fn ps_literal(path: &Path) -> String {
            format!("'{}'", path.to_string_lossy().replace('\'', "''"))
        }

        fn run_ps(script: &str) -> String {
            let output = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .env_remove("PSModulePath")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "Get-Acl/Set-Acl fixture failed (exit {:?}): {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
                    .chars()
                    .take(300)
                    .collect::<String>()
            );
            String::from_utf8(output.stdout).unwrap()
        }

        fn acl(path: &Path) -> Value {
            let script = format!(
                "$ErrorActionPreference='Stop'; $a=Get-Acl -LiteralPath {}; \
                 $everyone=@($a.Access | Where-Object {{ $_.AccessControlType -eq 'Allow' -and \
                 $_.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value -eq 'S-1-1-0' }}); \
                 [pscustomobject]@{{ protected=$a.AreAccessRulesProtected; everyoneAllow=($everyone.Count -gt 0); sddl=$a.Sddl }} | ConvertTo-Json -Compress",
                ps_literal(path)
            );
            serde_json::from_str(run_ps(&script).trim()).unwrap()
        }

        let root = temp_root();
        fs::create_dir_all(&root).unwrap();
        let setup = format!(
            "$ErrorActionPreference='Stop'; $p={}; $a=Get-Acl -LiteralPath $p; \
             $sid=[System.Security.Principal.SecurityIdentifier]::new('S-1-1-0'); \
             $flags=[System.Security.AccessControl.InheritanceFlags]::ContainerInherit -bor [System.Security.AccessControl.InheritanceFlags]::ObjectInherit; \
             $rule=[System.Security.AccessControl.FileSystemAccessRule]::new($sid, [System.Security.AccessControl.FileSystemRights]::FullControl, $flags, [System.Security.AccessControl.PropagationFlags]::None, [System.Security.AccessControl.AccessControlType]::Allow); \
             $a.AddAccessRule($rule); Set-Acl -LiteralPath $p -AclObject $a",
            ps_literal(&root)
        );
        run_ps(&setup);
        let parent_before = acl(&root);
        assert_eq!(parent_before["everyoneAllow"], true);

        let mut store = Store::open(root.clone()).unwrap();
        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "unknown",
            None,
            false,
            true,
        );
        let parent_after = acl(&root);
        assert_eq!(parent_after["sddl"], parent_before["sddl"]);
        for path in [root.join(DIRECTORY_NAME), usage_path(&root)] {
            let actual = acl(&path);
            assert_eq!(actual["protected"], true);
            assert_eq!(actual["everyoneAllow"], false);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_usage_child_does_not_change_profile_parent_mode() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root();
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        let mut store = Store::open(root.clone()).unwrap();
        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "unknown",
            None,
            false,
            true,
        );
        assert_eq!(
            fs::metadata(&root).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::metadata(root.join(DIRECTORY_NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(usage_path(&root))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn non_system_parent_symlink_is_rejected() {
        use std::os::unix::fs::symlink;
        let real = temp_root();
        let alias = temp_root();
        fs::create_dir_all(&real).unwrap();
        symlink(&real, &alias).unwrap();
        assert!(Store::open(alias.clone()).is_err());
        fs::remove_file(alias).unwrap();
        fs::remove_dir_all(real).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_system_tmp_alias_resolves_to_private_tmp() {
        let alias = Path::new("/tmp");
        assert!(fs::symlink_metadata(alias)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::canonicalize(alias).unwrap(), Path::new("/private/tmp"));
        let root = alias.join(format!("ultra-api-usage-{}", uuid::Uuid::new_v4()));
        let normalized = normalize_profile_root(root.clone());
        assert!(normalized.starts_with("/private/tmp"));
        let mut store = Store::open(root).unwrap();
        store.record(
            "polish",
            "gpt-6-luna",
            "priority",
            "unknown",
            None,
            false,
            true,
        );
        assert!(usage_path(&normalized).exists());
        fs::remove_dir_all(normalized).unwrap();
    }
}
