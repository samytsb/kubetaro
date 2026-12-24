# Opens the app given by its path on a cluster that does not exist, checks that its window
# comes up and stays, and saves a picture of the screen in window/. For the Windows job of the
# release workflow: no test of this repository opens a window.
param([Parameter(Mandatory)][string]$App)
$ErrorActionPreference = 'Stop'

New-Item -ItemType Directory -Force window | Out-Null
$config = Join-Path $env:RUNNER_TEMP 'kubeconfig.yaml'
@'
apiVersion: v1
kind: Config
current-context: nowhere
clusters: [{name: nowhere, cluster: {server: "https://127.0.0.1:9"}}]
users: [{name: nobody, user: {token: none}}]
contexts: [{name: nowhere, context: {cluster: nowhere, user: nobody}}]
'@ | Set-Content $config

$process = Start-Process (Resolve-Path $App) -PassThru -ArgumentList @(
  '--kubeconfig', $config, '--context', 'nowhere', '--window', '1200x760')
$deadline = (Get-Date).AddSeconds(40)
do {
  Start-Sleep -Milliseconds 500
  $process.Refresh()
} until ($process.HasExited -or $process.MainWindowTitle -or (Get-Date) -gt $deadline)
# The page, its styles and its fonts.
Start-Sleep -Seconds 8
$process.Refresh()

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$picture = [System.Drawing.Bitmap]::new($screen.Width, $screen.Height)
$graphics = [System.Drawing.Graphics]::FromImage($picture)
$graphics.CopyFromScreen($screen.Location, [System.Drawing.Point]::Empty, $screen.Size)
$picture.Save((Join-Path (Resolve-Path window) 'screen.png'))

if ($process.HasExited) { throw "the app stopped with code $($process.ExitCode)" }
$title = $process.MainWindowTitle
Stop-Process -Id $process.Id
if ($title -ne 'Kubetaro') { throw "no window of the app: '$title'" }
"The window is open: $title"
