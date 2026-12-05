//! 开发期对照入口，不进入 Tauri 安装包；输入使用合成材料或用户明确指定的离线包。
use nasdiag_tauri::analyzer;
use serde_json::json;
use std::{path::PathBuf, sync::atomic::AtomicBool, time::Instant};
fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().ok_or("需要本地日志包或目录")?);
    let repeats = args
        .next()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(3);
    if !(1..=20).contains(&repeats) {
        return Err("测量次数应为 1–20".into());
    }
    let start = Instant::now();
    let (rules, _) = analyzer::load_rules()?;
    let cold_rules_ms = start.elapsed().as_secs_f64() * 1000.0;
    let rule_count = rules.len();
    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(analyzer::load_rules()?);
    }
    let warm_rules_ms = start.elapsed().as_secs_f64() * 10.0;
    let mut runs = Vec::new();
    for _ in 0..repeats {
        let start = Instant::now();
        let stages = std::cell::RefCell::new(Vec::new());
        let result = analyzer::analyze(&root, &AtomicBool::new(false), |stage| {
            stages
                .borrow_mut()
                .push(json!({"stage":stage,"at_ms":start.elapsed().as_secs_f64()*1000.0}));
        })?;
        runs.push(json!({"elapsed_ms":start.elapsed().as_secs_f64()*1000.0,"files":result.files,"issues":result.issues,"report":result.report,"stages":stages.into_inner()}));
    }
    use windows_sys::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetCurrentProcess,
    };
    let peak_working_set = unsafe {
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        counters.cb = std::mem::size_of_val(&counters) as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) != 0 {
            Some(counters.PeakWorkingSetSize)
        } else {
            None
        }
    };
    println!(
        "{}",
        json!({"engine":"rust","rule_count":rule_count,"cold_rules_ms":cold_rules_ms,"warm_rules_ms":warm_rules_ms,"peak_working_set_bytes":peak_working_set,"runs":runs})
    );
    Ok(())
}
