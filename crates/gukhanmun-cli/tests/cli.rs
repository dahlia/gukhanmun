// Gukhanmun: Command-line interface for Gukhanmun plain-text conversion.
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
use std::fs;
use std::io::{Read, Write};
use std::process::{Command as StdCommand, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use assert_cmd::Command;
use gukhanmun_mkdict::{BuildOptions, DictionaryFormat, MergePolicy, build_dictionary};
use predicates::prelude::*;
use proptest::prelude::*;
use tempfile::tempdir;

#[test]
fn converts_stdin_to_stdout_with_bundled_stdict_by_default() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .write_stdin("漢字 北京 標識 一分錢 刻本 脚本\n")
        .assert()
        .success()
        // 刻本 and 脚本 share 각본 within the line, so the default
        // context-local detection glosses both.  漢字 and 標識 have no in-text
        // homophone here and are therefore left as plain hangul.
        .stdout("한자 베이징 표지 일푼전 각본(刻本) 각본(脚本)\n");
}

#[test]
fn dictionary_wide_homophones_ignore_derived_alias_spellings() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--homophone-detection",
            "dictionary-wide",
            "--disambiguation",
            "per-document",
        ])
        .write_stdin("紀念品 刻本 脚本\n")
        .assert()
        .success()
        // 記念品 is a recognition alias of 紀念品, so the canonical spelling is
        // not a homophone on its own; 刻本 and 脚本 are genuinely homophonous.
        .stdout("기념품 각본(刻本) 각본(脚本)\n");
}

#[test]
fn collapses_redundant_parenthetical_annotation_by_default() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .write_stdin("庫間(곳간)\n")
        .assert()
        .success()
        .stdout("곳간(庫間)\n");
}

#[test]
fn no_collapse_parens_keeps_the_redundant_parenthetical() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--no-collapse-parens")
        .write_stdin("庫間(곳간)\n")
        .assert()
        .success()
        .stdout("곳간(곳간)\n");
}

#[test]
fn collapses_in_the_streaming_fast_path() {
    // `--disambiguation off` selects the no-lookahead streaming path, which
    // must still run the collapser.
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--disambiguation")
        .arg("off")
        .write_stdin("庫間(곳간)\n")
        .assert()
        .success()
        .stdout("곳간(庫間)\n");
}

#[test]
fn collapses_in_the_html_pipeline() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--format")
        .arg("text/html")
        .write_stdin("<p>庫間(곳간)</p>")
        .assert()
        .success()
        .stdout("<p>곳간(庫間)</p>");
}

#[test]
fn collapses_in_the_html_pipeline_across_stdin_chunks() {
    // The HTML path streams `push_token` per stdin read and drains a tail at
    // EOF; split the parenthetical across two writes so a regression that only
    // handled a single buffered payload would be caught.
    let mut child = StdCommand::new(assert_cmd::cargo::cargo_bin("gukhanmun"))
        .args(["--format", "text/html"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all("<p>庫間(".as_bytes()).unwrap();
    stdin.flush().unwrap();
    stdin.write_all("곳간)</p>".as_bytes()).unwrap();
    stdin.flush().unwrap();
    drop(stdin);

    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "<p>곳간(庫間)</p>"
    );
}

#[test]
fn help_groups_options_by_pipeline_area() {
    let assert = Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--help")
        .assert()
        .success();
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();

    for heading in [
        "Input/output:",
        "Language and dictionaries:",
        "Conversion:",
        "Rendering policy:",
        "User directives:",
    ] {
        assert!(stdout.contains(heading), "missing help heading {heading}");
    }
    assert!(stdout.find("Input/output:") < stdout.find("Language and dictionaries:"));
    assert!(stdout.find("Language and dictionaries:") < stdout.find("Conversion:"));
    assert!(stdout.find("Conversion:") < stdout.find("Rendering policy:"));
    assert!(stdout.find("Rendering policy:") < stdout.find("User directives:"));
    assert!(stdout.contains("--numerals <NUMERALS>"));
    assert!(stdout.contains("[default: smart]"));
    assert!(stdout.contains("--recovery <RECOVERY>"));
    assert!(stdout.contains("--directives <PATH>"));
}

#[test]
fn rendering_option_selects_parenthesized_output() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--rendering", "hangul-hanja-parens"])
        .write_stdin("漢字\n")
        .assert()
        .success()
        .stdout("한자(漢字)\n");
}

#[test]
fn hanja_variant_set_changes_hanja_output_after_variant_recognition() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--rendering", "original"])
        .write_stdin("芸術\n")
        .assert()
        .success()
        .stdout("藝術\n");

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--rendering",
            "original",
            "--hanja-variant-set",
            "shinjitai",
        ])
        .write_stdin("芸術\n")
        .assert()
        .success()
        .stdout("芸術\n");
}

#[test]
fn ruby_rendering_in_plain_text_falls_back_to_parens() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--rendering", "ruby-on-hangul"])
        .write_stdin("漢字\n")
        .assert()
        .success()
        .stdout("한자(漢字)\n");
}

#[test]
fn ruby_rendering_in_html_emits_ruby_element() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--rendering", "ruby-on-hangul", "--format", "text/html"])
        .write_stdin("<p>漢字</p>")
        .assert()
        .success()
        .stdout("<p><ruby>한자<rp>(</rp><rt>漢字</rt><rp>)</rp></ruby></p>");
}

#[test]
fn original_with_ruby_gloss_uses_ruby_element_in_html_when_required() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--rendering",
            "original",
            "--original-gloss",
            "ruby",
            "--format",
            "text/html",
            "--require-hangul",
            "漢字",
        ])
        .write_stdin("<p>漢字</p>")
        .assert()
        .success()
        .stdout("<p><ruby>漢字<rp>(</rp><rt>한자</rt><rp>)</rp></ruby></p>");
}

#[test]
fn html_preserve_class_flag_preserves_matching_elements() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--html-preserve-class",
            "no-translate",
        ])
        .write_stdin("<div class=\"no-translate\">漢字</div><div>漢字</div>")
        .assert()
        .success()
        .stdout("<div class=\"no-translate\">漢字</div><div>한자</div>");
}

#[test]
fn html_preserve_class_flag_inherits_to_descendants() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--html-preserve-class",
            "no-translate",
        ])
        .write_stdin("<section class=\"no-translate\"><p>漢字</p></section><p>漢字</p>")
        .assert()
        .success()
        .stdout("<section class=\"no-translate\"><p>漢字</p></section><p>한자</p>");
}

