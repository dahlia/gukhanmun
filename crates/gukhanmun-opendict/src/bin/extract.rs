// Gukhanmun: Bundled Open Korean Dictionary data for Gukhanmun.
// Copyright (C) 2026–2027  Hong Minhee
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

use std::fs;
use std::io;
use std::path::PathBuf;

use clap::Parser;
use gukhanmun_opendict::extract::{
    CategoryWriters, extract_complete_path_to_files, extract_path_to_files,
};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "gukhanmun-opendict-extract",
    about = "Extract canonical TSVs from Open Korean Dictionary JSON."
)]
struct Cli {
    #[arg(value_name = "INPUT")]
    input: PathBuf,

    #[arg(long, value_name = "PATH")]
    general_output: PathBuf,

    #[arg(long, value_name = "PATH")]
    north_korean_output: PathBuf,

    #[arg(long, value_name = "PATH")]
    dialect_output: PathBuf,

    #[arg(long, value_name = "PATH")]
    archaic_output: PathBuf,

    /// Compare all four outputs without creating or overwriting any files.
    #[arg(long)]
    check: bool,

    /// Audit source coverage decisions against a verified complete ZIP or shard directory.
    #[arg(long)]
    audit_coverage: bool,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(io::stderr)
        .init();

    let mut general = Vec::new();
    let mut north_korean = Vec::new();
    let mut dialect = Vec::new();
    let mut archaic = Vec::new();
    let writers = CategoryWriters {
        general: &mut general,
        north_korean: &mut north_korean,
        dialect: &mut dialect,
        archaic: &mut archaic,
    };
    let stats = if cli.audit_coverage {
        extract_complete_path_to_files(&cli.input, writers)?
    } else {
        extract_path_to_files(&cli.input, writers)?
    };
    let outputs = [
        (&cli.general_output, general),
        (&cli.north_korean_output, north_korean),
        (&cli.dialect_output, dialect),
        (&cli.archaic_output, archaic),
    ];
    if cli.check {
        let mut drift = false;
        for (path, expected) in &outputs {
            match fs::read(path) {
                Ok(actual) if actual == *expected => {}
                Ok(_) => {
                    tracing::error!(path = %path.display(), "extraction drift");
                    drift = true;
                }
                Err(error) => {
                    tracing::error!(path = %path.display(), %error, "cannot check output");
                    drift = true;
                }
            }
        }
        if drift {
            return Err("Open Korean Dictionary extraction differs from checked outputs".into());
        }
    } else {
        // Source and pin validation completes for every category before the
        // first output is opened for writing.
        for (path, bytes) in outputs {
            fs::write(path, bytes)?;
        }
    }
    tracing::info!(
        general_entries = stats.general.entries_written,
        north_korean_entries = stats.north_korean.entries_written,
        dialect_entries = stats.dialect.entries_written,
        archaic_entries = stats.archaic.entries_written,
        "extraction complete"
    );
    Ok(())
}
