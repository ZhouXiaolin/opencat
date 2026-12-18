
use std::collections::BTreeSet;
use std::fs;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const MIN_AVAILABLE_MB_DEFAULT: u64 = 2048;
const SESSION_RSS_CAP_MB_DEFAULT: u64 = 12 * 1024;

fn gate_min_available_mb() -> u64 {
    std::env::var("OC_GATE_MIN_AVAILABLE_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(MIN_AVAILABLE_MB_DEFAULT)
}

fn gate_session_rss_cap_mb() -> u64 {
    std::env::var("OC_GATE_SESSION_RSS_CAP_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(SESSION_RSS_CAP_MB_DEFAULT)
}

fn chrome_pids_now() -> BTreeSet<i32> {
    let mut pids = BTreeSet::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return pids;
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(pid) = name.parse::<i32>() else {
            continue;
        };
        let Ok(comm) = fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        if comm.trim().starts_with("chrome") {
            pids.insert(pid);
        }
    }
    pids
}

pub fn snapshot_chrome_pids() -> BTreeSet<i32> {
    chrome_pids_now()
}

pub fn session_chrome_pids(before: &BTreeSet<i32>) -> BTreeSet<i32> {
    let after = chrome_pids_now();
    let diff: BTreeSet<i32> = after.difference(before).copied().collect();
    if diff.is_empty() { after } else { diff }
}

fn mem_available_mb() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            let kb = rest.trim().trim_end_matches(" kB").trim().parse::<u64>().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

fn session_rss_mb(pids: &BTreeSet<i32>) -> u64 {
    let page_bytes = 4096u64;
    let mut total = 0u64;
    for pid in pids {
        if let Ok(statm) = fs::read_to_string(format!("/proc/{pid}/statm")) {
            if let Some(resident) = statm.split_whitespace().nth(1) {
                if let Ok(pages) = resident.parse::<u64>() {
                    total += pages * page_bytes;
                }
            }
        }
    }
    total / (1024 * 1024)
}

pub fn kill_tree(pids: &BTreeSet<i32>) {
    let alive: Vec<String> = pids
        .iter()
        .filter(|p| fs::metadata(format!("/proc/{p}")).is_ok())
        .map(|p| p.to_string())
        .collect();
    if alive.is_empty() {
        return;
    }
    let _ = Command::new("kill").arg("-9").args(&alive).status();
}

async fn watch(
    pids: BTreeSet<i32>,
    abort_reason: Arc<AtomicU64>,
) -> &'static str {
    let min_avail = gate_min_available_mb();
    let rss_cap = gate_session_rss_cap_mb();
    loop {
        tokio::time::sleep(POLL_INTERVAL).await;
        if let Some(avail) = mem_available_mb() {
            if avail < min_avail {
                eprintln!(
                    "[mem-gate] MemAvailable {avail}MB < {min_avail}MB — killing session chrome tree {:?}",
                    pids
                );
                kill_tree(&pids);
                abort_reason.store(1, Ordering::SeqCst);
                return "system available memory below floor";
            }
        }
        let rss = session_rss_mb(&pids);
        if rss > rss_cap {
            eprintln!(
                "[mem-gate] session chrome RSS {rss}MB > {rss_cap}MB — killing {:?}",
                pids
            );
            kill_tree(&pids);
            abort_reason.store(2, Ordering::SeqCst);
            return "session chrome tree RSS over cap";
        }
    }
}

pub async fn with_memory_gate<T>(
    pids: &BTreeSet<i32>,
    fut: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let abort_reason = Arc::new(AtomicU64::new(0));
    let watcher = watch(pids.clone(), abort_reason.clone());
    let out = tokio::select! {
        biased;
        reason = watcher => {
            bail!("memory gate tripped: {reason} (chrome tree killed; tune OC_GATE_MIN_AVAILABLE_MB / OC_GATE_SESSION_RSS_CAP_MB)")
        }
        res = fut => res,
    };
    match out {
        Ok(v) => Ok(v),
        Err(err) => {
            if abort_reason.load(Ordering::SeqCst) != 0 {
                bail!("memory gate tripped during failed render: {err:#}");
            }
            Err(anyhow!(
                "{err:#}\nnote: if journalctl shows an oom-kill on chrome, the kernel\n\
                 preempted the 2s polling window — lower OC_GATE_MIN_AVAILABLE_MB\n\
                 or free system memory before rendering"
            ))
        }
    }
}
