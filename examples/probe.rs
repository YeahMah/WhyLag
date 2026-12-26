//! Watches for some seconds and prints what WhyLag would say.
//! cargo run --release --example probe -- 10
use whylag::{analyze::analyze, net::Net, sampler::Sampler, stutter::Stutter};

fn main() {
    let secs = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(10);
    let mut sampler = Sampler::new(Net::start(true), Stutter::start(true, 100));
    let mut samples = Vec::new();
    for _ in 0..secs {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let s = sampler.sample();
        let first = |v: &[whylag::model::Usage]| {
            v.first()
                .map_or(String::new(), |u| format!("{} {:.1}", u.name, u.value))
        };
        println!(
            "dt {:.2} cpu {:.0}% speed {:.0?} [{}] mem {:.0}% [{}] faults {:.0}/s disk {:.0}% io [{}] gpu {:?} [{}] vram [{}] net {:?} front {:?} hung {:?} hitches {:?}",
            s.dt,
            s.cpu,
            s.speed,
            first(&s.top_cpu),
            s.mem_percent(),
            first(&s.top_ram),
            s.hard_faults,
            s.disk_percent(),
            first(&s.top_io),
            s.gpu,
            first(&s.top_gpu),
            first(&s.top_vram),
            s.net,
            s.front,
            s.hung,
            s.hitches
        );
        samples.push(s);
    }
    println!("{:#?}", analyze(&samples));
}