#[test]
fn html_preserve_attr_flag_with_value_matches_exact_value() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--html-preserve-attr",
            "translate=no",
        ])
        .write_stdin("<p translate=\"no\">漢字</p><p translate=\"yes\">漢字</p>")
        .assert()
        .success()
        .stdout("<p translate=\"no\">漢字</p><p translate=\"yes\">한자</p>");
}

#[test]
fn html_preserve_attr_flag_without_value_matches_presence() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--html-preserve-attr",
            "data-no-mt",
        ])
        .write_stdin("<p data-no-mt>漢字</p><p>漢字</p>")
        .assert()
        .success()
        .stdout("<p data-no-mt>漢字</p><p>한자</p>");
}

#[test]
fn html_preserve_class_flag_decodes_html_entities_in_attribute_value() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--html-preserve-class",
            "no-translate",
        ])
        .write_stdin("<div class=\"no&#45;translate\">漢字</div><div>漢字</div>")
        .assert()
        .success()
        .stdout("<div class=\"no&#45;translate\">漢字</div><div>한자</div>");
}

#[test]
fn html_preserve_attr_flag_decodes_html_entities_in_attribute_value() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--html-preserve-attr",
            "data-tag=A&B",
        ])
        .write_stdin("<p data-tag=\"A&amp;B\">漢字</p><p data-tag=\"AB\">漢字</p>")
        .assert()
        .success()
        .stdout("<p data-tag=\"A&amp;B\">漢字</p><p data-tag=\"AB\">한자</p>");
}

#[test]
fn html_preserve_flags_compose_or_semantics() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--html-preserve-class",
            "no-translate",
            "--html-preserve-class",
            "skip",
            "--html-preserve-attr",
            "data-no-mt",
        ])
        .write_stdin(
            "<p class=\"skip\">漢字</p><p data-no-mt>漢字</p><p class=\"no-translate\">漢字</p><p>漢字</p>",
        )
        .assert()
        .success()
        .stdout(
            "<p class=\"skip\">漢字</p><p data-no-mt>漢字</p><p class=\"no-translate\">漢字</p><p>한자</p>",
        );
}

#[test]
fn html_preserve_class_rejected_for_plain_text_format() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/plain",
            "--html-preserve-class",
            "no-translate",
        ])
        .write_stdin("漢字\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "--html-preserve-class is only valid with --format text/html",
        ));
}

#[test]
fn html_preserve_attr_rejected_for_plain_text_format() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/plain",
            "--html-preserve-attr",
            "translate=no",
        ])
        .write_stdin("漢字\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "--html-preserve-attr is only valid with --format text/html",
        ));
}

#[test]
fn original_gloss_rejected_without_original_rendering() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--original-gloss", "ruby"])
        .write_stdin("漢字\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "--original-gloss is only valid with --rendering original",
        ));
}

#[test]
fn segmentation_option_selects_eager_longest_match() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n行事\t행사\n行事場\t행사장\n場所\t장소\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--rendering",
            "hangul-hanja-parens",
            "--segmentation",
            "eager",
        ])
        .write_stdin("行事場所\n")
        .assert()
        .success()
        .stdout("행사장(行事場)소(所)\n");
}

#[test]
fn short_segmentation_option_selects_eager_longest_match() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n行事\t행사\n行事場\t행사장\n場所\t장소\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--rendering",
            "hangul-hanja-parens",
            "-s",
            "eager",
        ])
        .write_stdin("行事場所\n")
        .assert()
        .success()
        .stdout("행사장(行事場)소(所)\n");
}

#[test]
fn numeral_option_selects_positional_arabic_conversion() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--numerals",
            "positional-arabic",
        ])
        .write_stdin("二〇一六年\n")
        .assert()
        .success()
        .stdout("2016년\n");
}

#[test]
fn numeral_option_selects_positional_arabic_with_bundled_calendar_entries() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--numerals", "positional-arabic"])
        .write_stdin("二〇二六年 六月 二〇日\n")
        .assert()
        .success()
        .stdout("2026년 6월 20일\n");
}

#[test]
fn numeral_option_selects_smart_conversion() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--no-bundled-dictionaries", "--numerals", "smart"])
        .write_stdin("十一月 一千二百三十四\n")
        .assert()
        .success()
        .stdout("11월 1234\n");
}

#[test]
fn numeral_option_selects_smart_with_bundled_calendar_entries() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--numerals", "smart"])
        .write_stdin("二〇二六年 六月 二〇日 十月\n")
        .assert()
        .success()
        .stdout("2026년 6월 20일 10월\n");
}

#[test]
fn numeral_option_defaults_to_smart_with_bundled_calendar_entries() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .write_stdin("二〇二六年 六月 二〇日 十月\n")
        .assert()
        .success()
        .stdout("2026년 6월 20일 10월\n");
}

#[test]
fn numeral_option_smart_overrides_user_calendar_entries_without_unit_entries() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n六月\t유월\n十月\t시월\n十一月\t십일월\n十二月\t십이월\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--numerals",
            "smart",
        ])
        .write_stdin("二〇二六年 六月 十月 十一月 十二月\n")
        .assert()
        .success()
        .stdout("2026년 6월 10월 11월 12월\n");
}

#[test]
fn numeral_option_smart_keeps_bundled_non_numeric_words() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--numerals", "smart"])
        .write_stdin("北京 一分錢\n")
        .assert()
        .success()
        .stdout("베이징 일푼전\n");
}

#[test]
fn numeral_option_hangul_phonetic_keeps_bundled_calendar_readings() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--numerals", "hangul-phonetic"])
        .write_stdin("六月 十月 十一月\n")
        .assert()
        .success()
        .stdout("유월 시월 십일월\n");
}

#[test]
fn no_bundled_dictionaries_uses_fallback_only_conversion() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--no-bundled-dictionaries")
        .write_stdin("北京 百濟 千里 十長生\n")
        .assert()
        .success()
        .stdout("북경 백제 천리 십장생\n");
}

#[test]
fn ko_kp_preset_uses_north_korean_opendict_and_disables_initial_sound_law() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--preset", "ko-kp"])
        .write_stdin("歷史 來日 勞動\n")
        .assert()
        .success()
        .stdout("력사 래일 로동\n");
}

#[test]
fn no_stdict_flag_is_no_longer_accepted() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--no-stdict")
        .write_stdin("漢字\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("unexpected argument"));
}

