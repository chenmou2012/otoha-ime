use anyhow::Result;
use otoha_runtime::inference::{Model, profile};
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

fn format_breakdown(snap: &profile::NeuralProfileSnapshot, iters: usize, total_us: f64) -> Value {
    let div = (iters as f64) * 1000.0;
    let us = |ns: u64| (ns as f64) / div;
    let enc_total = us(snap.enc_total_ns);
    let enc_sub = us(
        snap.enc_qlinear_ns
            + snap.enc_sdpa_ns
            + snap.enc_conv_ns
            + snap.enc_engram_ns
            + snap.enc_ctx_inj_ns,
    );
    let dec_total = us(snap.dec_total_ns);
    let dec_sub = us(
        snap.dec_qlinear_ns + snap.dec_sdpa_ns + snap.dec_engram_ns + snap.dec_ctx_inj_ns,
    );
    let pct = |v: f64| ((v / total_us.max(0.001)) * 1000.0).round() / 10.0;
    json!({
        "total_avg_us": total_us.round(),
        "context_enc_us": us(snap.context_enc_ns).round(),
        "enc_total_us": enc_total.round(),
        "enc_pct": pct(enc_total),
        "enc_qlinear_us": us(snap.enc_qlinear_ns).round(),
        "enc_sdpa_us": us(snap.enc_sdpa_ns).round(),
        "enc_conv_us": us(snap.enc_conv_ns).round(),
        "enc_engram_us": us(snap.enc_engram_ns).round(),
        "enc_ctx_inj_us": us(snap.enc_ctx_inj_ns).round(),
        "enc_other_us": (enc_total - enc_sub).max(0.0).round(),
        "dec_total_us": dec_total.round(),
        "dec_pct": pct(dec_total),
        "dec_qlinear_us": us(snap.dec_qlinear_ns).round(),
        "dec_sdpa_us": us(snap.dec_sdpa_ns).round(),
        "dec_engram_us": us(snap.dec_engram_ns).round(),
        "dec_ctx_inj_us": us(snap.dec_ctx_inj_ns).round(),
        "dec_other_us": (dec_total - dec_sub).max(0.0).round(),
        "dec_reorder_us": us(snap.dec_reorder_ns).round(),
        "lm_head_us": us(snap.lm_head_ns).round(),
        "lm_head_pct": pct(us(snap.lm_head_ns)),
        "beam_select_us": us(snap.beam_select_ns).round(),
    })
}

