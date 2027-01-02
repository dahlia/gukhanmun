// Gukhanmun: Builds Gukhanmun dictionary backend files from canonical TSV input.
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

//! Dictionary builder support for `gukhanmun-mkdict`.
//!
//! The crate owns parsers for normalized dictionary inputs and writers for the
//! first on-disk FST and CDB dictionary formats. Runtime lookup is handled by
//! backend crates.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::error::Error as StdError;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use ciborium::ser::into_writer;
use fst::MapBuilder;
use gukhanmun_cdb::CdbDictionary;
use gukhanmun_fst::FstDictionary;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use gukhanmun_core::{
    AliasKind, AliasTarget, CandidateRecord, DictionaryEvidence, MatchMark, PhraseEvidence,
    ReadingCandidate, ReadingCandidates, select_default_reading,
};

const MAGIC: &[u8; 8] = b"GUKHMFST";
const FIXED_HEADER_LEN: usize = 64;
const VALUE_MARK_SHIFT: u64 = 16;
const VALUE_OFFSET_SHIFT: u64 = 24;
const VALUE_MAX_OFFSET: u64 = (1u64 << 40) - 1;
const RESERVED_METADATA_KEYS: &[&str] = &[
    "entry_count",
    "version",
    "max_word_chars",
    "max_key_bytes",
    "prefix_count",
    "aliases",
    "candidate_evidence",
    "phrase_evidence",
];
const CDB_META_KEY: &[u8] = b"__gukhanmun_meta__";

/// Error returned while parsing inputs or building dictionary files.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The input violated the builder contract.
    #[error("{0}")]
    Message(String),

    /// An underlying operation failed with extra builder context.
    #[error("{context}: {source}")]
    Source {
        /// Builder context for the failing operation.
        context: String,
        /// Underlying source error.
        #[source]
        source: Box<dyn StdError + Send + Sync + 'static>,
    },

    /// FST backend validation or decoding failed.
    #[error(transparent)]
    Fst(#[from] gukhanmun_fst::Error),

    /// CDB backend validation or decoding failed.
    #[error(transparent)]
    Cdb(#[from] gukhanmun_cdb::Error),
}

impl Error {
    fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    fn source(context: impl Into<String>, source: impl StdError + Send + Sync + 'static) -> Self {
        Self::Source {
            context: context.into(),
            source: Box::new(source),
        }
    }
}

/// Result type returned by dictionary builder APIs.
pub type Result<T> = std::result::Result<T, Error>;

trait ResultContext<T> {
    fn context(self, context: impl Into<String>) -> Result<T>;

    fn with_context(self, context: impl FnOnce() -> String) -> Result<T>;
}

impl<T, E> ResultContext<T> for std::result::Result<T, E>
where
    E: StdError + Send + Sync + 'static,
{
    fn context(self, context: impl Into<String>) -> Result<T> {
        self.map_err(|source| Error::source(context, source))
    }

    fn with_context(self, context: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|source| Error::source(context(), source))
    }
}

trait OptionContext<T> {
    fn context(self, context: impl Into<String>) -> Result<T>;
}

impl<T> OptionContext<T> for Option<T> {
    fn context(self, context: impl Into<String>) -> Result<T> {
        self.ok_or_else(|| Error::message(context.into()))
    }
}

macro_rules! bail {
    ($($arg:tt)*) => {
        return Err(Error::message(format!($($arg)*)))
    };
}

macro_rules! ensure {
    ($condition:expr, $($arg:tt)*) => {
        if !$condition {
            bail!($($arg)*);
        }
    };
}

/// The maximum accepted UTF-8 key length when the CLI option is omitted.
pub const DEFAULT_MAX_KEY_BYTES: usize = 1024;

/// The supported output backend format for this implementation step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DictionaryFormat {
    /// Build the FST dictionary file format.
    Fst,

    /// Build the CDB-trie dictionary file format.
    Cdb,
}

/// Conflict policy used when the same hanja key appears more than once.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MergePolicy {
    /// Treat duplicate keys as an error.
    Error,

    /// Keep the first entry and ignore later duplicates.
    FirstWins,

    /// Replace earlier entries with the last duplicate.
    LastWins,
}

/// Dictionary-provided rendering constraints encoded in built files.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct EntryMark {
    /// Whether output should keep the original hanja visible.
    pub require_hanja: bool,

    /// Whether output should include a hangul gloss when hanja remains primary.
    pub require_hangul: bool,
}

/// One normalized dictionary entry after parsing and merge handling.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DictionaryEntry {
    hanja: String,
    reading: String,
    mark: EntryMark,
    suffix_reading: Option<String>,
    preference: Option<u32>,
    canonical: Option<String>,
    alias_kind: Option<AliasKind>,
}

impl DictionaryEntry {
    /// Creates a dictionary entry from a hanja key, hangul reading, and mark.
    pub fn new(hanja: impl Into<String>, reading: impl Into<String>, mark: EntryMark) -> Self {
        Self {
            hanja: hanja.into(),
            reading: reading.into(),
            mark,
            suffix_reading: None,
            preference: None,
            canonical: None,
            alias_kind: None,
        }
    }

    /// Returns the hanja key.
    pub fn hanja(&self) -> &str {
        &self.hanja
    }

    /// Returns the hangul reading.
    pub fn reading(&self) -> &str {
        &self.reading
    }

    /// Returns dictionary-provided rendering constraints.
    pub fn mark(&self) -> EntryMark {
        self.mark
    }

    /// Replaces the dictionary-provided rendering constraints in place.
    pub fn set_mark(&mut self, mark: EntryMark) {
        self.mark = mark;
    }
}

/// Selector kind used by a rules-file row.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum RuleKind {
    /// Match a single dictionary entry whose hanja key equals `pattern`.
    Entry,

    /// Match every dictionary entry whose hanja key contains the hanja
    /// substring in `pattern`.
    Contains,

    /// Match every dictionary entry whose hangul reading equals `pattern`.
    Reading,
}

impl RuleKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "entry" => Some(Self::Entry),
            "contains" => Some(Self::Contains),
            "reading" => Some(Self::Reading),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Entry => "entry",
            Self::Contains => "contains",
            Self::Reading => "reading",
        }
    }
}

/// One row from a rules file: a selector that picks dictionary entries and the
/// mark bits to OR into their [`EntryMark`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    kind: RuleKind,
    pattern: String,
    mark: EntryMark,
    reason: String,
    location: String,
}

impl Rule {
    /// Creates a rule for programmatic callers.
    ///
    /// This constructor is unchecked: the pattern, mark bits, and reason are
    /// stored verbatim.  All semantic validation—non-empty pattern, at least
    /// one mark bit set, and `contains` patterns that are hanja-only—runs in
    /// [`apply_rules`], so even programmatically constructed rules surface the
    /// same errors as rules parsed from a TSV file.
    pub fn new(
        kind: RuleKind,
        pattern: impl Into<String>,
        mark: EntryMark,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            pattern: pattern.into(),
            mark,
            reason: reason.into(),
            location: "<programmatic>".to_owned(),
        }
    }

    /// Returns the selector kind.
    pub fn kind(&self) -> RuleKind {
        self.kind
    }

    /// Returns the selector pattern.
    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// Returns the mark bits the rule contributes.
    pub fn mark(&self) -> EntryMark {
        self.mark
    }

    /// Returns the human-readable reason this rule exists.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Returns the source location used for error reporting.
    pub fn location(&self) -> &str {
        &self.location
    }
}

