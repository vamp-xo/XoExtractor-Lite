//! xoextractor-lite: turns Crossout's item pictures and interface images into PNG files, from the game's own files.

mod archive;
mod images;
mod model;
mod pictures;
mod render;
mod texture;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

pub type R<T> = Result<T, Box<dyn std::error::Error>>;

pub fn u32_at(d: &[u8], o: usize) -> R<u32> {
    Ok(u32::from_le_bytes(d.get(o..o + 4).ok_or("read past the end")?.try_into()?))
}

pub fn u64_at(d: &[u8], o: usize) -> R<u64> {
    Ok(u64::from_le_bytes(d.get(o..o + 8).ok_or("read past the end")?.try_into()?))
}

#[derive(Parser)]
#[command(version, about = "Turns Crossout's item pictures and interface images into PNG files. Only reads the game's files.")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Draw the item pictures of parts from their game models, the way the game draws them
    Pictures {
        #[arg(long)]
        game: PathBuf,
        /// tab-separated list with a header row: id, model (path without extension), and optionally editor_type
        /// and preview_emissive_intensity
        #[arg(long)]
        parts: PathBuf,
        /// folder to write <id>.png to
        #[arg(long)]
        out: PathBuf,
        /// picture size in pixels (the game's cards use 240)
        #[arg(long, default_value_t = 240, value_parser = clap::value_parser!(u32).range(16..=2048))]
        size: u32,
        /// light scale on the map's stored light; fitted to the game's own pictures
        #[arg(long, default_value_t = 6.5)]
        gain: f32,
        /// draw on the system's software renderer instead of the graphics card
        #[arg(long)]
        software: bool,
    },
    /// Write the game's portraits, banners, emblems, patches or icons as PNG, named after the game's sprites
    Images {
        #[arg(long)]
        game: PathBuf,
        #[arg(long, value_enum)]
        kind: images::Kind,
        /// folder to write <name>.png to
        #[arg(long)]
        out: PathBuf,
        /// only names containing this (case ignored)
        #[arg(long)]
        filter: Option<String>,
        /// icons only: the longer side in pixels (they are drawn from vector files)
        #[arg(long, default_value_t = 128, value_parser = clap::value_parser!(u32).range(8..=4096))]
        size: u32,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> R<()> {
    match cli.cmd {
        Cmd::Pictures { game, parts, out, size, gain, software } => pictures::run(&game, &parts, &out, size, gain, software)?,
        Cmd::Images { game, kind, out, filter, size } => images::run(&game, kind, &out, filter.as_deref(), size)?,
    }
    Ok(())
}
