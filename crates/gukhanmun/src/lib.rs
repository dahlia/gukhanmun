// Gukhanmun: umbrella library that wires the engine and adapters together.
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

//! Gukhanmun umbrella library.
//!
//! This crate is the high-level entry point for the gukhanmun hanja-to-hangul
//! conversion pipeline. It re-exports public items from the workspace's
//! sibling crates under feature flags and provides a [`Builder`] /
//! [`Converter`] facade that wires the reader, engine, middlewares, renderer,
//! and writer stages together. [`SharedBuilder`] and [`SharedConverter`]
//! provide an owned, thread-safe facade over the same pipeline.
//!
//! See the workspace's `DESIGN.md` for the architectural overview.
//!
//! # Quick start (default preset, bundled dictionaries)
//!
//! The default [`Preset::KoKr`] includes NIKL loanword examples ahead of the
//! *Standard Korean Language Dictionary*. User dictionaries take priority over
//! both. [`Preset::KoKp`] leaves loanwords disabled unless explicitly enabled.
//!
//! ```
//! # #[cfg(all(feature = "stdict", feature = "loanwords"))] {
//! use gukhanmun::Builder;
//!
//! let converter = Builder::new().build()?;
//! assert_eq!(converter.convert_text_to_string("學校")?, "학교");
//! # } Ok::<(), gukhanmun::Error>(())
//! ```
//!
//! # Custom user dictionary, no bundled data
//!
//! ```
//! use gukhanmun::{Builder, MapDictionary};
//!
//! let mut user = MapDictionary::new();
//! user.insert("外字", "외자");
//! let converter = Builder::new()
//!     .no_bundled_dictionaries()
//!     .push_dictionary(user)
//!     .build()?;
//! assert_eq!(converter.convert_text_to_string("外字")?, "외자");
//! # Ok::<(), gukhanmun::Error>(())
//! ```
//!
//! # North Korean (`ko-kp`) preset
//!
//! ```
//! use gukhanmun::{Builder, Preset};
//!
//! # #[cfg(feature = "opendict")] {
//! let converter = Builder::with_preset(Preset::KoKp).build()?;
//! // The preset includes the bundled Open Korean Dictionary 북한어 category.
//! assert_eq!(converter.convert_text_to_string("來日")?, "래일");
//! # } Ok::<(), gukhanmun::Error>(())
//! ```
//!
//! Use [`Builder::no_bundled_dictionaries`] to disable every bundled
//! dictionary selected by a preset. Use [`Builder::no_bundled_stdict`],
//! [`Builder::no_bundled_opendict`], or [`Builder::no_bundled_loanwords`] to
//! disable one family.
//!
//! # HTML fragment conversion (`feature = "html"`)
//!
//! ```
//! # #[cfg(all(feature = "html", feature = "stdict", feature = "loanwords"))] {
//! use gukhanmun::Builder;
//!
//! let converter = Builder::new().build()?;
//! let output = converter.convert_html_fragment_to_string("<p>學校</p>")?;
//! assert!(output.contains("학교"));
//! # } Ok::<(), gukhanmun::Error>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod builder;
mod configuration;
mod error;
mod options;
mod pipeline;
mod shared;

pub use builder::{Builder, BuilderRendering, Converter};
pub use error::{Error, Result};
pub use options::{ConversionOptions, Preset};
pub use shared::{SharedBuilder, SharedConverter};