#[test]
fn ko_kp_plain_stdin_writes_ready_output_before_eof() {
    assert_plain_stdin_writes_before_eof(["--preset", "ko-kp"], "北\n", "북\n");
}

#[test]
fn html_stdin_writes_complete_block_before_eof() {
    assert_plain_stdin_writes_before_eof(
        [
            "--format",
            "text/html",
            "--no-bundled-dictionaries",
            "--disambiguation",
            "off",
        ],
        "<p>北</p>",
        "<p>북</p>",
    );
}

fn assert_plain_stdin_writes_before_eof<const N: usize>(
    args: [&str; N],
    input: &str,
    expected: &str,
) {
    let mut child = StdCommand::new(assert_cmd::cargo::cargo_bin("gukhanmun"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    let expected_len = expected.len();

    let reader = std::thread::spawn(move || {
        let mut buffer = vec![0; expected_len];
        let result = stdout.read_exact(&mut buffer).map(|()| buffer);
        sender.send(result).unwrap();
    });

    stdin.write_all(input.as_bytes()).unwrap();
    stdin.flush().unwrap();

    let buffer = match receiver.recv_timeout(Duration::from_secs(2)) {
        Ok(result) => result.unwrap(),
        Err(error) => {
            child.kill().unwrap();
            drop(stdin);
            child.wait().unwrap();
            reader.join().unwrap();
            panic!("expected ready output before stdin EOF: {error}");
        }
    };

    drop(stdin);
    let status = child.wait().unwrap();
    reader.join().unwrap();

    assert!(status.success());
    assert_eq!(buffer, expected.as_bytes());
}

#[test]
fn reads_from_file_and_writes_to_output_file() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("input.txt");
    let output = temp.path().join("output.txt");
    fs::write(&input, "北京\n").unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--disambiguation",
            "off",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout("");

    assert_eq!(fs::read_to_string(output).unwrap(), "베이징\n");
}

#[test]
fn same_input_and_output_path_is_replaced_after_successful_conversion() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("text.txt");
    fs::write(&path, "北京\n上海\n").unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--disambiguation",
            "off",
            path.to_str().unwrap(),
            "-o",
            path.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout("");

    assert_eq!(fs::read_to_string(path).unwrap(), "베이징\n상하이\n");
}

#[cfg(unix)]
#[test]
fn same_input_and_output_path_preserves_file_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempdir().unwrap();
    let path = temp.path().join("private.txt");
    fs::write(&path, "北京\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--disambiguation",
            "off",
            path.to_str().unwrap(),
            "-o",
            path.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout("");

    assert_eq!(fs::read_to_string(&path).unwrap(), "베이징\n");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn user_dictionary_overrides_bundled_stdict() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n漢字\t사용자\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
        ])
        .write_stdin("漢字 北京\n")
        .assert()
        .success()
        .stdout("사용자 베이징\n");
}

#[test]
fn default_plain_stdin_preserves_homophone_context_across_lines() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n漢字\t한자\n翰字\t한자\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--dictionary", dictionary.to_str().unwrap()])
        .write_stdin("漢字\n翰字\n")
        .assert()
        .success()
        .stdout("한자(漢字)\n한자(翰字)\n");
}

#[test]
fn disambiguation_off_suppresses_dictionary_homophones() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n漢字\t한자\n翰字\t한자\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
        ])
        .write_stdin("漢字\n")
        .assert()
        .success()
        .stdout("한자\n");
}

#[test]
fn disambiguation_per_document_marks_dictionary_homophones() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n漢字\t한자\n翰字\t한자\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "per-document",
            "--homophone-detection",
            "dictionary-wide",
        ])
        .write_stdin("漢字\n")
        .assert()
        .success()
        .stdout("한자(漢字)\n");
}

#[test]
fn first_occurrence_per_document_clears_repeated_required_hanja() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\trequire_hanja\n漢字\t한자\ttrue\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
            "--first-occurrence",
            "per-document",
        ])
        .write_stdin("漢字 漢字\n")
        .assert()
        .success()
        .stdout("한자(漢字) 한자\n");
}

#[test]
fn first_occurrence_per_section_resets_at_html_headings() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\trequire_hanja\n漢字\t한자\ttrue\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
            "--first-occurrence",
            "per-section",
        ])
        .write_stdin("<h1>漢字</h1><p>漢字</p><h2>漢字</h2>")
        .assert()
        .success()
        .stdout("<h1>한자(漢字)</h1><p>한자</p><h2>한자(漢字)</h2>");
}

#[test]
fn directive_literal_requires_hanja() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--no-bundled-dictionaries", "--require-hanja", "漢字"])
        .write_stdin("漢字 天地\n")
        .assert()
        .success()
        .stdout("한자(漢字) 천지\n");
}

#[test]
fn directive_glob_requires_hangul_in_original_mode() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--rendering",
            "original",
            "--require-hangul-glob",
            "*字",
        ])
        .write_stdin("漢字 天地\n")
        .assert()
        .success()
        .stdout("漢字(한자) 天地\n");
}

#[test]
fn skip_directive_collapses_hangul_primary_renderer() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--rendering",
            "hangul-hanja-parens",
            "--skip-annotation",
            "漢字",
        ])
        .write_stdin("漢字\n")
        .assert()
        .success()
        .stdout("한자\n");
}

#[test]
fn skip_directive_glob_collapses_hanja_primary_renderer() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--rendering",
            "hanja-hangul-parens",
            "--skip-annotation-glob",
            "*字",
        ])
        .write_stdin("漢字 天地\n")
        .assert()
        .success()
        .stdout("漢字 天地(천지)\n");
}

#[test]
fn directives_file_applies_literal_and_glob_rules() {
    let temp = tempdir().unwrap();
    let directives = temp.path().join("directives.tsv");
    fs::write(
        &directives,
        "action\tpattern\tkind\nrequire-hanja\t漢字\tliteral\nrequire-hanja\t*地\tglob\n",
    )
    .unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--disambiguation",
            "off",
            "--directives",
            directives.to_str().unwrap(),
        ])
        .write_stdin("漢字 天地\n")
        .assert()
        .success()
        .stdout("한자(漢字) 천지(天地)\n");
}

