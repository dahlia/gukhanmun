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

//! Custom-dictionary and user-directive composition tests.

use gukhanmun::{Builder, ContextWindow, DirectiveAction, HomophoneDetection, MapDictionary};

#[test]
fn earlier_dictionaries_win_over_later_ones() {
    let mut high = MapDictionary::new();
    high.insert("學校", "교실");
    let mut low = MapDictionary::new();
    low.insert("學校", "학교");
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(high)
        .push_dictionary(low)
        .build()
        .expect("builder");
    assert_eq!(
        converter.convert_text_to_string("學校").expect("convert"),
        "교실"
    );
}

#[test]
fn context_local_detection_emits_hanja_for_in_text_collision() {
    let mut user = MapDictionary::new();
    user.insert("家長", "가장");
    user.insert("假裝", "가장");
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(user)
        .homophone_window(ContextWindow::PerDocument)
        .build()
        .expect("builder");
    // Both homophones share 가장 and both appear, so the default context-local
    // strategy glosses each occurrence.
    assert_eq!(
        converter
            .convert_text_to_string("家長과 假裝")
            .expect("convert"),
        "가장(家長)과 가장(假裝)"
    );
}

#[test]
fn context_local_detection_leaves_isolated_word_unglossed() {
    let mut user = MapDictionary::new();
    user.insert("家長", "가장");
    user.insert("假裝", "가장");
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(user)
        .homophone_window(ContextWindow::PerDocument)
        .build()
        .expect("builder");
    // 假裝 (가장) never appears, so 家長 is left as plain hangul by default.
    assert_eq!(
        converter.convert_text_to_string("家長").expect("convert"),
        "가장"
    );
}

#[test]
fn dictionary_wide_detection_emits_hanja_without_in_text_collision() {
    let mut user = MapDictionary::new();
    user.insert("家長", "가장");
    user.insert("假裝", "가장");
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(user)
        .homophone_window(ContextWindow::PerDocument)
        .homophone_detection(HomophoneDetection::DictionaryWide)
        .build()
        .expect("builder");
    // The opt-in dictionary-wide strategy glosses 家長 because 假裝 shares its
    // reading in the dictionary, even though it is absent from the text.
    assert_eq!(
        converter.convert_text_to_string("家長").expect("convert"),
        "가장(家長)"
    );
}

#[test]
fn user_directive_skip_annotation_collapses_to_plain_hangul() {
    let mut user = MapDictionary::new();
    user.insert_marked(
        "學校",
        "학교",
        gukhanmun::MatchMark {
            require_hanja: true,
            require_hangul: false,
        },
    );
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(user)
        .directive("學校", DirectiveAction::SkipAnnotation)
        .build()
        .expect("builder");
    assert_eq!(
        converter.convert_text_to_string("學校").expect("convert"),
        "학교"
    );
}

#[test]
fn candidate_sets_survive_builder_boxes_and_user_override() {
    use gukhanmun::{HanjaDictionary, MatchMark, ReadingCandidate, ReadingCandidates};
    let mut dictionary = MapDictionary::new();
    dictionary.insert_candidates(
        "東京",
        ReadingCandidates::new(vec![
            ReadingCandidate {
                reading: "동경".into(),
                suffix_reading: None,
                mark: MatchMark::default(),
                preference: 0,
                alias: None,
            },
            ReadingCandidate {
                reading: "도쿄".into(),
                suffix_reading: None,
                mark: MatchMark::default(),
                preference: 10,
                alias: None,
            },
        ])
        .unwrap(),
    );
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(dictionary.clone())
        .build()
        .unwrap();
    // Legacy candidate enumeration projects the cooperative default; the
    // source pool retains both readings for particle-driven selection.
    let projected = converter
        .dictionary()
        .candidate_matches_at("東京")
        .next()
        .unwrap();
    assert_eq!(projected.candidates.as_slice().len(), 1);
    assert_eq!(projected.select_default().reading, "도쿄");
    let raw = converter
        .dictionary()
        .source_matches_at("東京")
        .unwrap()
        .next()
        .unwrap();
    assert_eq!(raw.groups.len(), 1);
    assert_eq!(raw.groups[0].candidates.as_slice().len(), 2);
    assert_eq!(
        converter.convert_text_to_string("東京을").unwrap(),
        "동경을"
    );
    assert_eq!(
        converter.convert_text_to_string("東京를").unwrap(),
        "도쿄를"
    );
    let mut user = MapDictionary::new();
    user.insert("東京", "동경");
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(user)
        .push_dictionary(dictionary)
        .build()
        .unwrap();
    assert_eq!(
        converter.convert_text_to_string("東京을").unwrap(),
        "동경을"
    );
    assert_eq!(
        converter
            .dictionary()
            .candidate_entries()
            .unwrap()
            .next()
            .unwrap()
            .candidates
            .as_slice()
            .len(),
        1
    );
}

