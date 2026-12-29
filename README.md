# LifeScheduler

A local-only Windows tray app that tracks which app is in the foreground and how long you're idle,
maps that time to categories with rules you write in a TOML file, and plans your day from the moment
you start it. It never touches the network.

> Status: early. The app tracks your activity in the background and saves it to the database.
> You can start the day and choose what comes first. The day is planned when you start it and again
> when something gets in the way, and a window shows the plan and today's time per category and app. In
> the evening the app asks whether your workday has ended. Work Mode counts all time as Work while you are
> in a meeting on another computer.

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
cargo run -- --ui end-workday    # the same, on the End workday page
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
| `data.db` | SQLite database (WAL mode) with your tracked time, including window titles. After 90 days, only the time per day, category and app is kept. |
| `icon.png` | The icon shown on notifications, written again on every start. |
| `window.toml` | Page, size and position of the window and the *Whole day* switch, written by the app. Delete it to go back to the defaults. |
| `logs\lifescheduler.YYYY-MM-DD.log` | Daily log files; the last 14 are kept. |

It also registers its name and icon for notifications under
`HKEY_CURRENT_USER\Software\Classes\AppUserModelId\LifeScheduler`.

## Starting with Windows

The app starts by itself when you log in. It turns this on once, the first time it runs. Untick *Start with
Windows* in the tray menu to turn it off; it then stays off.

- While it is on, Windows starts the copy of the app that you ran last. So you can move the exe or switch
  from a debug to a release build: just start it once from its new place.
- If you switch the app off under *Startup apps* in Task Manager, it stays off too. The check mark shows that
  the next time the app starts, and ticking it switches the app on there again.
- The entry is `LifeScheduler` under `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`. That it
  was turned on or off before is remembered under `HKEY_CURRENT_USER\Software\LifeScheduler`. To get rid of the
  app, untick the item before you delete the exe.

## The icon and the window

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

1. Pick the kind of day: workday, weekend or day off. The likely one is already selected. A workday
   is the same at home and in the office. From 18:00 on, you also choose whether work is already done,
   for example when you come home from the office, or whether you are still working.
2. If you like, change the order of your categories for today with the arrows. Otherwise the order in
   `config.toml` counts.
3. Click *Start day*.

If you ignore the notification, tracking goes on as usual and you are asked again at the next unlock.
A day runs from `day_boundary` (04:00) to the same time the next morning.

## Ending the workday

On a workday, time without input counts as Work from `work_start` (11:00) until the workday ends.
What you do on this PC in the meantime counts for its own category.

From `work_end_prompt` (18:00) on, a notification asks "Has your workday ended?" every hour. Click it,
or choose *End workday…* in the tray menu at any time, to open the End workday page. It shows what you
have done today and lets you change the order of your categories for the evening. The workday ends when
you click *End workday* there.

- If you don't end it, it ends by itself at `work_end_latest` (21:00), also if the PC is off or asleep
  by then. For a later meeting, use Work Mode.
- `work_end_reprompt_minutes` sets how often the question comes; 0 means only once.
- While the PC is locked or Work Mode is on, the question waits.

These settings are in the `[wfh]` section of `config.toml`.

## Work Mode

Turn on *Work Mode* in the tray menu when you work on another computer, for example in a meeting.
While it is on, all time counts as Work, whatever this PC shows and even while it is locked.

- After an hour, and every hour after that, a notification asks "Still working?". Change
  `still_working_reminder_minutes` in `config.toml` for another interval; 0 turns the question off.
- It never turns itself off while the app is running.
- After a restart or a sleep it is still on if it is the same day. On the next day (from
  `day_boundary` on) it is off, and you are asked to start the day as usual.
- Time while the PC was off or asleep, or the app wasn't running, never counts as Work.

## The plan of the day

Starting the day makes a plan for it from your weekly targets, the day templates in `config.toml` and
what you have already done this week. The rest of the day is planned again when you turn Work Mode off,
when the workday ends, when you reload the config and when you choose *Replan from now* in the tray menu.
Doing something else than planned changes nothing.

The Today page of the window lists the planned blocks with their times. The current one is highlighted
and past ones are dimmed. The squares have the `color` of the category in `config.toml`; Work, meals and
Free are grey. After changing a colour, close the window and open it again. On a day off, a task that you
can do whenever you like is listed under the blocks. The plan can't be edited there.