/// Parses a rules TSV file.
///
/// The expected header is `kind`, `pattern`, `require_hanja`,
/// `require_hangul`, `reason` in any column order.  Unknown columns are
/// ignored with a warning printed to stderr, mirroring how dictionary inputs
/// are parsed.  Duplicate `(kind, pattern)` pairs are rejected.
pub fn parse_rules_file(path: &Path) -> Result<Vec<Rule>> {
    let file =
        fs::File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    parse_rules_reader(BufReader::new(file), path)
}

fn parse_rules_reader(reader: impl BufRead, path: &Path) -> Result<Vec<Rule>> {
    let mut lines = reader.lines();
    let header = loop {
        let Some(line) = lines.next() else {
            bail!("{} is empty", path.display());
        };
        let line = line.with_context(|| format!("failed to read {}", path.display()))?;
        if !line.is_empty() {
            break line;
        }
    };
    let columns = parse_rules_header(&header)?;
    let mut rules = Vec::new();
    let mut seen = BTreeSet::<(RuleKind, String)>::new();

    for (index, line) in lines.enumerate() {
        let line_number = index + 2;
        let line = line.with_context(|| format!("failed to read {}", path.display()))?;
        if line.is_empty() {
            continue;
        }
        let location = format!("{}:{line_number}", path.display());
        let rule = parse_rule_row(&line, &columns, &location)?;
        if !seen.insert((rule.kind, rule.pattern.clone())) {
            bail!(
                "{}: duplicate rule for kind `{}` and pattern `{}`",
                location,
                rule.kind.as_str(),
                rule.pattern,
            );
        }
        rules.push(rule);
    }

    Ok(rules)
}

#[derive(Clone, Debug)]
struct RulesHeaderColumns {
    kind: usize,
    pattern: usize,
    require_hanja: usize,
    require_hangul: usize,
    reason: usize,
    column_count: usize,
}

fn parse_rules_header(header: &str) -> Result<RulesHeaderColumns> {
    let columns = header.split('\t').collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    let mut kind = None;
    let mut pattern = None;
    let mut require_hanja = None;
    let mut require_hangul = None;
    let mut reason = None;

    for (index, column) in columns.iter().enumerate() {
        ensure!(
            !column.is_empty(),
            "rules TSV header contains an empty column name"
        );
        ensure!(
            seen.insert(*column),
            "rules TSV header contains duplicate `{column}` column"
        );
        match *column {
            "kind" => kind = Some(index),
            "pattern" => pattern = Some(index),
            "require_hanja" => require_hanja = Some(index),
            "require_hangul" => require_hangul = Some(index),
            "reason" => reason = Some(index),
            extra => tracing::warn!(column = extra, "ignoring unsupported rules TSV column"),
        }
    }

    Ok(RulesHeaderColumns {
        kind: kind.ok_or_else(|| Error::message("rules TSV missing required `kind` column"))?,
        pattern: pattern
            .ok_or_else(|| Error::message("rules TSV missing required `pattern` column"))?,
        require_hanja: require_hanja
            .ok_or_else(|| Error::message("rules TSV missing required `require_hanja` column"))?,
        require_hangul: require_hangul
            .ok_or_else(|| Error::message("rules TSV missing required `require_hangul` column"))?,
        reason: reason
            .ok_or_else(|| Error::message("rules TSV missing required `reason` column"))?,
        column_count: columns.len(),
    })
}

fn parse_rule_row(line: &str, columns: &RulesHeaderColumns, location: &str) -> Result<Rule> {
    let fields = line.split('\t').collect::<Vec<_>>();
    ensure!(
        fields.len() >= columns.column_count,
        "{location}: expected {} TSV fields, got {}",
        columns.column_count,
        fields.len()
    );

    let kind_field = fields[columns.kind];
    let kind = RuleKind::parse(kind_field).ok_or_else(|| {
        Error::message(format!(
            "{location}: unknown rule kind `{kind_field}`; expected `entry`, `contains`, or `reading`"
        ))
    })?;
    let pattern = fields[columns.pattern];
    ensure!(
        !pattern.is_empty(),
        "{location}: `pattern` must not be empty"
    );
    let require_hanja = parse_required_bool(fields[columns.require_hanja], location)?;
    let require_hangul = parse_required_bool(fields[columns.require_hangul], location)?;
    ensure!(
        require_hanja || require_hangul,
        "{location}: rule must set at least one of `require_hanja` or `require_hangul`"
    );
    let reason = fields[columns.reason].trim();
    ensure!(
        !reason.is_empty(),
        "{location}: `reason` must not be empty so future maintainers can audit the rule"
    );

    Ok(Rule {
        kind,
        pattern: pattern.to_owned(),
        mark: EntryMark {
            require_hanja,
            require_hangul,
        },
        reason: reason.to_owned(),
        location: location.to_owned(),
    })
}

fn parse_required_bool(value: &str, location: &str) -> Result<bool> {
    match value {
        "true" | "1" => Ok(true),
        "false" | "0" | "" => Ok(false),
        other => bail!("{location}: invalid boolean value `{other}`"),
    }
}

/// Applies parsed rules to dictionary entries by OR-merging their mark bits.
///
/// When `allow_unmatched` is false, all rules that matched no entry are
/// collected and reported as a single error so editors can fix them in one
/// pass.  When true, unmatched rules are silently ignored (useful for partial
/// dictionaries shared across builds).
pub fn apply_rules(
    entries: &mut [DictionaryEntry],
    rules: &[Rule],
    allow_unmatched: bool,
) -> Result<()> {
    if rules.is_empty() {
        return Ok(());
    }

    tracing::info!(
        rule_count = rules.len(),
        entry_count = entries.len(),
        "applying dictionary rules"
    );

    for rule in rules {
        ensure!(
            !rule.pattern.is_empty(),
            "{}: rule pattern must not be empty",
            rule.location,
        );
        ensure!(
            rule.mark.require_hanja || rule.mark.require_hangul,
            "{}: rule must set at least one of `require_hanja` or `require_hangul`",
            rule.location,
        );
        if matches!(rule.kind, RuleKind::Contains) {
            ensure!(
                rule.pattern.chars().all(gukhanmun_core::is_hanja),
                "{}: `contains` rule pattern `{}` must consist only of hanja characters; \
                 dictionary keys can be mixed-script so a pattern with hangul or other \
                 scripts would silently match unrelated entries",
                rule.location,
                rule.pattern,
            );
        }
    }
    let mut matched = vec![false; rules.len()];

    for entry in entries.iter_mut() {
        let hanja = entry.hanja().to_owned();
        let reading = entry.reading().to_owned();
        for (i, rule) in rules.iter().enumerate() {
            let hit = match rule.kind {
                RuleKind::Entry => hanja == rule.pattern,
                RuleKind::Contains => hanja.contains(rule.pattern.as_str()),
                RuleKind::Reading => reading == rule.pattern,
            };
            if hit {
                matched[i] = true;
                let mut mark = entry.mark();
                mark.require_hanja |= rule.mark.require_hanja;
                mark.require_hangul |= rule.mark.require_hangul;
                entry.set_mark(mark);
            }
        }
    }

    if !allow_unmatched {
        let mut unmatched = rules
            .iter()
            .zip(matched.iter())
            .filter(|(_, hit)| !**hit)
            .map(|(rule, _)| {
                format!(
                    "{}: rule `{}={}` matched no entries",
                    rule.location,
                    rule.kind.as_str(),
                    rule.pattern,
                )
            })
            .collect::<Vec<_>>();
        if !unmatched.is_empty() {
            tracing::error!(
                unmatched_count = unmatched.len(),
                "rules matched no entries"
            );
            unmatched.sort();
            bail!(
                "{} unmatched rule(s):\n  {}",
                unmatched.len(),
                unmatched.join("\n  ")
            );
        }
    }

    Ok(())
}

