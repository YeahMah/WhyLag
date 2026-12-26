# WhyLag?

Your PC, a game or an app froze? Press **Ctrl+Alt+W** and WhyLag? tells you what
happened and which program most likely caused it.

- Watches CPU, memory, graphics card (with its temperature on NVIDIA cards) and disk, and keeps the last ten minutes in memory.
- Maximize the window to go back in time: see what each program used at any second of the last
  ten minutes, and get a report about that moment.
- A checkup says in plain words why the PC is slow, whether it needs a look (room on the drives,
  restarts, updates, startup programs) and whether an upgrade would help.
- Made for games, work or a bit of both: choose it in Settings, and it shows what matters to you.
- Suggests one thing to try, and remembers which programs keep causing trouble.
- Keeps the full report of past freezes. Open one from History, or copy it to send to someone.
- Can notice freezes by itself. A dot on the icon and a small notice tell you once you left the game.
- Sums up each game you played: how long, how hot, and how many freezes and stutters.
- Warns when memory is almost full or an NVIDIA graphics card got too hot. You can turn it off.
- Notices short stutters in games. It sends the game in front an empty message a few times a
  second and times the answer, which changes nothing in the game. You can turn it off.
  It does not see every stutter, see [Limits](#limits).
- Names a program only when it clearly stands out. Otherwise it says that there is no clear cause,
  and which reading jumped the most.
- In English or Arabic, from right to left.
- Only watches. It never closes or changes other programs.
- Reads what Windows itself noted, such as a graphics driver that restarted, disk errors, a crash
  or a sudden shutdown.
- No driver, no administrator rights, and it never opens running programs or games. It reads their
  names and icons from their files on the disk, like Windows Explorer does.
- Your data stays on your PC, in `%LOCALAPPDATA%\WhyLag`: past freezes, their
  reports, games, settings, your answers, a few numbers per day, and the names and places of the
  programs in them.
- "Export for testing" in Settings saves one file on your desktop that you can send to someone.
  It has the freezes, reports, games, names of programs and the parts of your PC, but no folders.
- An optional ping check, off until you turn it on in Settings, pings your router and
  1.1.1.1 every two seconds to tell a frozen game from a lost connection. Nothing else is sent.
  It is not a speed test: the ping says how fast a server answers, not how fast you download.

## Limits

- **Stutters:** it times how fast the game's window answers, not the frames on the screen. Some
  games answer from a separate part of the program, and then the picture can stutter without
  WhyLag? noticing. So "no stutter" means that none was noticed, not that there was none.
  Games in a browser are not checked.
- **Games:** the game you are playing is saved when it ends, when you exit WhyLag? or when Windows
  shuts down. It is lost if the PC crashes or WhyLag? is ended in Task Manager.
- **Processor heat:** it cannot see how hot the processor is, because Windows allows that only with
  administrator rights. Freezes caused by it show up without a clear cause.

## Use

Open the newest `dist/WhyLag-<version>.exe` (Windows 11, 64-bit) and click **Install**. From then
on, press the Windows key and type WhyLag. It stays next to the clock. Open it again to see the live readings, past freezes and settings, where you can
also make it start with Windows or exit it.

It installs only for you, in `%LOCALAPPDATA%\Programs\WhyLag`, without administrator rights. To
update, open a newer file and click **Update**. To remove it, use Installed apps in Windows
Settings. "Not now" runs it without installing.

The file is not signed, so Windows may warn before it opens on another PC. Choose **More info**,
then **Run anyway**.

## Build

Needs Rust with the MSVC tools.

```powershell
powershell -ExecutionPolicy Bypass -File release.ps1
```

Raise the version in `Cargo.toml` for every update. Each build keeps its own number in
`dist`, and `CHANGELOG.md` says what changed.

| File | What it does |
|---|---|
| `src/sampler.rs`, `disk.rs`, `gpu.rs`, `heat.rs`, `stutter.rs`, `net.rs` | Take the readings |
| `src/names.rs`, `apps.rs` | Turn process names into names people know, and find their icons |
| `src/events.rs` | Reads what Windows noted about a freeze |
| `src/analyze.rs` | Decides what caused the freeze, with tests |
| `src/log.rs`, `saved.rs`, `games.rs`, `settings.rs` | Past freezes, their reports, games, choices, starting with Windows |
| `src/slow.rs`, `health.rs`, `days.rs` | The checkup: why it is slow, how the PC is doing, and numbers per day |
| `src/feedback.rs` | What the user said about the answers |
| `src/export.rs` | One file with everything needed to improve the answers |
| `src/lang.rs` | The Arabic texts. Files and exports stay in English |
| `src/install.rs` | Installing, updating and removing |
| `src/example.rs` | The made-up report for new users |
| `src/main.rs`, `src/view.rs` | Shortcut, tray icon and window |
| `examples/` | `probe` prints readings, `stress` creates harmless test load |