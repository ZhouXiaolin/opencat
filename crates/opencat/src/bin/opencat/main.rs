mod render;
mod view;

use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "opencat",
    version,
    about = "Render or preview an OpenCat HTML/dist composition"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Render {
        input: PathBuf,
        output: Option<String>,
        frame: Option<u32>,
        #[arg(long, value_name = "DIR")]
        base_dir: Option<PathBuf>,
        #[arg(long, value_name = "SPEC")]
        frames: Option<String>,
        #[arg(long, value_name = "START:END", hide = true)]
        segment: Option<String>,
    },
    View {
        input: PathBuf,
        #[arg(long, value_name = "DIR")]
        base_dir: Option<PathBuf>,
        #[arg(long)]
        scale: Option<f32>,
    },
}

struct StderrLogger(log::Level);

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= self.0
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("[{}] {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

fn ensure_angle_dir() {
    if std::env::var_os("OC_ANGLE_DIR").is_some() {
        return;
    }
    let candidates = [
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/angle-mac"),
        std::path::Path::new("tools/angle-mac").to_path_buf(),
    ];
    for dir in candidates {
        if dir.join("libEGL.dylib").is_file() && let Some(s) = dir.to_str() {
            unsafe { std::env::set_var("OC_ANGLE_DIR", s) };
            return;
        }
    }
}

fn init_logger() {
    let filter = std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".to_string()).to_lowercase();
    let level = if filter.contains("trace") {
        log::Level::Trace
    } else if filter.contains("debug") {
        log::Level::Debug
    } else if filter.contains("info") {
        log::Level::Info
    } else if filter == "off" {
        return;
    } else {
        log::Level::Warn
    };
    let logger: &'static StderrLogger = Box::leak(Box::new(StderrLogger(level)));
    let _ = log::set_logger(logger);
    log::set_max_level(level.to_level_filter());
}

fn main() -> anyhow::Result<()> {
    ensure_angle_dir();
    init_logger();
    let args = default_render_subcommand(std::env::args_os().collect());
    let cli = Cli::parse_from(args);
    match cli.command {
        Command::Render {
            input,
            output,
            frame,
            base_dir,
            frames,
            segment,
        } => render::render(input, output, frame, base_dir, frames, segment),
        Command::View {
            input,
            base_dir,
            scale,
        } => view::view(input, base_dir, scale),
    }
}

fn default_render_subcommand(mut args: Vec<OsString>) -> Vec<OsString> {
    let inject = !matches!(
        args.get(1).and_then(|s| s.to_str()),
        Some("render") | Some("view") | Some("help") | Some("-h") | Some("--help") | Some("-V")
            | Some("--version")
    );
    if inject {
        args.insert(1, OsString::from("render"));
    }
    args
}