// Always-on re-exports from `gukhanmun-core` so that downstream users do not
// have to depend on the core crate directly.
pub use gukhanmun_core::{
    AliasKind, AliasTarget, Annotation, AnnotationGranularity, AuthorizationKind, AuthorizedForm,
    CandidateError, CandidateEvidence, CandidateMatch, CandidateRecord, ChainDictionary,
    ContextWindow, DictionaryEvidence, DictionaryRecord, DirectiveAction, Engine, EngineOptions,
    EvidenceDiagnostic, EvidenceDiagnosticKind, EvidenceError, ExpandingRenderer,
    FirstOccurrenceFilter, HanjaDictionary, HanjaVariantSet, HomophoneDetection, HomophoneMarker,
    InputToken, LexemeIndex, MapDictionary, Match, MatchMark, NumeralStrategy, OriginalGloss,
    OutputToken, PlainScopeData, ReadingCandidate, ReadingCandidates, ReadingForm,
    RecoverableInputError, Recovery, RedundantParenCollapser, RelationWitness, RenderMode,
    RenderOptions, RenderedToken, Renderer, RubyBase, Scope, ScopeData, SegmentationStrategy,
    SenseId, SourceContribution, SourcePolicy, SourceReference, SourceRole, UnihanCharDict,
    UserDirectives, WordId, WordOrigin, apply_user_directives, apply_user_directives_iter,
    collapse_redundant_parens, convert_plain_text, convert_plain_text_with_options,
    filter_first_occurrences, is_hanja, is_initial_sound_law_pair, mark_homophones,
    mark_homophones_with_detection, process_fallible_tokens, process_fallible_tokens_with_options,
    process_tokens, process_tokens_iter, process_tokens_iter_with_options,
    process_tokens_with_options, read_plain_text, recover_input_token, recover_input_tokens,
    render_tokens, render_tokens_iter, render_tokens_iter_with_granularity, reverse_hanja,
    select_default_reading, write_plain_text,
};
pub use gukhanmun_core::{
    ChoiceReason, LegacySelection, MAX_PHRASE_CANDIDATES, OwnedPhraseEvidence, PhraseCandidateLink,
    PhraseChunk, PhraseEvidence, PhraseEvidenceError, PhraseIndex, PhraseRule, PhraseRuleId,
    PhraseSpelling, ResolutionEvent, ResolutionOutcome, ResolutionReport, SelectedReading,
    SelectionDiagnostic, SourceAnchor, SourceChoice, SourceGroup, SourceId, SourceMatch,
    SubheadwordWitness, TerminalExtension,
};

#[cfg(feature = "serde")]
pub use gukhanmun_core::{CustomPunctuationProfile, PunctuationConfig};
pub use gukhanmun_core::{
    DelimiterStyle, LiteralTextCodec, PunctuationBoundary, PunctuationConfigError, PunctuationIter,
    PunctuationNormalizer, PunctuationProfile, PunctuationTextCodec, PunctuationTextUnit,
    SpaceAfter, StopStyle, normalize_punctuation, normalize_punctuation_iter,
    normalize_punctuation_iter_with_codec,
};

/// HTML adapter (re-export of [`gukhanmun_html`]).
#[cfg(feature = "html")]
pub mod html {
    pub use gukhanmun_html::*;
}

/// Markdown adapter (re-export of [`gukhanmun_markdown`]).
#[cfg(feature = "markdown")]
pub mod markdown {
    pub use gukhanmun_markdown::*;
}

/// FST dictionary backend (re-export of [`gukhanmun_fst`]).
#[cfg(feature = "fst")]
pub mod fst {
    pub use gukhanmun_fst::*;
}

/// CDB dictionary backend (re-export of [`gukhanmun_cdb`]).
#[cfg(feature = "cdb")]
pub mod cdb {
    pub use gukhanmun_cdb::*;
}

/// Bundled *Standard Korean Language Dictionary* (re-export of
/// [`gukhanmun_stdict`]).
#[cfg(feature = "stdict")]
pub mod stdict {
    pub use gukhanmun_stdict::*;
}

/// Bundled Open Korean Dictionary (우리말샘) data (re-export of
/// [`gukhanmun_opendict`]).
#[cfg(feature = "opendict")]
pub mod opendict {
    pub use gukhanmun_opendict::*;
}

/// Bundled NIKL loanword examples, independently selectable and offline.
#[cfg(feature = "loanwords")]
pub mod loanwords {
    pub use gukhanmun_loanwords::*;
}
