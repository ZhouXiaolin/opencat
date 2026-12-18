
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;
use opencat_web_oracle::{
    BrowserHarness, BrowserTestEnv, WebAppServer, repo_root, web_envelope_with_extract,
};
use serde_json::Value;

#[derive(Parser)]
#[command(
    name = "opencat-web-render",
    about = "Render a composition to MP4 on the web stack (wasm + CanvasKit, headless Chrome)"
)]
struct Cli {
    input: PathBuf,

    #[arg(long)]
    out: PathBuf,

    #[arg(long)]
    base_dir: Option<PathBuf>,

    #[arg(long, default_value_t = 0)]
    start: u32,

    #[arg(long)]
    end: Option<u32>,

    #[arg(long, value_name = "RANGES")]
    exclude: Option<String>,
}

fn parse_ranges(spec: &str) -> Result<Vec<(u32, u32)>> {
    let mut ranges = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (a, b) = part
            .split_once('-')
            .ok_or_else(|| anyhow!("invalid range `{part}` (expected `a-b`)"))?;
        let start: u32 = a
            .trim()
            .parse()
            .with_context(|| format!("range `{part}`"))?;
        let end: u32 = b
            .trim()
            .parse()
            .with_context(|| format!("range `{part}`"))?;
        if end < start {
            bail!("range `{part}` is reversed");
        }
        ranges.push((start, end));
    }
    ranges.sort();
    Ok(ranges)
}

fn kept_segments(first: u32, last: u32, ranges: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut segments = Vec::new();
    let mut cursor = first;
    for (start, end) in ranges {
        if *start > last {
            break;
        }
        if *start > cursor && cursor <= last {
            segments.push((cursor, (*start).saturating_sub(1)));
        }
        cursor = cursor.max(end.saturating_add(1));
    }
    if cursor <= last {
        segments.push((cursor, last));
    }
    segments
}

fn composition_meta(extract: &Value) -> Result<(u32, u32, u32, u32)> {
    let meta = extract
        .get("meta")
        .context("html extract: missing `meta` object")?;
    let field = |key: &str| -> Result<f64> {
        meta.get(key)
            .and_then(Value::as_f64)
            .ok_or_else(|| anyhow!("html extract meta: `{key}` missing or not a number"))
    };
    let width = (field("width")? as i32).max(1) as u32;
    let height = (field("height")? as i32).max(1) as u32;
    let fps = (field("fps")? as i32).max(1) as u32;
    let frames = opencat_core::frame_ctx::duration_secs_to_frames(field("duration")?, fps).max(1);
    Ok((width, height, fps, frames))
}

