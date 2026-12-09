param([string]$ExePath = "d:\Documents\Project\Capsule Taksbar\release\capsule-bar.exe")
# Loop: launch the exe with WebView2 remote debugging and read the page URL the capsule loaded.
# RED   = page URL is the Vite dev server (http://localhost:1420), blank/error page in release
# GREEN = page URL is the embedded protocol (tauri.localhost / https://tauri.localhost)
Get-Process capsule-bar -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 1
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9333"
$p = Start-Process $ExePath -WorkingDirectory (Split-Path $ExePath) -PassThru
$pages = @()
for ($i = 0; $i -lt 25; $i++) {
    Start-Sleep -Milliseconds 600
    try { $all = Invoke-RestMethod "http://127.0.0.1:9333/json" -TimeoutSec 2 } catch { continue }
    $pages = @($all | Where-Object { $_.type -eq "page" })
    if ($pages | Where-Object { $_.url -ne "about:blank" }) { break }
}
Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
foreach ($pg in $pages) { "url=$($pg.url) title=$($pg.title)" }
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
if ($pages.Count -eq 0) { "NO_PAGES"; exit 2 }
if ($pages | Where-Object { $_.url -match "localhost:1420" }) { "RED: capsule loads dev server URL"; exit 1 }
if ($pages | Where-Object { $_.url -match "tauri.localhost" }) { "GREEN: capsule loads embedded assets"; exit 0 }
"INCONCLUSIVE"; exit 3
