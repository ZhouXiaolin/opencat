
mod harness;
mod mem_gate;
mod static_server;
mod webdriver;

pub use harness::{BrowserHarness, BrowserTestEnv, FramesMp4, WebFrame};
pub use static_server::WebAppServer;

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use serde_json::{Value, json};

pub fn web_envelope_for_oracle(source: &str, base_dir: Option<&Path>) -> Result<String> {
    web_envelope_with_extract(source, base_dir).map(|(envelope, _)| envelope)
}

pub fn web_envelope_with_extract(source: &str, base_dir: Option<&Path>) -> Result<(String, Value)> {
    let trimmed = source.trim_start();
    if !trimmed.starts_with('<') {
        return Err(anyhow!(
            "web oracle accepts HTML/dist documents only; compile JSX/Remotion sources to HTML/JS first"
        ));
    }
    let (extract, driver) =
        opencat_engine::script::html::extract_html_with_base_dir(source, base_dir)?;
    let base_dir = base_dir.map(|p| {
        let root = repo_root().ok();
        root.as_deref()
            .and_then(|r| p.strip_prefix(r).ok().map(|rel| rel.to_path_buf()))
            .or_else(|| {
                let parent = root.as_deref().and_then(Path::parent);
                parent.and_then(|parent| p.strip_prefix(parent).ok().map(|rel| rel.to_path_buf()))
            })
            .unwrap_or_else(|| p.to_path_buf())
    });
    let envelope = serde_json::to_string(&json!({
        "extract": extract,
        "driver": driver,
        "html": true,
        "baseDir": base_dir.map(|p| p.to_string_lossy().into_owned()),
    }))?;
    Ok((envelope, extract))
}

pub fn repo_root() -> Result<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("failed to derive repo root from CARGO_MANIFEST_DIR"))
}
