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
use std::io::Write;

use assert_cmd::Command;
use gukhanmun_core::HanjaDictionary;
use gukhanmun_opendict::extract::{
    CategoryWriters, ExtractStats, extract_complete_path_to_files, extract_json_reader_to_files,
    extract_path_to_files,
};
use predicates::str::contains;
use tempfile::tempdir;
use zip::ZipWriter;
use zip::write::FileOptions;

fn general_default_pin_count() -> usize {
    include_str!("../data/defaults.tsv")
        .lines()
        .skip(1)
        .filter(|line| line.starts_with("general\t"))
        .count()
}

#[test]
fn extracts_category_tsvs_from_synthetic_json() {
    let mut general = Vec::new();
    let mut north_korean = Vec::new();
    let mut dialect = Vec::new();
    let mut archaic = Vec::new();
    let stats = extract_json_reader_to_files(
        synthetic_json().as_bytes(),
        CategoryWriters {
            general: &mut general,
            north_korean: &mut north_korean,
            dialect: &mut dialect,
            archaic: &mut archaic,
        },
    )
    .unwrap();

    assert_eq!(
        stats.general,
        ExtractStats {
            items_seen: 7,
            entries_written: 5,
            duplicate_keys: 1,
            skipped_items: 2,
            skipped_default_pins: general_default_pin_count(),
        }
    );
    let general = String::from_utf8(general).unwrap();
    assert_eq!(
        general,
        "hanja\thangul\trequire_hanja\trequire_hangul\tpreference\tsuffix_reading\tsource_ids\n\
         勞動\t노동\tfalse\tfalse\t\t\t\n\
         北京\t베이징\tfalse\tfalse\t\t\t\n\
         歷史\t다른역사\tfalse\tfalse\t1\t\t\n\
         歷史\t역사\tfalse\tfalse\t0\t\t\n\
         색깔論\t색깔론\tfalse\tfalse\t\t\t\n"
    );
    assert!(!general.contains("引\t히끼"));
    assert_eq!(
        String::from_utf8(north_korean).unwrap(),
        "hanja\thangul\trequire_hanja\trequire_hangul\tpreference\tsuffix_reading\tsource_ids\n\
         勞動\t로동\tfalse\tfalse\t\t\t\n\
         歷史\t력사\tfalse\tfalse\t\t\t\n"
    );
    assert_eq!(
        String::from_utf8(dialect).unwrap(),
        "hanja\thangul\trequire_hanja\trequire_hangul\tpreference\tsuffix_reading\tsource_ids\n\
         濟州\t제주\tfalse\tfalse\t\t\t\n"
    );
    assert_eq!(
        String::from_utf8(archaic).unwrap(),
        "hanja\thangul\trequire_hanja\trequire_hangul\tpreference\tsuffix_reading\tsource_ids\n\
         古語\t고어\tfalse\tfalse\t\t\t\n"
    );
}

