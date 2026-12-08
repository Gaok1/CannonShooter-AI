# Renderiza os sprites de art/render.html para PNG com o Edge headless.
# Uso:  powershell -File art\render.ps1 [background wall ...]
param([string[]]$Items = @('background', 'brick', 'stone', 'cannon_barrel', 'cannon_base', 'bullseye', 'ball'))

$ErrorActionPreference = 'Continue'
$art = $PSScriptRoot
$out = Join-Path (Split-Path $art) 'sprite'
$edge = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
$profile = 'D:\tools\edge-headless-profile'   # perfil temporário fora do C:
$sizes = @{ background = '3840,1080'; brick = '128,128'; stone = '128,128'; cannon_barrel = '64,200'; cannon_base = '300,140'; bullseye = '128,128'; ball = '48,48' }

foreach ($item in $Items) {
    $png = Join-Path $out "$item.png"
    $url = 'file:///' + ((Join-Path $art 'render.html') -replace '\\', '/') + "?item=$item"
    & $edge --headless=new --disable-gpu --hide-scrollbars --force-device-scale-factor=1 `
        --default-background-color=00000000 --user-data-dir=$profile `
        --window-size=$($sizes[$item]) --screenshot=$png $url 2>&1 | Out-Null
    Start-Sleep -Milliseconds 300
    if (Test-Path $png) { "ok  $item -> $png" } else { "FALHOU  $item" }
}
