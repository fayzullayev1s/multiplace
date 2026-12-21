# multiproapp.ps1 — prototype multi-profile launcher for Windows
# Companion to the macOS/Linux `multiproapp` bash script. Same verified mechanism:
#   Start-Process <App.exe> -ArgumentList "--user-data-dir=<profile dir>"
#     (EQUALS form; the isolation lever is Electron/Chromium, so it is cross-platform)
# No binaries are modified. No env overrides needed. Windows Credential store is never touched.
#
# STATUS: implemented following the verified macOS mechanism + multigravity.ps1 conventions,
#         but NOT yet tested on real Windows hardware. Treat verdicts as provisional until
#         you run `multiproapp probe <app>` on your machine.
#
# Install:  copy this file somewhere on PATH as multiproapp.cmd shim, or call directly:
#           powershell -ExecutionPolicy Bypass -File multiproapp.ps1 <command> ...

param([Parameter(Position=0)][string]$Command = "help",
      [Parameter(ValueFromRemainingArguments=$true)][string[]]$Rest)

$ErrorActionPreference = "Stop"
$VERSION = "0.6.0"

if (-not $env:MULTIPROAPP_HOME) { $env:MULTIPROAPP_HOME = $env:MULTIPLACE_HOME }   # its name up to 0.5.0
$Root      = if ($env:MULTIPROAPP_HOME) { $env:MULTIPROAPP_HOME } else { Join-Path $env:APPDATA "MultiProapp" }
$Earlier   = "MultiPlace", "MultiP-lace", "Multiapp"   # the names up to 0.5.0, of 0.4.0, and up to 0.3.6: clones made then stay usable
if (-not $env:MULTIPROAPP_HOME) { foreach ($n in $Earlier) { $b = Join-Path $env:APPDATA $n
  if ((Test-Path (Join-Path $b "Profiles")) -and -not (Test-Path (Join-Path $Root "Profiles"))) { $Root = $b } } }
$Profiles  = Join-Path $Root "Profiles"
$Trash     = Join-Path $Root "Trash"
$UserReg   = Join-Path $Root "registry.local"
$Wrappers  = [Environment]::GetFolderPath("Programs")   # Start Menu\Programs
$ClaudeMain= Join-Path $env:APPDATA "Claude"            # Claude desktop userData on Windows

# scan locations for Electron apps
$ScanDirs = @(
  (Join-Path $env:LOCALAPPDATA "Programs"),
  $env:ProgramFiles,
  ${env:ProgramFiles(x86)}
) | Where-Object { $_ -and (Test-Path $_) }

# ---- built-in registry (Windows paths are best-effort; run `scan` to be sure) ----
# key ; exe path ; display ; adapter ; verdict ; note
$Builtin = @"
claude;$env:LOCALAPPDATA\AnthropicClaude\claude.exe;Claude;electron;supported;
chatgpt;$env:LOCALAPPDATA\Programs\ChatGPT\ChatGPT.exe;ChatGPT;electron;partial;Data isolates but the ACCOUNT is shared across profiles. Do NOT sign out inside a profile.
notion;$env:LOCALAPPDATA\Programs\Notion\Notion.exe;Notion;electron;supported;
vscode;$env:LOCALAPPDATA\Programs\Microsoft VS Code\Code.exe;Visual Studio Code;vscode;supported;
github;$env:LOCALAPPDATA\GitHubDesktop\GitHubDesktop.exe;GitHub Desktop;electron;supported;
telegram;$env:APPDATA\Telegram Desktop\Telegram.exe;Telegram;none;unsupported;Telegram has native multi-account; profiles are unnecessary.
"@

function Get-Registry {
  $rows = @()
  foreach ($line in ($Builtin -split "`n")) {
    $line = $line.Trim(); if (-not $line) { continue }
    $p = $line -split ";", 6
    $rows += [pscustomobject]@{ key=$p[0]; path=$p[1]; name=$p[2]; adapter=$p[3]; verdict=$p[4]; note=$p[5] }
  }
  if (Test-Path $UserReg) {
    foreach ($line in (Get-Content $UserReg)) {
      $line = $line.Trim(); if (-not $line) { continue }
      $p = $line -split ";", 6
      $rows += [pscustomobject]@{ key=$p[0]; path=$p[1]; name=$p[2]; adapter=$p[3]; verdict=$p[4]; note=$p[5] }
    }
  }
  $rows
}

