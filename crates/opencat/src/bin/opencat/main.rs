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

fn main() -> anyhow::Result<()> {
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
    let inject = match args.get(1).and_then(|s| s.to_str()) {
        Some("render") | Some("view") | Some("help") | Some("-h") | Some("--help") | Some("-V")
        | Some("--version") => false,
        _ => true,
    };
    if inject {
        args.insert(1, OsString::from("render"));
    }
    args
}
