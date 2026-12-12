param(
  [switch]$SkipCargoBuild,
  [switch]$SelfSign
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$tauriConfPath = Join-Path $repoRoot "src-tauri\tauri.conf.json"
$msixSourceDir = Join-Path $repoRoot "src-tauri\msix"
$releaseExe = Join-Path $repoRoot "src-tauri\target\release\akshar.exe"
$stagingDir = Join-Path $repoRoot "src-tauri\target\release\msix-staging"
$bundleOutDir = Join-Path $repoRoot "src-tauri\target\release\bundle\msix"

$tauriConf = Get-Content $tauriConfPath -Raw | ConvertFrom-Json
$appVersion = [string]$tauriConf.version
$msixVersion = if ($appVersion -match '^\d+\.\d+\.\d+$') { "$appVersion.0" } else { $appVersion }

if (-not $SkipCargoBuild) {
  Write-Host "Building Akshar release binary (no installer bundle)..." -ForegroundColor Cyan
  Push-Location $repoRoot
  try {
    & npm.cmd run build
    if ($LASTEXITCODE -ne 0) { throw "Frontend build failed with exit code $LASTEXITCODE" }
    & cargo tauri build --no-bundle --ci
    if ($LASTEXITCODE -ne 0) { throw "Tauri release build failed with exit code $LASTEXITCODE" }
  }
  finally {
    Pop-Location
  }
}

if (-not (Test-Path $releaseExe)) {
  throw "Release executable not found at $releaseExe"
}

$makeAppx = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "makeappx.exe" -ErrorAction SilentlyContinue |
  Where-Object { $_.FullName -match '\\x64\\makeappx\.exe$' } |
  Sort-Object FullName -Descending |
  Select-Object -First 1 -ExpandProperty FullName

if (-not $makeAppx) {
  $fallbackMakeAppx = "C:\Program Files (x86)\Windows Kits\10\App Certification Kit\makeappx.exe"
  if (Test-Path $fallbackMakeAppx) { $makeAppx = $fallbackMakeAppx }
}

if (-not $makeAppx) {
  throw "Could not locate x64 makeappx.exe from Windows 10/11 SDK."
}

if (Test-Path $stagingDir) {
  Remove-Item $stagingDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stagingDir | Out-Null
New-Item -ItemType Directory -Force -Path $bundleOutDir | Out-Null

Copy-Item $releaseExe (Join-Path $stagingDir "akshar.exe") -Force
Copy-Item (Join-Path $msixSourceDir "Assets") (Join-Path $stagingDir "Assets") -Recurse -Force

$manifestXml = Get-Content (Join-Path $msixSourceDir "AppxManifest.xml") -Raw
$manifestXml = $manifestXml -creplace '(<Identity\b[^>]*\bVersion=")[^"]+(")', "`${1}$msixVersion`$2"
[System.IO.File]::WriteAllText(
  (Join-Path $stagingDir "AppxManifest.xml"),
  $manifestXml,
  [System.Text.UTF8Encoding]::new($false)
)

$outMsix = Join-Path $bundleOutDir "Akshar_${appVersion}_x64.msix"
if (Test-Path $outMsix) {
  Remove-Item $outMsix -Force
}

Write-Host "Packing MSIX with $makeAppx..." -ForegroundColor Cyan
& $makeAppx pack /d $stagingDir /p $outMsix /o
if ($LASTEXITCODE -ne 0) {
  throw "makeappx pack failed with exit code $LASTEXITCODE"
}

if ($SelfSign) {
  $signTool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter "signtool.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty FullName
  if (-not $signTool) {
    throw "signtool.exe not found for -SelfSign."
  }
  $publisherSubject = "CN=C317B83F-7E9F-44EB-A61B-97E11B650B0E"
  $cert = Get-ChildItem Cert:\CurrentUser\My |
    Where-Object { $_.Subject -eq $publisherSubject } |
    Select-Object -First 1
  if (-not $cert) {
    $cert = New-SelfSignedCertificate `
      -Type Custom `
      -Subject $publisherSubject `
      -KeyUsage DigitalSignature `
      -FriendlyName "Akshar Local MSIX Test Cert" `
      -CertStoreLocation "Cert:\CurrentUser\My" `
      -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
  }
  & $signTool sign /fd SHA256 /sha1 $cert.Thumbprint $outMsix
  if ($LASTEXITCODE -ne 0) {
    throw "signtool failed with exit code $LASTEXITCODE"
  }
  Write-Host "Self-signed MSIX for local testing: $outMsix" -ForegroundColor Green
}
else {
  Write-Host "Created upload-ready unsigned MSIX for Partner Center: $outMsix" -ForegroundColor Green
}
