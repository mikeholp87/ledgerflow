# Checks the Windows prerequisites for building LedgerFlow. Installs nothing.
$ErrorActionPreference = 'Stop'
function Check($name, $cmd) {
  if (Get-Command $cmd -ErrorAction SilentlyContinue) { "{0,-12} {1}" -f $name, (& $cmd --version | Select-Object -First 1) }
  else { "{0,-12} MISSING" -f $name }
}
Check 'rustc' 'rustc'; Check 'cargo' 'cargo'; Check 'node' 'node'; Check 'pnpm' 'pnpm'

$rustup = & rustup show active-toolchain 2>$null
if ($rustup -notmatch 'msvc') { 'WARNING: install the MSVC Rust toolchain: rustup default stable-x86_64-pc-windows-msvc' }

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere) -or -not (& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)) {
  'MISSING: Visual Studio Build Tools with the "Desktop development with C++" workload'
}
$wv = Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue
if ($wv) { "WebView2     $($wv.pv)" } else { 'MISSING: WebView2 runtime (preinstalled on Windows 11)' }
'Perl and make are required to build the vendored SQLCipher/OpenSSL (Strawberry Perl + `winget install GnuWin32.Make` or MSYS2).'
'Then: pnpm install; pnpm tauri dev'
'Installers: WiX Toolset (MSI) and NSIS are downloaded automatically by tauri build.'
'Not yet tested on Windows: see docs/PROJECT_STATUS.md'