/// Options controlling dictionary file construction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildOptions {
    /// Output backend format.
    pub format: DictionaryFormat,

    /// Duplicate-key merge policy.
    pub merge: MergePolicy,

    /// Whether to reopen and validate the generated output.
    pub validate: bool,

    /// Maximum accepted UTF-8 byte length for dictionary keys.
    pub max_key_bytes: usize,

    /// User-supplied metadata values embedded in the output file.
    pub metadata: BTreeMap<String, String>,

    /// Paths to rules TSV files whose entries OR-merge marks into the
    /// dictionary entries before serialization.
    pub rules: Vec<PathBuf>,

    /// Allow rules that match no entries to pass instead of erroring.
    pub allow_unmatched_rules: bool,

    /// Paths to relation TSV files that attach alias identity to existing
    /// entries without duplicating their keys.
    pub relations: Vec<PathBuf>,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            format: DictionaryFormat::Fst,
            merge: MergePolicy::Error,
            validate: false,
            max_key_bytes: DEFAULT_MAX_KEY_BYTES,
            metadata: BTreeMap::new(),
            rules: Vec::new(),
            allow_unmatched_rules: false,
            relations: Vec::new(),
        }
    }
}

/// Builds a dictionary file from normalized TSV, CSV, or JSONL inputs.
pub fn build_dictionary(
    input_paths: &[PathBuf],
    output_path: impl AsRef<Path>,
    options: &BuildOptions,
) -> Result<()> {
    build_dictionary_internal(input_paths, output_path.as_ref(), options, None, None)
}

/// Builds a dictionary carrying critical, candidate-linked source evidence.
///
/// Evidence is validated against the final candidates after rules, aliases and
/// input merging. The output uses container version 4 so older readers reject
/// evidence they cannot interpret. Canonical reading payloads remain unchanged.
/// Use [`build_dictionary`] when no source evidence is available.
pub fn build_dictionary_with_evidence(
    input_paths: &[PathBuf],
    output_path: impl AsRef<Path>,
    options: &BuildOptions,
    evidence: &DictionaryEvidence,
) -> Result<()> {
    build_dictionary_internal(
        input_paths,
        output_path.as_ref(),
        options,
        Some(evidence),
        None,
    )
}

/// Builds a dictionary with independently optional candidate and phrase evidence.
///
/// Both collections are checked against the final normalized candidates before
/// any output is written. Either collection requires a version 4 container;
/// older readers reject unsupported critical phrase metadata.
pub fn build_dictionary_with_all_evidence(
    input_paths: &[PathBuf],
    output_path: impl AsRef<Path>,
    options: &BuildOptions,
    evidence: Option<&DictionaryEvidence>,
    phrase_evidence: Option<&PhraseEvidence>,
) -> Result<()> {
    build_dictionary_internal(
        input_paths,
        output_path.as_ref(),
        options,
        evidence,
        phrase_evidence,
    )
}

fn build_dictionary_internal(
    input_paths: &[PathBuf],
    output_path: &Path,
    options: &BuildOptions,
    evidence: Option<&DictionaryEvidence>,
    phrase_evidence: Option<&PhraseEvidence>,
) -> Result<()> {
    ensure!(
        !input_paths.is_empty(),
        "at least one input file is required"
    );
    tracing::info!(
        input_count = input_paths.len(),
        output = %output_path.display(),
        ?options.format,
        "building dictionary"
    );
    let mut entries = read_and_merge_inputs(input_paths, options)?;
    if !options.rules.is_empty() {
        let mut rules = Vec::new();
        let mut seen = BTreeSet::<(RuleKind, String)>::new();
        for path in &options.rules {
            for rule in parse_rules_file(path)? {
                if !seen.insert((rule.kind, rule.pattern.clone())) {
                    bail!(
                        "{}: duplicate rule for kind `{}` and pattern `{}`",
                        rule.location,
                        rule.kind.as_str(),
                        rule.pattern,
                    );
                }
                rules.push(rule);
            }
        }
        apply_rules(&mut entries, &rules, options.allow_unmatched_rules)?;
    }
    if !options.relations.is_empty() {
        apply_relations(&mut entries, &options.relations)?;
    }
    let mut metadata = build_metadata(&options.metadata, &entries)?;
    if let Some(evidence) = evidence {
        evidence
            .validate_records(
                candidate_groups(&entries)?
                    .into_iter()
                    .map(|(hanja, candidates)| CandidateRecord { hanja, candidates }),
            )
            .context("source evidence does not match final dictionary candidates")?;
        metadata.insert("version".into(), "4".into());
    }
    if let Some(phrase_evidence) = phrase_evidence {
        phrase_evidence
            .validate_records(
                candidate_groups(&entries)?
                    .into_iter()
                    .map(|(hanja, candidates)| CandidateRecord { hanja, candidates }),
            )
            .context("phrase evidence does not match final dictionary candidates")?;
        metadata.insert("version".into(), "4".into());
    }
    match options.format {
        DictionaryFormat::Fst => {
            let bytes = build_fst_bytes(&entries, &metadata, evidence, phrase_evidence)?;
            fs::write(output_path, &bytes)
                .with_context(|| format!("failed to write {}", output_path.display()))?;

            if options.validate {
                let dictionary = FstDictionary::open(output_path)
                    .with_context(|| format!("failed to validate {}", output_path.display()))?;
                validate_fst_round_trip(&entries, &dictionary)?;
            }
        }
        DictionaryFormat::Cdb => {
            reject_reserved_cdb_keys(&entries)?;
            build_cdb_file(&entries, &metadata, output_path, evidence, phrase_evidence)?;

            if options.validate {
                let dictionary = CdbDictionary::open(output_path)
                    .with_context(|| format!("failed to validate {}", output_path.display()))?;
                validate_cdb_round_trip(&entries, &dictionary)?;
            }
        }
    }

    tracing::info!(entry_count = entries.len(), "dictionary build complete");
    Ok(())
}

fn read_and_merge_inputs(
    input_paths: &[PathBuf],
    options: &BuildOptions,
) -> Result<Vec<DictionaryEntry>> {
    let mut merged = BTreeMap::<String, Vec<DictionaryEntry>>::new();
    for path in input_paths {
        let file =
            fs::File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
        let mut local = BTreeMap::<String, Vec<DictionaryEntry>>::new();
        for entry in parse_input(BufReader::new(file), path, options.max_key_bytes)? {
            if let Some(previous) = local.get_mut(entry.hanja()) {
                ensure!(
                    previous[0].preference.is_some() == entry.preference.is_some(),
                    "{}: mixed candidate and legacy rows for `{}`",
                    path.display(),
                    entry.hanja()
                );
                if entry.preference.is_some() {
                    previous.push(entry);
                } else {
                    match options.merge {
                        MergePolicy::Error => bail!("duplicate entry for `{}`", entry.hanja()),
                        MergePolicy::FirstWins => {}
                        MergePolicy::LastWins => *previous = vec![entry],
                    }
                }
            } else {
                local.insert(entry.hanja.clone(), vec![entry]);
            }
        }
        for (key, entries) in local {
            match (options.merge, merged.contains_key(&key)) {
                (MergePolicy::Error, true) => bail!("duplicate entry for `{key}`"),
                (MergePolicy::FirstWins, true) => {}
                _ => {
                    merged.insert(key, entries);
                }
            }
        }
    }
    Ok(merged.into_values().flatten().collect())
}

