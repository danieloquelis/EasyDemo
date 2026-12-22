# Build the Windows installer: target\dist\EasyDemo-<version>-Setup.exe. Run on Windows from the repository.
# Needs Rust, Visual Studio Build Tools (with CMake) and LLVM (LIBCLANG_PATH) for whisper.cpp.
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot)
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
cargo build --release -p easydemo
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force target\dist | Out-Null
$setup = "target\dist\EasyDemo-$version-Setup.exe"
Copy-Item target\release\easydemo.exe $setup -Force
"Wrote $setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
