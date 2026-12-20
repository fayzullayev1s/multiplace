<h1 align="center">MultiPlace</h1>

<p align="center">
  <b>Run several independent profiles of the same desktop app — separate logins, cookies and
  settings — without modifying, copying or re-signing the app.</b>
</p>

<p align="center">
  <img alt="platform" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-informational">
  <img alt="rust" src="https://img.shields.io/badge/Rust-2021-b7410e">
  <img alt="licence" src="https://img.shields.io/badge/licence-MIT-blue">
</p>

<p align="center">
  <a href="https://github.com/fayzullayev1s/multiplace/releases/latest"><b>Download the latest version</b></a>
</p>

<p align="center">
  <i>One flag does all the work: <code>--user-data-dir=&lt;dir&gt;</code>.
  No binary patching, no re-signing, and the credential store is never touched.</i>
</p>

---

<p align="center">
  <img src="app/assets/icon_1024.png" alt="MultiPlace" width="128">
</p>

<p align="center">
  <img src="docs/img/main.png" alt="The main window: every app and its clones" width="820">
</p>
<p align="center">
  <img src="docs/img/chats.png" alt="Copying sessions from the main app to a clone" width="820">
</p>

```console
$ multiplace new "Google Chrome" work
created Google Chrome/work
  ~/Library/Application Support/MultiPlace/Profiles/Google Chrome/work
launch it:  multiplace launch "Google Chrome" "work"

$ multiplace launch "Google Chrome" work
launched Google Chrome/work

$ multiplace list
APP                PROFILE                STATE
Google Chrome      personal               stopped
Google Chrome      work                   running

$ multiplace stop "Google Chrome" work
Google Chrome/work stopped

$ multiplace list
APP                PROFILE                STATE
Google Chrome      personal               stopped
Google Chrome      work                   stopped
```

<p align="center">
  <sub>Not a mock-up — real output from <code>multiplace</code> against a real Chrome install. The
  author's own everyday Chrome was running throughout and was still running afterwards: profiles are
  matched on the whole <code>--user-data-dir</code> value, so stopping one never reaches another
  instance.</sub>
</p>

---

## Contents