fn candidate_groups(entries: &[DictionaryEntry]) -> Result<BTreeMap<String, ReadingCandidates>> {
    let mut groups = BTreeMap::<String, Vec<ReadingCandidate>>::new();
    for entry in entries {
        groups
            .entry(entry.hanja.clone())
            .or_default()
            .push(ReadingCandidate {
                reading: entry.reading.clone(),
                suffix_reading: entry.suffix_reading.clone(),
                mark: MatchMark {
                    require_hanja: entry.mark.require_hanja,
                    require_hangul: entry.mark.require_hangul,
                },
                preference: entry.preference.unwrap_or(0),
                alias: match (&entry.canonical, entry.alias_kind) {
                    (Some(canonical), Some(kind)) => Some(AliasTarget {
                        canonical: canonical.clone(),
                        kind,
                    }),
                    (None, None) => None,
                    _ => bail!(
                        "`{}` must set both `canonical` and `alias_kind`",
                        entry.hanja
                    ),
                },
            });
    }
    groups
        .into_iter()
        .map(|(key, candidates)| {
            let candidates = ReadingCandidates::new(candidates)
                .with_context(|| format!("invalid candidates for `{key}`"))?;
            Ok((key, candidates))
        })
        .collect()
}

fn encoded_candidates(candidates: &ReadingCandidates) -> Result<(u8, Vec<u8>)> {
    if candidates.is_scalar() {
        let selected = select_default_reading(candidates);
        u16::try_from(selected.reading.len()).context("reading is too long")?;
        Ok((
            u8::from(selected.mark.require_hanja) | (u8::from(selected.mark.require_hangul) << 1),
            selected.reading.as_bytes().to_vec(),
        ))
    } else {
        Ok((
            0x80,
            candidates
                .encode_payload()
                .context("cannot encode candidates")?,
        ))
    }
}

fn reject_reserved_cdb_keys(entries: &[DictionaryEntry]) -> Result<()> {
    for entry in entries {
        ensure!(
            entry.hanja().as_bytes() != CDB_META_KEY,
            "`{}` is reserved for CDB metadata",
            entry.hanja()
        );
    }
    Ok(())
}

fn parse_input(
    reader: impl BufRead,
    path: &Path,
    max_key_bytes: usize,
) -> Result<Vec<DictionaryEntry>> {
    let format = match path.extension().and_then(|ext| ext.to_str()) {
        Some("csv") => "csv",
        Some("jsonl") => "jsonl",
        _ => "tsv",
    };
    tracing::debug!(path = %path.display(), format, "detected dictionary input format");
    match format {
        "csv" => parse_csv(reader, path, max_key_bytes),
        "jsonl" => parse_jsonl(reader, path, max_key_bytes),
        _ => parse_tsv(reader, path, max_key_bytes),
    }
}

fn parse_tsv(
    reader: impl BufRead,
    path: &Path,
    max_key_bytes: usize,
) -> Result<Vec<DictionaryEntry>> {
    let mut lines = reader.lines();
    let header = loop {
        let Some(line) = lines.next() else {
            bail!("{} is empty", path.display());
        };
        let line = line.with_context(|| format!("failed to read {}", path.display()))?;
        if !line.is_empty() {
            break line;
        }
    };
    let columns = parse_header(&header)?;
    let mut entries = Vec::new();

    for (index, line) in lines.enumerate() {
        let line_number = index + 2;
        let line = line.with_context(|| format!("failed to read {}", path.display()))?;
        if line.is_empty() {
            continue;
        }
        entries.push(parse_row(
            &line,
            &columns,
            max_key_bytes,
            &format!("{}:{line_number}", path.display()),
        )?);
    }

    Ok(entries)
}

fn parse_csv(
    reader: impl BufRead,
    path: &Path,
    max_key_bytes: usize,
) -> Result<Vec<DictionaryEntry>> {
    let mut reader = csv::Reader::from_reader(reader);
    let header = reader
        .headers()
        .with_context(|| format!("failed to read CSV header from {}", path.display()))?
        .iter()
        .collect::<Vec<_>>()
        .join("\t");
    let columns = parse_header_with_format(&header, "CSV")?;
    let mut entries = Vec::new();

    for (index, record) in reader.records().enumerate() {
        let location = format!("{}:{}", path.display(), index + 2);
        let record = record.with_context(|| format!("failed to read CSV record at {location}"))?;
        let fields = record.iter().collect::<Vec<_>>();
        entries.push(parse_fields(&fields, &columns, max_key_bytes, &location)?);
    }

    Ok(entries)
}

fn parse_jsonl(
    reader: impl BufRead,
    path: &Path,
    max_key_bytes: usize,
) -> Result<Vec<DictionaryEntry>> {
    let mut entries = Vec::new();
    for (index, line) in reader.lines().enumerate() {
        let line_number = index + 1;
        let line = line.with_context(|| format!("failed to read {}", path.display()))?;
        if line.trim().is_empty() {
            continue;
        }
        let record: JsonLineEntry = serde_json::from_str(&line).with_context(|| {
            format!(
                "failed to parse JSONL record at {}:{line_number}",
                path.display()
            )
        })?;
        let mut entry = normalize_entry(
            &record.hanja,
            &record.hangul,
            EntryMark {
                require_hanja: record.require_hanja,
                require_hangul: record.require_hangul,
            },
            max_key_bytes,
            &format!("{}:{line_number}", path.display()),
        )?;
        ensure!(
            !record.suffix_reading.as_ref().is_some_and(String::is_empty),
            "empty suffix reading at {}:{line_number}",
            path.display()
        );
        for (field, value) in [
            ("hanja", Some(record.hanja.as_str())),
            ("hangul", Some(record.hangul.as_str())),
            ("suffix_reading", record.suffix_reading.as_deref()),
            ("canonical", record.canonical.as_deref()),
        ] {
            if let Some(value) = value {
                ensure!(
                    !value.contains(['\t', '\n', '\r']),
                    "{}:{line_number}: `{field}` must not contain tabs or line breaks",
                    path.display()
                );
            }
        }
        entry.suffix_reading = record.suffix_reading;
        entry.preference = record.preference;
        entry.canonical = record.canonical.filter(|value| !value.is_empty());
        entry.alias_kind = record
            .alias_kind
            .filter(|value| !value.is_empty())
            .map(|value| parse_alias_kind(&value, &format!("{}:{line_number}", path.display())))
            .transpose()?;
        ensure!(
            entry.canonical.is_some() == entry.alias_kind.is_some(),
            "{}:{line_number}: `canonical` and `aliasKind` must be set together",
            path.display()
        );
        entries.push(entry);
    }
    Ok(entries)
}

#[derive(Clone, Debug)]
struct HeaderColumns {
    hanja: usize,
    hangul: usize,
    require_hanja: Option<usize>,
    require_hangul: Option<usize>,
    preference: Option<usize>,
    suffix_reading: Option<usize>,
    canonical: Option<usize>,
    alias_kind: Option<usize>,
    column_count: usize,
}

fn parse_header(header: &str) -> Result<HeaderColumns> {
    parse_header_with_format(header, "TSV")
}

fn parse_header_with_format(header: &str, format_name: &str) -> Result<HeaderColumns> {
    let columns = header.split('\t').collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    let mut hanja = None;
    let mut hangul = None;
    let mut require_hanja = None;
    let mut require_hangul = None;
    let mut preference = None;
    let mut suffix_reading = None;
    let mut canonical = None;
    let mut alias_kind = None;

    for (index, column) in columns.iter().enumerate() {
        ensure!(
            !column.is_empty(),
            "{format_name} header contains an empty column name"
        );
        ensure!(
            seen.insert(*column),
            "{format_name} header contains duplicate `{column}` column"
        );
        match *column {
            "hanja" => hanja = Some(index),
            "hangul" => hangul = Some(index),
            "require_hanja" => require_hanja = Some(index),
            "require_hangul" => require_hangul = Some(index),
            "preference" => preference = Some(index),
            "suffix_reading" => suffix_reading = Some(index),
            "canonical" => canonical = Some(index),
            "alias_kind" => alias_kind = Some(index),
            "source_ids" => {}
            extra => {
                tracing::warn!(
                    column = extra,
                    format = format_name,
                    "ignoring unsupported input column"
                );
            }
        }
    }

    Ok(HeaderColumns {
        hanja: hanja.ok_or_else(|| Error::message("missing required `hanja` column"))?,
        hangul: hangul.ok_or_else(|| Error::message("missing required `hangul` column"))?,
        require_hanja,
        require_hangul,
        preference,
        suffix_reading,
        canonical,
        alias_kind,
        column_count: columns.len(),
    })
}