#[test]
fn bundled_particles_and_format_boundaries() {
    use gukhanmun::SegmentationStrategy;
    for strategy in [SegmentationStrategy::Eager, SegmentationStrategy::Lattice] {
        // Isolate the standard dictionary candidate set from loanword overrides.
        let converter = Builder::new()
            .no_bundled_loanwords()
            .segmentation(strategy)
            .homophone_window(ContextWindow::Off)
            .build()
            .unwrap();
        for (input, expected) in [
            ("東京을", "동경을"),
            ("東京를", "도쿄를"),
            ("東京이다", "동경이다"),
            ("七分을", "칠분을"),
            ("一切가", "일체가"),
            ("一切로", "일절로"),
        ] {
            assert_eq!(
                converter.convert_text_to_string(input).unwrap(),
                expected,
                "{input}"
            );
        }
        // Use a controlled 東京-only dictionary: bundled 東京이 is itself a
        // longer mixed-script key, so it cannot isolate copula evidence.
        let mut controlled = MapDictionary::new();
        controlled.insert_candidates(
            "東京",
            gukhanmun::ReadingCandidates::new(vec![
                gukhanmun::ReadingCandidate {
                    reading: "도쿄".into(),
                    suffix_reading: None,
                    preference: 10,
                    mark: gukhanmun::MatchMark::default(),
                    alias: None,
                },
                gukhanmun::ReadingCandidate {
                    reading: "동경".into(),
                    suffix_reading: None,
                    preference: 0,
                    mark: gukhanmun::MatchMark::default(),
                    alias: None,
                },
            ])
            .unwrap(),
        );
        let converter = Builder::new()
            .no_bundled_dictionaries()
            .push_dictionary(controlled)
            .segmentation(strategy)
            .homophone_window(ContextWindow::Off)
            .build()
            .unwrap();
        #[cfg(feature = "html")]
        for (input, expected) in [
            ("東京이<b>다</b>", "도쿄이<b>다</b>"),
            ("<p>東京이</p>", "<p>동경이</p>"),
            ("東京<b>을</b>", "도쿄<b>을</b>"),
            ("<b>東京이</b>다", "<b>도쿄이</b>다"),
            ("<b>東京을</b>", "<b>동경을</b>"),
            ("東京을<br>", "도쿄을<br>"),
            ("東京을&nbsp;", "도쿄을&nbsp;"),
            ("東京을 <br>", "동경을 <br>"),
            ("東京을<code>x</code>", "도쿄을<code>x</code>"),
        ] {
            assert_eq!(
                converter.convert_html_fragment_to_string(input).unwrap(),
                expected,
                "{input}"
            );
        }
        #[cfg(feature = "markdown")]
        for (input, expected) in [
            ("*東京이*다", "*도쿄이*다"),
            ("[東京을](u)", "[도쿄을](u)"),
            ("東京을\n간다", "도쿄을\n간다"),
            ("東京을  \n간다", "도쿄을  \n간다"),
        ] {
            assert_eq!(
                converter
                    .convert_markdown_to_string(
                        input,
                        gukhanmun::markdown::MarkdownVariant::CommonMark
                    )
                    .unwrap()
                    .trim(),
                expected,
                "{input}"
            );
        }
    }
}

#[test]
fn conversions_reuse_the_resolved_lexeme_index() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gukhanmun::{CandidateMatch, HanjaDictionary, LexemeIndex, MapDictionary, Match};

    struct CountingLexemes {
        inner: MapDictionary,
        calls: Arc<AtomicUsize>,
    }

    impl HanjaDictionary for CountingLexemes {
        fn candidate_matches_at<'a>(
            &'a self,
            s: &'a str,
        ) -> Box<dyn Iterator<Item = CandidateMatch> + 'a> {
            self.inner.candidate_matches_at(s)
        }

        fn matches_at<'a>(&'a self, s: &'a str) -> Box<dyn Iterator<Item = Match> + 'a> {
            self.inner.matches_at(s)
        }

        fn lexemes(&self) -> Option<LexemeIndex> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.inner.lexemes()
        }
    }

    let mut inner = MapDictionary::new();
    inner.insert("外字", "외자");
    let calls = Arc::new(AtomicUsize::new(0));
    let dictionary = CountingLexemes {
        inner,
        calls: calls.clone(),
    };
    let converter = Builder::new()
        .no_bundled_dictionaries()
        .push_dictionary(dictionary)
        .source_policy(gukhanmun::SourcePolicy::Ordered)
        .build()
        .expect("builder");
    let after_build = calls.load(Ordering::SeqCst);
    assert!(after_build > 0, "build resolves the index once");
    calls.store(0, Ordering::SeqCst);
    for _ in 0..2 {
        converter.convert_text_to_string("外字").expect("convert");
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "conversions must reuse the index resolved at build time"
    );
}

#[test]
fn bundled_source_phrases_are_default_and_respect_scope_and_override() {
    use gukhanmun::SegmentationStrategy;
    for strategy in [SegmentationStrategy::Eager, SegmentationStrategy::Lattice] {
        let converter = Builder::new()
            .segmentation(strategy)
            .homophone_window(ContextWindow::Off)
            .html_preserve_when(|element| element.raw_attributes.contains("translate=\"no\""))
            .build()
            .unwrap();
        assert_eq!(
            converter
                .convert_text_to_string("車間距離 車間 江門八學士 江門")
                .unwrap(),
            "차간거리 찻간 강문팔학사 장먼"
        );
        assert_eq!(
            converter
                .convert_text_to_string(
                    "無條件降服 無條件降服하다 무조건 降服 降服 생부에게는 降服되는"
                )
                .unwrap(),
            "무조건항복 무조건강복하다 무조건 항복 강복 생부에게는 강복되는"
        );
        assert_eq!(
            converter
                .convert_html_fragment_to_string("<p>무조건</p><p>降服</p>")
                .unwrap(),
            "<p>무조건</p><p>강복</p>"
        );
        assert_eq!(
            converter
                .convert_html_fragment_to_string("<span translate=\"no\">無條件降服</span>")
                .unwrap(),
            "<span translate=\"no\">無條件降服</span>"
        );
        let mut overrides = MapDictionary::new();
        overrides.insert("降服", "강복");
        overrides.insert("降服하다", "강복하다");
        let converter = Builder::new()
            .segmentation(strategy)
            .homophone_window(ContextWindow::Off)
            .push_dictionary(overrides)
            .build()
            .unwrap();
        assert_eq!(
            converter
                .convert_text_to_string("無條件降服 無條件降服하다")
                .unwrap(),
            "무조건강복 무조건강복하다"
        );
    }
}