function Reg($key) { Get-Registry | Where-Object { $_.key -eq $key } | Select-Object -First 1 }
function Die($m)   { Write-Error "multiproapp: $m"; exit 1 }
function Warn($m)  { Write-Host "!!  $m" -ForegroundColor Yellow }
function Info($m)  { Write-Host $m }
function Test-Name($n) { if ($n -notmatch '^[a-zA-Z0-9][a-zA-Z0-9-]{0,40}$') { Die "invalid profile name '$n'" } }
function ProfileDir($key,$name) { Join-Path (Join-Path $Profiles $key) $name }

function Require-App($key) {
  $r = Reg $key
  if (-not $r) { Die "unknown app '$key' — see: multiproapp apps" }
  if ($r.verdict -eq "unsupported") { Die "'$key' is UNSUPPORTED: $($r.note)" }
  if ($r.verdict -eq "untested")    { Warn "'$key' is untested — verify: multiproapp probe $key" }
  if (-not (Test-Path $r.path))     { Die "app not installed: $($r.path)" }
  $r
}

function Running-Procs($dir) {
  # by the switch, or a program that lives in the profile's own folder (proc::lives_in)
  $own = ($dir -replace "\\data$", "") + "\"
  Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
    Where-Object { ($_.CommandLine -and ($_.CommandLine.Contains("--user-data-dir=$dir") -or $_.CommandLine.Contains("--user-data-dir=`"$dir`""))) -or
      ($_.ExecutablePath -and $_.ExecutablePath.StartsWith($own, [StringComparison]::OrdinalIgnoreCase)) }
  # Hermes's background program names the profile only in its environment; its pid file says who it is
  # (Grok Build's helper too, and it stays until it is asked to quit)
  foreach ($n in @("hermes-home\gateway.pid", "*hermes*"), @("grok-home\daemon.json", "*agent-host*")) {
    $f = Join-Path $dir $n[0]
    if (-not (Test-Path $f)) { continue }
    $id = try { (Get-Content $f -Raw | ConvertFrom-Json).pid } catch { $null }
    if ($id) { Get-CimInstance Win32_Process -Filter "ProcessId=$id" -ErrorAction SilentlyContinue | Where-Object { $_.CommandLine -like $n[1] -or $_.Name -in "Cursor.exe", "Grok Build.exe" } }
  }
}
function Is-Running($dir) { [bool](Running-Procs $dir) }

# Home entries that hold an app's account or sessions (adapter::OWN_HOME in the Rust core)
$OwnHome = @{
  "qoder"     = ".qoder", ".config/Qoder", ".config/com.qoder.app.stable"
  "qoderwork" = ".qoderwork", ".qoder"
  "trae"      = ".trae", ".config/Trae"
  "devin"     = ".codeium", ".devin", ".devin-shared", ".windsurf", ".config/devin", ".local/share/devin"
  "zcode"     = @(".zcode")
  "githubcopilot" = ".copilot", ".config/github-copilot", ".config/com.github.githubapp", ".local/share/com.github.githubapp", ".cache/copilot"
  "opencode"  = ".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode", ".config/ai.opencode.desktop", ".local/share/ai.opencode.desktop"
  "kiro"      = ".kiro", ".kiro-shared", ".aws/sso"
}

function Is-Link($p) { $i = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue; [bool]($i -and ($i.Attributes -band [IO.FileAttributes]::ReparsePoint)) }

function Link-All($to, $from, $skip) {
  foreach ($e in Get-ChildItem -LiteralPath $from -Force -ErrorAction SilentlyContinue) {
    $link = Join-Path $to $e.Name
    if ($skip -contains $e.Name -or $e.Name -like "ntuser*" -or (Test-Path -LiteralPath $link)) { continue }
    if ($e.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }  # "My Documents" and the like
    $type = if ($e.PSIsContainer) { "Junction" } else { "HardLink" }        # neither asks for administrator rights
    New-Item -ItemType $type -Path $link -Value $e.FullName -ErrorAction SilentlyContinue | Out-Null
  }
}

# A home folder of the profile's own: links to all of the real one but the app's entries (launch::plain_home)
function Plain-Home($data, $entries) {
  $real = $env:USERPROFILE; $h = Join-Path (Split-Path $data -Parent) "home"
  $own = @("Library", "AppData", ".Trash", ".CFUserTextEncoding")
  New-Item -ItemType Directory -Force -Path (Join-Path $h "AppData\Roaming"), (Join-Path $h "AppData\Local") | Out-Null
  foreach ($e in $entries) {
    $parts = $e.Split("/"); $own += $parts[0]; $at = ""
    for ($i = 0; $i -lt $parts.Count; $i++) {
      $at = if ($at) { "$at/$($parts[$i])" } else { $parts[$i] }
      $d = Join-Path $h $at
      if (Is-Link $d) { [IO.Directory]::Delete($d) }  # the link only, never what it points to
      New-Item -ItemType Directory -Force -Path $d | Out-Null
      if ($i -lt $parts.Count - 1) {
        $skip = $entries | Where-Object { $_.StartsWith("$at/") } | ForEach-Object { $_.Substring($at.Length + 1).Split("/")[0] }
        Link-All $d (Join-Path $real $at) $skip
      }
    }
  }
  Link-All $h $real $own
  $h
}

# What an app must be told so that its account and sessions are the profile's own
function Own-Env($exe, $data) {
  $id = ([IO.Path]::GetFileNameWithoutExtension($exe)).ToLower() -replace "[ _-]", ""
  if ($id -eq "github") { $id = "githubcopilot" } elseif ($id -eq "opencodedesktop") { $id = "opencode" }  # adapter::plain_stem
  $v = @{}
  switch ($id) {  # adapter::ENV_HOME in the Rust core
    "kimicode" { $v.KIMI_CODE_HOME = Join-Path $data "kimi-home" }
    "zcode" { $v.ZCODE_DESKTOP_USER_DATA_DIR = $data }
    "factory" { $v.FACTORY_HOME_OVERRIDE = Join-Path $data "factory-home" }
    "goose" { $v.GOOSE_PATH_ROOT = Join-Path $data "goose-home" }
  }
  foreach ($d in @($v.Values)) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
  # the keys go to that folder, not to the one credential store of the whole computer
  if ($id -eq "factory") { $v.FACTORY_DISABLE_KEYRING = "1" }
  if ($id -eq "goose") { $v.GOOSE_DISABLE_KEYRING = "true" }
  if ($OwnHome.ContainsKey($id)) {
    $h = Plain-Home $data $OwnHome[$id]
    # it asks Windows for the home folder, not USERPROFILE
    if ($id -eq "githubcopilot") { $v.COPILOT_HOME = Join-Path $h ".copilot" }
    if ($id -eq "opencode") {  # a port of its own for its service (launch::opencode_port)
      $sha = [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($data.ToLower()))
      $f = Join-Path $h ".config\opencode\service.json"; $j = [pscustomobject]@{}
      if (Test-Path $f) { $j = Get-Content $f -Raw | ConvertFrom-Json }
      $j | Add-Member -NotePropertyName port -NotePropertyValue (20000 + [BitConverter]::ToUInt16($sha, 0) % 8000) -Force
      [IO.File]::WriteAllText($f, ($j | ConvertTo-Json -Depth 9))  # without a byte order mark
    }
    $v.USERPROFILE = $h; $v.APPDATA = Join-Path $h "AppData\Roaming"; $v.LOCALAPPDATA = Join-Path $h "AppData\Local"
  }
  $v
}

function Launch($exe, $data, $extra) {
  # not $args, which is PowerShell's own; no empty entries; quoted, because Start-Process joins them with spaces
  $argv = @("--user-data-dir=$data") + @($extra | Where-Object { $_ }) | ForEach-Object { if ($_ -match '\s' -and $_ -notmatch '"') { $k, $v = $_ -split '=', 2; if ($null -ne $v) { "$k=`"$v`"" } else { "`"$_`"" } } else { $_ } }
  $own = Own-Env $exe $data; $wasOwn = @{}
  foreach ($k in $own.Keys) { $wasOwn[$k] = [Environment]::GetEnvironmentVariable($k) }
  # DeepSeek Harness keeps its sign-in and sessions in DSH_HOME, which --user-data-dir does not move
  $was = $env:DSH_HOME
  $names = "HERMES_HOME", "HERMES_DESKTOP_USER_DATA_DIR", "HERMES_DESKTOP_HERMES_ROOT", "MOLTEN_GLASS_DAEMON_DIR"
  $wasH = $names | ForEach-Object { [Environment]::GetEnvironmentVariable($_) }
  # Hermes does the same in HERMES_HOME; the installer opens the app it built (launch::hermes_env)
  if ((Split-Path $exe -Leaf) -in "Hermes.exe", "Hermes-Setup.exe") {
    $hr = Join-Path $env:LOCALAPPDATA "hermes\hermes-agent"
    if ((Split-Path $exe -Leaf) -eq "Hermes-Setup.exe") {
      $exe = "win-unpacked", "win-arm64-unpacked" | ForEach-Object { Join-Path $hr "apps\desktop\release\$_\Hermes.exe" } |
        Where-Object { Test-Path $_ } | Select-Object -First 1
      if (-not $exe) { throw "Hermes is not set up yet: open it once and let it finish installing" }
    }
    $env:HERMES_HOME = Join-Path $data "hermes-home"
    New-Item -ItemType Directory -Force -Path $env:HERMES_HOME | Out-Null
    $env:HERMES_DESKTOP_USER_DATA_DIR = $data
    if (Test-Path $hr) { $env:HERMES_DESKTOP_HERMES_ROOT = $hr }
  }
  # Grok Build's helper keeps the agents' sessions in this folder (launch::grok_home)
  if ((Split-Path $exe -Leaf) -in "Cursor.exe", "Grok Build.exe") {
    $env:MOLTEN_GLASS_DAEMON_DIR = Join-Path $data "grok-home"
    New-Item -ItemType Directory -Force -Path $env:MOLTEN_GLASS_DAEMON_DIR | Out-Null
  }
  if ((Split-Path $exe -Leaf) -eq "DeepSeek Harness.exe") {
    $env:DSH_HOME = Join-Path $data "dsh-home"
    New-Item -ItemType Directory -Force -Path $env:DSH_HOME | Out-Null
  }
  foreach ($k in $own.Keys) { [Environment]::SetEnvironmentVariable($k, $own[$k]) }
  try { Start-Process -FilePath $exe -ArgumentList $argv } finally {
    foreach ($k in $own.Keys) { [Environment]::SetEnvironmentVariable($k, $wasOwn[$k]) }
    $env:DSH_HOME = $was
    for ($i = 0; $i -lt $names.Count; $i++) { [Environment]::SetEnvironmentVariable($names[$i], $wasH[$i]) }
  }
}

# ------------------------------------------------------------------ commands
function Cmd-Apps {
  "{0,-20} {1,-22} {2,-11} {3}" -f "KEY","APP","VERDICT","NOTE"
  foreach ($r in Get-Registry) {
    $v = if (Test-Path $r.path) { $r.verdict } else { "not installed" }
    "{0,-20} {1,-22} {2,-11} {3}" -f $r.key,$r.name,$v,$r.note
  }
}

function Cmd-Scan {
  New-Item -ItemType Directory -Force -Path $Root | Out-Null
  Info "scanning for profile-capable apps (windows)…"
  $added=0; $known=0; $nonelectron=0
  foreach ($d in $ScanDirs) {
    Get-ChildItem -Path $d -Directory -ErrorAction SilentlyContinue | ForEach-Object {
      $exe = Get-ChildItem -Path $_.FullName -Filter *.exe -ErrorAction SilentlyContinue | Select-Object -First 1
      if (-not $exe) { return }
      # Electron heuristic: a resources\app.asar next to the exe, or Chromium data files
      $isElectron = (Test-Path (Join-Path $_.FullName "resources\app.asar")) -or (Test-Path (Join-Path $_.FullName "icudtl.dat"))
      if (-not $isElectron) { $nonelectron++; return }
      if (Get-Registry | Where-Object { $_.path -eq $exe.FullName }) { $known++; return }
      $base = $_.Name
      $key = ($base.ToLower() -replace '[^a-z0-9]+','-').Trim('-')
      if (-not $key) { return }
      if (Get-Registry | Where-Object { $_.key -eq $key }) { return }
      "$key;$($exe.FullName);$base;electron;untested;found by scan (windows); verify: multiproapp probe $key" |
        Out-File -Append -Encoding utf8 $UserReg
      Info "  + $base  ->  key: $key  (electron, untested)"; $added++
    }
  }
  Info ""; Info "scan done: $added added, $known known, $nonelectron non-electron skipped"
  if ($added -gt 0) { Info "verify with:  multiproapp probe <key>" }
}

function Cmd-New($key,$name) {
  if (-not $key -or -not $name) { Die "usage: multiproapp new <app> <profile>" }
  Test-Name $name; Require-App $key | Out-Null
  $dir = ProfileDir $key $name
  if (Test-Path $dir) { Die "profile already exists: $dir" }
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  $r = Reg $key; if ($r.note) { Warn $r.note }
  Info "created profile '$name' for $key"; Info "launch it:  multiproapp launch $key $name"
}

function Cmd-Launch($key,$name,$passthru) {
  if (-not $key -or -not $name) { Die "usage: multiproapp launch <app> <profile> [-- app args]" }
  Test-Name $name; $r = Require-App $key
  $dir = ProfileDir $key $name
  if (-not (Test-Path $dir)) { Die "no such profile '$name' for '$key' — create it: multiproapp new $key $name" }
  $data = Join-Path $dir "data"
  if (Is-Running $data) { Warn "profile '$name' already has a running instance" }
  if ($r.note) { Warn $r.note }
  $extra = @()
  if ($r.adapter -eq "vscode") { $ext = Join-Path $dir "extensions"; New-Item -ItemType Directory -Force -Path $ext | Out-Null; $extra = @("--extensions-dir","$ext") }
  New-Item -ItemType Directory -Force -Path $data | Out-Null
  Launch $r.path $data ($extra + $passthru)
  Info "launched $key/$name"
}

function Cmd-List($filter) {
  if (-not (Test-Path $Profiles)) { Info "no profiles yet — create one: multiproapp new <app> <profile>"; return }
  "{0,-16} {1,-20} {2,-9}" -f "APP","PROFILE","STATE"
  Get-ChildItem $Profiles -Directory | ForEach-Object {
    $key = $_.Name; if ($filter -and $key -ne $filter) { return }
    Get-ChildItem $_.FullName -Directory | ForEach-Object {
      $data = Join-Path $_.FullName "data"
      $state = if (Is-Running $data) { "running" } else { "stopped" }
      "{0,-16} {1,-20} {2,-9}" -f $key,$_.Name,$state
    }
  }
}

# Ask the windows of these processes to close, the twin of winquit.rs. Stop-Process would end the app on
# the spot, with whatever is unsaved. First the close button; $firmly: what Windows itself asks when the
# person signs out, because ZCode and others answer the close button by staying in the tray.
function Ask-Quit([uint32[]]$ids, [bool]$firmly) {
  if (-not ("MultiProappQuit" -as [type])) {
    Add-Type -TypeDefinition @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class MultiProappQuit {
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr h, int what);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessageTimeoutW(IntPtr h, uint m, IntPtr w, IntPtr l, uint f, uint ms, out IntPtr r);
  static bool Send(IntPtr h, uint m, int w) {
    IntPtr r; return SendMessageTimeoutW(h, m, (IntPtr)w, (IntPtr)1, 2, 3000, out r) != IntPtr.Zero && r != IntPtr.Zero;
  }
  public static void Ask(uint[] ids, bool firmly) {
    var own = new Dictionary<uint, List<IntPtr>>(); var seen = new List<IntPtr>();
    foreach (var id in ids) own[id] = new List<IntPtr>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
      if (own.ContainsKey(p)) { own[p].Add(h); if (IsWindowVisible(h) && (GetWindowLongW(h, -20) & 0x80) == 0) seen.Add(h); } return true; }, IntPtr.Zero);
    if (!firmly && seen.Count > 0) { foreach (var h in seen) PostMessageW(h, 0x10, IntPtr.Zero, IntPtr.Zero); return; }
    foreach (var w in own.Values) if (w.TrueForAll(h => Send(h, 0x11, 0))) foreach (var h in w) Send(h, 0x16, 1);
  }
}
"@
  }
  [MultiProappQuit]::Ask($ids, $firmly)
}