fn parse_row(
    line: &str,
    columns: &HeaderColumns,
    max_key_bytes: usize,
    location: &str,
) -> Result<DictionaryEntry> {
    let fields = line.split('\t').collect::<Vec<_>>();
    parse_fields(&fields, columns, max_key_bytes, location)
}

fn parse_fields(
    fields: &[&str],
    columns: &HeaderColumns,
    max_key_bytes: usize,
    location: &str,
) -> Result<DictionaryEntry> {
    ensure!(
        fields.len() >= columns.column_count,
        "{location}: expected {} TSV fields, got {}",
        columns.column_count,
        fields.len()
    );

    let hanja = fields[columns.hanja];
    let hangul = fields[columns.hangul];
    let require_hanja = parse_optional_bool(fields, columns.require_hanja, location)?;
    let require_hangul = parse_optional_bool(fields, columns.require_hangul, location)?;

    let mut entry = normalize_entry(
        hanja,
        hangul,
        EntryMark {
            require_hanja,
            require_hangul,
        },
        max_key_bytes,
        location,
    )?;
    entry.preference = columns
        .preference
        .and_then(|i| fields.get(i))
        .filter(|v| !v.is_empty())
        .map(|v| {
            v.parse::<u32>()
                .with_context(|| format!("{location}: invalid preference `{v}`"))
        })
        .transpose()?;
    entry.suffix_reading = columns
        .suffix_reading
        .and_then(|i| fields.get(i))
        .filter(|v| !v.is_empty())
        .map(|v| (*v).to_owned());
    entry.canonical = columns
        .canonical
        .and_then(|i| fields.get(i))
        .filter(|v| !v.is_empty())
        .map(|v| (*v).to_owned());
    entry.alias_kind = columns
        .alias_kind
        .and_then(|i| fields.get(i))
        .filter(|v| !v.is_empty())
        .map(|v| parse_alias_kind(v, location))
        .transpose()?;
    ensure!(
        entry.canonical.is_some() == entry.alias_kind.is_some(),
        "{location}: `canonical` and `alias_kind` must be set together"
    );
    Ok(entry)
}

fn parse_alias_kind(value: &str, location: &str) -> Result<AliasKind> {
    match value {
        "sibling" => Ok(AliasKind::Sibling),
        "lexical" => Ok(AliasKind::Lexical),
        "recognition" => Ok(AliasKind::Recognition),
        _ => bail!("{location}: invalid alias_kind `{value}`"),
    }
}

fn normalize_entry(
    hanja: &str,
    hangul: &str,
    mark: EntryMark,
    max_key_bytes: usize,
    location: &str,
) -> Result<DictionaryEntry> {
    ensure!(!hanja.is_empty(), "{location}: `hanja` must not be empty");
    ensure!(!hangul.is_empty(), "{location}: `hangul` must not be empty");
    ensure!(
        hanja.len() <= max_key_bytes,
        "{location}: key `{hanja}` exceeds --max-key-bytes={max_key_bytes}"
    );

    Ok(DictionaryEntry::new(hanja, hangul, mark))
}

fn parse_optional_bool(fields: &[&str], index: Option<usize>, location: &str) -> Result<bool> {
    let Some(index) = index else {
        return Ok(false);
    };
    let Some(value) = fields.get(index).copied() else {
        return Ok(false);
    };
    if value.is_empty() {
        return Ok(false);
    }
    match value {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => bail!("{location}: invalid boolean value `{value}`"),
    }
}

fn apply_relations(entries: &mut [DictionaryEntry], paths: &[PathBuf]) -> Result<()> {
    for path in paths {
        let file =
            fs::File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
        let mut lines = BufReader::new(file).lines();
        let header = loop {
            let Some(line) = lines.next() else {
                bail!("{} is empty", path.display());
            };
            let line = line.with_context(|| format!("failed to read {}", path.display()))?;
            if !line.is_empty() {
                break line;
            }
        };
        let columns = header.split('\t').collect::<Vec<_>>();
        let index = |name: &str| {
            columns
                .iter()
                .position(|column| *column == name)
                .ok_or_else(|| {
                    Error::message(format!("{}: missing `{name}` column", path.display()))
                })
        };
        let hanja_index = index("hanja")?;
        let hangul_index = index("hangul")?;
        let canonical_index = index("canonical")?;
        let kind_index = index("alias_kind")?;
        for (line_index, line) in lines.enumerate() {
            let line_number = line_index + 2;
            let line = line.with_context(|| format!("failed to read {}", path.display()))?;
            if line.is_empty() {
                continue;
            }
            let fields = line.split('\t').collect::<Vec<_>>();
            ensure!(
                fields.len() == columns.len(),
                "{}:{line_number}: expected {} relation fields, got {}",
                path.display(),
                columns.len(),
                fields.len()
            );
            let hanja = fields[hanja_index];
            let hangul = fields[hangul_index];
            let canonical = fields[canonical_index];
            ensure!(
                !canonical.is_empty(),
                "{}:{line_number}: `canonical` must not be empty",
                path.display()
            );
            let kind = parse_alias_kind(
                fields[kind_index],
                &format!("{}:{line_number}", path.display()),
            )?;
            let mut matched = 0;
            for entry in entries
                .iter_mut()
                .filter(|entry| entry.hanja() == hanja && entry.reading() == hangul)
            {
                entry.canonical = Some(canonical.to_owned());
                entry.alias_kind = Some(kind);
                matched += 1;
            }
            ensure!(
                matched > 0,
                "{}:{line_number}: no entry for `{hanja}` read as `{hangul}`",
                path.display()
            );
        }
    }
    Ok(())
}

fn build_metadata(
    user_metadata: &BTreeMap<String, String>,
    entries: &[DictionaryEntry],
) -> Result<BTreeMap<String, String>> {
    for key in RESERVED_METADATA_KEYS {
        ensure!(
            !user_metadata.contains_key(*key),
            "`{key}` metadata is reserved"
        );
    }

    let mut metadata = BTreeMap::new();
    metadata.insert(
        "source".to_owned(),
        user_metadata.get("source").cloned().unwrap_or_default(),
    );
    metadata.insert(
        "license".to_owned(),
        user_metadata.get("license").cloned().unwrap_or_default(),
    );
    metadata.insert(
        "build_date".to_owned(),
        user_metadata
            .get("build_date")
            .cloned()
            .unwrap_or_else(default_build_date),
    );
    let groups = candidate_groups(entries)?;
    metadata.insert("entry_count".to_owned(), groups.len().to_string());
    let has_alias = entries.iter().any(|entry| entry.canonical.is_some());
    metadata.insert(
        "version".to_owned(),
        if has_alias {
            "3"
        } else if groups.values().all(ReadingCandidates::is_scalar) {
            "1"
        } else {
            "2"
        }
        .to_owned(),
    );
    let mut alias_lines = Vec::new();
    for (hanja, candidates) in &groups {
        for candidate in candidates.as_slice() {
            let Some(alias) = &candidate.alias else {
                continue;
            };
            let kind = match alias.kind {
                AliasKind::Sibling => "sibling",
                AliasKind::Lexical => "lexical",
                AliasKind::Recognition => "recognition",
            };
            alias_lines.push(format!(
                "{}\t{}\t{}\t{}",
                hanja, candidate.reading, kind, alias.canonical
            ));
            if let Some(suffix) = &candidate.suffix_reading
                && suffix != &candidate.reading
            {
                alias_lines.push(format!(
                    "{}\t{}\t{}\t{}",
                    hanja, suffix, kind, alias.canonical
                ));
            }
        }
    }
    if !alias_lines.is_empty() {
        metadata.insert("aliases".to_owned(), alias_lines.join("\n"));
    }
    metadata.insert(
        "max_word_chars".to_owned(),
        entries
            .iter()
            .map(|entry| entry.hanja().chars().count())
            .max()
            .unwrap_or(0)
            .to_string(),
    );
    metadata.insert(
        "max_key_bytes".to_owned(),
        entries
            .iter()
            .map(|entry| entry.hanja().len())
            .max()
            .unwrap_or(0)
            .to_string(),
    );

    for (key, value) in user_metadata {
        metadata.entry(key.clone()).or_insert_with(|| value.clone());
    }

    Ok(metadata)
}