#[test]
fn multiple_directives_files_compose_with_inline_directives() {
    let temp = tempdir().unwrap();
    let first = temp.path().join("first.tsv");
    let second = temp.path().join("second.tsv");
    fs::write(
        &first,
        "action\tpattern\tkind\nrequire-hanja\t天地\tliteral\n",
    )
    .unwrap();
    fs::write(
        &second,
        "action\tpattern\tkind\nskip-annotation\t天地\tliteral\n",
    )
    .unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--disambiguation",
            "off",
            "--directives",
            first.to_str().unwrap(),
            "--directives",
            second.to_str().unwrap(),
            "--require-hanja",
            "漢字",
        ])
        .write_stdin("漢字 天地\n")
        .assert()
        .success()
        .stdout("한자(漢字) 천지\n");
}

#[test]
fn malformed_directives_file_reports_path_and_line() {
    let temp = tempdir().unwrap();
    let directives = temp.path().join("directives.tsv");
    fs::write(
        &directives,
        "action\tpattern\tkind\nrequire-hanja\t\tliteral\n",
    )
    .unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--directives", directives.to_str().unwrap()])
        .write_stdin("漢字\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("directives.tsv:2"))
        .stderr(predicate::str::contains("`pattern` must not be empty"));
}

#[test]
fn stdin_streaming_preserves_dictionary_matches_across_chunk_boundaries() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n汽車길\t기찻길\n",
    );
    let prefix = "a".repeat(8189);
    let input = format!("{prefix}汽車길\n");
    let expected = format!("{prefix}기찻길\n");

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
        ])
        .write_stdin(input)
        .assert()
        .success()
        .stdout(expected);
}

#[test]
fn ignore_dictionary_required_hanja_applies_to_all_cli_formats() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\trequire_hanja\n憂鬱症\t우울증\ttrue\n",
    );
    let command = |format, window| {
        let mut command = Command::cargo_bin("gukhanmun").unwrap();
        command.args([
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
            "-f",
            format,
            "--disambiguation",
            window,
        ]);
        command
    };
    command("text/plain", "off")
        .write_stdin("憂鬱症")
        .assert()
        .success()
        .stdout("우울증(憂鬱症)");
    for (format, window, input, expected) in [
        (
            "text/plain",
            "off",
            "憂鬱症\n憂鬱症(우울증) 憂鬱症",
            "우울증\n우울증(憂鬱症) 우울증",
        ),
        ("text/plain", "per-document", "憂鬱症", "우울증"),
        (
            "text/html",
            "off",
            "<p>憂鬱症 <code>憂鬱症</code></p>憂鬱症",
            "<p>우울증 <code>憂鬱症</code></p>우울증",
        ),
        ("text/markdown", "off", "憂鬱症\n", "우울증\n"),
    ] {
        command(format, window)
            .arg("--ignore-dictionary-required-hanja")
            .write_stdin(input)
            .assert()
            .success()
            .stdout(expected);
    }
    command("text/plain", "off")
        .args([
            "--ignore-dictionary-required-hanja",
            "-r",
            "hangul-hanja-parens",
        ])
        .write_stdin("憂鬱症")
        .assert()
        .success()
        .stdout("우울증(憂鬱症)");
}

#[test]
fn annotation_granularity_survives_plain_stream_chunks_and_eof() {
    const FLAGS: [&str; 4] = [
        "--annotation-granularity",
        "hanja-run",
        "-r",
        "ruby-on-hanja",
    ];
    let prefix = "a".repeat(8189) + " ";
    let input = format!("{prefix}半달形\n汽車길");
    let expected = format!("{prefix}半(반)달形(형)\n汽車(기찻)길");
    for window in ["off", "per-document"] {
        Command::cargo_bin("gukhanmun")
            .unwrap()
            .args(FLAGS)
            .args(["--disambiguation", window])
            .write_stdin(input.as_bytes())
            .assert()
            .success()
            .stdout(expected.clone());
    }
}

#[test]
fn annotation_granularity_in_html_and_markdown() {
    const SPLIT: &str = concat!(
        "<ruby>半<rp>(</rp><rt>반</rt><rp>)</rp></ruby>달",
        "<ruby>形<rp>(</rp><rt>형</rt><rp>)</rp></ruby>"
    );
    const FLAGS: [&str; 4] = [
        "--annotation-granularity",
        "hanja-run",
        "-r",
        "ruby-on-hanja",
    ];
    for tag in ["title", "option"] {
        let restricted = format!("<{tag}>半달形</{tag}>");
        let fallback = format!("<{tag}>半(반)달形(형)</{tag}>");
        for tail in ["", "<p>半달形</p>"] {
            Command::cargo_bin("gukhanmun")
                .unwrap()
                .args(FLAGS)
                .args(["-f", "text/html", "--disambiguation", "off"])
                .write_stdin(format!("{restricted}{tail}"))
                .assert()
                .success()
                .stdout(format!("{fallback}{}", tail.replace("半달形", SPLIT)));
        }
    }
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(FLAGS)
        .args(["-f", "text/markdown"])
        .write_stdin("半달形\n")
        .assert()
        .success()
        .stdout(format!("{SPLIT}\n"));
}

#[test]
fn annotation_granularity_keeps_word_default_and_rejects_unknown_values() {
    for args in [vec![], vec!["--annotation-granularity", "word"]] {
        Command::cargo_bin("gukhanmun")
            .unwrap()
            .args(["-r", "hangul-hanja-parens"])
            .args(args)
            .write_stdin("汽車길")
            .assert()
            .success()
            .stdout("기찻길(汽車길)");
    }
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--annotation-granularity", "character"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("hanja-run"));
}

#[test]
fn stdin_reports_invalid_utf8() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .write_stdin(vec![0xff])
        .assert()
        .failure()
        .stderr(predicate::str::contains("failed to read UTF-8 input"));
}

#[test]
fn cdb_user_dictionary_overrides_bundled_stdict() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture_with_format(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukcdb"),
        "hanja\thangul\n漢字\t사용자\n",
        DictionaryFormat::Cdb,
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
        ])
        .write_stdin("漢字 北京\n")
        .assert()
        .success()
        .stdout("사용자 베이징\n");
}

#[test]
fn extensionless_cdb_user_dictionary_loads_from_file_contents() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture_with_format(
        temp.path().join("user.tsv"),
        temp.path().join("user-dict"),
        "hanja\thangul\n漢字\t사용자\n",
        DictionaryFormat::Cdb,
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
        ])
        .write_stdin("漢字 北京\n")
        .assert()
        .success()
        .stdout("사용자 베이징\n");
}

