# WhyLag

Your PC, a game or an app froze? Press **Ctrl+Alt+W** and WhyLag tells you what
happened and which program most likely caused it.

- Watches CPU, memory, graphics card (with its temperature on NVIDIA cards) and disk, and keeps the last minute in memory.
- Suggests one thing to try, and remembers which programs keep causing trouble.
- Keeps the full report of past freezes. Open one from History, or copy it to send to someone.
- Can notice freezes by itself. A dot on the icon and a small notice tell you once you left the game.
- Notices short stutters in games. It sends the game in front an empty message a few times a
  second and times the answer, which changes nothing in the game. You can turn it off.
- Names a program only when it clearly stands out. Otherwise it says "Not sure".
- Only watches. It never closes or changes anything.
- No driver, no administrator rights, and it never opens other programs or games.
- Your data stays on your PC, in `%LOCALAPPDATA%\WhyLag`: past freezes, their reports and settings.
- An internet check pings your router and 1.1.1.1 every
  two seconds to tell a frozen game from a lost connection. Nothing else is sent, and you can
  turn it off in Settings.

It cannot see how hot the processor is, because Windows allows that only with administrator
rights. Freezes caused by it show up as "Not sure".

## Use

Run the newest `dist/WhyLag-<version>.exe` (Windows 11, 64-bit). It stays next to the clock.
Run it again to see the live readings, past freezes and settings, where you can
also make it start with Windows or exit it.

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
| `src/names.rs` | Turns process names into names people know |
| `src/analyze.rs` | Decides what caused the freeze, with tests |
| `src/log.rs`, `saved.rs`, `settings.rs` | Past freezes, their reports, choices, starting with Windows |
| `src/main.rs`, `src/view.rs` | Shortcut, tray icon and window |
| `examples/` | `probe` prints readings, `stress` creates harmless test load |