fn main() -> Result<()> {
    let raw_args: Vec<_> = std::env::args().collect();
    let breakdown = raw_args.iter().any(|a| a == "--breakdown");
    let args: Vec<String> = raw_args
        .into_iter()
        .filter(|a| a != "--breakdown")
        .collect();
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
        profile::set_enabled(false);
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
            let mut row = json!({"syllables":n,"p50_ms":quantile(&wall,0.5),"p95_ms":quantile(&wall,0.95),"cpu_ms":quantile(&cpu_ms,0.5),"wall_raw":wall,"cpu_raw":cpu_ms});
            if breakdown {
                profile::set_enabled(true);
                profile::reset();
                let iters = 18usize;
                let t0 = Instant::now();
                for shift in 0..iters {
                    let p = &stream[shift % 3..shift % 3 + n];
                    m.predict(p, || false)?;
                }
                let avg_us = t0.elapsed().as_secs_f64() * 1e6 / (iters as f64);
                let snap = profile::snapshot();
                profile::set_enabled(false);
                row["breakdown"] = format_breakdown(&snap, iters, avg_us);
            }
            groups.push(row);
        }

        // 若模型支持 context_v2，额外分项报告缓存前文尾键、纯增量追加 4 字、迟滞滑窗重置与 64 字冷预填延迟
        let mut ctx_bench = Value::Null;
        if m.supports_context() {
            let ctx_mid = "今天的季度产品评审会已经整理好纪要，接下来先确认端侧延迟";
            let ctx_mid_plus4 = format!("{ctx_mid}并完成回归");
            let ctx_long = "今天的季度产品评审会已经整理好纪要，接下来我们先确认端侧输入法在多轮对话与长文档场景下的延迟表现，确保整体响应稳定在单帧以内";
            let ctx_long_plus4 = format!("{ctx_long}并完成回归");
            let py8 = &stream[..8];
            // 预热
            m.predict_with_context(1, Some(ctx_long), py8, None, None, None, None, || false)?;

            let mut cached_wall = Vec::new();
            for shift in 0..18 {
                let p = &stream[shift % 3..shift % 3 + 8];
                let t0 = Instant::now();
                m.predict_with_context(1, Some(ctx_long), p, None, None, None, None, || false)?;
                cached_wall.push(t0.elapsed().as_secs_f64() * 1000.);
            }

            let mut inc4_wall = Vec::new();
            for shift in 0..18 {
                let p = &stream[shift % 3..shift % 3 + 8];
                // 保持在 max_ctx_len=64 以内，先回退到 ctx_mid 再测纯增量追加 4 字 + 8 音节解码
                m.predict_with_context(2, Some(ctx_mid), &stream[..2], None, None, None, None, || false)?;
                let t0 = Instant::now();
                m.predict_with_context(2, Some(&ctx_mid_plus4), p, None, None, None, None, || false)?;
                inc4_wall.push(t0.elapsed().as_secs_f64() * 1000.);
            }

            let mut hyst_wall = Vec::new();
            for shift in 0..18 {
                let p = &stream[shift % 3..shift % 3 + 8];
                m.predict_with_context(4, Some(ctx_long), &stream[..2], None, None, None, None, || false)?;
                let t0 = Instant::now();
                m.predict_with_context(4, Some(&ctx_long_plus4), p, None, None, None, None, || false)?;
                hyst_wall.push(t0.elapsed().as_secs_f64() * 1000.);
            }

            let mut cold64_wall = Vec::new();
            for shift in 0..18 {
                let p = &stream[shift % 3..shift % 3 + 8];
                m.clear_context_session(3);
                let t0 = Instant::now();
                m.predict_with_context(3, Some(ctx_long), p, None, None, None, None, || false)?;
                cold64_wall.push(t0.elapsed().as_secs_f64() * 1000.);
            }

            let mut ctx_bd = Value::Null;
            if breakdown {
                // 前序冷启/增量用例已覆盖 2 槽 LRU，先重新预热会话 1 确保此处测纯缓存命中。
                m.predict_with_context(1, Some(ctx_long), py8, None, None, None, None, || false)?;
                profile::set_enabled(true);
                profile::reset();
                let iters = 18usize;
                let t0 = Instant::now();
                for shift in 0..iters {
                    let p = &stream[shift % 3..shift % 3 + 8];
                    m.predict_with_context(1, Some(ctx_long), p, None, None, None, None, || false)?;
                }
                let avg_us = t0.elapsed().as_secs_f64() * 1e6 / (iters as f64);
                let snap = profile::snapshot();
                profile::set_enabled(false);
                ctx_bd = format_breakdown(&snap, iters, avg_us);
            }

            ctx_bench = json!({
                "syllables": 8,
                "cached_ctx_p50_ms": quantile(&cached_wall, 0.5),
                "cached_ctx_p95_ms": quantile(&cached_wall, 0.95),
                "inc4_plus_decode_p50_ms": quantile(&inc4_wall, 0.5),
                "inc4_plus_decode_p95_ms": quantile(&inc4_wall, 0.95),
                "hysteresis_reset_p50_ms": quantile(&hyst_wall, 0.5),
                "cold64_plus_decode_p50_ms": quantile(&cold64_wall, 0.5),
                "cold64_plus_decode_p95_ms": quantile(&cold64_wall, 0.95),
                "cached_ctx_breakdown": ctx_bd,
            });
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
        report.push(json!({
            "model": dir,
            "supports_context": m.supports_context(),
            "beam_width": m.beam_width(),
            "load_ms": load_ms,
            "rusage_maxrss_kib_inherited_possible": max_rss,
            "memory": memory,
            "groups": groups,
            "context_bench": ctx_bench,
        }));
    }
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