- What is already past stays in the plan, and what you really did today counts.
- An allowance like Games is never cut. If its time is missed, it moves later and tasks get less.
- The first plan ends at `bedtime` (23:30). A new plan may go on until `bedtime_final_nudge` (00:00) with
  tasks that didn't fit. Whatever is left over stays in the week.

When a block starts, a notification says what is on, for example "Now: Projects until 23:30". Click it to
open the Today page. Each block is announced once, Free is not, and blocks that started while the PC was
off or asleep are left out unless they are still going on.

At `bedtime` and at `bedtime_final_nudge`, a notification says that it is time to stop, on every kind of
day. While Work Mode is on or the PC is locked, all of these wait; after that you only see what is on then.

## The timeline

At the top of the Today page, a bar shows the day in colour: what was planned in the upper row, what you
really did in the lower one. The vertical line is now. It is there as soon as something is planned or tracked.

- It shows the hours from the first thing planned or tracked until the end of the plan, or until now if that
  is later. Switch on *Whole day* to see all of it, from one `day_boundary` (04:00) to the next. The window
  remembers the switch.
- Categories have their `color` from `config.toml`. Work, meals and Free are grey, Uncategorized is light
  grey, Away is very faint and Device off is hatched. Where nothing was tracked, the row is empty.
- Hold the mouse over a piece to see its name and times.

## The time so far

Under the plan, the Today page lists today's time per category, longest first. It includes Work, Away,
Device off (the PC was off or asleep, or the app wasn't running) and Uncategorized.

- Click a category to see the apps behind it, and click it again to close it.
- *Uncategorized* shows the titles of the windows that no rule matched, each with its app. Use them to
  write new rules in `config.toml`.
- Away and Device off have no apps, so they can't be opened. "No app" under Work is Work Mode or time
  while the PC was locked.

## Tray menu

Right-click the icon for the menu:

| Item | What it does |
|---|---|
| *Open Today* | Opens the window on the Today page: the date, whether the day has been started, the timeline, the plan and the time per category so far, updated every 2 seconds. |
| *Start day…* | Opens the window on the Start day page. Only there until the day is started. |
| *End workday…* | Opens the window on the End workday page. Only there while a workday is going on. |
| *Work Mode* | Turns Work Mode on or off. The check mark shows whether it is on. |
| *Replan from now* | Plans the rest of the day again. Greyed out until the day is started. |
| *Reload config* | Uses your edited `config.toml` without a restart, and sorts today's Uncategorized time again with the new rules. Time that already has a category doesn't change. If the file has a mistake, the app keeps the config it was using and a notification shows the first problem; click it to open the file. The icon's tooltip shows the problem too, and the log lists them all. |
| *Open config file* | Opens `config.toml` in Notepad. |
| *Start with Windows* | Turns starting at login on or off. The check mark shows whether it is on. |
| *Quit* | Saves and stops tracking. |

## Test and lint

```powershell
./scripts/check.ps1              # fmt check + clippy (warnings are errors) + all tests + script tests
cargo test                       # all tests
cargo test -p lifescheduler-core # one crate
cargo fmt                        # format the code
```

CI runs the same checks on `windows-latest` for every push and pull request to `main`.

One of the tests fails if a crate made for networking, or a networking part of the Windows API, gets into
the build. Clippy refuses `std::net` in the app's own code.

## Measure memory, CPU and connections

```powershell
./scripts/measure.ps1            # measure the running app until Ctrl+C, then show the summary
./scripts/measure.ps1 -Hours 12  # stop by itself after 12 hours
./scripts/measure.ps1 -Summary   # show the summary of the newest measurement again
```

Start the app first, preferably the release build, because that is the one for daily use. Every 10 seconds
the script notes the memory, CPU time, connections and loaded network DLLs of the tray app and of the window
in `target\measure\`. It doesn't store window titles. The goals for the tray app are a median of at most
30 MB of memory (working set) and less than 1 % CPU, and neither process may have a connection. About 9 MB of
that are DLLs that Windows loads with the first notification. While the PC sleeps, nothing is counted.

## Layout

| Crate | Package | Role |
|---|---|---|
| `crates/core` | `lifescheduler-core` | Pure logic: config, classification, spans, day state, planner. No Windows, no SQLite, no clock. |
| `crates/storage` | `lifescheduler-storage` | SQLite schema, migrations and queries. |
| `crates/app` | `lifescheduler-app` | The `lifescheduler.exe` binary: tray, windows, Windows APIs, logging. |

`core` and `storage` build and test on any OS. `app` only runs on Windows.
