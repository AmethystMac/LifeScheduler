# LifeScheduler

A local-only Windows tray app that tracks which app is in the foreground and how long you're idle,
maps that time to categories with rules you write in a TOML file, and plans your day from the moment
you start it. It never touches the network.

> Status: early. The app tracks your activity in the background and saves it to the database.
> You can start the day and choose what comes first, and a plain window shows today's time per
> category. Work Mode counts all time as Work while you are in a meeting on another computer.
> Planning is not built yet, so the chosen order is only saved for now.

## Requirements

- Windows 10/11
- [Rust](https://rustup.rs) (stable, MSVC toolchain). `rust-toolchain.toml` selects the channel and components.
- Visual Studio Build Tools with the "Desktop development with C++" workload (MSVC linker + Windows SDK)

```powershell
winget install Rustlang.Rustup
rustup default stable-msvc
```

## Build and run

```powershell
cargo build                      # debug build
cargo build --release            # target\release\lifescheduler.exe
cargo run                        # start the tray app and track until you choose Quit
cargo run -- --ui                # show the window without the tray app, as it was last time
cargo run -- --ui today          # the same, on the Today page
cargo run -- --ui start-day      # the same, on the Start day page
cargo run -- --probe             # log what the activity probes see, every 2 s
```

`--probe` is a diagnostic mode: it appends one line every 2 seconds to
`%APPDATA%\LifeScheduler\probe.log` with the foreground program, window title, idle time,
full-screen checks, the "keep display on" state and the lock state. It has no tray icon; stop it
with `Stop-Process -Name lifescheduler`. The file contains window titles, so keep it private.

On first run the app creates `%APPDATA%\LifeScheduler\` with:

| File | Contents |
|---|---|
| `config.toml` | Categories, rules, targets and day templates. Edit it by hand. |
| `data.db` | SQLite database (WAL mode) with your tracked time, including window titles. |
| `icon.png` | The icon shown on notifications, written again on every start. |
| `window.toml` | Page, size and position of the window, written by the app. Delete it to go back to the defaults. |
| `logs\lifescheduler.YYYY-MM-DD.log` | Daily log files; the last 14 are kept. |

It also registers its name and icon for notifications under
`HKEY_CURRENT_USER\Software\Classes\AppUserModelId\LifeScheduler`.

Only one copy runs at a time. Starting the app again while it is running opens its window.

Left-click the tray icon to open the window, or to bring it to the front if it is already open. It
opens on the same page, at the same size and in the same place as when you closed it; if that place
is on a screen that is gone, it moves to the nearest one. The window is a process of its own, so its
memory is freed when you close it. Closing it leaves the tray app running, and quitting the tray app
leaves the window open.

## Starting the day

When you log in, unlock the PC or wake it up and the day isn't started yet, a notification asks
"Ready to start your day?". Click it, or choose *Start day…* in the tray menu, to open the Start day
page:

1. Pick the kind of day: working from home, evening, weekend or day off. The likely one is already
   selected.
2. If you like, change the order of your categories for today with the arrows. Otherwise the order in
   `config.toml` counts.
3. Click *Start day*.

If you ignore the notification, tracking goes on as usual and you are asked again at the next unlock.
A day runs from `day_boundary` (04:00) to the same time the next morning. On a day working from home,
time without input counts as Work from `work_start` (11:00) on.

## Work Mode

Turn on *Work Mode* in the tray menu when you work on another computer, for example in a meeting.
While it is on, all time counts as Work, whatever this PC shows and even while it is locked.

- After an hour, and every hour after that, a notification asks "Still working?". Change
  `still_working_reminder_minutes` in `config.toml` for another interval; 0 turns the question off.
- It never turns itself off while the app is running.
- After a restart or a sleep it is still on if it is the same day. On the next day (from
  `day_boundary` on) it is off, and you are asked to start the day as usual.
- Time while the PC was off or asleep, or the app wasn't running, never counts as Work.

## Tray menu

Right-click the icon for the menu:

| Item | What it does |
|---|---|
| *Open Today* | Opens the window on the Today page: the date, whether the day has been started and the time per category so far, updated every 2 seconds. |
| *Start day…* | Opens the window on the Start day page. Only there until the day is started. |
| *Work Mode* | Turns Work Mode on or off. The check mark shows whether it is on. |
| *Reload config* | Uses your edited `config.toml` without a restart, and sorts today's Uncategorized time again with the new rules. Time that already has a category doesn't change. If the file has a mistake, the app keeps the config it was using and a notification shows the first problem; click it to open the file. The icon's tooltip shows the problem too, and the log lists them all. |
| *Open config file* | Opens `config.toml` in Notepad. |
| *Quit* | Saves and stops tracking. |

## Test and lint

```powershell
./scripts/check.ps1              # fmt check + clippy (warnings are errors) + all tests
cargo test                       # all tests
cargo test -p lifescheduler-core # one crate
cargo fmt                        # format the code
```

CI runs the same checks on `windows-latest` for every push and pull request to `main`.

## Layout

| Crate | Package | Role |
|---|---|---|
| `crates/core` | `lifescheduler-core` | Pure logic: config, classification, spans, day state, planner. No Windows, no SQLite, no clock. |
| `crates/storage` | `lifescheduler-storage` | SQLite schema, migrations and queries. |
| `crates/app` | `lifescheduler-app` | The `lifescheduler.exe` binary: tray, windows, Windows APIs, logging. |

`core` and `storage` build and test on any OS. `app` only runs on Windows.
