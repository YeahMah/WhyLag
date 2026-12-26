# WhyLag

Your PC, a game or an app froze? Press **Ctrl+Alt+W** and WhyLag tells you what
happened and which program most likely caused it.

- Watches CPU, memory and disk, and keeps only the last minute, in memory.
- Names a program only when it clearly stands out. Otherwise it says "Not sure".
- Only watches. It never closes or changes anything.
- No driver, no administrator rights, and it never opens other programs or games.
- No network access. Nothing leaves your PC.

It does not look at the graphics card, network or temperature yet, so freezes
caused by those show up as "Not sure".

## Use

Run `dist/WhyLag.exe` (Windows 11, 64-bit). It stays next to the clock, where
you can also exit it. Run it again to see the live readings.

## Build

Needs Rust with the MSVC tools.

```powershell
powershell -ExecutionPolicy Bypass -File release.ps1
```

| File | What it does |
|---|---|
| `src/sampler.rs`, `src/disk.rs` | Take one reading per second |
| `src/analyze.rs` | Decides what caused the freeze, with tests |
| `src/main.rs`, `src/view.rs` | Shortcut, tray icon and window |
| `examples/` | `probe` prints readings, `stress` creates harmless test load |