function Cmd-Stop($key,$name) {
  if (-not $key -or -not $name) { Die "usage: multiproapp stop <app> <profile>" }
  $data = Join-Path (ProfileDir $key $name) "data"
  if (-not (Is-Running $data)) { Die "no running instance for $key/$name" }
  for ($round = 0; $round -lt 7; $round++) {
    $procs = @(Running-Procs $data)
    if (-not $procs) { Info "$key/$name is stopped"; return }
    $main = @($procs | Where-Object { $_.CommandLine -notmatch '--type=' })
    if ($main) { $procs = $main }
    Ask-Quit ([uint32[]]@($procs | ForEach-Object { $_.ProcessId })) ($round -ge 2)
    for ($i = 0; $i -lt 3 -and (Is-Running $data); $i++) { Start-Sleep 1 }
  }
  if (Is-Running $data) { Die "$key/$name did not quit. It may be asking about unsaved work: look at its window" }
  Info "$key/$name is stopped"
}

function Cmd-Clone($key,$src,$dst) {
  if (-not $key -or -not $src -or -not $dst) { Die "usage: multiproapp clone <app> <src> <dst>" }
  Test-Name $src; Test-Name $dst; Require-App $key | Out-Null
  $s = ProfileDir $key $src; $d = ProfileDir $key $dst
  if (-not (Test-Path $s)) { Die "no such profile: $key/$src" }
  if (Test-Path $d) { Die "target already exists: $key/$dst" }
  if (Is-Running (Join-Path $s "data")) { Die "stop '$src' before cloning" }
  Warn "cloning copies session cookies — the server will see a duplicated session"
  Copy-Item -Recurse $s $d
  Info "cloned $key/$src -> $key/$dst"
}