fn run(cli: &Cli) -> Result<()> {
    let repo = repo_root()?;
    let input = if cli.input.is_absolute() {
        cli.input.clone()
    } else {
        repo.join(&cli.input)
    };
    if !input.is_file() {
        bail!("input not found: {}", input.display());
    }
    let source = fs::read_to_string(&input).with_context(|| format!("read {}", input.display()))?;
    let base_dir = cli
        .base_dir
        .clone()
        .or_else(|| input.parent().map(Path::to_path_buf));
    let base_dir = base_dir.as_deref();

    let (envelope, extract) = web_envelope_with_extract(&source, base_dir)
        .with_context(|| format!("extract HTML for the web oracle ({})", input.display()))?;
    let (width, height, fps, total_frames) = composition_meta(&extract)?;
    let start = cli.start.min(total_frames.saturating_sub(1));
    let end = cli
        .end
        .unwrap_or(total_frames.saturating_sub(1))
        .min(total_frames.saturating_sub(1));
    if end < start {
        bail!("frame range {start}..={end} is empty");
    }
    let exclude = match &cli.exclude {
        Some(spec) => parse_ranges(spec)?,
        None => Vec::new(),
    };
    let segments = kept_segments(start, end, &exclude);
    if segments.is_empty() {
        bail!("frame range {start}..={end} is fully excluded");
    }
    let kept_frames: u64 = segments.iter().map(|(a, b)| u64::from(b - a + 1)).sum();
    let excluded_frames = u64::from(end - start + 1) - kept_frames;

    let Some(browser_env) = BrowserTestEnv::detect()? else {
        bail!(
            "ChromeDriver/Chrome unavailable. Set CHROMEDRIVER_BIN + CHROME_BIN, or CHROMEDRIVER_URL."
        );
    };

    eprintln!(
        "opencat-web-render: {}  {width}x{height} @{fps}fps frames {start}..={end} \
         ({} segment(s), {excluded_frames} excluded) -> {}",
        input.display(),
        segments.len(),
        cli.out.display()
    );

    let runtime = tokio::runtime::Runtime::new().context("failed to create tokio runtime")?;
    let rendered: Vec<(u32, u32, opencat_web_oracle::FramesMp4)> = runtime.block_on(async {
        let web_server = WebAppServer::new(&repo)?;
        let browser = BrowserHarness::new(&browser_env, width as i32, height as i32).await?;
        let page_url = if std::env::var("OC_ORACLE_HW_GL").as_deref() == Ok("1") {
            web_server.url("/test-oracle.html?nopreserve=1")
        } else {
            web_server.url("/test-oracle.html")
        };
        let page_url = match std::env::var("OC_ORACLE_PAGE_EXTRA") {
            Ok(extra) if !extra.is_empty() => {
                let sep = if page_url.contains('?') { '&' } else { '?' };
                format!("{page_url}{sep}{}", extra.split(',').map(str::trim).collect::<Vec<_>>().join("&"))
            }
            _ => page_url,
        };
        browser
            .navigate(&page_url)
            .await
            .context("navigate test-oracle.html")?;
        let mut rendered = Vec::with_capacity(segments.len());
        let mut result: Result<()> = Ok(());
        for (seg_start, seg_end) in &segments {
            match browser
                .render_frames_to_mp4(&envelope, *seg_start, *seg_end)
                .await
            {
                Ok(mp4) => rendered.push((*seg_start, *seg_end, mp4)),
                Err(err) => {
                    result = Err(err)
                        .with_context(|| format!("web render frames {seg_start}..={seg_end}"));
                    break;
                }
            }
        }
        for line in browser.browser_logs().await {
            eprintln!("browser-console {line}");
        }
        let _ = browser.shutdown().await;
        drop(web_server);
        result?;
        Ok::<Vec<(u32, u32, opencat_web_oracle::FramesMp4)>, anyhow::Error>(rendered)
    })?;

    for (seg_start, seg_end, mp4) in &rendered {
        if mp4.width != width || mp4.height != height {
            bail!(
                "web video size {}x{} != composition {width}x{height}",
                mp4.width,
                mp4.height
            );
        }
        let expected = seg_end - seg_start + 1;
        if mp4.frames_encoded != expected {
            bail!(
                "web video encoded {} frames, expected {expected} ({seg_start}..={seg_end})",
                mp4.frames_encoded
            );
        }
    }

    if let Some(parent) = cli.out.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }

    const COLOR_BSF_PC: &[&str] = &[
        "-bsf:v",
        "h264_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=1",
        "-color_range",
        "pc",
    ];
    const COLOR_BSF_TV: &[&str] = &[
        "-bsf:v",
        "h264_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0",
        "-color_range",
        "tv",
    ];
    let color_bsf = if std::env::var("OC_ORACLE_VUI_TV").as_deref() == Ok("1") {
        COLOR_BSF_TV
    } else {
        COLOR_BSF_PC
    };

    if rendered.len() == 1 {
        let (_, _, mp4) = &rendered[0];
        let seg_path = cli.out.with_extension("raw.mp4");
        fs::write(&seg_path, &mp4.mp4).with_context(|| format!("write {}", seg_path.display()))?;
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(&seg_path)
            .args(["-c", "copy"])
            .args(color_bsf)
            .arg(&cli.out)
            .status();
        let _ = fs::remove_file(&seg_path);
        match status {
            Ok(status) if status.success() => {}
            status => {
                eprintln!("warning: ffmpeg VUI tag failed ({status:?}); wrote untagged bitstream");
                fs::write(&cli.out, &mp4.mp4)
                    .with_context(|| format!("write {}", cli.out.display()))?;
            }
        }
        println!(
            "Done: {} ({} frames, {} bytes)",
            cli.out.display(),
            mp4.frames_encoded,
            mp4.mp4.len()
        );
        return Ok(());
    }

    let concat_dir = cli
        .out
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let mut list = String::new();
    let mut total_frames = 0u32;
    for (idx, (seg_start, seg_end, mp4)) in rendered.iter().enumerate() {
        let stem = cli.out.file_stem().unwrap_or_default().to_string_lossy();
        let raw_path = concat_dir.join(format!("{stem}.seg{idx:02}.raw.mp4"));
        let seg_path = concat_dir.join(format!("{stem}.seg{idx:02}.mp4"));
        fs::write(&raw_path, &mp4.mp4)
            .with_context(|| format!("write segment {}", raw_path.display()))?;
        let tagged = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(&raw_path)
            .args(["-c", "copy"])
            .args(color_bsf)
            .arg(&seg_path)
            .status()
            .context("spawn ffmpeg to tag web render segment VUI")?;
        if !tagged.success() {
            bail!("ffmpeg VUI tag failed for segment {idx}");
        }
        let _ = fs::remove_file(&raw_path);
        eprintln!(
            "  segment {idx}: frames {seg_start}..={seg_end} -> {} ({} bytes)",
            seg_path.display(),
            mp4.mp4.len()
        );
        list.push_str(&format!(
            "file '{}'\n",
            seg_path.file_name().unwrap_or_default().to_string_lossy()
        ));
        total_frames += mp4.frames_encoded;
    }
    let list_path = concat_dir.join(format!(
        "{}.concat.txt",
        cli.out.file_stem().unwrap_or_default().to_string_lossy()
    ));
    fs::write(&list_path, &list).with_context(|| format!("write {}", list_path.display()))?;
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list_path)
        .args(["-vf", "setpts=N/FRAME_RATE/TB", "-r"])
        .arg(fps.to_string())
        .args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
        ])
        .arg(&cli.out)
        .status()
        .context("spawn ffmpeg to concatenate web render segments")?;
    let _ = fs::remove_file(&list_path);
    for (idx, _) in rendered.iter().enumerate() {
        let seg_path = concat_dir.join(format!(
            "{}.seg{idx:02}.mp4",
            cli.out.file_stem().unwrap_or_default().to_string_lossy()
        ));
        let _ = fs::remove_file(&seg_path);
    }
    if !status.success() {
        bail!(
            "ffmpeg segment concatenation failed (exit {:?})",
            status.code()
        );
    }
    println!(
        "Done: {} ({} frames in {} segments)",
        cli.out.display(),
        total_frames,
        rendered.len()
    );
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::composition_meta;
    use serde_json::json;

    #[test]
    fn full_meta_maps_to_dimensions_fps_frames() {
        let extract =
            json!({ "meta": { "width": 1920, "height": 1080, "fps": 30, "duration": 10.0 } });
        assert_eq!(composition_meta(&extract).unwrap(), (1920, 1080, 30, 300));
    }

    #[test]
    fn fractional_duration_keeps_frame_count_rule() {
        let extract =
            json!({ "meta": { "width": 1280, "height": 720, "fps": 60, "duration": 0.1 } });
        assert_eq!(composition_meta(&extract).unwrap(), (1280, 720, 60, 6));
    }

    #[test]
    fn floors_match_the_parsed_composition_path() {
        let extract = json!({ "meta": { "width": 0, "height": -40, "fps": 0, "duration": 0.0 } });
        assert_eq!(composition_meta(&extract).unwrap(), (1, 1, 1, 1));
    }

    #[test]
    fn missing_or_non_numeric_meta_fails_loud() {
        assert!(composition_meta(&json!({})).is_err());
        let bad =
            json!({ "meta": { "width": "1920", "height": 1080, "fps": 30, "duration": 3.0 } });
        assert!(composition_meta(&bad).is_err());
    }
}