fn default_build_date() -> String {
    let Some(epoch) = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|epoch| epoch.parse::<i64>().ok())
    else {
        return "1970-01-01T00:00:00Z".to_owned();
    };
    OffsetDateTime::from_unix_timestamp(epoch)
        .ok()
        .and_then(|datetime| datetime.format(&Rfc3339).ok())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_owned())
}

struct EvidencePayload<'a>(&'a DictionaryEvidence);
impl Serialize for EvidencePayload<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        gukhanmun_core::serialize_dictionary_evidence(self.0, serializer)
    }
}

struct EvidenceMetadata<'a> {
    strings: &'a BTreeMap<String, String>,
    evidence: Option<&'a DictionaryEvidence>,
    phrase_evidence: Option<&'a PhraseEvidence>,
}

impl Serialize for EvidenceMetadata<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let mut map = serializer.serialize_map(Some(
            self.strings.len()
                + usize::from(self.evidence.is_some())
                + usize::from(self.phrase_evidence.is_some()),
        ))?;
        for (key, value) in self.strings {
            map.serialize_entry(key, value)?;
        }
        if let Some(evidence) = self.evidence {
            map.serialize_entry("candidate_evidence", &EvidencePayload(evidence))?;
        }
        if let Some(evidence) = self.phrase_evidence {
            map.serialize_entry("phrase_evidence", evidence)?;
        }
        map.end()
    }
}

fn encode_metadata(
    metadata: &BTreeMap<String, String>,
    evidence: Option<&DictionaryEvidence>,
    phrase_evidence: Option<&PhraseEvidence>,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if evidence.is_some() || phrase_evidence.is_some() {
        into_writer(
            &EvidenceMetadata {
                strings: metadata,
                evidence,
                phrase_evidence,
            },
            &mut bytes,
        )
        .context("failed to encode dictionary source metadata")?;
    } else {
        into_writer(metadata, &mut bytes).context("failed to encode dictionary metadata")?;
    }
    ensure!(
        bytes.len() <= gukhanmun_core::MAX_EVIDENCE_METADATA_BYTES,
        "metadata exceeds host byte limit"
    );
    Ok(bytes)
}

fn build_fst_bytes(
    entries: &[DictionaryEntry],
    metadata: &BTreeMap<String, String>,
    evidence: Option<&DictionaryEvidence>,
    phrase_evidence: Option<&PhraseEvidence>,
) -> Result<Vec<u8>> {
    let metadata_bytes = encode_metadata(metadata, evidence, phrase_evidence)?;

    let mut readings = Vec::new();
    let mut builder = MapBuilder::memory();
    for (key, candidates) in candidate_groups(entries)? {
        let (mark, payload) = encoded_candidates(&candidates)?;
        let length = u16::try_from(payload.len()).context("candidate payload is too long")?;
        let offset = u64::try_from(readings.len()).context("reading table offset too large")?;
        ensure!(
            offset <= VALUE_MAX_OFFSET,
            "reading table exceeds the FST value layout"
        );
        let value = u64::from(length)
            | (u64::from(mark) << VALUE_MARK_SHIFT)
            | (offset << VALUE_OFFSET_SHIFT);
        builder
            .insert(key.as_bytes(), value)
            .with_context(|| format!("failed to insert `{key}` into FST"))?;
        readings.extend_from_slice(&payload);
    }
    let fst_bytes = builder.into_inner().context("failed to finish FST map")?;

    let metadata_offset = u64::try_from(FIXED_HEADER_LEN).expect("header length fits in u64");
    let fst_offset = metadata_offset
        .checked_add(u64::try_from(metadata_bytes.len()).context("metadata too large")?)
        .context("FST offset overflow")?;
    let readings_offset = fst_offset
        .checked_add(u64::try_from(fst_bytes.len()).context("FST bytes too large")?)
        .context("reading table offset overflow")?;
    let header = FixedHeader {
        format_version: metadata["version"].parse().expect("builder format version"),
        metadata_offset,
        metadata_len: u64::try_from(metadata_bytes.len()).context("metadata too large")?,
        fst_offset,
        fst_len: u64::try_from(fst_bytes.len()).context("FST bytes too large")?,
        readings_offset,
        readings_len: u64::try_from(readings.len()).context("reading table too large")?,
    };

    let mut output = Vec::with_capacity(
        FIXED_HEADER_LEN + metadata_bytes.len() + fst_bytes.len() + readings.len(),
    );
    header.write(&mut output);
    output.extend(metadata_bytes);
    output.extend(fst_bytes);
    output.extend(readings);
    tracing::info!(
        entry_count = entries.len(),
        total_bytes = output.len(),
        "built FST dictionary bytes"
    );
    Ok(output)
}

fn build_cdb_file(
    entries: &[DictionaryEntry],
    metadata: &BTreeMap<String, String>,
    output_path: &Path,
    evidence: Option<&DictionaryEvidence>,
    phrase_evidence: Option<&PhraseEvidence>,
) -> Result<()> {
    let records = build_cdb_records(entries)?;
    let mut metadata = metadata.clone();
    metadata.insert("prefix_count".to_owned(), records.len().to_string());
    let metadata_bytes = encode_metadata(&metadata, evidence, phrase_evidence)?;

    let output_name = output_path.to_str().ok_or_else(|| {
        Error::message(format!(
            "CDB output path must be valid UTF-8: {}",
            output_path.display()
        ))
    })?;
    let mut writer = cdb::CDBWriter::create(output_name)
        .with_context(|| format!("failed to create {}", output_path.display()))?;
    writer
        .add(CDB_META_KEY, &metadata_bytes)
        .context("failed to add CDB metadata record")?;
    for (key, record) in records {
        let value = encode_cdb_record(record.as_ref())?;
        writer
            .add(key.as_bytes(), &value)
            .with_context(|| format!("failed to add CDB record `{key}`"))?;
    }
    writer
        .finish()
        .with_context(|| format!("failed to finish {}", output_path.display()))?;
    tracing::info!(
        entry_count = entries.len(),
        path = %output_path.display(),
        "built CDB dictionary file"
    );
    Ok(())
}

fn build_cdb_records(
    entries: &[DictionaryEntry],
) -> Result<BTreeMap<String, Option<ReadingCandidates>>> {
    let mut records = BTreeMap::new();
    for (key, candidates) in candidate_groups(entries)? {
        let mut prefix = String::new();
        for ch in key.chars() {
            prefix.push(ch);
            records.entry(prefix.clone()).or_insert(None);
        }
        records.insert(key, Some(candidates));
    }
    Ok(records)
}

