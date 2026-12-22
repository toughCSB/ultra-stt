//! Passive timing for one isolated, opt-in cursor QA run.
//!
//! No user text, target identity, clipboard data, or IPC is recorded. The
//! runtime gate requires the `cursor-qa` Cargo feature, an explicit run tag,
//! and an already owned isolated profile with a matching marker file.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

struct Trace {
    run_id: String,
    host: String,
    clock_kind: &'static str,
    active: Mutex<Active>,
}

#[derive(Default)]
struct Active {
    generation: Option<u64>,
    last: Option<Stage>,
    used: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    SttComplete,
    PolishComplete,
    PolishSkipped,
    OutputComplete,
    PathSkipped,
}

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::SttComplete => "stt_complete",
            Self::PolishComplete => "polish_complete",
            Self::PolishSkipped => "polish_skipped",
            Self::OutputComplete => "output_complete",
            Self::PathSkipped => "path_skipped",
        }
    }
}

static TRACE: OnceLock<Trace> = OnceLock::new();

/// Called once during application setup, after the normal profile path is known.
pub(crate) fn initialize(profile: &Path, default_profile: &Path) {
    if std::env::var("ULTRA_STT_CURSOR_QA").ok().as_deref() != Some("1") {
        return;
    }
    let Ok(run_id) = std::env::var("ULTRA_STT_CURSOR_QA_RUN_TAG") else {
        return;
    };
    if !valid_run_tag(&run_id) {
        return;
    }
    let Some(configured) = std::env::var_os("ULTRA_STT_DATA_DIR") else {
        return;
    };
    if !owned_profile(profile, default_profile, Path::new(&configured), &run_id) {
        return;
    }
    let Some((clock_kind, _)) = clock_ns() else {
        return;
    };
    let Some(host) = host_name() else {
        return;
    };
    let _ = TRACE.set(Trace {
        run_id,
        host,
        clock_kind,
        active: Mutex::new(Active::default()),
    });
}