function Cmd-Rename($key,$old,$new) {
  if (-not $key -or -not $old -or -not $new) { Die "usage: multiproapp rename <app> <old> <new>" }
  Test-Name $old; Test-Name $new; Require-App $key | Out-Null
  $o = ProfileDir $key $old; $n = ProfileDir $key $new
  if (-not (Test-Path $o)) { Die "no such profile: $key/$old" }
  if (Test-Path $n) { Die "target name already exists: $key/$new" }
  if (Is-Running (Join-Path $o "data")) { Die "profile is running — stop it first" }
  Move-Item $o $n
  Info "renamed $key/$old -> $key/$new"
  $lnk = Join-Path $Wrappers ("$((Reg $key).name) - $old.lnk")
  if (Test-Path $lnk) { Remove-Item $lnk; Cmd-Wrapper $key $new }
}

function Cmd-Delete($key,$name) {
  if (-not $key -or -not $name) { Die "usage: multiproapp delete <app> <profile>" }
  Test-Name $name
  $dir = ProfileDir $key $name
  if (-not (Test-Path $dir)) { Die "no such profile: $key/$name" }
  if (Is-Running (Join-Path $dir "data")) { Die "profile is running — stop it first" }
  $ans = Read-Host "Type the profile name to move '$key/$name' to MultiProapp Trash (recoverable)"
  if ($ans -ne $name) { Die "aborted (name mismatch)" }
  New-Item -ItemType Directory -Force -Path $Trash | Out-Null
  $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
  Move-Item $dir (Join-Path $Trash "${key}__${name}__$stamp")
  Info "moved to $Trash — restore by moving it back, purge with: multiproapp trash purge"
}

