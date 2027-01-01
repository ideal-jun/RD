param([switch]$VerifyInstall, [switch]$Offline)
$ErrorActionPreference = 'Stop'
Set-Location (Resolve-Path "$PSScriptRoot\..\..")
$version = (Get-Content Cargo.toml | Select-String '^version = "(.+)"$').Matches[0].Groups[1].Value
if (!(Select-String -Path packaging\windows\installer.iss -Pattern "^AppVersion=$([regex]::Escape($version))$")) {
    throw 'Windows and Cargo versions differ'
}
cargo build --locked --release
if ($LASTEXITCODE -ne 0) { throw 'Release build failed' }
$binary = Resolve-Path 'target\release\redis-desk.exe'
python packaging\windows\portable.py "$binary"
if ($LASTEXITCODE -ne 0) { throw 'Portable package verification failed' }
$compiler = Get-Command ISCC.exe -ErrorAction SilentlyContinue
if ($compiler) { $compiler = $compiler.Source }
else { $compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe' }
& $compiler 'packaging\windows\installer.iss'
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
if (!$VerifyInstall) { return }

# Disposable CI runner only. Don't change an existing user's installation.
if (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\dev.redisdesk.desktop_is1') {
    throw 'Run installer checks on a clean Windows runner'
}
$shortcuts = foreach ($folder in 'DesktopDirectory', 'Programs') {
    Join-Path ([Environment]::GetFolderPath($folder)) 'RD.lnk'
}
foreach ($shortcut in $shortcuts) {
    if (Test-Path -LiteralPath $shortcut) { throw "Existing shortcut: $shortcut" }
}
$shell = New-Object -ComObject WScript.Shell
$dir = Join-Path ([IO.Path]::GetTempPath()) "rd-test-$([guid]::NewGuid())"
$setup = Resolve-Path 'dist\RD-Setup.exe'
function Invoke-RDSetup([string]$program, [string[]]$options) {
    $child = Start-Process -FilePath $program -ArgumentList $options -Wait -PassThru
    if ($child.ExitCode -ne 0) { throw "$program exited with $($child.ExitCode)" }
}
$silent = @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART')
try {
    foreach ($pass in @('install','reinstall')) {
        Invoke-RDSetup $setup ($silent + @("/DIR=""$dir"""))
        foreach ($shortcut in $shortcuts) {
            if ($shell.CreateShortcut($shortcut).TargetPath -ne "$dir\RD.exe") {
                throw "Missing or incorrect shortcut after ${pass}: $shortcut"
            }
        }
        if ((Get-FileHash "$dir\RD.exe").Hash -ne (Get-FileHash $binary).Hash) {
            throw "Installed executable differs after $pass"
        }
        if ($Offline) { continue }
        python tests\installed.py "$dir\RD.exe" --reconnect
        if ($LASTEXITCODE -ne 0) { throw "Start and Redis checks failed after $pass" }
    }
} finally {
    if (Test-Path "$dir\unins000.exe") { Invoke-RDSetup "$dir\unins000.exe" $silent }
}
if (Test-Path "$dir\RD.exe") { throw 'Uninstall failed' }
foreach ($shortcut in $shortcuts) {
    if (Test-Path -LiteralPath $shortcut) { throw "Shortcut left after uninstall: $shortcut" }
}
