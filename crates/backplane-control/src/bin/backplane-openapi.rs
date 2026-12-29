//! CLI binary that exports the deterministic Backplane OpenAPI 3.1 JSON specification.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;

#[derive(Debug, Parser)]
#[command(
    name = "backplane-openapi",
    about = "Export the Backplane control-plane OpenAPI 3.1 JSON document"
)]
struct Args {
    /// Destination path for the exported OpenAPI JSON file.
    #[arg(long, default_value = "openapi.json")]
    out: PathBuf,
}

fn main() -> ExitCode {
    let args = Args::parse();

    if let Err(err) = export_openapi(&args.out) {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn export_openapi(out: &Path) -> Result<(), String> {
    let json = backplane_control::openapi::build_openapi_json()
        .map_err(|err| format!("failed to build OpenAPI JSON: {err}"))?;

    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "failed to create output directory {}: {err}",
                parent.display()
            )
        })?;
    }

    fs::write(out, json).map_err(|err| format!("failed to write {}: {err}", out.display()))
}
