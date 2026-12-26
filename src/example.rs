//! A made-up minute, so that new users can see a report without a real freeze.

use crate::model::{GpuUse, Sample, Usage};

pub fn minute() -> Vec<Sample> {
    const GB: u64 = 1 << 30;
    (0..60)
        .map(|i| {
            let wave = (i as f64 / 4.0).sin();
            let busy = (42..55).contains(&i);
            let usage = |name: &str, value| Usage {
                name: name.into(),
                value,
            };
            Sample {
                t: 1000.0 + i as f64,
                dt: 1.0,
                cores: 8,
                cpu: if busy { 98.0 } else { 27.0 + 6.0 * wave },
                top_cpu: if busy {
                    vec![usage("video-export.exe", 81.0), usage("my-game.exe", 12.0)]
                } else {
                    vec![usage("my-game.exe", 20.0)]
                },
                mem_total: 16 * GB,
                mem_avail: 7 * GB,
                gpu: Some(GpuUse {
                    busy: if busy { 15.0 } else { 70.0 + 8.0 * wave },
                    ..Default::default()
                }),
                front: Some("my-game.exe".into()),
                hung: (48..55).contains(&i).then(|| "my-game.exe".into()),
                ..Default::default()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::analyze::{Confidence, Verdict, analyze};

    #[test]
    fn the_example_has_a_clear_answer() {
        let report = analyze(&super::minute());
        let culprit = Verdict::Culprit("video-export.exe".into(), Confidence::High);
        assert_eq!(report.verdict, culprit);
        assert_eq!(report.frozen.as_deref(), Some("my-game.exe"));
    }
}
