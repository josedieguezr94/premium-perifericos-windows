# Install from a normal Windows terminal. Updates preserve the user's startup choice.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$dest = Join-Path $env:LOCALAPPDATA 'Programs\PremiumPerifericos'
$exe = Join-Path $dest 'premium-perifericos.exe'
$source = Join-Path $root 'target\release\premium-perifericos.exe'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

function Close-PremiumPerifericos {
    $instances = @(Get-Process -Name premium-perifericos -ErrorAction SilentlyContinue)
    if ($instances.Count -eq 0) { return }
    if ($instances.Count -ne 1 -or $instances[0].Path -ne $exe) {
        throw 'Hay otra copia de Premium Periféricos. Ciérrala con «Salir» antes de actualizar.'
    }

    # Acquire the original process handle before sending the asynchronous quit request.
    $app = $instances[0]
    $null = $app.Handle
    Start-Process -FilePath $exe -ArgumentList '--salir' -WindowStyle Hidden
    if (-not $app.WaitForExit(10000)) {
        throw 'La aplicación no se cerró a tiempo. Se canceló la actualización para proteger el perfil del mouse.'
    }
    if ($app.ExitCode -ne 0 -or (Get-Process -Name premium-perifericos -ErrorAction SilentlyContinue)) {
        throw 'No se pudo confirmar un cierre correcto. Revisa el registro antes de actualizar.'
    }
}

if ($env:LOCALAPPDATA -ne [Environment]::GetFolderPath('LocalApplicationData') -or
    $env:LOCALAPPDATA -like '*\#!sandbox.*' -or $env:LOCALAPPDATA -like '*\Packages\*\LocalCache*') {
    throw 'Abre una terminal normal de Windows para instalar en tu perfil de usuario.'
}

if (-not (Get-Command -Name cargo.exe -CommandType Application -ErrorAction SilentlyContinue)) {
    throw 'No encontré Cargo. Instala Rust para Windows con MSVC y vuelve a abrir PowerShell.'
}

Push-Location $root
try {
    # Windows PowerShell may treat cargo's progress on stderr as an error.
    $ErrorActionPreference = 'Continue'
    cargo.exe build --release --locked --target-dir target
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $source -PathType Leaf)) {
        throw 'La compilación falló.'
    }
} finally {
    $ErrorActionPreference = 'Stop'
    Pop-Location
}

$firstInstall = -not (Test-Path -LiteralPath $exe -PathType Leaf)
$enableStartup = $firstInstall -and (-not (Test-Path -LiteralPath $runKey) -or
    (Get-Item -LiteralPath $runKey).GetValueNames() -notcontains 'PremiumPerifericos')
Close-PremiumPerifericos
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item -LiteralPath $source -Destination $exe -Force
if ($enableStartup) {
    if (-not (Test-Path -LiteralPath $runKey)) {
        New-Item -Path $runKey | Out-Null
    }
    New-ItemProperty -LiteralPath $runKey -Name 'PremiumPerifericos' -PropertyType String -Value ('"' + $exe + '"') | Out-Null
}

$programs = [Environment]::GetFolderPath('Programs')
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut((Join-Path $programs 'Premium Periféricos.lnk'))
$link.TargetPath = $exe
$link.Description = 'Batería y ajustes del teclado y el mouse'
$link.Save()

Start-Process -FilePath $exe -WindowStyle Hidden
"Instalado en $exe ($([math]::Round((Get-Item -LiteralPath $exe).Length / 1KB)) KB)."
if ($enableStartup) { 'Se activó el inicio con Windows.' } else { 'Se conservó la configuración de inicio con Windows.' }
