// Gukhanmun: Bundled Standard Korean Language Dictionary for Gukhanmun.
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

use std::collections::BTreeMap;
use std::env;
use std::path::PathBuf;

use anyhow::Result;
use gukhanmun_mkdict::{
    BuildOptions, DictionaryFormat, MergePolicy, build_dictionary_with_all_evidence,
};

fn main() -> Result<()> {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let input = manifest_dir.join("data").join("stdict.tsv");
    let aliases = manifest_dir.join("data").join("aliases.tsv");
    let relations = manifest_dir.join("data").join("relations.tsv");
    let rules = manifest_dir.join("data").join("rules.tsv");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("out dir")).join("stdict.gukfst");

    println!("cargo:rerun-if-changed={}", input.display());
    println!("cargo:rerun-if-changed={}", aliases.display());
    println!("cargo:rerun-if-changed={}", relations.display());
    println!("cargo:rerun-if-changed={}", rules.display());
    let evidence_path = manifest_dir.join("data/source-evidence.json");
    println!("cargo:rerun-if-changed={}", evidence_path.display());
    let evidence = serde_json::from_slice(&std::fs::read(evidence_path)?)?;
    let phrase_path = manifest_dir.join("data/phrase-evidence.json");
    println!("cargo:rerun-if-changed={}", phrase_path.display());
    let phrases = serde_json::from_slice(&std::fs::read(phrase_path)?)?;
    let metadata = manifest_dir.join("data/metadata.json");
    println!("cargo:rerun-if-changed={}", metadata.display());
    let provenance: BTreeMap<String, String> = serde_json::from_slice(&std::fs::read(metadata)?)?;
    build_dictionary_with_all_evidence(
        &[input, aliases],
        output,
        &BuildOptions {
            format: DictionaryFormat::Fst,
            merge: MergePolicy::Error,
            validate: true,
            max_key_bytes: gukhanmun_mkdict::DEFAULT_MAX_KEY_BYTES,
            metadata: provenance,
            rules: vec![rules],
            allow_unmatched_rules: false,
            relations: vec![relations],
        },
        Some(&evidence),
        Some(&phrases),
    )?;

    Ok(())
}