#[test]
fn later_user_dictionary_has_higher_priority_than_earlier_dictionary() {
    let temp = tempdir().unwrap();
    let first = build_dictionary_fixture(
        temp.path().join("first.tsv"),
        temp.path().join("first.gukfst"),
        "hanja\thangul\n漢字\t첫째\n",
    );
    let second = build_dictionary_fixture(
        temp.path().join("second.tsv"),
        temp.path().join("second.gukfst"),
        "hanja\thangul\n漢字\t둘째\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--dictionary",
            first.to_str().unwrap(),
            "--dictionary",
            second.to_str().unwrap(),
        ])
        .write_stdin("漢字\n")
        .assert()
        .success()
        .stdout("둘째\n");
}

#[test]
fn missing_dictionary_path_reports_a_human_readable_error() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--dictionary", "missing.gukfst"])
        .write_stdin("漢字\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("failed to load dictionary"));
}

#[test]
fn format_text_html_converts_html_input() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/html", "--disambiguation", "off"])
        .write_stdin("<p>北京</p>")
        .assert()
        .success()
        .stdout("<p>베이징</p>");
}

#[test]
fn default_strict_recovery_rejects_malformed_html() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--no-bundled-dictionaries",
            "--disambiguation",
            "off",
        ])
        .write_stdin("<p>學校 <1invalid> 北京")
        .assert()
        .failure()
        .stderr(predicate::str::contains("failed to convert HTML fragment"));
}

#[test]
fn recovery_lenient_preserves_malformed_html_and_continues() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--no-bundled-dictionaries",
            "--disambiguation",
            "off",
            "--recovery",
            "lenient",
        ])
        .write_stdin("<p>學校 <1invalid> 北京")
        .assert()
        .success()
        .stdout("<p>학교 <1invalid> 북경");
}

#[test]
fn invalid_recovery_value_is_rejected() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--recovery", "invalid"])
        .write_stdin("漢字\n")
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid value"));
}

#[test]
fn format_text_markdown_converts_markdown_input() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--disambiguation", "off"])
        .write_stdin("# 北京\n")
        .assert()
        .success()
        .stdout("베이징\n======\n");
}

#[test]
fn format_text_markdown_ruby_reference_link_preserves_definition_label() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--rendering", "ruby-on-hanja"])
        .write_stdin("[大韓民國憲法]\n\n[大韓民國憲法]: https://example.com/law\n")
        .assert()
        .success()
        .stdout(
            predicate::str::contains("[<ruby>大韓民國")
                .and(predicate::str::contains("][大韓民國憲法]"))
                .and(predicate::str::contains(
                    "[大韓民國憲法]: https://example.com/law",
                ))
                .and(predicate::str::contains("[]:").not())
                .and(predicate::str::contains("\\[]:").not()),
        );
}

#[test]
fn format_text_markdown_does_not_transform_punctuation() {
    // Hongdown's punctuation options (curly quotes, em dash, ellipsis) must be
    // disabled so non-hanja text content is not unexpectedly mutated.
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown"])
        .write_stdin("\"Hello\" -- world...\n")
        .assert()
        .success()
        .stdout(predicates::str::contains("\"Hello\""))
        .stdout(predicates::str::contains("--"))
        .stdout(predicates::str::contains("..."));
}

#[test]
fn format_text_markdown_gfm_variant_with_space_enables_gfm_extensions() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown; variant=GFM",
            "--disambiguation",
            "off",
        ])
        .write_stdin("~~北京~~\n")
        .assert()
        .success()
        .stdout("~~베이징~~\n");
}

#[test]
fn format_text_markdown_gfm_variant_no_space_enables_gfm_extensions() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown;variant=GFM",
            "--disambiguation",
            "off",
        ])
        .write_stdin("~~北京~~\n")
        .assert()
        .success()
        .stdout("~~베이징~~\n");
}

#[test]
fn format_text_markdown_gfm_variant_extra_whitespace_and_unknown_param() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown;   foo=bar;   variant=GFM",
            "--disambiguation",
            "off",
        ])
        .write_stdin("~~北京~~\n")
        .assert()
        .success()
        .stdout("~~베이징~~\n");
}

#[test]
fn markdown_frontmatter_convert_converts_selected_field_only() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown",
            "--disambiguation",
            "off",
            "--markdown-frontmatter-convert",
            "$.title",
        ])
        .write_stdin("---\ntitle: 北京\nsubtitle: 北京\n---\n\n# 北京\n")
        .assert()
        .success()
        // `title` is converted; `subtitle` keeps its hanja; the body is converted.
        .stdout("---\ntitle: 베이징\nsubtitle: 北京\n---\n베이징\n======\n");
}

#[test]
fn markdown_frontmatter_convert_supports_wildcard_selector() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown",
            "--disambiguation",
            "off",
            "--markdown-frontmatter-convert",
            "$.items[*].text",
        ])
        .write_stdin("---\nitems:\n  - text: 北京\n  - text: 北京\n---\n\nbody\n")
        .assert()
        .success()
        .stdout("---\nitems:\n  - text: 베이징\n  - text: 베이징\n---\nbody\n");
}

#[test]
fn markdown_frontmatter_convert_leaves_non_string_matches_untouched() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown",
            "--disambiguation",
            "off",
            "--markdown-frontmatter-convert",
            "$.count",
        ])
        .write_stdin("---\ncount: 3\ntitle: 北京\n---\n\nbody\n")
        .assert()
        .success()
        // A numeric match is left as-is; an untargeted hanja field is preserved.
        .stdout("---\ncount: 3\ntitle: 北京\n---\nbody\n");
}

#[test]
fn markdown_frontmatter_convert_without_frontmatter_warns_and_converts_body() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown",
            "--disambiguation",
            "off",
            "--markdown-frontmatter-convert",
            "$.title",
        ])
        .write_stdin("# 北京\n")
        .assert()
        .success()
        .stdout("베이징\n======\n")
        .stderr(predicates::str::contains("no YAML front matter"));
}

#[test]
fn markdown_frontmatter_convert_rejects_non_markdown_format() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/plain",
            "--markdown-frontmatter-convert",
            "$.title",
        ])
        .write_stdin("北京\n")
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "--markdown-frontmatter-convert is only valid with --format text/markdown",
        ));
}

