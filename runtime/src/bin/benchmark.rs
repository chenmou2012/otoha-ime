use anyhow::Result;
use otoha_runtime::inference::Model;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Instant};
#[cfg(unix)]
fn cpu() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t);
    }
    t.tv_sec as f64 * 1000. + t.tv_nsec as f64 / 1e6
}

#[cfg(not(unix))]
fn cpu() -> f64 {
    0.0
}
fn quantile(v: &[f64], q: f64) -> f64 {
    let mut x = v.to_vec();
    x.sort_by(f64::total_cmp);
    let i = (x.len() - 1) as f64 * q;
    let n = i as usize;
    x[n] + (x[(n + 1).min(x.len() - 1)] - x[n]) * (i - n as f64)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let probes: Value = serde_json::from_slice(&fs::read(&args[1])?)?;
    let stream: Vec<String> = probes["rows"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| {
            r["pinyin"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_owned())
        })
        .collect();
    let mut report = Vec::new();
    for dir in &args[2..] {
        let start = Instant::now();
        let mut m = Model::load(Path::new(dir))?;
        let load_ms = start.elapsed().as_secs_f64() * 1000.;
        let mut groups = Vec::new();
        for n in [4, 8, 16, 32, 64] {
            let py = &stream[..n];
            m.predict(py, || false)?;
            m.predict(py, || false)?;
            let mut wall = Vec::new();
            let mut cpu_ms = Vec::new();
            for shift in 0..18 {
                let p = &stream[shift % 3..shift % 3 + n];
                let c = cpu();
                let start = Instant::now();
                m.predict(p, || false)?;
                wall.push(start.elapsed().as_secs_f64() * 1000.);
                cpu_ms.push(cpu() - c);
            }
            groups.push(json!({"syllables":n,"p50_ms":quantile(&wall,0.5),"p95_ms":quantile(&wall,0.95),"cpu_ms":quantile(&cpu_ms,0.5),"wall_raw":wall,"cpu_raw":cpu_ms}));
        }
        #[cfg(unix)]
        let (max_rss, memory): (i64, Vec<String>) = {
            let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe {
                libc::getrusage(libc::RUSAGE_SELF, &mut usage);
            }
            let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
            let mem = status
                .lines()
                .filter(|l| l.starts_with("VmRSS:") || l.starts_with("VmHWM:"))
                .map(str::to_owned)
                .collect();
            (usage.ru_maxrss as i64, mem)
        };
        #[cfg(not(unix))]
        let (max_rss, memory): (i64, Vec<String>) = (0, Vec::new());
        report.push(json!({"model":dir,"load_ms":load_ms,"rusage_maxrss_kib_inherited_possible":max_rss,"memory":memory,"groups":groups}));
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