fn valid_run_tag(run_id: &str) -> bool {
    run_id.len() == 12
        && run_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn owned_profile(profile: &Path, default_profile: &Path, configured: &Path, run_id: &str) -> bool {
    if !profile.is_absolute() || !configured.is_absolute() || !valid_run_tag(run_id) {
        return false;
    }
    let (Ok(profile), Ok(configured)) = (profile.canonicalize(), configured.canonicalize()) else {
        return false;
    };
    if profile != configured {
        return false;
    }
    let default = default_profile
        .canonicalize()
        .unwrap_or_else(|_| default_profile.to_path_buf());
    if profile == default || profile.starts_with(&default) || default.starts_with(&profile) {
        return false;
    }
    let marker = profile.join(format!("cursor-qa-owned-{run_id}.marker"));
    std::fs::read_to_string(marker)
        .ok()
        .as_deref()
        .map(str::trim)
        == Some(run_id)
}

/// The stop edge is key-up in hold mode, or the second press in toggle mode.
pub(crate) fn release(generation: u64) {
    let Some(trace) = TRACE.get() else { return };
    release_with(trace, generation, log);
}

fn release_with(
    trace: &Trace,
    generation: u64,
    emit: impl Fn(&Trace, &str, u64, Option<&'static str>),
) {
    if generation == 0 {
        return;
    }
    let Some((_, stamp)) = clock_ns() else { return };
    let mut state = trace
        .active
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if state.used {
        return;
    }
    state.used = true;
    state.generation = Some(generation);
    state.last = None;
    emit(trace, "release", stamp, None);
}

pub(crate) fn stage(generation: u64, stage: Stage, reason: Option<&'static str>) {
    let Some(trace) = TRACE.get() else { return };
    stage_with(trace, generation, stage, reason, log);
}

fn stage_with(
    trace: &Trace,
    generation: u64,
    stage: Stage,
    reason: Option<&'static str>,
    emit: impl Fn(&Trace, &str, u64, Option<&'static str>),
) {
    let Some((_, stamp)) = clock_ns() else { return };
    let mut state = trace
        .active
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if state.generation != Some(generation) {
        return;
    }
    let allowed = matches!(
        (state.last, stage),
        (None, Stage::SttComplete | Stage::PathSkipped)
            | (
                Some(Stage::SttComplete),
                Stage::PolishComplete | Stage::PolishSkipped | Stage::PathSkipped
            )
            | (
                Some(Stage::PolishComplete | Stage::PolishSkipped),
                Stage::OutputComplete | Stage::PathSkipped
            )
    );
    if !allowed {
        return;
    }
    state.last = Some(stage);
    emit(trace, stage.name(), stamp, reason);
    if matches!(stage, Stage::OutputComplete | Stage::PathSkipped) {
        state.generation = None;
    }
}

fn log(trace: &Trace, stage: &str, monotonic_ns: u64, reason: Option<&'static str>) {
    tracing::info!(
        "[Cursor QA Timing] {}",
        event(trace, stage, monotonic_ns, reason)
    );
}

fn event(
    trace: &Trace,
    stage: &str,
    monotonic_ns: u64,
    reason: Option<&'static str>,
) -> serde_json::Value {
    let mut event = serde_json::json!({
        "run_id": &trace.run_id,
        "stage": stage,
        "host": &trace.host,
        "clock_kind": trace.clock_kind,
        "monotonic_ns": monotonic_ns,
    });
    if let Some(reason) = reason {
        event["reason"] = serde_json::Value::String(reason.to_string());
    }
    event
}

#[cfg(target_os = "macos")]
fn clock_ns() -> Option<(&'static str, u64)> {
    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut Timebase) -> i32;
    }
    let mut base = Timebase { numer: 0, denom: 0 };
    if unsafe { mach_timebase_info(&mut base) } != 0 || base.denom == 0 {
        return None;
    }
    let ticks = unsafe { mach_absolute_time() };
    let nanos = (ticks as u128).checked_mul(base.numer as u128)? / base.denom as u128;
    Some(("mach_absolute_ns", u64::try_from(nanos).ok()?))
}

#[cfg(target_os = "windows")]
fn clock_ns() -> Option<(&'static str, u64)> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(value: *mut i64) -> i32;
        fn QueryPerformanceFrequency(value: *mut i64) -> i32;
    }
    let (mut counter, mut frequency) = (0_i64, 0_i64);
    if unsafe { QueryPerformanceCounter(&mut counter) } == 0
        || unsafe { QueryPerformanceFrequency(&mut frequency) } == 0
        || counter < 0
        || frequency <= 0
    {
        return None;
    }
    let nanos = (counter as u128).checked_mul(1_000_000_000)? / frequency as u128;
    Some(("windows_qpc_ns", u64::try_from(nanos).ok()?))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn clock_ns() -> Option<(&'static str, u64)> {
    None
}

#[cfg(target_os = "windows")]
fn host_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

#[cfg(target_os = "macos")]
fn host_name() -> Option<String> {
    unsafe extern "C" {
        fn gethostname(name: *mut std::ffi::c_char, len: usize) -> i32;
    }
    let mut bytes = [0_i8; 256];
    if unsafe { gethostname(bytes.as_mut_ptr(), bytes.len()) } != 0 {
        return None;
    }
    unsafe { std::ffi::CStr::from_ptr(bytes.as_ptr()) }
        .to_str()
        .ok()
        .map(str::to_string)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn host_name() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn isolated_profile_gate_rejects_default_and_wrong_marker() {
        let root = std::env::temp_dir().join(format!(
            "ultra-cursor-qa-test-{}-{}",
            std::process::id(),
            clock_ns().unwrap().1
        ));
        let isolated = root.join("isolated");
        let default = root.join("normal");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&isolated).unwrap();
        std::fs::create_dir(&default).unwrap();
        let tag = "abc123abc123";
        let marker = isolated.join(format!("cursor-qa-owned-{tag}.marker"));
        std::fs::write(&marker, tag).unwrap();
        assert!(owned_profile(&isolated, &default, &isolated, tag));
        assert!(!owned_profile(&default, &default, &default, tag));
        assert!(!owned_profile(&isolated, &default, &isolated, "invalid"));
        std::fs::write(&marker, "wrong").unwrap();
        assert!(!owned_profile(&isolated, &default, &isolated, tag));
        std::fs::remove_file(marker).unwrap();
        std::fs::remove_dir(isolated).unwrap();
        std::fs::remove_dir(default).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn trace_emits_real_clock_order_and_only_one_run() {
        let trace = Trace {
            run_id: "abc123abc123".to_string(),
            host: host_name().unwrap(),
            clock_kind: clock_ns().unwrap().0,
            active: Mutex::new(Active::default()),
        };
        let events = Mutex::new(Vec::new());
        let sink = |trace: &Trace, stage: &str, stamp: u64, reason| {
            events
                .lock()
                .unwrap()
                .push(event(trace, stage, stamp, reason));
        };
        release_with(&trace, 7, &sink);
        stage_with(&trace, 8, Stage::SttComplete, None, &sink);
        stage_with(&trace, 7, Stage::SttComplete, None, &sink);
        stage_with(
            &trace,
            7,
            Stage::PolishSkipped,
            Some("disabled_or_unavailable"),
            &sink,
        );
        stage_with(&trace, 7, Stage::OutputComplete, None, &sink);
        stage_with(&trace, 7, Stage::OutputComplete, None, &sink);
        release_with(&trace, 8, &sink);
        let events = events.lock().unwrap();
        let stages: Vec<_> = events
            .iter()
            .map(|value| value["stage"].as_str().unwrap())
            .collect();
        assert_eq!(
            stages,
            [
                "release",
                "stt_complete",
                "polish_skipped",
                "output_complete"
            ]
        );
        let stamps: Vec<_> = events
            .iter()
            .map(|value| value["monotonic_ns"].as_u64().unwrap())
            .collect();
        assert!(stamps.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(events[0]["run_id"], "abc123abc123");
        assert_eq!(events[0]["clock_kind"], trace.clock_kind);
        assert_eq!(events[2]["reason"], "disabled_or_unavailable");
        assert!(!events[0].to_string().contains("target"));
    }
}
