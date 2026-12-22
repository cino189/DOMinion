use anyhow::Result;
use clap::Parser;
use dom_fighter_capture::{CaptureArgs, run_capture};

#[derive(Debug, Parser)]
#[command(
    name = "dom-fighter-capture",
    about = "Capture any web page or authenticated SPA tab into a DOM Fighter stage bundle"
)]
struct Cli {
    #[command(flatten)]
    capture: CaptureArgs,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    run_capture(&cli.capture)?;
    Ok(())
}