#[test]
fn markdown_frontmatter_convert_preserves_empty_frontmatter_block() {
    // An empty front matter block must not be serialised back as a literal
    // `null`.
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/markdown",
            "--disambiguation",
            "off",
            "--markdown-frontmatter-convert",
            "$.title",
        ])
        .write_stdin("---\n---\n\n# 北京\n")
        .assert()
        .success()
        .stdout("---\n---\n베이징\n======\n");
}

#[test]
fn markdown_without_flag_preserves_frontmatter_verbatim() {
    // Front matter is always split off: without a selector it passes through
    // byte-for-byte (its hanja is not converted) while the body is converted.
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--disambiguation", "off"])
        .write_stdin("---\ntitle: 北京\n---\n\n# 北京\n")
        .assert()
        .success()
        .stdout("---\ntitle: 北京\n---\n베이징\n======\n");
}

#[test]
fn markdown_without_flag_preserves_leading_bom_with_frontmatter() {
    // A leading UTF-8 BOM in front of the front matter must survive verbatim
    // passthrough.
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--disambiguation", "off"])
        .write_stdin("\u{feff}---\ntitle: 北京\n---\n\nbody\n")
        .assert()
        .success()
        .stdout("\u{feff}---\ntitle: 北京\n---\nbody\n");
}

#[test]
fn markdown_without_flag_preserves_frontmatter_formatting() {
    // Verbatim passthrough keeps quoting/comments/closing fence style that the
    // parse-and-reserialise path would normalise away.
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--disambiguation", "off"])
        .write_stdin("---\n# a comment\ntitle: \"北京\"\n...\nbody\n")
        .assert()
        .success()
        .stdout("---\n# a comment\ntitle: \"北京\"\n...\nbody\n");
}

#[test]
fn html_extension_infers_html_format() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("doc.html");
    let output = temp.path().join("out.html");
    fs::write(&input, "<p>北京</p>").unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--disambiguation",
            "off",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();

    assert_eq!(fs::read_to_string(output).unwrap(), "<p>베이징</p>");
}

#[test]
fn md_extension_infers_markdown_format() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("doc.md");
    let output = temp.path().join("out.md");
    fs::write(&input, "# 北京\n").unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--disambiguation",
            "off",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();

    assert_eq!(fs::read_to_string(output).unwrap(), "베이징\n======\n");
}

#[test]
fn unknown_extension_falls_back_to_plain_text() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("doc.txt");
    let output = temp.path().join("out.txt");
    fs::write(&input, "北京\n").unwrap();

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--disambiguation",
            "off",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
        ])
        .assert()
        .success();

    assert_eq!(fs::read_to_string(output).unwrap(), "베이징\n");
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 32,
        failure_persistence: None,
        .. ProptestConfig::default()
    })]

    #[test]
    fn non_hanja_multiline_input_is_preserved(input in "[A-Za-z0-9가-힣 .,!?()\\n]{0,256}") {
        let assert = Command::cargo_bin("gukhanmun")
            .unwrap()
            .write_stdin(input.clone())
            .assert()
            .success();

        let output = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
        prop_assert_eq!(output, input);
    }
}

#[test]
fn verbose_flag_long_is_accepted() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--verbose"])
        .write_stdin("漢字\n")
        .assert()
        .success();
}

#[test]
fn verbose_flag_short_is_accepted() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["-v"])
        .write_stdin("漢字\n")
        .assert()
        .success();
}

#[test]
fn verbose_flag_emits_debug_output_to_stderr() {
    let assert = Command::cargo_bin("gukhanmun")
        .unwrap()
        .env_remove("RUST_LOG")
        .args(["--verbose"])
        .write_stdin("漢字\n")
        .assert()
        .success();
    let stderr = String::from_utf8(assert.get_output().stderr.clone()).unwrap();
    assert!(
        stderr.contains("segmentation"),
        "expected segmentation debug event in stderr: {stderr}"
    );
}

fn build_dictionary_fixture(
    input: std::path::PathBuf,
    output: std::path::PathBuf,
    tsv: &str,
) -> std::path::PathBuf {
    build_dictionary_fixture_with_format(input, output, tsv, DictionaryFormat::Fst)
}

fn build_dictionary_fixture_with_format(
    input: std::path::PathBuf,
    output: std::path::PathBuf,
    tsv: &str,
    format: DictionaryFormat,
) -> std::path::PathBuf {
    fs::write(&input, tsv).unwrap();
    build_dictionary(
        &[input],
        &output,
        &BuildOptions {
            format,
            merge: MergePolicy::Error,
            validate: true,
            max_key_bytes: gukhanmun_mkdict::DEFAULT_MAX_KEY_BYTES,
            metadata: BTreeMap::new(),
            rules: Vec::new(),
            allow_unmatched_rules: false,
            relations: Vec::new(),
        },
    )
    .unwrap();
    output
}

#[test]
fn loanwords_follow_presets_and_can_be_overridden() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .write_stdin("香港")
        .assert()
        .success()
        .stdout("홍콩");
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--no-loanwords")
        .write_stdin("香港")
        .assert()
        .success()
        .stdout("샹강");
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--preset", "ko-kp", "--loanwords"])
        .write_stdin("香港")
        .assert()
        .success()
        .stdout("홍콩");
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--loanwords", "--no-loanwords"])
        .assert()
        .failure();
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--loanwords")
        .write_stdin("香港")
        .assert()
        .success()
        .stdout("홍콩");
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--loanwords", "--no-bundled-dictionaries"])
        .write_stdin("香港")
        .assert()
        .failure();
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--preset", "ko-kp"])
        .write_stdin("香港")
        .assert()
        .success()
        .stdout(predicate::str::contains("홍콩").not());
}

