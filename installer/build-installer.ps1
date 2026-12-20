param(
    [string]$RuntimeRoot = '',
    [string]$OutputDir = '',
    [string]$Iscc = ''
)

$ErrorActionPreference = 'Stop'
$installerDir = $PSScriptRoot
$repoRoot = Split-Path $installerDir -Parent

if (-not $RuntimeRoot) {
    $RuntimeRoot = Split-Path $repoRoot -Parent
}
if (-not $OutputDir) {
    $OutputDir = Join-Path $repoRoot 'dist'
}
if (-not $Iscc) {
    $candidates = @(
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
        'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
        'C:\Program Files\Inno Setup 6\ISCC.exe'
    )
    $Iscc = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $Iscc -or -not (Test-Path $Iscc)) {
    throw 'ISCC.exe не найден. Установите Inno Setup 6 и повторите запуск.'
}
foreach ($required in @('droidlite.exe', 'sdk', 'scrcpy')) {
    if (-not (Test-Path (Join-Path $RuntimeRoot $required))) {
        throw "В RuntimeRoot ($RuntimeRoot) не найден $required. Соберите droidlite.exe и положите рядом sdk и scrcpy."
    }
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
& $Iscc "/DRuntimeRoot=$RuntimeRoot" "/DOutputDir=$OutputDir" (Join-Path $installerDir 'DroidHub.iss')
if ($LASTEXITCODE -ne 0) {
    throw "ISCC завершился с кодом $LASTEXITCODE"
}
Get-ChildItem $OutputDir -Filter 'DroidHub-Setup-*.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1 | Select-Object FullName, Length, LastWriteTime