fn encode_cdb_record(entry: Option<&ReadingCandidates>) -> Result<Vec<u8>> {
    let Some(candidates) = entry else {
        return Ok(vec![0, 0, 0, 0]);
    };
    let (mark, payload) = encoded_candidates(candidates)?;
    let mut output = vec![1, mark];
    output.extend_from_slice(
        &u16::try_from(payload.len())
            .context("candidate payload is too long")?
            .to_le_bytes(),
    );
    output.extend_from_slice(&payload);
    Ok(output)
}

fn validate_fst_round_trip(entries: &[DictionaryEntry], dictionary: &FstDictionary) -> Result<()> {
    let groups = candidate_groups(entries)?;
    ensure!(
        dictionary.entry_count() == groups.len() as u64,
        "round-trip validation failed: entry count mismatch"
    );
    for (key, candidates) in groups {
        let actual = dictionary.lookup(&key)?.ok_or_else(|| {
            Error::message(format!("round-trip validation failed: `{key}` is missing"))
        })?;
        ensure!(
            actual.candidates() == &candidates,
            "round-trip validation failed for `{key}`"
        );
    }
    Ok(())
}

fn validate_cdb_round_trip(entries: &[DictionaryEntry], dictionary: &CdbDictionary) -> Result<()> {
    let groups = candidate_groups(entries)?;
    ensure!(
        dictionary.entry_count() == groups.len() as u64,
        "round-trip validation failed: entry count mismatch"
    );
    for (key, candidates) in groups {
        let actual = dictionary.lookup(&key)?.ok_or_else(|| {
            Error::message(format!("round-trip validation failed: `{key}` is missing"))
        })?;
        ensure!(
            actual.candidates() == &candidates,
            "round-trip validation failed for `{key}`"
        );
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct JsonLineEntry {
    #[serde(default)]
    preference: Option<u32>,
    #[serde(default, alias = "suffixReading")]
    suffix_reading: Option<String>,
    hanja: String,
    hangul: String,
    #[serde(default, alias = "requireHanja")]
    require_hanja: bool,
    #[serde(default, alias = "requireHangul")]
    require_hangul: bool,
    #[serde(default)]
    canonical: Option<String>,
    #[serde(default, alias = "aliasKind")]
    alias_kind: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FixedHeader {
    format_version: u32,
    metadata_offset: u64,
    metadata_len: u64,
    fst_offset: u64,
    fst_len: u64,
    readings_offset: u64,
    readings_len: u64,
}

impl FixedHeader {
    fn write(self, output: &mut Vec<u8>) {
        output.extend_from_slice(MAGIC);
        output.extend_from_slice(&self.format_version.to_le_bytes());
        output.extend_from_slice(&(FIXED_HEADER_LEN as u32).to_le_bytes());
        output.extend_from_slice(&self.metadata_offset.to_le_bytes());
        output.extend_from_slice(&self.metadata_len.to_le_bytes());
        output.extend_from_slice(&self.fst_offset.to_le_bytes());
        output.extend_from_slice(&self.fst_len.to_le_bytes());
        output.extend_from_slice(&self.readings_offset.to_le_bytes());
        output.extend_from_slice(&self.readings_len.to_le_bytes());
        debug_assert_eq!(output.len(), FIXED_HEADER_LEN);
    }
}

/// Parses one `KEY=VAL` metadata argument.
pub fn parse_metadata_arg(arg: &str) -> Result<(String, String)> {
    let (key, value) = arg
        .split_once('=')
        .ok_or_else(|| Error::message("metadata must use KEY=VAL syntax"))?;
    ensure!(!key.is_empty(), "metadata key must not be empty");
    Ok((key.to_owned(), value.to_owned()))
}

#[cfg(test)]
mod tests {
    use tracing_test::traced_test;

    use super::*;

    #[traced_test]
    #[test]
    fn unmatched_rules_emits_error_event() {
        let mut entries = vec![DictionaryEntry::new("漢字", "한자", EntryMark::default())];
        let rules = vec![Rule::new(
            RuleKind::Entry,
            "天地",
            EntryMark {
                require_hanja: true,
                require_hangul: false,
            },
            "missing entry",
        )];

        let result = apply_rules(&mut entries, &rules, false);

        assert!(result.is_err());
        assert!(logs_contain("rules matched no entries"));
    }

    #[test]
    fn parses_headered_tsv_and_optional_flags() {
        let input = "hanja\thangul\trequire_hanja\trequire_hangul\tcategory\n漢字\t한자\t1\tfalse\tnoun\n天地\t천지\t\ttrue\tnoun\n";

        let entries = parse_tsv(input.as_bytes(), Path::new("fixture.tsv"), 1024).unwrap();

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].hanja(), "漢字");
        assert_eq!(entries[0].reading(), "한자");
        assert!(entries[0].mark().require_hanja);
        assert!(!entries[0].mark().require_hangul);
        assert!(!entries[1].mark().require_hanja);
        assert!(entries[1].mark().require_hangul);
    }

    #[test]
    fn rejects_invalid_boolean_values() {
        let input = "hanja\thangul\trequire_hanja\n漢字\t한자\tyes\n";

        let error = parse_tsv(input.as_bytes(), Path::new("fixture.tsv"), 1024).unwrap_err();

        assert!(error.to_string().contains("invalid boolean value `yes`"));
    }

    #[test]
    fn rejects_reserved_metadata_keys() {
        let metadata = BTreeMap::from([("entry_count".to_owned(), "1".to_owned())]);

        let error = build_metadata(&metadata, &[]).unwrap_err();

        assert!(error.to_string().contains("reserved"));
    }

    fn parse_rules_str(input: &str) -> Result<Vec<Rule>> {
        parse_rules_reader(input.as_bytes(), Path::new("rules.tsv"))
    }

    #[test]
    fn parses_minimal_rules_tsv() {
        let input = "kind\tpattern\trequire_hanja\trequire_hangul\treason\n\
                     entry\t漢字\ttrue\tfalse\thomophone\n\
                     contains\t驟\ttrue\tfalse\trare hanja\n\
                     reading\t사기\ttrue\tfalse\tcommon homophone\n";

        let rules = parse_rules_str(input).unwrap();

        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].kind(), RuleKind::Entry);
        assert_eq!(rules[0].pattern(), "漢字");
        assert!(rules[0].mark().require_hanja);
        assert!(!rules[0].mark().require_hangul);
        assert_eq!(rules[0].reason(), "homophone");
        assert_eq!(rules[1].kind(), RuleKind::Contains);
        assert_eq!(rules[2].kind(), RuleKind::Reading);
    }

    #[test]
    fn rejects_unknown_rule_kind() {
        let input = "kind\tpattern\trequire_hanja\trequire_hangul\treason\n\
                     glob\t漢*\ttrue\tfalse\tnope\n";

        let error = parse_rules_str(input).unwrap_err();

        let text = error.to_string();
        assert!(text.contains("unknown rule kind `glob`"), "{text}");
        // Recovery guidance must enumerate the currently accepted kinds.
        assert!(text.contains("`entry`"), "{text}");
        assert!(text.contains("`contains`"), "{text}");
        assert!(text.contains("`reading`"), "{text}");
    }

    #[test]
    fn rejects_contains_rule_with_non_hanja_pattern_from_tsv() {
        // Mixed-script dictionary keys (e.g. `布告하다`) mean a non-hanja
        // `contains` pattern would silently mark unrelated entries; reject at
        // the apply step.
        let input = "kind\tpattern\trequire_hanja\trequire_hangul\treason\n\
                     contains\t하다\ttrue\tfalse\ttypo\n";
        let rules = parse_rules_str(input).unwrap();
        let mut entries = vec![entry("布告하다", "포고하다")];

        let error = apply_rules(&mut entries, &rules, false).unwrap_err();

        assert!(
            error.to_string().contains("must consist only of hanja"),
            "{error}"
        );
    }

    #[test]
    fn rejects_rule_with_empty_reason() {
        let input = "kind\tpattern\trequire_hanja\trequire_hangul\treason\n\
                     entry\t漢字\ttrue\tfalse\t\n";

        let error = parse_rules_str(input).unwrap_err();

        assert!(error.to_string().contains("reason"), "{error}");
    }

    #[test]
    fn rejects_rule_with_no_mark_bits_set() {
        let input = "kind\tpattern\trequire_hanja\trequire_hangul\treason\n\
                     entry\t漢字\tfalse\tfalse\tno-op\n";

        let error = parse_rules_str(input).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("at least one of `require_hanja` or `require_hangul`"),
            "{error}"
        );
    }

    #[test]
    fn rejects_duplicate_rule_keys() {
        let input = "kind\tpattern\trequire_hanja\trequire_hangul\treason\n\
                     entry\t漢字\ttrue\tfalse\tfirst\n\
                     entry\t漢字\tfalse\ttrue\tsecond\n";

        let error = parse_rules_str(input).unwrap_err();

        assert!(error.to_string().contains("duplicate rule"), "{error}");
    }

    #[test]
    fn allows_overlapping_rules_across_kinds() {
        let input = "kind\tpattern\trequire_hanja\trequire_hangul\treason\n\
                     entry\t漢字\ttrue\tfalse\thomophone entry\n\
                     contains\t漢\ttrue\tfalse\trare character\n";

        let rules = parse_rules_str(input).unwrap();

        assert_eq!(rules.len(), 2);
    }

    fn entry(hanja: &str, reading: &str) -> DictionaryEntry {
        DictionaryEntry::new(hanja, reading, EntryMark::default())
    }

    #[test]
    fn apply_rules_or_merges_marks_across_kinds() {
        let mut entries = vec![
            entry("漢字", "한자"),
            entry("天地", "천지"),
            entry("史記", "사기"),
            entry("詐欺", "사기"),
        ];
        let rules = vec![
            Rule::new(
                RuleKind::Entry,
                "漢字",
                EntryMark {
                    require_hanja: true,
                    require_hangul: false,
                },
                "homophone-heavy entry",
            ),
            Rule::new(
                RuleKind::Contains,
                "天",
                EntryMark {
                    require_hanja: true,
                    require_hangul: false,
                },
                "rare hanja",
            ),
            Rule::new(
                RuleKind::Reading,
                "사기",
                EntryMark {
                    require_hanja: true,
                    require_hangul: false,
                },
                "ambiguous reading",
            ),
        ];

        apply_rules(&mut entries, &rules, false).unwrap();

        assert!(
            entries[0].mark().require_hanja,
            "entry rule applied to 漢字"
        );
        assert!(
            entries[1].mark().require_hanja,
            "contains rule applied to 天地"
        );
        assert!(
            entries[2].mark().require_hanja,
            "reading rule applied to 史記"
        );
        assert!(
            entries[3].mark().require_hanja,
            "reading rule applied to 詐欺"
        );
    }

    #[test]
    fn apply_rules_or_merges_multiple_rules_on_one_entry() {
        let mut entries = vec![entry("漢字", "한자")];
        let rules = vec![
            Rule::new(
                RuleKind::Entry,
                "漢字",
                EntryMark {
                    require_hanja: true,
                    require_hangul: false,
                },
                "entry-level",
            ),
            Rule::new(
                RuleKind::Reading,
                "한자",
                EntryMark {
                    require_hanja: false,
                    require_hangul: true,
                },
                "reading-level",
            ),
        ];

        apply_rules(&mut entries, &rules, false).unwrap();

        let mark = entries[0].mark();
        assert!(mark.require_hanja);
        assert!(mark.require_hangul);
    }

    #[test]
    fn apply_rules_reports_all_unmatched_rules_in_one_error() {
        let mut entries = vec![entry("漢字", "한자")];
        let rules = vec![
            Rule::new(
                RuleKind::Entry,
                "天地",
                EntryMark {
                    require_hanja: true,
                    require_hangul: false,
                },
                "missing entry",
            ),
            Rule::new(
                RuleKind::Contains,
                "驟",
                EntryMark {
                    require_hanja: true,
                    require_hangul: false,
                },
                "missing contains",
            ),
        ];

        let error = apply_rules(&mut entries, &rules, false).unwrap_err();

        let text = error.to_string();
        assert!(text.contains("entry=天地"), "{text}");
        assert!(text.contains("contains=驟"), "{text}");
        assert!(text.contains("2 unmatched"), "{text}");
    }

    #[test]
    fn apply_rules_accepts_multi_hanja_contains_pattern() {
        // `contains` is a substring matcher, so multi-character hanja patterns
        // mark every entry containing the substring.
        let mut entries = vec![
            entry("國民學校", "국민학교"),
            entry("國民年金", "국민연금"),
            entry("民國", "민국"),
        ];
        let rules = vec![Rule::new(
            RuleKind::Contains,
            "國民",
            EntryMark {
                require_hanja: true,
                require_hangul: false,
            },
            "compound containing 國民",
        )];

        apply_rules(&mut entries, &rules, false).unwrap();

        assert!(entries[0].mark().require_hanja);
        assert!(entries[1].mark().require_hanja);
        assert!(
            !entries[2].mark().require_hanja,
            "民國 does not contain the substring 國民"
        );
    }

    #[test]
    fn apply_rules_rejects_contains_rule_with_non_hanja_character() {
        // Dictionary keys can be mixed-script (e.g. `布告하다`), so a `contains`
        // pattern with hangul would silently mark every `~하다` entry.
        let mut entries = vec![entry("布告하다", "포고하다"), entry("漢字", "한자")];
        let rules = vec![Rule::new(
            RuleKind::Contains,
            "하",
            EntryMark {
                require_hanja: true,
                require_hangul: false,
            },
            "typo: meant a rare hanja",
        )];

        let error = apply_rules(&mut entries, &rules, false).unwrap_err();

        let text = error.to_string();
        assert!(text.contains("must consist only of hanja"), "{text}");
        assert!(
            !entries[0].mark().require_hanja,
            "the typo'd rule must not silently mark 布告하다"
        );
    }

    #[test]
    fn apply_rules_rejects_programmatic_empty_pattern() {
        let mut entries = vec![entry("漢字", "한자")];
        let rules = vec![Rule::new(
            RuleKind::Entry,
            "",
            EntryMark {
                require_hanja: true,
                require_hangul: false,
            },
            "programmatic mistake",
        )];

        let error = apply_rules(&mut entries, &rules, false).unwrap_err();

        assert!(error.to_string().contains("must not be empty"), "{error}");
    }

    #[test]
    fn apply_rules_rejects_programmatic_no_mark_bits() {
        let mut entries = vec![entry("漢字", "한자")];
        let rules = vec![Rule::new(
            RuleKind::Entry,
            "漢字",
            EntryMark::default(),
            "programmatic mistake",
        )];

        let error = apply_rules(&mut entries, &rules, false).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("at least one of `require_hanja` or `require_hangul`"),
            "{error}"
        );
    }

    #[test]
    fn apply_rules_allows_unmatched_when_configured() {
        let mut entries = vec![entry("漢字", "한자")];
        let rules = vec![Rule::new(
            RuleKind::Entry,
            "天地",
            EntryMark {
                require_hanja: true,
                require_hangul: false,
            },
            "missing entry",
        )];

        apply_rules(&mut entries, &rules, true).unwrap();

        assert!(!entries[0].mark().require_hanja);
    }
}