#[test]
fn punctuation_profiles_across_cli_formats() {
    for (format, input, expected) in [
        ("text/plain", "가、나。", "가, 나."),
        ("text/html", "<p>가&#12290;나</p>", "<p>가. 나</p>"),
        ("text/html", "가。 <form>나</form>", "가.<form>나</form>"),
    ] {
        Command::cargo_bin("gukhanmun")
            .unwrap()
            .args([
                "--format",
                format,
                "--punctuation",
                "modern",
                "--disambiguation",
                "off",
            ])
            .write_stdin(input)
            .assert()
            .success()
            .stdout(expected);
    }
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--punctuation", "traditional"])
        .write_stdin("가, 나. 〈다〉")
        .assert()
        .success()
        .stdout("가、나。「다」");
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("punctuation.json");
    std::fs::write(&path, r#"{"base":"modern","period":null}"#).unwrap();
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .arg("--punctuation-profile")
        .arg(&path)
        .write_stdin("가、나。 다")
        .assert()
        .success()
        .stdout("가, 나。 다");
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--punctuation", "modern", "--punctuation-profile"])
        .arg(path)
        .assert()
        .failure();
}

#[test]
fn punctuation_survives_cli_chunks_and_markdown_formatting() {
    let prefix = "가".repeat(2730);
    let input = format!("{prefix}。 다음、 끝");
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--punctuation", "modern", "--disambiguation", "off"])
        .write_stdin(input)
        .assert()
        .success()
        .stdout(format!("{prefix}. 다음, 끝"));
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--punctuation", "traditional"])
        .write_stdin("*끝。* 다음\n")
        .assert()
        .success()
        .stdout(predicates::str::contains("<em>끝。</em>다음"));
}

#[test]
fn punctuation_markdown_hard_break_inside_emphasis_survives_hongdown() {
    let output = Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--punctuation", "modern"])
        .write_stdin("**\\\n끝** 다음")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("<strong><br"), "{text}");
    assert!(text.contains("끝</strong> 다음"), "{text}");
}

#[test]
fn punctuation_markdown_preserves_inline_raw_text_through_hongdown() {
    for source in [
        "앞 <script>alert(1);</script> 뒤",
        "앞 <style>.x { color: red; }</style> 뒤",
    ] {
        let output = Command::cargo_bin("gukhanmun")
            .unwrap()
            .args(["--format", "text/markdown", "--punctuation", "modern"])
            .write_stdin(source)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), source);
    }
}

#[test]
fn punctuation_markdown_entity_line_endings_survive_hongdown() {
    let output = Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--punctuation", "modern"])
        .write_stdin("**&#10;[글](dest)** 다음")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.contains("<strong>&#10;[글](dest)</strong> 다음"),
        "{text}"
    );
}

#[test]
fn punctuation_headings_keep_inline_structure_through_hongdown() {
    fn html(source: &str) -> String {
        let mut html = String::new();
        pulldown_cmark::html::push_html(
            &mut html,
            pulldown_cmark::Parser::new_ext(source, pulldown_cmark::Options::ENABLE_STRIKETHROUGH),
        );
        html
    }
    for (profile, source, expected) in [
        ("modern", "# *가。* 다음", "# <em>가.</em> 다음"),
        ("traditional", "# *가。* 다음", "# <em>가。</em>다음"),
        ("modern", "# **가。** 다음", "# <strong>가.</strong> 다음"),
        (
            "traditional",
            "# **가。** 다음",
            "# <strong>가。</strong>다음",
        ),
        ("modern", "# ~~가。~~ 다음", "# <del>가.</del> 다음"),
        (
            "traditional",
            "# [*가。*](d) 다음",
            "# [<em>가。</em>](d)다음",
        ),
        (
            "modern",
            "# \u{e000} *가。* 다음",
            "# \u{e000} <em>가.</em> 다음",
        ),
    ] {
        let output = Command::cargo_bin("gukhanmun")
            .unwrap()
            .args([
                "--format",
                "text/markdown; variant=GFM",
                "--punctuation",
                profile,
            ])
            .write_stdin(source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(html(&text), html(expected), "{source}: {text}");
    }
}
#[test]
fn punctuation_heading_protection_keeps_document_reference_context() {
    let input = "앞 [링크][target]\n\n# *가。* 다음\n\n뒤 [링크][target]\n\n[target]: https://example.com\n";
    let output = Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", "text/markdown", "--punctuation", "traditional"])
        .write_stdin(input)
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new(&text));
    assert!(html.contains("<h1><em>가。</em>다음</h1>"), "{text}");
    assert_eq!(
        html.matches("href=\"https://example.com\"").count(),
        2,
        "{text}"
    );
}

fn markdown_events(markdown: &str) -> Vec<String> {
    let options = pulldown_cmark::Options::ENABLE_TABLES
        | pulldown_cmark::Options::ENABLE_FOOTNOTES
        | pulldown_cmark::Options::ENABLE_STRIKETHROUGH
        | pulldown_cmark::Options::ENABLE_TASKLISTS
        | pulldown_cmark::Options::ENABLE_GFM;
    let mut normalized = Vec::new();
    let mut pending_text = String::new();
    for event in pulldown_cmark::Parser::new_ext(markdown, options) {
        match event {
            pulldown_cmark::Event::Text(text) => pending_text.push_str(&text),
            other => {
                if !pending_text.is_empty() {
                    normalized.push(format!("text:{pending_text:?}"));
                    pending_text.clear();
                }
                normalized.push(format!("{other:?}"));
            }
        }
    }
    if !pending_text.is_empty() {
        normalized.push(format!("text:{pending_text:?}"));
    }
    normalized
}

fn run_markdown(input: &str, format: &str) -> String {
    let assert = Command::cargo_bin("gukhanmun")
        .unwrap()
        .args(["--format", format, "--disambiguation", "off"])
        .write_stdin(input)
        .assert()
        .success();
    String::from_utf8(assert.get_output().stdout.clone()).unwrap()
}

#[test]
fn markdown_output_escapes_source_markup() {
    let input = "a \\<img src=x onerror=alert(1)> b\n\n\
                 c &lt;script&gt;alert(1)&lt;/script&gt; d\n\n\
                 e \\[x\\](y) f\n";
    let output = run_markdown(input, "text/markdown");

    assert!(!output.contains("<img"), "raw image leaked: {output:?}");
    assert!(!output.contains("<script"), "raw script leaked: {output:?}");
    assert_eq!(markdown_events(&output), markdown_events(input));
}

#[test]
fn markdown_output_preserves_distinct_destinations_for_identical_link_text() {
    let input = "[guide](https://example.com/first) [guide](https://example.com/second)\n";
    let output = run_markdown(input, "text/markdown");
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new(&output));
    assert_eq!(
        html,
        "<p><a href=\"https://example.com/first\">guide</a> \
         <a href=\"https://example.com/second\">guide</a></p>\n"
    );
}

