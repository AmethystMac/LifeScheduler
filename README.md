# LifeScheduler

A local-only Windows tray app that tracks which app is in the foreground and how long you're idle,
maps that time to categories with rules you write in a TOML file, and plans your day from the moment
you start it. It never touches the network.

> Status: early. The app tracks your activity in the background and saves it to the database.
> A first, plain window shows today's time per category. Notifications so far only report a broken
> config. Planning is not built yet.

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
cargo run -- --ui today          # show the Today window without the tray app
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
| `logs\lifescheduler.YYYY-MM-DD.log` | Daily log files; the last 14 are kept. |

It also registers its name and icon for notifications under
`HKEY_CURRENT_USER\Software\Classes\AppUserModelId\LifeScheduler`.

Only one copy runs at a time; starting a second one exits immediately.

The tray icon's menu:

| Item | What it does |
|---|---|
| *Open Today* | Shows today's date, whether the day has been started and the time per category so far. The window updates every 2 seconds. It is a process of its own, so its memory is freed when you close it, and it stays open if you quit the tray app. Only one can be open; choosing it again brings that one to the front. |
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
