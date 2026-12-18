use std::path::Path;

use opencat_core::parse::document::ParsedComposition;

pub fn parse_source(
    input: &str,
    _base_font_db: &fontdb::Database,
) -> anyhow::Result<ParsedComposition> {
    let trimmed = input.trim_start();
    if !trimmed.starts_with('{') {
        anyhow::bail!(
            "web parse_source: HTML sources are extracted host-side; pass the {{extract, driver}} envelope"
        )
    }
    let envelope: serde_json::Value = serde_json::from_str(trimmed)
        .map_err(|e| anyhow::anyhow!("web parse_source: invalid extract envelope: {e}"))?;
    let extract = envelope
        .get("extract")
        .ok_or_else(|| anyhow::anyhow!("web parse_source: envelope missing `extract`"))?;
    let base_dir = envelope
        .get("baseDir")
        .and_then(serde_json::Value::as_str)
        .map(Path::new);
    let driver = envelope
        .get("driver")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    opencat_core::parse::extract::from_extract(extract, driver, base_dir)
}
