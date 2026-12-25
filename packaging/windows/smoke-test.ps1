# Checks a built .exe on Windows: it opens its window, and it updates itself
# from a stand-in for GitHub's releases. Screenshots land in smoke-test/.
#
#   packaging/windows/smoke-test.ps1 malen|model-editor
param([Parameter(Mandatory)][ValidateSet('malen', 'model-editor')][string]$App)
$ErrorActionPreference = 'Stop'

$root = Resolve-Path "$PSScriptRoot/../.."
$name = if ($App -eq 'malen') { 'Malen.org' } else { 'Modular-Creation-Engine' }
$dir = "$root/smoke-test"
New-Item -ItemType Directory -Force "$dir/web", "$dir/app" | Out-Null
$exe = "$dir/app/$name.exe"
Copy-Item "$root/dist/$name.exe" $exe

# Build servers have no graphics driver, and Windows' own OpenGL is too old for
# the model editor: put Mesa's software one next to it.
if ($App -eq 'model-editor') {
    $mesa = 'https://github.com/pal1000/mesa-dist-win/releases/download/24.3.4/mesa3d-24.3.4-release-msvc.7z'
    Invoke-WebRequest $mesa -OutFile "$dir/mesa.7z"
    7z e "$dir/mesa.7z" "-o$dir/app" x64/opengl32.dll x64/libgallium_wgl.dll x64/libglapi.dll | Out-Null
    # Mesa would otherwise pick its Direct3D 12 driver, which crashes on these
    # servers when it shows the first picture.
    $env:GALLIUM_DRIVER = 'llvmpipe'
}

function Save-Screenshot($file) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save("$dir/$file")
}

function Start-App {
    $p = Start-Process $exe -PassThru
    foreach ($i in 1..60) {
        Start-Sleep 1
        $p.Refresh()
        if ($p.HasExited) { throw "$name stopped with code $($p.ExitCode)" }
        if ($p.MainWindowHandle -ne 0) { Start-Sleep 5; return $p }
    }
    Save-Screenshot "$App-no-window.png"
    throw "$name opened no window"
}

function Stop-App($p) {
    if ($p.HasExited) { throw "$name stopped by itself with code $($p.ExitCode)" }
    Stop-Process $p
    $p.WaitForExit()
}

# 1. It starts.
$env:TPF3_NO_UPDATE_CHECK = '1'
$p = Start-App
Save-Screenshot "$App-start.png"
Stop-App $p
Remove-Item Env:TPF3_NO_UPDATE_CHECK

# 2. It replaces itself with a "newer" release: the same program with a few
# bytes added, which Windows ignores.
$new = "$dir/web/$name.exe"
Copy-Item $exe $new
[IO.File]::AppendAllText($new, 'newer')
$sum = (Get-FileHash $new).Hash.ToLower()
$web = 'http://127.0.0.1:8765'
ConvertTo-Json -Depth 5 @(, @{
        tag_name = "$App-v99.0.0"; html_url = $web
        assets   = @(, @{
                name = "$name.exe"; browser_download_url = "$web/$name.exe"
                size = (Get-Item $new).Length; digest = "sha256:$sum"
            })
    }) | Set-Content "$dir/web/releases.json"
$server = Start-Process python -ArgumentList '-m', 'http.server', '8765', '--bind', '127.0.0.1', '--directory', "$dir/web" -PassThru -WindowStyle Hidden
try {
    # The app asks once, at launch: wait until the server answers.
    foreach ($i in 1..30) {
        try { Invoke-WebRequest "$web/releases.json" | Out-Null; break } catch { Start-Sleep 1 }
    }
    $env:TPF3_UPDATE_API = "$web/releases.json"
    $p = Start-App
    foreach ($i in 1..30) {
        if ((Test-Path $exe) -and (Test-Path "$exe.old") -and (Get-FileHash $exe).Hash -eq $sum) { break }
        Start-Sleep 1
    }
    Start-Sleep 2
    Save-Screenshot "$App-updated.png"
    if ((Get-FileHash $exe).Hash -ne $sum) { throw 'the update was not installed' }
    Stop-App $p
}
finally {
    Stop-Process $server
    Remove-Item Env:TPF3_UPDATE_API
}

# 3. The new version starts and clears away the old one.
$env:TPF3_NO_UPDATE_CHECK = '1'
$p = Start-App
if (Test-Path "$exe.old") { throw 'the old version was left behind' }
Stop-App $p
Write-Output "$name starts and updates itself."
