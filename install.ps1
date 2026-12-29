#Requires -Version 5.1
# Собирает и ставит morda-wow в %LOCALAPPDATA%\MordaWow.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $root
try {
    cargo build --release
    $target = Join-Path $root 'target\release\morda-wow.exe'
    if (-not (Test-Path $target)) { throw "не найден $target" }
    $dest = Join-Path $env:LOCALAPPDATA 'MordaWow'
    New-Item -ItemType Directory -Force $dest | Out-Null
    $procs = Get-Process morda-wow, morda -ErrorAction SilentlyContinue
    if ($procs) {
        $procs | Stop-Process -Force
        $procs | Wait-Process -Timeout 5 -ErrorAction SilentlyContinue
    }
    # файл может быть занят ещё мгновение после выхода процесса — пробуем несколько раз
    $copied = $false
    for ($i = 0; $i -lt 10 -and -not $copied; $i++) {
        try {
            Copy-Item $target (Join-Path $dest 'morda-wow.exe') -Force -ErrorAction Stop
            $copied = $true
        } catch {
            Start-Sleep -Milliseconds 300
        }
    }
    if (-not $copied) { throw "не удалось записать $dest\morda-wow.exe" }
    Write-Host "Установлено: $dest\morda-wow.exe"

    # ярлык на рабочем столе: запускать нужно именно установленную копию,
    # иначе Windows ограничивает процесс и значок в трей не попадает
    $exe = Join-Path $dest 'morda-wow.exe'
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path ([Environment]::GetFolderPath('Desktop')) 'Мордашка.lnk'))
    $shortcut.TargetPath = $exe
    $shortcut.WorkingDirectory = $dest
    $shortcut.Save()
    Write-Host "Ярлык на рабочем столе: Мордашка"

    # убираем установку прежнего имени (morda)
    $old = Join-Path $env:LOCALAPPDATA 'Morda'
    if (Test-Path $old) { Remove-Item $old -Recurse -Force -ErrorAction SilentlyContinue }
}
finally {
    Pop-Location
}