#[test]
fn extracts_verified_equ_literals_without_stdict_source_corrections() {
    let original = |spelling: &str, language: &str| serde_json::json!({"original_language": spelling, "language_type": language});
    let item = |id: u64, word: &str, originals: Vec<serde_json::Value>| {
        serde_json::json!({
            "target_code": id,
            "wordinfo": {
                "word": word,
                "word_unit": "어휘",
                "original_language_info": originals
            },
            "senseinfo": {"type": "일반어"}
        })
    };
    let dump = serde_json::json!({"channel": {"item": [
        item(332043, "봉쇄", vec![original("封<equ>鎖</equ>", "한자")]),
        item(335366, "봉쇄", vec![original("封<equ>&#x9396;</equ>", "한자")]),
        item(23828, "고식", vec![original("苦<equ>焹</equ>", "한자")]),
        item(512676, "하르샤바르다나-왕", vec![
            original("Har<equ>ṣ</equ>avardhana", "안 밝힘"),
            original("王", "한자"),
        ]),
    ]}});
    let mut general = Vec::new();
    let stats = extract_json_reader_to_files(
        dump.to_string().as_bytes(),
        CategoryWriters {
            general: &mut general,
            north_korean: Vec::new(),
            dialect: Vec::new(),
            archaic: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(stats.general.skipped_items, 2);
    assert_eq!(
        String::from_utf8(general)
            .unwrap()
            .lines()
            .skip(1)
            .collect::<Vec<_>>(),
        ["封鎖\t봉쇄\tfalse\tfalse\t\t\t332043,335366"]
    );
}

#[test]
fn skips_uncovered_words_in_single_japanese_alternatives() {
    let item = |id: u64, word: &str, origins: &[(&str, &str)]| {
        let originals: Vec<_> = origins
            .iter()
            .map(|(language, spelling)| {
                serde_json::json!({"language_type": language, "original_language": spelling})
            })
            .collect();
        serde_json::json!({
            "target_code": id,
            "wordinfo": {"word": word, "word_unit": "어휘", "original_language_info": originals},
            "senseinfo": {"type": "일반어"}
        })
    };
    let items = [
        item(
            1322496,
            "돈코츠-라면",
            &[("일본어", "←donkotsu[豚骨] râmen")],
        ),
        item(
            1538187,
            "돈코츠-라멘",
            &[("일본어", "donkotsu[豚骨] râmen")],
        ),
        item(1538188, "쇼유-라멘", &[("일본어", "shoyu[醤油] râmen")]),
        item(
            3,
            "돈코츠-쇼유-라멘",
            &[("일본어", "donkotsu[豚骨] shôyu râmen")],
        ),
        item(4, "카레-우동-라멘", &[("일본어", "karê udon[饂飩] râmen")]),
        item(
            5,
            "쇼유-미소-라멘",
            &[("일본어", "shoyu[醤油] miso ラーメン")],
        ),
        item(782439, "돈골", &[("한자", "豚骨")]),
        item(922756, "시나노-레드", &[("안 밝힘", "Shinano[信濃] Red")]),
        item(1377127, "차완무시", &[("일본어", "chawanmu[茶碗蒸]shi")]),
        item(383398, "마오-쩌둥", &[("안 밝힘", "Mao Zedong[毛澤東]")]),
        item(
            1493164,
            "돈가스-류",
            &[("일본어", "←ton[豚]kasu"), ("한자", "類")],
        ),
        item(
            2,
            "돈코츠-라멘-류",
            &[("일본어", "donkotsu[豚骨] râmen"), ("한자", "類")],
        ),
        item(
            1,
            "쇼유-라멘",
            &[
                ("일본어", "shoyu[醤油] râmen"),
                ("/(병기)", "/"),
                ("한자", "醤油"),
                ("고유어", "라멘"),
            ],
        ),
    ];
    let input = serde_json::json!({"channel": {"item": items}}).to_string();
    let mut general = Vec::new();
    let stats = extract_json_reader_to_files(
        input.as_bytes(),
        CategoryWriters {
            general: &mut general,
            north_korean: Vec::new(),
            dialect: Vec::new(),
            archaic: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(stats.general.skipped_items, 4);
    let general = String::from_utf8(general).unwrap();
    for (key, reading, id) in [
        ("豚骨", "돈골", 782439),
        ("信濃", "시나노레드", 922756),
        ("茶碗蒸", "차완무시", 1377127),
        ("毛澤東", "마오쩌둥", 383398),
        ("豚類", "돈가스류", 1493164),
        ("豚骨類", "돈코츠라멘류", 2),
        ("醤油라멘", "쇼유라멘", 1),
        ("饂飩", "카레우동라멘", 4),
        ("醤油", "쇼유미소라멘", 5),
    ] {
        assert!(general.contains(&format!("{key}\t{reading}\tfalse\tfalse\t\t\t{id}\n")));
    }
    assert_eq!(stats.general.entries_written, 9);
}

fn east_market_dump(originals: serde_json::Value) -> String {
    serde_json::json!({"channel": {"item": [
        {
            "target_code": 1417307,
            "wordinfo": {
                "word": "히가시카가와-시",
                "word_unit": "어휘",
                "original_language_info": originals
            },
            "senseinfo": {"type": "일반어"}
        },
        {
            "target_code": 381914,
            "wordinfo": {"word": "동시", "word_unit": "어휘", "original_language_info": [
                {"language_type": "한자", "original_language": "東市"}
            ]},
            "senseinfo": {"type": "일반어"}
        }
    ]}})
    .to_string()
}

#[test]
fn coverage_decision_only_removes_the_matching_source_alternative() {
    let foreign =
        serde_json::json!({"language_type": "안 밝힘", "original_language": "Higashi[東]kagawa"});
    let city = serde_json::json!({"language_type": "한자", "original_language": "市"});
    let native = serde_json::json!({"language_type": "한자", "original_language": "東市"});
    let separator = serde_json::json!({"language_type": "/(병기)", "original_language": "/"});
    for (originals, competing_reading) in [
        (serde_json::json!([foreign, city]), false),
        // A separate source alternative independently projects to the same key.
        (serde_json::json!([native, separator, foreign, city]), true),
        // An unrelated original with this source ID must keep its reading.
        (serde_json::json!([native]), true),
    ] {
        let mut general = Vec::new();
        let input = east_market_dump(originals);
        extract_json_reader_to_files(
            input.as_bytes(),
            CategoryWriters {
                general: &mut general,
                north_korean: Vec::new(),
                dialect: Vec::new(),
                archaic: Vec::new(),
            },
        )
        .unwrap();
        let general = String::from_utf8(general).unwrap();
        let rows: Vec<_> = general.lines().skip(1).collect();
        if competing_reading {
            assert_eq!(
                rows,
                [
                    "東市\t동시\tfalse\tfalse\t1\t\t381914",
                    "東市\t히가시카가와시\tfalse\tfalse\t0\t\t1417307",
                ]
            );
        } else {
            assert_eq!(rows, ["東市\t동시\tfalse\tfalse\t\t\t381914"]);
        }
    }
}

#[test]
fn complete_coverage_audit_checks_every_shard_before_writing() {
    let temp = tempdir().unwrap();
    let valid = temp.path().join("2.json");
    fs::write(
        temp.path().join("1.json"),
        east_market_dump(serde_json::json!([
            {"language_type": "한자", "original_language": "東市"}
        ])),
    )
    .unwrap();
    let mut general = Vec::new();
    let writers = || CategoryWriters {
        general: Vec::new(),
        north_korean: Vec::new(),
        dialect: Vec::new(),
        archaic: Vec::new(),
    };
    let error = extract_complete_path_to_files(
        temp.path(),
        CategoryWriters {
            general: &mut general,
            north_korean: Vec::new(),
            dialect: Vec::new(),
            archaic: Vec::new(),
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("general/1417307"));
    assert!(general.is_empty());

    // All shards are considered before declaring an expected decision stale.
    fs::write(
        &valid,
        east_market_dump(serde_json::json!([
            {"language_type": "안 밝힘", "original_language": "Higashi[東]kagawa"},
            {"language_type": "한자", "original_language": "市"}
        ])),
    )
    .unwrap();
    let stats = extract_complete_path_to_files(temp.path(), writers()).unwrap();
    assert_eq!(stats.general.entries_written, 2);
}

#[test]
fn complete_coverage_audit_rejects_a_recategorized_sense() {
    let temp = tempdir().unwrap();
    let mut dump: serde_json::Value = serde_json::from_str(&east_market_dump(serde_json::json!([
        {"language_type": "안 밝힘", "original_language": "Higashi[東]kagawa"},
        {"language_type": "한자", "original_language": "市"}
    ])))
    .unwrap();
    dump["channel"]["item"][0]["senseinfo"]["type"] = serde_json::json!("방언");
    fs::write(temp.path().join("shard.json"), dump.to_string()).unwrap();

    let mut general = Vec::new();
    let mut dialect = Vec::new();
    let error = extract_complete_path_to_files(
        temp.path(),
        CategoryWriters {
            general: &mut general,
            north_korean: Vec::new(),
            dialect: &mut dialect,
            archaic: Vec::new(),
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("general/1417307"));
    assert!(general.is_empty());
    assert!(dialect.is_empty());
}

#[test]
fn curry_udon_does_not_contribute_a_reading_for_bare_udon() {
    let curry_udon = serde_json::json!({
        "target_code": 1373096,
        "wordinfo": {"word": "카레-우동", "word_unit": "어휘", "original_language_info": [
            {"original_language": "karê udon[饂飩]", "language_type": "일본어"}
        ]},
        "senseinfo": {"type": "일반어"}
    });
    let udon = serde_json::json!({
        "target_code": 430435,
        "wordinfo": {"word": "우동", "word_unit": "어휘", "original_language_info": [
            {"original_language": "udon[饂飩]", "language_type": "일본어"}
        ]},
        "senseinfo": {"type": "일반어"}
    });

    let temp = tempdir().unwrap();
    let shards = temp.path().join("shards");
    fs::create_dir(&shards).unwrap();
    let zip_path = temp.path().join("dict.zip");
    let mut zip = ZipWriter::new(fs::File::create(&zip_path).unwrap());
    for (index, items) in [[&curry_udon], [&udon]].into_iter().enumerate() {
        let dump = serde_json::json!({"channel": {"item": items}}).to_string();
        fs::write(shards.join(format!("{index}.json")), &dump).unwrap();
        zip.start_file::<_, ()>(format!("{}.json", 1 - index), FileOptions::default())
            .unwrap();
        zip.write_all(dump.as_bytes()).unwrap();
    }
    zip.finish().unwrap();

    let extract = |path: &std::path::Path| {
        let mut outputs = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let [general, north_korean, dialect, archaic] = &mut outputs;
        let stats = extract_path_to_files(
            path,
            CategoryWriters {
                general,
                north_korean,
                dialect,
                archaic,
            },
        )
        .unwrap();
        let general = std::str::from_utf8(&outputs[0]).unwrap();
        assert_eq!(
            general.lines().skip(1).collect::<Vec<_>>(),
            ["饂飩\t우동\tfalse\tfalse\t\t\t430435"]
        );
        assert_eq!(stats.general.items_seen, 2);
        assert_eq!(stats.general.skipped_items, 1);
        outputs
    };
    assert_eq!(extract(&shards), extract(&zip_path));
}

#[test]
fn curry_udon_exclusion_preserves_other_keys_and_source_records() {
    let input = serde_json::json!({"channel": {"item": [
        {
            "target_code": 1373096,
            "wordinfo": {"word": "카레-우동", "word_unit": "어휘", "original_language_info": [
                {"original_language": "karê udon[饂飩]", "language_type": "일본어"},
                {"original_language": "/", "language_type": "/(병기)"},
                {"original_language": "카레", "language_type": "고유어"},
                {"original_language": "饂飩", "language_type": "한자"}
            ]},
            "senseinfo": {"type": "일반어"}
        },
        {
            "target_code": 1,
            "wordinfo": {"word": "카레-우동", "word_unit": "어휘", "original_language_info": [
                {"original_language": "karê udon[饂飩]", "language_type": "일본어"}
            ]},
            "senseinfo": {"type": "일반어"}
        },
        {
            "target_code": 1373096,
            "wordinfo": {"word": "우동", "word_unit": "어휘", "original_language_info": [
                {"original_language": "udon[饂飩]", "language_type": "일본어"}
            ]},
            "senseinfo": {"type": "일반어"}
        },
        {
            "target_code": 1373096,
            "wordinfo": {"word": "카레-우동", "word_unit": "어휘", "original_language_info": [
                {"original_language": "karê udon[饂飩]", "language_type": "일본어"}
            ]},
            "senseinfo": {"type": "방언"}
        }
    ]}})
    .to_string();
    let mut general = Vec::new();
    let mut dialect = Vec::new();
    let stats = extract_json_reader_to_files(
        input.as_bytes(),
        CategoryWriters {
            general: &mut general,
            north_korean: Vec::new(),
            dialect: &mut dialect,
            archaic: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(stats.general.items_seen, 3);
    assert_eq!(stats.general.skipped_items, 0);
    assert_eq!(
        std::str::from_utf8(&general)
            .unwrap()
            .lines()
            .skip(1)
            .collect::<Vec<_>>(),
        [
            "饂飩\t우동\tfalse\tfalse\t1\t\t1373096",
            "饂飩\t카레우동\tfalse\tfalse\t0\t\t1",
            "카레饂飩\t카레우동\tfalse\tfalse\t\t\t1373096",
        ]
    );
    assert!(
        std::str::from_utf8(&dialect)
            .unwrap()
            .lines()
            .any(|line| line == "饂飩\t카레우동\tfalse\tfalse\t\t\t1373096")
    );
}

#[test]
fn cli_ignores_json_named_subdirectories() {
    let temp = tempdir().unwrap();
    let input_dir = temp.path().join("input");
    let general_path = temp.path().join("general.tsv");
    let north_korean_path = temp.path().join("north-korean.tsv");
    let dialect_path = temp.path().join("dialect.tsv");
    let archaic_path = temp.path().join("archaic.tsv");
    fs::create_dir(&input_dir).unwrap();
    fs::write(input_dir.join("part.json"), synthetic_json()).unwrap();
    fs::create_dir(input_dir.join("nested.json")).unwrap();

    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .args([
            input_dir.to_str().unwrap(),
            "--general-output",
            general_path.to_str().unwrap(),
            "--north-korean-output",
            north_korean_path.to_str().unwrap(),
            "--dialect-output",
            dialect_path.to_str().unwrap(),
            "--archaic-output",
            archaic_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    assert!(
        fs::read_to_string(general_path)
            .unwrap()
            .contains("歷史\t역사")
    );
}

#[test]
fn cli_reads_uppercase_json_extensions_in_directories() {
    let temp = tempdir().unwrap();
    let input_dir = temp.path().join("input");
    let general_path = temp.path().join("general.tsv");
    let north_korean_path = temp.path().join("north-korean.tsv");
    let dialect_path = temp.path().join("dialect.tsv");
    let archaic_path = temp.path().join("archaic.tsv");
    fs::create_dir(&input_dir).unwrap();
    fs::write(input_dir.join("part.JSON"), synthetic_json()).unwrap();

    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .args([
            input_dir.to_str().unwrap(),
            "--general-output",
            general_path.to_str().unwrap(),
            "--north-korean-output",
            north_korean_path.to_str().unwrap(),
            "--dialect-output",
            dialect_path.to_str().unwrap(),
            "--archaic-output",
            archaic_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    assert!(
        fs::read_to_string(general_path)
            .unwrap()
            .contains("歷史\t역사")
    );
}

#[test]
fn cli_extracts_from_zip_archives() {
    let temp = tempdir().unwrap();
    let zip_path = temp.path().join("opendict.zip");
    let general_path = temp.path().join("general.tsv");
    let north_korean_path = temp.path().join("north-korean.tsv");
    let dialect_path = temp.path().join("dialect.tsv");
    let archaic_path = temp.path().join("archaic.tsv");
    let zip_file = fs::File::create(&zip_path).unwrap();
    let mut zip = ZipWriter::new(zip_file);
    zip.start_file::<_, ()>("part.json", FileOptions::default())
        .unwrap();
    zip.write_all(synthetic_json().as_bytes()).unwrap();
    zip.finish().unwrap();

    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .args([
            zip_path.to_str().unwrap(),
            "--general-output",
            general_path.to_str().unwrap(),
            "--north-korean-output",
            north_korean_path.to_str().unwrap(),
            "--dialect-output",
            dialect_path.to_str().unwrap(),
            "--archaic-output",
            archaic_path.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(contains("extraction complete"));

    assert!(
        fs::read_to_string(general_path)
            .unwrap()
            .contains("歷史\t역사")
    );
    assert!(
        fs::read_to_string(north_korean_path)
            .unwrap()
            .contains("歷史\t력사")
    );
    assert!(
        fs::read_to_string(dialect_path)
            .unwrap()
            .contains("濟州\t제주")
    );
    assert!(
        fs::read_to_string(archaic_path)
            .unwrap()
            .contains("古語\t고어")
    );
}

#[test]
fn cli_extracts_from_uppercase_zip_archive_extensions() {
    let temp = tempdir().unwrap();
    let zip_path = temp.path().join("opendict.ZIP");
    let general_path = temp.path().join("general.tsv");
    let north_korean_path = temp.path().join("north-korean.tsv");
    let dialect_path = temp.path().join("dialect.tsv");
    let archaic_path = temp.path().join("archaic.tsv");
    let zip_file = fs::File::create(&zip_path).unwrap();
    let mut zip = ZipWriter::new(zip_file);
    zip.start_file::<_, ()>("part.JSON", FileOptions::default())
        .unwrap();
    zip.write_all(synthetic_json().as_bytes()).unwrap();
    zip.finish().unwrap();

    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .args([
            zip_path.to_str().unwrap(),
            "--general-output",
            general_path.to_str().unwrap(),
            "--north-korean-output",
            north_korean_path.to_str().unwrap(),
            "--dialect-output",
            dialect_path.to_str().unwrap(),
            "--archaic-output",
            archaic_path.to_str().unwrap(),
        ])
        .assert()
        .success();

    assert!(
        fs::read_to_string(general_path)
            .unwrap()
            .contains("歷史\t역사")
    );
}

#[test]
fn bundled_dictionaries_are_partitioned_by_category() {
    let general = gukhanmun_opendict::general();
    let north_korean = gukhanmun_opendict::north_korean();
    let dialect = gukhanmun_opendict::dialect();
    let archaic = gukhanmun_opendict::archaic();

    for (dictionary, tsv) in [
        (general, include_str!("../data/general.tsv")),
        (north_korean, include_str!("../data/north-korean.tsv")),
        (dialect, include_str!("../data/dialect.tsv")),
        (archaic, include_str!("../data/archaic.tsv")),
    ] {
        let aliases = match dictionary {
            _ if std::ptr::eq(dictionary, general) => include_str!("../data/general-aliases.tsv"),
            _ if std::ptr::eq(dictionary, north_korean) => {
                include_str!("../data/north-korean-aliases.tsv")
            }
            _ if std::ptr::eq(dictionary, dialect) => include_str!("../data/dialect-aliases.tsv"),
            _ => include_str!("../data/archaic-aliases.tsv"),
        };
        let keys: std::collections::BTreeSet<_> = tsv
            .lines()
            .skip(1)
            .map(|line| line.split('\t').next().unwrap())
            .chain(
                aliases
                    .lines()
                    .skip(1)
                    .filter(|line| !line.is_empty())
                    .map(|line| line.split('\t').next().unwrap()),
            )
            .collect();
        assert_eq!(dictionary.entry_count(), keys.len() as u64);
        assert_eq!(
            dictionary.max_word_chars(),
            keys.iter().map(|key| key.chars().count()).max()
        );
    }

    assert_eq!(general.lookup("歷史").unwrap().unwrap().reading(), "역사");
    assert_eq!(general.lookup("來日").unwrap().unwrap().reading(), "내일");
    assert_eq!(general.lookup("勞動").unwrap().unwrap().reading(), "노동");

    assert_eq!(
        north_korean.lookup("歷史").unwrap().unwrap().reading(),
        "력사"
    );
    assert_eq!(
        north_korean.lookup("來日").unwrap().unwrap().reading(),
        "래일"
    );
    assert_eq!(
        north_korean.lookup("勞動").unwrap().unwrap().reading(),
        "로동"
    );

    assert_eq!(
        dialect.lookup("一家방답").unwrap().unwrap().reading(),
        "일가방답"
    );
    assert_eq!(archaic.lookup("禮數").unwrap().unwrap().reading(), "례수");
}

fn synthetic_json() -> &'static str {
    r#"
{
  "channel": {
    "item": [
      {
        "wordinfo": {
          "word": "역사",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "歷史", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "일반어" }
      },
      {
        "wordinfo": {
          "word": "다른역사",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "歷史", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "일반어" }
      },
      {
        "wordinfo": {
          "word": "베이징",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "Beijing[北京]", "language_type": "안밝힘" }
          ]
        },
        "senseinfo": { "type": " 일반어 " }
      },
      {
        "wordinfo": {
          "word": "색깔-론",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "색깔", "language_type": "고유어" },
            { "original_language": "論", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "일반어" }
      },
      {
        "wordinfo": {
          "word": "히끼",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "hiki[引]", "language_type": "안밝힘" }
          ]
        },
        "senseinfo": { "type": "일반어" }
      },
      {
        "wordinfo": {
          "word": "전문어",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "專門語", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "전문어" }
      },
      {
        "wordinfo": {
          "word": "로동",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "勞動", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "북한어" }
      },
      {
        "wordinfo": {
          "word": "력사",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "歷史", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "북한어" }
      },
      {
        "wordinfo": {
          "word": "노동",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "勞動", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "일반어" }
      },
      {
        "wordinfo": {
          "word": "제주",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "濟州", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "방언" }
      },
      {
        "wordinfo": {
          "word": "고어",
          "word_unit": "어휘",
          "original_language_info": [
            { "original_language": "古語", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "옛말" }
      },
      {
        "wordinfo": {
          "word": "관용구",
          "word_unit": "관용구",
          "original_language_info": [
            { "original_language": "慣用句", "language_type": "한자" }
          ]
        },
        "senseinfo": { "type": "일반어" }
      }
    ]
  }
}
"#
}

#[test]
fn cli_check_reports_all_drift_without_creating_or_overwriting_outputs() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("input.json");
    fs::write(&input, synthetic_json()).unwrap();
    let paths = ["general.tsv", "north.tsv", "dialect.tsv", "archaic.tsv"]
        .map(|name| temp.path().join(name));
    fs::write(&paths[0], "sentinel").unwrap();
    let mut command = Command::cargo_bin("gukhanmun-opendict-extract").unwrap();
    command
        .arg(&input)
        .args(["--general-output"])
        .arg(&paths[0])
        .arg("--north-korean-output")
        .arg(&paths[1])
        .arg("--dialect-output")
        .arg(&paths[2])
        .arg("--archaic-output")
        .arg(&paths[3])
        .arg("--check")
        .assert()
        .failure()
        .stderr(contains("general.tsv"))
        .stderr(contains("north.tsv"))
        .stderr(contains("dialect.tsv"))
        .stderr(contains("archaic.tsv"));
    assert_eq!(fs::read(&paths[0]).unwrap(), b"sentinel");
    assert!(paths[1..].iter().all(|path| !path.exists()));
    // Malformed source must also leave existing snapshots untouched in write mode.
    fs::write(&input, "{").unwrap();
    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .arg(&input)
        .arg("--general-output")
        .arg(&paths[0])
        .arg("--north-korean-output")
        .arg(&paths[1])
        .arg("--dialect-output")
        .arg(&paths[2])
        .arg("--archaic-output")
        .arg(&paths[3])
        .assert()
        .failure();
    assert_eq!(fs::read(&paths[0]).unwrap(), b"sentinel");
    assert!(paths[1..].iter().all(|path| !path.exists()));
}

#[test]
fn cli_check_audits_source_coverage_even_when_the_tsvs_match() {
    let temp = tempdir().unwrap();
    let shards = temp.path().join("shards");
    fs::create_dir(&shards).unwrap();
    let input = shards.join("shard.json");
    let paths = ["general.tsv", "north.tsv", "dialect.tsv", "archaic.tsv"]
        .map(|name| temp.path().join(name));
    let aliases = temp.path().join("aliases");
    let command = || {
        let mut command = Command::cargo_bin("gukhanmun-opendict-extract").unwrap();
        command
            .arg(&shards)
            .arg("--general-output")
            .arg(&paths[0])
            .arg("--north-korean-output")
            .arg(&paths[1])
            .arg("--dialect-output")
            .arg(&paths[2])
            .arg("--archaic-output")
            .arg(&paths[3])
            .arg("--aliases-dir")
            .arg(&aliases);
        command
    };

    fs::write(
        &input,
        east_market_dump(serde_json::json!([
            {"language_type": "안 밝힘", "original_language": "Higashi[東]kagawa"},
            {"language_type": "한자", "original_language": "市"}
        ])),
    )
    .unwrap();
    command().arg("--audit-coverage").assert().success();
    let expected = paths.each_ref().map(|path| fs::read(path).unwrap());
    let manifest = aliases.join("general-manifest.jsonl");
    let expected_manifest = fs::read(&manifest).unwrap();

    // The changed sense still has the ID, but contributes no candidate.
    fs::write(&input, east_market_dump(serde_json::json!([]))).unwrap();
    command().arg("--check").assert().success();
    command()
        .args(["--check", "--audit-coverage"])
        .assert()
        .failure()
        .stderr(contains("expected source alternative for general/1417307"));
    assert_eq!(paths.map(|path| fs::read(path).unwrap()), expected);
    assert_eq!(fs::read(manifest).unwrap(), expected_manifest);
}

#[test]
fn reordered_shards_and_items_produce_identical_outputs() {
    let temp = tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let value: serde_json::Value = serde_json::from_str(synthetic_json()).unwrap();
    let items = value["channel"]["item"].as_array().unwrap();
    for (index, item) in items.iter().enumerate() {
        let dump = serde_json::json!({"channel": {"item": [item]}}).to_string();
        fs::write(first.join(format!("{index:03}.json")), &dump).unwrap();
        fs::write(
            second.join(format!("{:03}.json", items.len() - index)),
            &dump,
        )
        .unwrap();
    }
    let extract = |path: &std::path::Path| {
        let mut outputs = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let [general, north_korean, dialect, archaic] = &mut outputs;
        extract_path_to_files(
            path,
            CategoryWriters {
                general,
                north_korean,
                dialect,
                archaic,
            },
        )
        .unwrap();
        outputs
    };
    assert_eq!(extract(&first), extract(&second));
}

#[test]
fn all_category_candidates_roundtrip_through_fst_and_cdb() {
    use gukhanmun_mkdict::{BuildOptions, DictionaryFormat, MergePolicy, build_dictionary};
    use std::collections::BTreeMap;
    let temp = tempdir().unwrap();
    for (category, fst) in [
        ("general", gukhanmun_opendict::general()),
        ("north-korean", gukhanmun_opendict::north_korean()),
        ("dialect", gukhanmun_opendict::dialect()),
        ("archaic", gukhanmun_opendict::archaic()),
    ] {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        let input = data.join(format!("{category}.tsv"));
        let aliases = data.join(format!("{category}-aliases.tsv"));
        let relations = data.join(format!("{category}-relations.tsv"));
        let output = temp.path().join(format!("{category}.cdb"));
        let mut inputs = vec![input];
        if aliases.exists() {
            inputs.push(aliases);
        }
        let relations = if relations.exists() {
            vec![relations]
        } else {
            Vec::new()
        };
        build_dictionary(
            &inputs,
            &output,
            &BuildOptions {
                format: DictionaryFormat::Cdb,
                merge: MergePolicy::Error,
                validate: true,
                relations,
                ..BuildOptions::default()
            },
        )
        .unwrap();
        let cdb = gukhanmun_cdb::CdbDictionary::open(&output).unwrap();
        let entries = |dictionary: &dyn HanjaDictionary| {
            dictionary
                .candidate_entries()
                .unwrap()
                .map(|entry| (entry.hanja, entry.candidates))
                .collect::<BTreeMap<_, _>>()
        };
        let fst_entries = entries(fst);
        assert_eq!(fst_entries, entries(&cdb), "{category}");
        if category == "general" {
            for (key, reading) in [("饂飩", "우동"), ("東市", "동시"), ("豚骨", "돈골")]
            {
                let [candidate] = fst_entries[key].as_slice() else {
                    panic!("the general dictionary should have exactly one candidate for {key}");
                };
                assert_eq!(candidate.reading, reading);
            }
            let candidates = fst_entries["保安"].as_slice();
            let [default, alternate] = candidates else {
                panic!("the general dictionary should retain both readings of 保安");
            };
            assert_eq!(default.reading, "보안");
            assert_eq!(alternate.reading, "호안");
            assert!(!fst_entries.contains_key("醤油"));
        }
    }
}

#[test]
fn actual_candidates_preserve_defaults_priority_homophones_and_streaming() {
    use gukhanmun_core::{
        ChainDictionary, ContextWindow, Engine, EngineOptions, HomophoneDetection, InputToken,
        MapDictionary, OutputToken, PlainScopeData, RenderMode, SegmentationStrategy,
        mark_homophones_with_detection, process_tokens_with_options, read_plain_text,
        render_tokens, write_plain_text,
    };
    let general = gukhanmun_opendict::general();
    let north = gukhanmun_opendict::north_korean();
    assert_eq!(
        general
            .lookup("俳句")
            .unwrap()
            .unwrap()
            .candidates()
            .as_slice()
            .len(),
        2
    );
    assert_eq!(general.lookup("俳句").unwrap().unwrap().reading(), "하이쿠");
    assert_eq!(
        write_plain_text(render_tokens(
            gukhanmun_core::process_tokens(
                read_plain_text("情報 保安 系列 系列는 大同은"),
                general
            ),
            RenderMode::HangulOnly,
        )),
        "정보 보안 계열 게이레츠는 대동은",
    );
    assert!(general.has_homophone("假語", "존마게"));
    // The unselected 丁髷 → 촌마게 must not introduce a homophone for
    // a separate user entry. Isolate it from genuine homophones in the corpus.
    assert!(!general.has_homophone("假語", "촌마게"));
    let mut probe = MapDictionary::new();
    probe.insert("假語", "촌마게");
    let mut homophones = ChainDictionary::new();
    homophones.push(&probe as &dyn HanjaDictionary);
    homophones.push(general as &dyn HanjaDictionary);
    let marked = mark_homophones_with_detection(
        gukhanmun_core::process_tokens(read_plain_text("假語"), &homophones),
        &homophones,
        ContextWindow::PerDocument,
        HomophoneDetection::DictionaryWide,
    );
    assert!(
        !marked
            .iter()
            .any(|t| matches!(t,OutputToken::Annotated(a) if a.homophone))
    );
    for (dictionaries, expected, count) in [
        (vec![north as &dyn HanjaDictionary, general], "계치", 2),
        (vec![general as &dyn HanjaDictionary, north], "해치", 1),
    ] {
        let mut chain = ChainDictionary::new();
        for dictionary in dictionaries {
            chain.push(dictionary);
        }
        let selected = chain.candidate_matches_at("齘齒").next().unwrap();
        assert_eq!(selected.candidates.as_slice().len(), count);
        assert_eq!(selected.select_default().reading, expected);
    }
    for input in ["俳句 排球", "1990年代 1998年度", "비率 年率 年"] {
        let mut baseline = None;
        for segmentation in [SegmentationStrategy::Eager, SegmentationStrategy::Lattice] {
            let options = EngineOptions {
                segmentation,
                ..EngineOptions::default()
            };
            let expected = write_plain_text(render_tokens(
                process_tokens_with_options(
                    [InputToken::<PlainScopeData>::Text(input.into())],
                    general,
                    options,
                ),
                RenderMode::HangulHanjaParens,
            ));
            if let Some(ref baseline) = baseline {
                assert_eq!(&expected, baseline);
            } else {
                baseline = Some(expected.clone());
            }
            for split in input.char_indices().map(|(i, _)| i).chain([input.len()]) {
                let mut engine = Engine::<PlainScopeData, _>::with_options(general, options);
                let mut tokens = engine.push_token(InputToken::Text(input[..split].into()));
                tokens.extend(engine.push_token(InputToken::Text(input[split..].into())));
                tokens.extend(engine.finish());
                assert_eq!(
                    write_plain_text(render_tokens(tokens, RenderMode::HangulHanjaParens)),
                    expected,
                    "{input} split {split} {segmentation:?}"
                );
            }
        }
    }
}

#[test]
fn pin_drift_validation_leaves_every_library_writer_untouched() {
    for (key, category) in [("俳句", "일반어"), ("齘齒", "북한어")] {
        let input = serde_json::json!({"channel": {"item": [{
            "target_code": 1,
            "wordinfo": {"word":"새로운독음", "word_unit":"어휘", "original_language_info": [
                {"original_language":key, "language_type":"한자"}]},
            "senseinfo": {"type":category}
        }, {
            "target_code": 2,
            "wordinfo": {"word":"갑을", "word_unit":"어휘", "original_language_info": [
                {"original_language":"甲乙", "language_type":"한자"}]},
            "senseinfo": {"type":"일반어"}
        }]}})
        .to_string();
        let mut outputs = [
            b"first".to_vec(),
            b"second".to_vec(),
            b"third".to_vec(),
            b"fourth".to_vec(),
        ];
        let before = outputs.clone();
        let [general, north_korean, dialect, archaic] = &mut outputs;
        let error = extract_json_reader_to_files(
            input.as_bytes(),
            CategoryWriters {
                general,
                north_korean,
                dialect,
                archaic,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("candidate set changed"));
        assert_eq!(outputs, before, "{category}/{key}");
    }
}

#[test]
fn partial_pinned_keys_allow_known_readings_but_full_inputs_require_signatures() {
    let dump = |readings: &[&str]| {
        serde_json::json!({"channel": {"item": readings.iter().enumerate().map(|(id, word)| {
            serde_json::json!({
                "target_code": id + 1,
                "wordinfo": {"word": word, "word_unit": "어휘", "original_language_info": [
                    {"original_language": "七分", "language_type": "한자"}]},
                "senseinfo": {"type": "일반어"}
            })
        }).collect::<Vec<_>>()}})
        .to_string()
    };
    let temp = tempdir().unwrap();
    let path = temp.path().join("shard.json");
    for reading in ["시치부", "칠분"] {
        let input = dump(&[reading]);
        fs::write(&path, &input).unwrap();
        for from_path in [false, true] {
            let mut general = Vec::new();
            let writers = CategoryWriters {
                general: &mut general,
                north_korean: Vec::new(),
                dialect: Vec::new(),
                archaic: Vec::new(),
            };
            let stats = if from_path {
                extract_path_to_files(&path, writers)
            } else {
                extract_json_reader_to_files(input.as_bytes(), writers)
            }
            .unwrap();
            assert_eq!(
                stats.general.skipped_default_pins,
                general_default_pin_count()
            );
            assert!(
                String::from_utf8(general)
                    .unwrap()
                    .contains(&format!("七分\t{reading}\tfalse\tfalse\t\t\t1\n"))
            );
        }
        let mut general = b"sentinel".to_vec();
        let error = extract_path_to_files(
            temp.path(),
            CategoryWriters {
                general: &mut general,
                north_korean: Vec::new(),
                dialect: Vec::new(),
                archaic: Vec::new(),
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("candidate set changed"));
        assert_eq!(general, b"sentinel");
    }
    let input = dump(&["시치부", "칠분"]);
    let mut general = Vec::new();
    let stats = extract_json_reader_to_files(
        input.as_bytes(),
        CategoryWriters {
            general: &mut general,
            north_korean: Vec::new(),
            dialect: Vec::new(),
            archaic: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(
        stats.general.skipped_default_pins,
        general_default_pin_count() - 1
    );
    let output = String::from_utf8(general).unwrap();
    assert!(output.contains("七分\t시치부\tfalse\tfalse\t0\t\t1\n"));
    assert!(output.contains("七分\t칠분\tfalse\tfalse\t1\t\t2\n"));
}

#[test]
fn partial_pinned_positional_key_accepts_initial_without_its_suffix_record() {
    let input = serde_json::json!({"channel": {"item": [{
        "target_code": 1,
        "wordinfo": {"word": "연대", "word_unit": "어휘", "original_language_info": [
            {"original_language": "年代", "language_type": "한자"}]},
        "senseinfo": {"type": "일반어"}
    }]}})
    .to_string();
    let mut general = Vec::new();
    let stats = extract_json_reader_to_files(
        input.as_bytes(),
        CategoryWriters {
            general: &mut general,
            north_korean: Vec::new(),
            dialect: Vec::new(),
            archaic: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(
        stats.general.skipped_default_pins,
        general_default_pin_count()
    );
    assert!(
        String::from_utf8(general)
            .unwrap()
            .contains("年代\t연대\tfalse\tfalse\t\t\t1\n")
    );
}

#[test]
fn alias_extraction_writes_per_category_files() {
    use std::fs;
    use tempfile::tempdir;

    let temp = tempdir().unwrap();
    let input = temp.path().join("dump.json");
    let dump = serde_json::json!({"channel": {"item": [
        {"target_code": 1, "wordinfo": {"word": "기념", "word_unit": "어휘", "original_language_info": [
            {"original_language": "紀念", "language_type": "한자"},
            {"original_language": "/", "language_type": "/(병기)"},
            {"original_language": "記念", "language_type": "한자"}
        ]}, "senseinfo": {"type": "일반어"}},
        {"target_code": 2, "wordinfo": {"word": "기념-관", "word_unit": "어휘", "original_language_info": [
            {"original_language": "紀念館", "language_type": "한자"}
        ]}, "senseinfo": {"type": "일반어"}},
        {"target_code": 3, "wordinfo": {"word": "기념-관", "word_unit": "어휘", "original_language_info": [
            {"original_language": "紀念館", "language_type": "한자"}
        ]}, "senseinfo": {"type": "방언"}},
        {"target_code": 4, "wordinfo": {"word": "기념", "word_unit": "어휘", "original_language_info": [
            {"original_language": "紀念", "language_type": "한자"},
            {"original_language": "/", "language_type": "/(병기)"},
            {"original_language": "記念", "language_type": "한자"}
        ]}, "senseinfo": {"type": "방언"}}
    ]}});
    fs::write(&input, dump.to_string()).unwrap();
    let mut general = Vec::new();
    let mut north = Vec::new();
    let mut dialect = Vec::new();
    let mut archaic = Vec::new();
    let (_, outputs) = gukhanmun_opendict::extract::extract_path_to_all_files(
        &input,
        gukhanmun_opendict::extract::CategoryWriters {
            general: &mut general,
            north_korean: &mut north,
            dialect: &mut dialect,
            archaic: &mut archaic,
        },
    )
    .unwrap();
    let general = &outputs[&gukhanmun_opendict::extract::Category::General];
    assert!(
        String::from_utf8_lossy(&general.aliases)
            .contains("記念館\t기념관\tfalse\tfalse\t10\t\t紀念館\trecognition\t紀念>記念")
    );
    let dialect = &outputs[&gukhanmun_opendict::extract::Category::Dialect];
    assert!(String::from_utf8_lossy(&dialect.aliases).contains("記念館\t기념관"));
}

#[test]
fn cli_alias_dir_writes_and_checks_without_overwriting() {
    let temp = tempdir().unwrap();
    let input = temp.path().join("dump.json");
    let general = temp.path().join("general.tsv");
    let north = temp.path().join("north-korean.tsv");
    let dialect = temp.path().join("dialect.tsv");
    let archaic = temp.path().join("archaic.tsv");
    let alias_dir = temp.path().join("aliases");
    fs::write(
        &input,
        serde_json::json!({"channel": {"item": [
            {"target_code": 1, "wordinfo": {"word": "기념", "word_unit": "어휘", "original_language_info": [
                {"original_language": "紀念", "language_type": "한자"},
                {"original_language": "/", "language_type": "/(병기)"},
                {"original_language": "記念", "language_type": "한자"}
            ]}, "senseinfo": {"type": "일반어"}},
            {"target_code": 2, "wordinfo": {"word": "기념-관", "word_unit": "어휘", "original_language_info": [
                {"original_language": "紀念館", "language_type": "한자"}
            ]}, "senseinfo": {"type": "일반어"}}
        ]}})
        .to_string(),
    )
    .unwrap();
    let args = [
        input.to_str().unwrap(),
        "--general-output",
        general.to_str().unwrap(),
        "--north-korean-output",
        north.to_str().unwrap(),
        "--dialect-output",
        dialect.to_str().unwrap(),
        "--archaic-output",
        archaic.to_str().unwrap(),
        "--aliases-dir",
        alias_dir.to_str().unwrap(),
    ];
    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .args(args)
        .assert()
        .success();
    let general_aliases = alias_dir.join("general-aliases.tsv");
    assert!(
        fs::read_to_string(&general_aliases)
            .unwrap()
            .contains("記念館\t기념관")
    );
    for category in ["general", "north-korean", "dialect", "archaic"] {
        for suffix in ["aliases.tsv", "relations.tsv", "manifest.jsonl"] {
            assert!(
                alias_dir.join(format!("{category}-{suffix}")).exists(),
                "{category}-{suffix} was not written"
            );
        }
    }

    fs::write(&general_aliases, "stale\n").unwrap();
    let mut check_args = args.to_vec();
    check_args.push("--check");
    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .args(&check_args)
        .assert()
        .failure();
    assert_eq!(fs::read_to_string(&general_aliases).unwrap(), "stale\n");

    fs::remove_file(&general_aliases).unwrap();
    Command::cargo_bin("gukhanmun-opendict-extract")
        .unwrap()
        .args(&check_args)
        .assert()
        .failure();
    assert!(!general_aliases.exists());
}
