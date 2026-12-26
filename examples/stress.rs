//! Harmless, short load for testing: stress cpu|disk|hang|hang-plain|hang-back [seconds]
//! stutter draws nothing, but fills the screen and hitches for 250 ms every 2 seconds.
//! hang-back answers again for 8 seconds after the freeze.
use std::{
    fs,
    io::Write,
    os::windows::fs::OpenOptionsExt,
    time::{Duration, Instant},
};
use windows::{Win32::UI::WindowsAndMessaging::*, core::w};

fn main() {
    let mut args = std::env::args().skip(1);
    let kind = args.next().unwrap_or_default();
    let secs = args
        .next()
        .and_then(|a| a.parse().ok())
        .unwrap_or(8)
        .min(20);
    let end = Instant::now() + Duration::from_secs(secs);
    match kind.as_str() {
        "cpu" => {
            let n = std::thread::available_parallelism().unwrap().get();
            let threads: Vec<_> = (0..n)
                .map(|_| {
                    std::thread::spawn(move || {
                        while Instant::now() < end {
                            std::hint::spin_loop()
                        }
                    })
                })
                .collect();
            threads.into_iter().for_each(|t| t.join().unwrap());
        }
        "disk" => {
            // Rewrites one 64 MB temporary file, straight to the disk.
            let path = std::env::temp_dir().join("whylag-stress.tmp");
            let mut opts = fs::OpenOptions::new();
            opts.write(true)
                .create(true)
                .truncate(true)
                .custom_flags(0x8000_0000); // write through
            let block = vec![7u8; 1 << 20];
            let mut written = 0u64;
            while Instant::now() < end && written < 4 << 30 {
                let mut f = opts.open(&path).unwrap();
                for _ in 0..64 {
                    f.write_all(&block).unwrap();
                    written += 1 << 20;
                }
            }
            let _ = fs::remove_file(path);
        }
        "hang" | "hang-plain" | "hang-back" => unsafe {
            if kind == "hang-plain" {
                DisableProcessWindowsGhosting();
            } // no stand-in window
            // A normal window that answers for a moment, then stops.
            let window = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("Hang test"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                200,
                200,
                400,
                200,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = SetForegroundWindow(window);
            let mut m = MSG::default();
            let ready = Instant::now() + Duration::from_secs(1);
            while Instant::now() < ready {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(end - Instant::now());
            let back = Instant::now() + Duration::from_secs(8);
            while kind == "hang-back" && Instant::now() < back {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        },
        "stutter" => unsafe {
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let style = WS_POPUP | WS_VISIBLE;
            let (class, title) = (w!("STATIC"), w!("Stutter test"));
            let window =
                CreateWindowExW(Default::default(), class, title, style, 0, 0, w, h, None, None, None, None)
                    .unwrap();
            let _ = SetForegroundWindow(window);
            let mut m = MSG::default();
            let mut next = Instant::now() + Duration::from_secs(2);
            while Instant::now() < end {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(16)); // one frame
                if Instant::now() > next {
                    std::thread::sleep(Duration::from_millis(250));
                    next = Instant::now() + Duration::from_secs(2);
                }
            }
        },
        _ => eprintln!("stress cpu|disk|hang|hang-plain|hang-back [seconds]"),
    }
}
