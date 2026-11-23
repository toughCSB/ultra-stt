param([switch]$ApprovedSixJobs)
$ErrorActionPreference = 'Stop'
if (!$ApprovedSixJobs) { throw 'Explicit six-job approval required; pass -ApprovedSixJobs only after approval' }
$repo = (Resolve-Path "$PSScriptRoot/../../..").Path
$root = (Resolve-Path "$repo/..").Path
$buildRoot = Join-Path $env:TEMP 'ultra-qa-20261123'
$cargoHome = Join-Path $root 'cache/cargo'
$toolchain = Join-Path $env:USERPROFILE '.rustup/toolchains/1.96.1-x86_64-pc-windows-msvc/bin'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
if (!(Test-Path (Join-Path $root 'runtime/codex-app-home/model-instructions.md'))) { throw 'Isolated app profile missing' }
if ((Get-Content -LiteralPath (Join-Path $root 'runtime/codex-profile') -Raw).Trim() -ne 'isolated') { throw 'Shared profile forbidden' }
if (!(Test-Path $cargoHome)) { throw 'Existing Cargo cache missing' }
$vs = & $vswhere -latest -products '*' -property installationPath
if (!$vs) { throw 'Visual Studio build tools missing' }
$env:PATH = "$toolchain;$(Join-Path $vs.Trim() 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin');$env:PATH"
$env:CARGO_TARGET_DIR = Join-Path $buildRoot 'target'
$env:CARGO_HOME = $cargoHome
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_BUILD_JOBS = '3'
$env:CARGO_INCREMENTAL = '0'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:RUST_TEST_THREADS = '1'
$env:ULTRA_STT_ROOT = $root
$env:ULTRA_CLEANUP_APPROVAL = '6_SYNTHETIC_CALLS_APPROVED'
$log = Join-Path $buildRoot 'korean-cleanup-model-comparison.log'
Set-Location $repo
& cargo.exe test --locked --offline --manifest-path src-tauri/Cargo.toml --test cleanup_comparison compare_original_and_minimal_on_same_synthetic_texts -- --ignored --exact --nocapture *> $log
$code = $LASTEXITCODE
Write-Output "model_log=$log exit=$code"
exit $code
