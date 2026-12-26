//! The internet check, which can be turned off: one tiny ping to the router and one to a
//! public server, every two seconds. Off, the thread sleeps and sends nothing.

use crate::model::NetUse;
use std::{
    ffi::c_void,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::Thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    NetworkManagement::IpHelper::{GetBestRoute, IcmpCreateFile, IcmpSendEcho, MIB_IPFORWARDROW},
    System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST},
};

/// Cloudflare's public DNS server.
const SERVER: u32 = u32::from_ne_bytes([1, 1, 1, 1]);
const INTERVAL: Duration = Duration::from_secs(2);
const TIMEOUT_MS: u32 = 1000;

#[derive(Default)]
struct Shared {
    on: AtomicBool,
    latest: Mutex<Option<(Instant, NetUse)>>,
}

#[derive(Clone)]
pub struct Net {
    shared: Arc<Shared>,
    thread: Option<Thread>,
}

impl Net {
    pub fn start(on: bool) -> Self {
        let shared = Arc::new(Shared {
            on: on.into(),
            ..Default::default()
        });
        let copy = shared.clone();
        let handle = std::thread::Builder::new()
            .name("net".into())
            .spawn(move || run(&copy))
            .ok();
        Self {
            shared,
            thread: handle.map(|h| h.thread().clone()),
        }
    }

    pub fn set(&self, on: bool) {
        self.shared.on.store(on, Ordering::Relaxed);
        if let Some(thread) = &self.thread {
            thread.unpark();
        }
    }

    pub fn latest(&self) -> Option<NetUse> {
        let latest = self.shared.latest.lock().unwrap();
        latest
            .as_ref()
            .filter(|(at, _)| at.elapsed() < INTERVAL * 3)
            .map(|(_, n)| *n)
    }
}

fn run(shared: &Shared) {
    // Otherwise a busy CPU could make the internet look slow.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    let Ok(icmp) = (unsafe { IcmpCreateFile() }) else {
        return;
    };
    let (mut worked, mut router, mut router_answers) = (false, 0, false);
    loop {
        if !shared.on.load(Ordering::Relaxed) {
            *shared.latest.lock().unwrap() = None;
            worked = false;
            std::thread::park();
            continue;
        }
        let ms = ping(icmp, SERVER);
        // The route disappears with the connection, so remember the router.
        if let Some(now) = gateway().filter(|&now| now != router) {
            (router, router_answers) = (now, false);
        }
        let answered = router != 0 && ping(icmp, router).is_some();
        router_answers |= answered;
        worked |= ms.is_some();
        // Some networks block pings. Until one works, silence means nothing.
        *shared.latest.lock().unwrap() = worked.then(|| {
            (
                Instant::now(),
                NetUse {
                    ms,
                    router_ok: router_answers.then_some(answered),
                },
            )
        });
        std::thread::park_timeout(INTERVAL);
    }
}

fn gateway() -> Option<u32> {
    let mut route = MIB_IPFORWARDROW::default();
    let status = unsafe { GetBestRoute(SERVER, None, &mut route) };
    (status == 0 && route.dwForwardNextHop != 0).then_some(route.dwForwardNextHop)
}

/// Milliseconds until the answer, if one came.
fn ping(icmp: HANDLE, address: u32) -> Option<f64> {
    let data = *b"WhyLag";
    let mut reply = [0u64; 32];
    let count = unsafe {
        IcmpSendEcho(
            icmp,
            address,
            data.as_ptr() as *const c_void,
            data.len() as u16,
            None,
            reply.as_mut_ptr() as *mut c_void,
            size_of_val(&reply) as u32,
            TIMEOUT_MS,
        )
    };
    // The reply starts with: address, status, round trip time.
    let status = (reply[0] >> 32) as u32;
    (count > 0 && status == 0).then_some(reply[1] as u32 as f64)
}
