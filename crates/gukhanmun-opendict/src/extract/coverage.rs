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

use std::collections::BTreeMap;

use gukhanmun_dict_extract::{OriginalKey, OriginalLanguageInfo, normalize_word, original_keys};

use super::{Category, Error, Result};

#[derive(Default)]
pub(super) struct CoverageTable {
    decisions: BTreeMap<u64, Vec<Decision>>,
}

struct Decision {
    category: Category,
    reading: String,
    originals: Vec<OriginalLanguageInfo>,
    key: String,
    line: usize,
    seen: bool,
    matched: bool,
    applied: bool,
}

impl CoverageTable {
    pub(super) fn parse(text: &str) -> Result<Self> {
        let mut lines = text.lines();
        if lines.next() != Some("category\tsense_id\treading\toriginals\tkey\tsource\treason") {
            return Err(Error::CoverageDecision(
                "invalid coverage table header".into(),
            ));
        }

        let mut table = Self::default();
        for (index, row) in lines.enumerate() {
            let line = index + 2;
            let invalid = || Error::CoverageDecision(format!("invalid row at line {line}"));
            let fields: Vec<_> = row.split('\t').collect();
            let [category, sense, reading, originals, key, source, reason] = fields.as_slice()
            else {
                return Err(invalid());
            };
            let category = Category::from_id(category).ok_or_else(invalid)?;
            let sense = sense.parse::<u64>().map_err(|_| invalid())?;
            let originals: Vec<OriginalLanguageInfo> =
                serde_json::from_str(originals).map_err(|_| invalid())?;
            if sense == 0
                || [reading, key, source, reason]
                    .iter()
                    .any(|s| s.trim().is_empty())
                || normalize_word(reading.trim()) != *reading
                || originals.is_empty()
                || originals.iter().any(|piece| {
                    piece.original_language.as_deref().is_none_or(str::is_empty)
                        || piece.language_type.as_deref().is_none_or(str::is_empty)
                })
            {
                return Err(invalid());
            }

            if original_keys(&originals).is_none_or(|keys| {
                !keys
                    .iter()
                    .any(|candidate| candidate.key == *key && candidate.originals == originals)
            }) {
                return Err(invalid());
            }

            let group = table.decisions.entry(sense).or_default();
            if group.iter().any(|other| {
                other.category == category
                    && other.reading == *reading
                    && other.originals == originals
                    && other.key == *key
            }) {
                return Err(Error::CoverageDecision(format!(
                    "duplicate coverage decision at line {line}"
                )));
            }
            group.push(Decision {
                category,
                reading: (*reading).into(),
                originals,
                key: (*key).into(),
                line,
                seen: false,
                matched: false,
                applied: false,
            });
        }
        Ok(table)
    }

    pub(super) fn observe(&mut self, sense: Option<u64>) {
        if let Some(group) = sense.and_then(|sense| self.decisions.get_mut(&sense)) {
            for decision in group {
                decision.seen = true;
            }
        }
    }

    pub(super) fn suppress(
        &mut self,
        category: Category,
        sense: Option<u64>,
        reading: &str,
        candidate: &OriginalKey<'_>,
        excluded_by_rule: bool,
    ) -> bool {
        let Some(group) = sense.and_then(|sense| self.decisions.get_mut(&sense)) else {
            return false;
        };
        let Some(decision) = group.iter_mut().find(|decision| {
            decision.category == category
                && decision.reading == reading
                && decision.originals == candidate.originals
                && decision.key == candidate.key
        }) else {
            return false;
        };

        decision.matched = true;
        decision.applied |= !excluded_by_rule;
        true
    }

    pub(super) fn audit(&self, strict: bool) -> Result<()> {
        for (&sense, group) in &self.decisions {
            for decision in group {
                let category = decision.category;
                if decision.seen && !decision.matched {
                    let message = format!(
                        "expected source alternative for {}/{sense}, key `{}` (line {})",
                        category.id(),
                        decision.key,
                        decision.line,
                    );
                    if strict {
                        return Err(Error::CoverageDecision(message));
                    }
                    tracing::warn!("{message}");
                } else if strict && !decision.seen {
                    tracing::warn!(
                        category = category.id(),
                        sense,
                        key = decision.key,
                        "coverage source sense is absent"
                    );
                } else if strict && decision.matched && !decision.applied {
                    tracing::warn!(
                        category = category.id(),
                        sense,
                        key = decision.key,
                        "coverage decision is redundant with extraction rules"
                    );
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "category\tsense_id\treading\toriginals\tkey\tsource\treason";
    const ROW: &str = concat!(
        "general\t123\t돈코츠라멘\t",
        r#"[{"language_type":"일본어","original_language":"donkotsu[豚骨] râmen"}]"#,
        "\t豚骨\tsource\treason",
    );

    #[test]
    fn rejects_duplicate_decisions() {
        assert!(matches!(
            CoverageTable::parse(&format!("{HEADER}\n{ROW}\n{ROW}\n")),
            Err(Error::CoverageDecision(message)) if message.contains("duplicate")
        ));
    }

    #[test]
    fn audit_distinguishes_redundancy_from_source_drift() {
        let mut table = CoverageTable::parse(&format!("{HEADER}\n{ROW}\n")).unwrap();
        table.observe(Some(123));
        assert!(table.audit(true).is_err());

        let originals = [OriginalLanguageInfo {
            language_type: Some("일본어".into()),
            original_language: Some("donkotsu[豚骨] râmen".into()),
        }];
        let keys = original_keys(&originals).unwrap();
        assert!(table.suppress(Category::General, Some(123), "돈코츠라멘", &keys[0], true));
        table.audit(true).unwrap();
        let decision = &table.decisions[&123][0];
        assert!(decision.matched);
        assert!(!decision.applied);
    }
}
