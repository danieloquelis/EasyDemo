# Build the Windows downloads into target\dist. Run on Windows from the repository:
#   EasyDemo-<version>-Installer.exe  the installer for the download page (the app installs itself)
#   EasyDemo-<version>.msix       the Microsoft Store package; Microsoft signs it when it is published
# With -Store the package carries EasyDemo's identity from Partner Center > Product identity. Without it, it is only for testing: with
# Developer Mode on, `Add-AppxPackage -Register target\msix\AppxManifest.xml` installs it without a signature.
# Needs Rust, Visual Studio Build Tools (with CMake and the Windows SDK) and LLVM (LIBCLANG_PATH) for whisper.cpp.
param(
    # The identity Partner Center gave EasyDemo (Store ID 9NJDWBZGWP3B), for the package that is uploaded.
    [switch]$Store,
    # The Store never takes two different packages with one number, not even after refusing the first. This gives the
    # package its own number, such as 3.0.1, while the app and the installer keep the version in Cargo.toml.
    [string]$PackageVersion,
    [string]$IdentityName = "EasyDemo.Test",
    [string]$Publisher = "CN=EasyDemo Test",
    [string]$PublisherDisplayName = "EasyDemo"
)
if ($Store) {
    $IdentityName = "DanielOquelis.EasyDemo"
    $Publisher = "CN=36D0ECC5-EAB7-441C-B0D0-7A0152EB1EA2"
    $PublisherDisplayName = "Daniel Oquelis"
}
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot)
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
cargo build --release -p easydemo
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
New-Item -ItemType Directory -Force target\dist | Out-Null

$setup = "target\dist\EasyDemo-$version-Installer.exe"
Copy-Item target\release\easydemo.exe $setup -Force
"Wrote $setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"

$stage = "target\msix"
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item target\release\easydemo.exe "$stage\EasyDemo.exe"
Copy-Item -Recurse packaging\msix\Assets "$stage\Assets"
if (-not $PackageVersion) { $PackageVersion = ($version -split '[.-]')[0..2] -join '.' }
if ($PackageVersion -notmatch '^\d+\.\d+\.\d+$') { throw "The package version must look like 1.2.3, not $PackageVersion" }
(Get-Content packaging\msix\AppxManifest.xml -Raw).
    Replace("{IdentityName}", $IdentityName).
    Replace("{Publisher}", [Security.SecurityElement]::Escape($Publisher)).
    Replace("{PublisherDisplayName}", [Security.SecurityElement]::Escape($PublisherDisplayName)).
    Replace("{Version}", "$PackageVersion.0") | Set-Content "$stage\AppxManifest.xml" -Encoding UTF8
$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" | Sort-Object FullName | Select-Object -Last 1
if (-not $makeappx) { throw "makeappx.exe not found: install the Windows SDK" }
$msix = "target\dist\EasyDemo-$PackageVersion.msix"
& $makeappx.FullName pack /o /d $stage /p $msix | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makeappx failed" }
"Wrote $msix ($([math]::Round((Get-Item $msix).Length / 1MB, 1)) MB)"