function Cmd-Trash($sub) {
  switch ($sub) {
    "purge" {
      if (-not (Test-Path $Trash)) { Info "trash is empty"; return }
      if ((Read-Host "Permanently delete everything in $Trash ? [y/N]") -ne "y") { Die "aborted" }
      Remove-Item -Recurse -Force $Trash; Info "trash purged"
    }
    default { if (Test-Path $Trash) { Get-ChildItem $Trash } else { Info "trash is empty" } }
  }
}

function Cmd-Wrapper($key,$name) {
  if (-not $key -or -not $name) { Die "usage: multiproapp wrapper <app> <profile>" }
  Test-Name $name; $r = Require-App $key
  $dir = ProfileDir $key $name
  if (-not (Test-Path $dir)) { Die "no such profile: $key/$name" }
  $self = $PSCommandPath
  $lnk = Join-Path $Wrappers ("$($r.name) - $name.lnk")
  $sh = New-Object -ComObject WScript.Shell
  $s = $sh.CreateShortcut($lnk)
  $s.TargetPath = "powershell.exe"
  $s.Arguments  = "-WindowStyle Hidden -ExecutionPolicy Bypass -File `"$self`" launch $key $name"
  $s.IconLocation = $r.path
  $s.Save()
  Info "shortcut created: $lnk  (pin it to Start/Taskbar)"
}

function Cmd-Probe($key) {
  if (-not $key) { Die "usage: multiproapp probe <app>" }
  $r = Reg $key; if (-not $r) { Die "unknown app '$key'" }
  if (-not (Test-Path $r.path)) { Die "not installed: $($r.path)" }
  $tmp = Join-Path $Root "Probes\$key-$PID"
  New-Item -ItemType Directory -Force -Path $tmp | Out-Null
  Info "probing $key (launches for ~10s)…"
  Launch $r.path $tmp @()
  Start-Sleep 10
  $honored = (Get-ChildItem $tmp -ErrorAction SilentlyContinue | Measure-Object).Count -gt 0
  Running-Procs $tmp | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  Start-Sleep 2
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
  $verdict = if ($honored) { "HONORED"; $nv="supported" } else { "IGNORED"; $nv="unsupported" }
  Info "${key}: --user-data-dir= $verdict"
  if (Test-Path $UserReg) {
    $lines = Get-Content $UserReg | ForEach-Object {
      if ($_ -match "^$key;") { $p = $_ -split ";",6; $p[4]=$nv; $p[5]="probe $(Get-Date -Format yyyy-MM-dd)"; ($p -join ";") } else { $_ }
    }
    $lines | Set-Content $UserReg
    Info "registry updated: $key -> $nv"
  }
}

function Cmd-Doctor {
  Info "multiproapp $VERSION  (windows)"
  Info "os:        $((Get-CimInstance Win32_OperatingSystem).Caption)"
  Info "root:      $Root"
  $n = 0; if (Test-Path $Profiles) { $n = (Get-ChildItem $Profiles -Directory -Recurse -Depth 1 -ErrorAction SilentlyContinue | Where-Object { $_.Parent.Parent.Name -eq "Profiles" }).Count }
  Info "profiles:  $n"
  foreach ($r in Get-Registry) { if (-not (Test-Path $r.path)) { Info "  missing app: $($r.key) ($($r.path))" } }
}

function Cmd-Help {
@"
multiproapp $VERSION — run multiple isolated profiles of desktop apps (windows)

usage:  multiproapp <command> [args]      (via: powershell -File multiproapp.ps1 ...)

  apps                          list known apps + support verdicts
  scan                          discover installed Electron apps -> registry
  new     <app> <profile>       create a profile
  launch  <app> <profile>       launch an isolated instance
  list    [app]                 list profiles (state)
  stop    <app> <profile>       stop a profile's instance
  clone   <app> <src> <dst>     duplicate a stopped profile
  rename  <app> <old> <new>     rename a stopped profile (shortcut regenerated)
  delete  <app> <profile>       move a profile to MultiProapp Trash (staged)
  trash   [list|purge]          inspect / empty the staged trash
  wrapper <app> <profile>       create a Start-Menu .lnk launcher
  probe   <app>                 canary-test whether the app honors the flag
  doctor                        environment self-check
  help                          this text

session transfer/export/import: use the macOS/Linux `multiproapp` for now (Claude Code
  session model verified there; Windows port pending).

mechanism: Start-Process <App> -ArgumentList "--user-data-dir=<profile>"   (equals form)
profiles live in: $Profiles
"@
}

# ------------------------------------------------------------------ dispatch
$a = @($Rest | Where-Object { $_ })   # "list" alone: no arguments is an empty list, not $null
switch ($Command) {
  "apps"    { Cmd-Apps }
  "scan"    { Cmd-Scan }
  "new"     { Cmd-New   $a[0] $a[1] }
  "launch"  { Cmd-Launch $a[0] $a[1] ($a | Select-Object -Skip 2) }
  "list"    { Cmd-List  $a[0] }
  "ls"      { Cmd-List  $a[0] }
  "stop"    { Cmd-Stop  $a[0] $a[1] }
  "clone"   { Cmd-Clone $a[0] $a[1] $a[2] }
  "rename"  { Cmd-Rename $a[0] $a[1] $a[2] }
  "delete"  { Cmd-Delete $a[0] $a[1] }
  "trash"   { Cmd-Trash $a[0] }
  "wrapper" { Cmd-Wrapper $a[0] $a[1] }
  "probe"   { Cmd-Probe $a[0] }
  "doctor"  { Cmd-Doctor }
  default   { Cmd-Help }
}