- [What MultiPlace is](#what-multiplace-is)
- [What MultiPlace is not](#what-multiplace-is-not)
- [Features](#features)
- [How it works](#how-it-works)
- [Compatibility](#compatibility)
- [Project status](#project-status)
- [Installing](#installing)
- [Control with AI](#control-with-ai)
- [Building from source](#building-from-source)
- [Repository layout](#repository-layout)
- [Testing](#testing)
- [Documentation](#documentation)
- [Licence](#licence)

---

## What MultiPlace is

MultiPlace gives one installed application several independent identities. A second Claude account,
a work Notion beside a personal one, three Chrome profiles that are genuinely three browsers —
each with its own login, cookies, local storage and settings, all from the single copy of the app
already on your machine.

It also backs up and restores an app's real local data, and — separately, and much smaller — just
the **login session**, so that reinstalling an app does not mean signing in to everything again.

Three properties shape every decision in it:

**The app is never modified.** No binary patching, no re-signing, no injected libraries, no copied
bundles. MultiPlace launches the app you already have with one extra command-line flag. That is the
whole mechanism, and it is why an app update never breaks a profile.

**Credential stores are never touched.** MultiPlace does not read, write, export or decrypt anything
in the macOS Keychain or Windows Credential Manager. This is a deliberate limit with a visible
consequence — logins do not travel to another machine — and the tool says so rather than pretending
otherwise.

**A verdict has to be earned.** Every app in the compatibility table below was tested, and the ones
that do not work say why. Gemini is listed as unsupported because deleting every one of its session
files left it still signed in; that is a measurement, not an assumption.

## What MultiPlace is not

It is **not a sandbox and not a security boundary.** Profiles run as the same user, with the same
Keychain and the same TCC permission grants. They isolate *sessions*, not *privileges*. A profile
will not stop a malicious app from reading another profile's files.

It is **not a way around licensing, subscription seat limits, account limits, authentication, app
integrity checks or terms of service.** Nothing here defeats a protection; it passes a documented
Chromium flag to an unmodified binary. Whether running two accounts is permitted is a question for
the service's terms, not for this tool.

It does **not work for every app** — see [Compatibility](#compatibility). Sandboxed apps, native
apps with no web layer, and apps that override their own data directory in code cannot be profiled
by any flag, and MultiPlace reports those as unsupported rather than failing quietly.

---

## Features

### Working today

| | |
|---|---|
| **Profiles** | Create, launch, list, stop, clone, rename and delete isolated profiles of an installed app |
| **Discovery** | `scan` finds Electron/Chromium apps automatically, so apps installed later appear without a code change; natives and sandboxed apps are skipped with a reason |
| **Probing** | `probe` is a 10-second canary that launches an app and checks whether the flag was actually honoured, then records the verdict |
| **Launchers** | Clickable per-profile launchers — a macOS `.app` applet carrying the real app's icon, a Linux `.desktop` entry, a Windows Start-Menu shortcut |
| **Menu bar app** | A second macOS app with the same design and the same functions as the window, opened from the menu bar |
| **App backup** | Archive an app's real local data and restore it. Restores **merge** rather than replace, and anything they displace is staged to a recoverable Trash first |
| **Login sessions** | Save and restore just the login — kilobytes, not gigabytes — for any installed app, including ones that cannot be profiled at all |
| **Session reporting** | `session-check` shows what session data an app holds, which **sites** its cookies belong to, and whether any of it would survive a move to another Mac |
| **Claude Code sessions** | Copy chosen sessions between profiles as a true copy — new session ids and a duplicated transcript — because transcripts live outside the profile and sharing one is a live-session collision |
| **Codex, Antigravity, Grok Build, DeepSeek Harness, Hermes and OpenCode sessions** | Copy chosen sessions from the main app to a clone, back, or between clones. Reads only what is stored on this computer; the originals are never changed, and a session already there is left alone |
| **Desktop app** | A Tauri window on macOS, Windows and Linux: every app with its clones, several clones at once, launch/stop, rename, copy, delete, backup and restore. Eight languages: O'zbekcha, Русский, English, Français, Deutsch, 中文, العربية and Español; dark, light or system theme |
| **Control with AI (MCP)** | Any AI that speaks MCP can list, create, launch, stop, rename and trash clones and copy sessions, and the window shows each step as it happens. See [Control with AI](#control-with-ai) |
| **Portable core** | `multiplace-core` carries profiles, process matching, app-data discovery and the archive format; `multiplace-cli` exposes `new · launch · list · stop · where`. One codebase for all three platforms |
| **Safety** | Deleted clones go to MultiPlace's own Trash; erasing one for good is always confirmed first; a containment guard that refuses any path outside MultiPlace's own root, and graceful quit that never force-kills |

### Not built yet

Claude Code session transfer and app export/import are still macOS-only, in the shell tool. Copying
Codex, Antigravity, Grok Build, DeepSeek Harness, Hermes and OpenCode sessions has been tested on macOS only. Signed
and notarised macOS builds need a paid Apple Developer ID. The macOS `.app` bundle is ad-hoc signed
and the Windows installer is unsigned, so both warn on first run.

---

## How it works

```
┌──────────────────────────────────────────────────────────────┐
│  MultiPlace.app           the desktop window (Tauri 2)      │
│  MultiPlace Menu Bar.app  the same UI from the menu bar     │
└───────────────────────────────┬──────────────────────────────┘
                                │ never touches profiles directly
┌───────────────────────────────▼──────────────────────────────┐
│  multiplace  (bash)      27 commands — macOS only              │
│  rust/multiplace-gui     the desktop window (Tauri 2)          │
│  rust/multiplace-cli     new · launch · list · stop · where    │
└───────────────┬──────────────────────────────┬───────────────┘
┌───────────────▼──────────────┐ ┌─────────────▼───────────────┐
│  the launch lever            │ │  the data layer              │
│  --user-data-dir=<profile>   │ │  per-profile directories,    │
│  + `open -n` on macOS only   │ │  staged Trash, containment   │
└──────────────────────────────┘ └──────────────────────────────┘
                 │
┌────────────────▼─────────────────────────────────────────────┐
│  the unmodified application — launched, never altered         │
└──────────────────────────────────────────────────────────────┘
```

A few consequences worth stating plainly:

- **The equals form is mandatory.** `--user-data-dir=/path` works; `--user-data-dir /path` is
  silently ignored by Chromium's switch parser. That distinction cost a day to find and is now the
  single most important line in the codebase.
- **`open -n` is a macOS-only workaround.** Launch Services would otherwise focus the running copy
  instead of starting a second one. Windows and Linux have no such rule — running the binary again
  is enough.
- **Some apps keep their account outside the flag's folder**, in a dotfolder such as `~/.kiro`. Where
  the app has a variable of its own for that folder, MultiPlace sets it: `CODEX_HOME`, `DSH_HOME`,
  `HERMES_HOME`, `KIMI_CODE_HOME`, `FACTORY_HOME_OVERRIDE`, `GOOSE_PATH_ROOT`. The others get a home
  folder of their own inside the clone, through `HOME` and, for Cocoa, which ignores `HOME`,
  `CFFIXED_USER_HOME`. Everything else in that home is a link to the real one, so the clone still
  finds your projects, `~/.ssh` and `~/.gitconfig`. GitHub Copilot and OpenCode are native and ignore
  the flag; that home alone separates them.
- **Profile matching is on the exact flag value.** A profile named `work` is a prefix of `work2`,
  and a substring match reports a stopped profile as running. Both the bash and Rust
  implementations compare the whole value, and there is a regression test pinning it.
- **Restores merge, never replace.** A cache-excluding archive is an *incomplete* copy of the
  directories it covers, and replacing with it deletes everything it skipped. This was found the
  hard way: a Telegram restore took 18,918 files down to 521.

---

## Compatibility

Verified on macOS. Every verdict below came from actually running the app.

| Status | Apps |
|---|---|
| **Supported** | Claude · Notion · Notion Calendar · GitHub Desktop · Visual Studio Code · Antigravity (macOS only) · Antigravity IDE · ChatGPT (with Codex; tested on macOS) · Grok Build (formerly Cursor; tested on macOS) · DeepSeek Harness (tested on macOS) · Hermes (tested on macOS) · Kimi Code · ZCode · Factory · Goose · Qoder · QoderWork · Trae · Devin · Kiro · GitHub Copilot · OpenCode (these eleven tested on macOS) · OpenMTP · Google Chrome · Firefox · Telegram Desktop |
| **Unsupported** | Zed and Cline (a second copy closes itself) · Warp (its database is in a macOS group container that every copy shares) · Gemini and ChatGPT Classic (native, no isolation lever) · Telegram for macOS (sandboxed — its container is keyed to the bundle id and cannot be redirected) · HDRezka-Client (overrides its own `userData` path in code, so the flag is ignored) |
| **Untested** | anything `scan` discovers — run `multiplace probe <app>` and it records the result |

Backup and login-session commands work for **any** installed app that holds a session, including
every app in the unsupported row.

---

## Project status

Working and in daily use on macOS. The desktop app was tested on Windows 11 and Ubuntu (ARM64) on
2026-12-20 with the AI coding apps listed in the release notes.

| Area | State |
|---|---|
| Profiles, discovery, probing, launchers (macOS) | Complete |
| macOS menu-bar app and signed DMG | Complete (ad-hoc signed) |
| App backup and restore | Complete |
| Login-session save and restore | Complete |
| Export / import of any app's local data | Complete |
| Rust portable core and CLI | `new · launch · list · stop · where` complete — **verified by CI on Windows and Linux** |
| Windows (`multiplace.ps1`) | Profile commands only; `new`, `launch`, `list`, `stop`, `clone`, `rename` tried on Windows 11 in PowerShell 5.1 |
| Linux (`multiplace` bash) | Implemented from verified patterns, **never executed on Linux** |
| Cross-platform CI | Green on Windows and Linux; skips the GUI test on macOS runners — see below |
| Desktop app (Tauri) | macOS, Windows and Linux: clones, backup and restore, Trash. Claude session transfer is macOS only; copying Codex, Antigravity, Grok Build, DeepSeek Harness, Hermes and OpenCode sessions is tested on macOS |

**What is actually verified, and by what.** The Rust CLI is exercised on every push by a CI job that
launches a real Chromium app, asserts it wrote into the isolated profile, asserts a prefix-named
sibling profile is *not* reported as running, and asserts graceful stop works:

| Runner | App driven | Result |
|---|---|---|
| `windows-latest` | Edge, `C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe` | passes — including graceful stop via `taskkill` without `/F` |
| `ubuntu-latest` | Chrome, `/usr/bin/google-chrome`, headless | passes |
| `macos-latest` | — | **skipped**, see below |

The macOS job cannot run it. macOS launches through LaunchServices (`open -n`), which needs a usable
window server, and GitHub's macOS runners do not have one — `open` blocks there instead of failing,
which cost one CI run a ten-minute hang before it was diagnosed. Detecting the condition was itself
misleading: those runners report `launchctl managername` as **Aqua**, so the obvious check passed and
the test failed anyway. The test now simply skips on macOS under CI and says why. Nothing is lost by
that, because macOS is the one platform verified on a real desktop on every change; CI exists here to
reach Windows and Linux, which the development machine cannot.

That hang also produced a product fix: `launch()` no longer waits on `open` indefinitely. It gives up
after 30 seconds and reports a stuck LaunchServices, which a user with a wedged window server would
have wanted too.

**Tested on a real Windows machine, not only CI.** A Windows 11 VM ran the shipped `multiplace.exe`
and confirmed: the profile directory is written, the profile is reported as running, and a
prefix-named sibling (`work` vs `work2`) is correctly reported as stopped. Two bugs came out of it
that CI could not have found, both in `launch`:

- the child inherited multiplace's stdio, so the browser held its launcher's handles — over SSH that
  hung the connection for ten minutes;
- nulling the stdio was not enough, because on Windows a child stays attached to its parent's
  **console** and a shell waits on that console's process tree. `DETACHED_PROCESS` fixed it.

**One thing remains genuinely unresolved: graceful `stop` on an interactive Windows desktop.**
`taskkill` without `/F` posts `WM_CLOSE` to a process's top-level windows. A browser launched over
SSH has none — an SSH session runs in a separate window station — so stop cannot work there, and
`MainWindowHandle` read over SSH always reads 0 even when a window exists, which makes the condition
unmeasurable remotely too. The CI job's stop assertion passes, but for the same reason it is not
evidence about a normal desktop. Running `scripts/test-windows.ps1` from a real desktop session is
what will settle it; until then, treat Windows `stop` as unverified. multiplace never force-kills, so
the failure mode is a message telling you to quit the app yourself — not lost data.

Two further limits. What CI verifies is the **Rust** CLI — the bash tool with its 27 commands is
macOS-only in practice and has no automated suite. And `multiplace.ps1` is a separate implementation
that **does not parse under PowerShell**: its first execution ever, on that same VM, failed at
`multiplace.ps1:186` with "The '<' operator is reserved for future use". It has never worked, and the
README should not have implied otherwise.

---

## Installing

Every release on the [Releases](../../releases) page carries the same set of files. `X.Y.Z` is the
version number.

| File | What it is for |
|---|---|
| `MultiPlace_X.Y.Z_aarch64.dmg` | macOS (Apple Silicon): the desktop app |
| `MultiPlace-MenuBar-X.Y.Z.dmg` | macOS: the menu bar app |
| `MultiPlace_X.Y.Z_x64-setup.exe` | Windows x64: installer |
| `MultiPlace.exe` | Windows x64: portable, no install (does not update itself) |
| `MultiPlace_X.Y.Z_amd64.AppImage` | Linux x86_64 |
| `MultiPlace_X.Y.Z_aarch64.AppImage` | Linux ARM64 |
| `MultiPlace_X.Y.Z_aarch64.app.tar.gz` | Automatic update for macOS. Not for manual download |
| `MultiPlace-MenuBar_X.Y.Z_aarch64.app.tar.gz` | Automatic update for the macOS menu bar app. Not for manual download |
| `latest.json` | Automatic update index for the desktop app, all systems. Not for manual download |
| `latest-menubar.json` | Automatic update index for the menu bar app. Not for manual download |

The last four files are there for the built-in updaters. A macOS app cannot update itself from a
`.dmg`, so it downloads the `.app.tar.gz` instead; the two `.json` files tell every installed copy
which version is newest and where to get it. To install MultiPlace, use one of the first six files.

**macOS.** Download the DMG from [Releases](../../releases), drag MultiPlace to Applications, then
right-click → **Open** → **Open** on first launch (the build is ad-hoc signed, so Gatekeeper warns
once). For the CLI:

```bash
./multiplace install-stub
```

That puts a small self-locating stub on your `PATH`. The stub records where the real script lives
and re-finds it through the OS file index if the folder is ever moved, so moving or renaming the
project directory does not break the command.

**Windows.** Download `MultiPlace_X.Y.Z_x64-setup.exe` from [Releases](../../releases) and run it —
that is what puts MultiPlace in the Start Menu, with an uninstaller in Add or Remove Programs. A
portable `MultiPlace.exe` is also published for people who would rather not install anything; a bare
executable is registered nowhere by Windows, so it has an **＋ Start Menu** button in the UI that
creates the shortcut on request.

Verified on a real Windows 11 machine: the Start Menu entry appears after install, and a canary file
placed among the profiles survived a silent uninstall — the uninstaller removes what it installed,
not the directory tree it shares with the profile data.

The command-line `multiplace.exe` is a separate, smaller download for scripting. No build step and no
installer — `multiplace.ps1` runs on the PowerShell already in
Windows. Read [`WINDOWS.md`](WINDOWS.md) first; it lists what is
implemented and what has never been exercised.

```powershell
powershell -ExecutionPolicy Bypass -File .\multiplace.ps1 doctor
```

---

## Control with AI

MultiPlace is its own MCP server: an AI app starts the same program with the word `mcp` and talks to
it over stdin and stdout. Nothing more to install, no open port, the same on macOS, Windows and Linux.

In MultiPlace open **Settings → Control with AI → Connect** and choose your AI app; the text to paste
is copied with the right path in it. On a Mac it looks like this:

```bash
claude mcp add --scope user multiplace -- "/Applications/MultiPlace.app/Contents/MacOS/multiplace-gui" mcp
codex mcp add multiplace -- "/Applications/MultiPlace.app/Contents/MacOS/multiplace-gui" mcp
```

```json
{ "mcpServers": { "multiplace": { "command": "/Applications/MultiPlace.app/Contents/MacOS/multiplace-gui", "args": ["mcp"] } } }
```

A local model needs an app around it that speaks MCP and can start a local server (LM Studio, for
example): a model runner such as Ollama or MLX alone has no tools to call.

What the AI does is visible: the first change opens the MultiPlace window if it is closed, and a line
there says who does what, on that clone's page. What it cannot do: erase anything for good (a clone
goes to the Trash and can come back), force an app to quit, or write files that hold a login.

## Building from source

Only the Rust core and the macOS app have a build step.

```bash
cd rust && cargo build --release
```

```bash
bash app/build.sh
```

The first produces `multiplace` (or `multiplace.exe`); the second builds the macOS menu-bar app with
plain `swiftc` — no Xcode project — installs it to `~/Applications`, and lays out a DMG.

---

## Repository layout

```
multiplace                 the macOS/Linux CLI — 27 commands, one bash file
multiplace.ps1             the Windows CLI — profile commands only
app/MultiPlace.swift       the earlier menu bar app (AppKit), no longer shipped
app/build.sh             swiftc build + DMG layout, no Xcode required
app/make-assets.swift    icon and DMG background, drawn with CoreGraphics
rust/crates/multiplace-core   paths, process matching, launching, profiles
rust/crates/multiplace-gui    the desktop app and the macOS menu bar app (Tauri)
rust/crates/multiplace-cli    the portable command-line front end
docs/                    research report, experiment results
scripts/test-windows.ps1 one-command Windows verification run
.github/workflows/ci.yml build + real-app integration tests on all three OSes
```

## Testing

```bash
cd rust && cargo test
```

Nine tests: eight unit tests covering the prefix-collision guard, name validation, the containment
guard, the environment override and the on-disk layout — plus one integration test that drives a
**real Chromium app**. That test launches it into a throwaway profile, waits for the app to write
there, confirms the process is found by profile, confirms a prefix-named sibling is not, and stops
it gracefully. It skips rather than fails where no such app is installed.

The bash CLI has no automated suite; its verdicts come from the experiment logs in
[`docs/experiments/`](docs/experiments/), which record what was actually run and observed.

## Documentation

`docs/` is the evidence base, not a summary written afterwards.

| File | What it holds |
|---|---|
| [`REPORT.md`](docs/REPORT.md) | The full technical design report — mechanisms, alternatives, compatibility analysis, risk register, and every conclusion labelled as verified, inferred, or unknown |
| [`MULTIGRAVITY-ANALYSIS.md`](docs/MULTIGRAVITY-ANALYSIS.md) | Source-level analysis of the reference project this work started from, read from its actual files rather than its README |
| [`BACKUP-MIGRATE-SPEC.md`](docs/BACKUP-MIGRATE-SPEC.md) | What can and cannot be migrated between machines, and why |
| [`../WINDOWS.md`](WINDOWS.md) | Honest state of the Windows port |
| [`experiments/`](docs/experiments/) | E1–E12 — the raw results, including the ones that disproved the original design |

The experiments are the file to read first. They record what was measured, including the cases
where a measurement contradicted the assumption and the design had to change — the `HOME` override
that turned out to do nothing, and the session files whose deletion left an app still signed in.

## Licence

**MIT** — see [`LICENSE`](LICENSE). Use it, fork it, ship it.

MultiPlace is an independent project. It is not affiliated with or endorsed by any of the
applications it launches, and their names are used only to describe compatibility. It contains no
code taken from them, modifies none of them, and circumvents no protection in any of them: it
passes a documented Chromium command-line flag to a binary it leaves untouched.

Backup archives produced by this tool can contain live session data. **Treat them like passwords.**

---

<p align="center"><sub>Built in Tashkent, Uzbekistan</sub></p>