#[test]
fn markdown_output_preserves_block_markers_after_hongdown() {
    for input in [
        "a\n\\> b\n",
        "- \\# c\n",
        "a | b\n\\|---|---|\n",
        "# 1\\. 서론\n",
        "## \\- 항목\n",
        "**a**\\![x](y)\n",
        "&#32;`a`\n",
        "a\n\\:-:\n",
        "a&#32;\nb\n",
        "a&#9;\nb\n",
        "\\[*a*\\](https://example.com)\n",
        "\\[\na\n\\](https://example.com)\n",
        "\\[*a*] and [*a*]\n\n[*a*]: https://example.com\n",
        "\\\\\\[*x*\\](https://example.com)\n",
    ] {
        let output = run_markdown(input, "text/markdown; variant=GFM");
        assert_eq!(
            markdown_events(&output),
            markdown_events(input),
            "CLI output did not round-trip for {input:?}: {output:?}"
        );
    }
}

#[test]
fn markdown_output_preserves_gfm_table_escaped_pipe() {
    let input = "| a | b |\n|---|---|\n| c \\| d | e |\n";
    let output = run_markdown(input, "text/markdown; variant=GFM");

    assert!(
        !output.contains("\\\\|"),
        "table pipe was double-escaped: {output:?}"
    );
    assert_eq!(markdown_events(&output), markdown_events(input));
}

// ── GHSA-j87h-8h88-wm6g: dictionary readings must not become markup ──────────

#[test]
fn html_output_escapes_dictionary_readings() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n漢字\t<img src=x onerror=alert(1)>\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
            "--format",
            "text/html",
        ])
        .write_stdin("<p>漢字</p>")
        .assert()
        .success()
        .stdout("<p>&lt;img src=x onerror=alert(1)&gt;</p>");
}

/// The CLI reformats Markdown output with hongdown. hongdown preserves the
/// character references the Markdown writer emits for annotation text, so the
/// reading stays literal after formatting. This test pins that behavior: a
/// hongdown change that decodes the references again would reopen
/// GHSA-j87h-8h88-wm6g on the CLI.
#[test]
fn markdown_output_preserves_annotation_character_references() {
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("user.tsv"),
        temp.path().join("user.gukfst"),
        "hanja\thangul\n漢字\t<img src=x onerror=alert(1)>\n",
    );

    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
            "--format",
            "text/markdown",
        ])
        .write_stdin("漢字\n")
        .assert()
        .success()
        .stdout("&lt;img src=x onerror=alert(1)>\n");
}

#[test]
fn html_directive_reaches_reviewed_alias() {
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--format",
            "text/html",
            "--disambiguation",
            "off",
            "--first-occurrence",
            "per-document",
            "--require-hanja",
            "連絡處",
        ])
        .write_stdin("<p>連絡處 聯絡處</p>")
        .assert()
        .success()
        .stdout("<p>연락처(連絡處) 연락처(聯絡處)</p>");
}

#[test]
fn plain_stream_with_directive_writes_before_eof() {
    // Test alias-aware streaming without charging the full bundled corpus's
    // startup decoding to the two-second before-EOF deadline.
    let temp = tempdir().unwrap();
    let dictionary = build_dictionary_fixture(
        temp.path().join("aliases.tsv"),
        temp.path().join("aliases.gukfst"),
        "hanja\thangul\tcanonical\talias_kind\n連絡處\t연락처\t\t\n聯絡處\t연락처\t連絡處\tlexical\n",
    );
    assert_plain_stdin_writes_before_eof(
        [
            "--no-bundled-dictionaries",
            "--dictionary",
            dictionary.to_str().unwrap(),
            "--disambiguation",
            "off",
            "--first-occurrence",
            "off",
            "--require-hanja",
            "連絡處",
        ],
        "聯絡處\n",
        "연락처(聯絡處)\n",
    );
}

#[test]
fn source_policy_cli_flags_register_cooperative_sources_and_filter_independent_loans() {
    let temp = tempdir().unwrap();
    let reference = build_dictionary_fixture(
        temp.path().join("reference.tsv"),
        temp.path().join("reference.gukfst"),
        "hanja\thangul\n宙名\t가온\n",
    );
    let loanword = build_dictionary_fixture(
        temp.path().join("loanword.tsv"),
        temp.path().join("loanword.gukfst"),
        "hanja\thangul\n宙名\t누리\n",
    );
    for (policy, reference_only, expected) in [
        ("reference-authorized", false, "가온\n"),
        ("reference-first", false, "가온\n"),
        ("loanword-first", false, "누리\n"),
        ("loanword-first", true, "가온\n"),
        ("ordered", true, "누리\n"),
    ] {
        let mut command = Command::cargo_bin("gukhanmun").unwrap();
        command
            .args([
                "--no-bundled-dictionaries",
                "--disambiguation",
                "off",
                "--source-policy",
                policy,
            ])
            .arg("--reference-dictionary")
            .arg(&reference)
            .arg("--loanword-dictionary")
            .arg(&loanword);
        if reference_only {
            command.arg("--reference-only");
        }
        command
            .write_stdin("宙名\n")
            .assert()
            .success()
            .stdout(expected);
    }
}

#[test]
fn dictionary_flag_forces_authored_override_over_binary_reference_role() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("override.tsv");
    let output = temp.path().join("override.gukfst");
    fs::write(&input, "hanja\thangul\n宙名\t다솜\n").unwrap();
    gukhanmun_mkdict::build_dictionary_with_evidence(
        &[input],
        &output,
        &BuildOptions::default(),
        &gukhanmun::DictionaryEvidence {
            schema_version: 1,
            role: gukhanmun::SourceRole::Reference,
            entries: BTreeMap::new(),
        },
    )
    .unwrap();
    let loanword = build_dictionary_fixture(
        temp.path().join("loan.tsv"),
        temp.path().join("loan.gukfst"),
        "hanja\thangul\n宙名\t누리\n",
    );
    Command::cargo_bin("gukhanmun")
        .unwrap()
        .args([
            "--no-bundled-dictionaries",
            "--source-policy",
            "loanword-first",
            "--disambiguation",
            "off",
        ])
        .arg("--loanword-dictionary")
        .arg(loanword)
        .arg("-d")
        .arg(output)
        .write_stdin("宙名\n")
        .assert()
        .success()
        .stdout("다솜\n");
}

#[test]
fn bundled_source_phrases_are_enabled_without_changing_bare_readings() {
    for strategy in ["eager", "lattice"] {
        Command::cargo_bin("gukhanmun")
            .unwrap()
            .args(["--segmentation", strategy, "--disambiguation", "off"])
            .write_stdin("無條件降服 無條件降服하다 무조건 降服 降服 생부에게는 降服되는\n")
            .assert()
            .success()
            .stdout("무조건항복 무조건강복하다 무조건 항복 강복 생부에게는 강복되는\n");
    }
}
