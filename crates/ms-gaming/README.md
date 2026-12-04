# ms-gaming: the gaming detector (Lane E)

One signal, `gaming` or `desktop`, for the core. While gaming the companion is hidden, draws nothing, makes no sound and does not listen; the core queues updates for one roundup afterwards.

## How it decides

Every 2 s (`TICK`) it reads four signals:

| Signal | Source | Reason text |
|---|---|---|
| Foreground window covers the **main** monitor | `GetForegroundWindow`, `GetWindowRect`, `GetMonitorInfoW` (`MONITORINFOF_PRIMARY`; per-monitor DPI on the reading thread, so 125% scaling does not matter) | `full-screen: msedge.exe` |
| Windows' "do not disturb" state, while a full-screen window is on the main monitor | `SHQueryUserNotificationState`: busy, full-screen Direct3D, presentation mode. Busy and Direct3D are reported for a full-screen window on *any* monitor, so they never decide alone: the visible top-level windows are walked top to bottom (only while Windows says busy) to find the full-screen one and its monitor | `windows: busy (full-screen program): vlc.exe` (that window's program, not the foreground one) |
| Steam is running a game | `HKCU\Software\Valve\Steam\RunningAppID`, counted only while Steam runs (its `ActiveProcess\pid` is a live `steam.exe`) | `steam app 100000 (Example Game)` |
| A program with a window runs from a game folder | the owners of visible top-level windows (`EnumWindows`), each one's path read once, checked against the folders below | `game folder: example_game.exe` |

Any signal enters gaming at once (within one tick). Leaving needs 20 s (`LEAVE_AFTER`) in a row with no signal.

**Only full screen on the main (primary) monitor counts** (by design). A full-screen video, a browser in F11 or anything else on another monitor does not hide the companion; the probe shows it as `other-monitor=`. Steam's running game and programs from game folders count on any monitor. Presentation mode always counts. With one monitor, it is the main one, so full screen there counts. The rule is `rules::signals`, pure and unit-tested: the probe gathers an `Observation` (Windows' state, the full-screen windows with their monitor, Steam, game folders) and that function turns it into `Signals`.

Not full screen: the desktop and taskbar, a minimised or cloaked window, an ordinary maximised window with a title bar (even when an auto-hiding taskbar lets it reach the edges), and (in the window walk) click-through overlays and tool windows.

## Game folders

Found at start and every 5 minutes (`ms-gaming-probe --folders` lists them):

- Steam: `steamapps\common` of every library in `libraryfolders.vdf` (Steam's folder comes from `HKCU\Software\Valve\Steam\SteamPath`).
- Xbox: the folder named in each fixed drive's `.GamingRoot` (often `C:\XboxGames`).
- Epic: `InstallLocation` of each manifest in `C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests`, and `C:\Program Files\Epic Games`.
- Battle.net: install paths in the agent's `product.db`, and `DefaultInstallPath` from `%APPDATA%\Battle.net\Battle.net.config`. When that is a whole drive (such as `E:/`) it is skipped; each game's own path in `product.db` is used instead.
- EA: `C:\Program Files\EA Games`, `C:\Program Files (x86)\Origin Games`.
- Settings: `extra_game_folders`.

## What never counts

- Built-in programs (`rules::BUILT_IN_IGNORED_PROGRAMS`): Steam and its overlay, launchers and their helpers, Wallpaper Engine, crash reporters, redistributable installers, Lossless Scaling, the Windows shell (Task View, Start, search, lock screen, the snipping overlay), screensavers (`*.scr`), and the companion itself.
- Built-in first-level folders inside a game folder (`rules::BUILT_IN_IGNORED_SUBFOLDERS`): `Steamworks Shared`, `Steam Controller Configs`, `wallpaper_engine`, `Launcher`, `GameSave`.
- Steam app 431960 (Wallpaper Engine).
- Settings `ignore_programs`: a name (`wallpaper64.exe`, or `wallpaper64`) ignores that program; an entry with a slash or backslash is a folder and ignores everything under it.

## Cost and behaviour in games

- No hooks, no injection, no per-frame work, nothing read from another process's memory. The only handle opened to another process is `PROCESS_QUERY_LIMITED_INFORMATION`, once per window-owning process to read its path, closed at once (what Task Manager does).
- No process snapshot: only processes that own a visible top-level window are looked at (a game always has one). A full snapshot cost 3.3 ms a tick on the test PC; the window walk costs about 0.03 ms, and a whole reading about 0.14 ms (`cargo test --release -p ms-gaming cost_of_a_reading -- --ignored --nocapture`). A console program, or a game server with no window, in a game folder does not count.
- The detector thread runs at the lowest thread priority with EcoQoS (efficiency cores).
- Small files (the lists above) are read only when the folder list is rebuilt, every 5 minutes.

## Using it from the core

```rust
let handle = ms_gaming::spawn(settings, move |change| {
    // called on the detector's thread: forward to the core's queue
    tx.send(change).ok();
});
handle.mode();   // current mode at any time
handle.stop();   // returns at once; dropping the handle also stops it
```

The first reading is made straight away, so a game already running when the core starts gives a `Gaming` change at once. For tests, `Detector::with_probe` and `spawn_with` take a fake `Probe`, and `Decider` is the timing alone.

## Probe

```
ms-gaming-probe [--verbose] [--for <seconds>] [--extra-folder <path>]... [--ignore <name>]...
ms-gaming-probe --folders
```

Prints each change with its reason; `--verbose` prints every tick's signals and any full-screen program on another monitor (`other-monitor=`, which does not count); `--for` stops after that long and prints the probe's own CPU use.
