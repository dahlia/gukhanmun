# Gukhanmun: Consumer typing expectations for the installed Python package.
# Copyright (C) 2026–2027  Hong Minhee
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
# GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program.  If not, see <https://www.gnu.org/licenses/>.

from collections.abc import Iterator
from typing import assert_type

from gukhanmun import (
    AnnotationGranularity,
    ConversionStream, Converter, CustomPunctuationProfile, DictionaryEntry, Directives, ErrorCause, ErrorCode,
    DictionaryFormat, GukhanmunError, HtmlOptions, InputFormat, LoadedDictionary, MapDictionarySource, UrlDictionarySource,
    MarkdownOptions, Preset, ResolvedOptions, SourceRole, StopStyle, UNSET, UnsetType, __version__, load_dictionary,
)

assert_type(__version__, str)

entry = DictionaryEntry(hanja="漢字", reading="한자")
dictionary = MapDictionarySource(entries=[entry], role=SourceRole.OVERRIDE)
assert_type(dictionary.entries, tuple[DictionaryEntry, ...])
assert_type(Directives(require_hanja=["漢字"]).require_hanja, tuple[str, ...])
assert_type(HtmlOptions(preserve_classes=["keep"]).preserve_classes, tuple[str, ...])
loaded = assert_type(load_dictionary(dictionary), LoadedDictionary)
converter = Converter(preset=Preset.KO_KR, dictionaries=[loaded, dictionary],
                      annotation_granularity=AnnotationGranularity.HANJA_RUN)
assert_type(converter.convert("漢字"), str)
assert_type(converter.convert("漢字", format=InputFormat.HTML), str)
assert_type(converter.convert("漢字", format=MarkdownOptions(gfm=True)), str)
assert_type(converter.options, ResolvedOptions)
assert_type(converter.options.preset, Preset)
assert_type(converter.options.initial_sound_law, bool)
assert_type(converter.options.annotation_granularity, AnnotationGranularity)
assert_type(Converter(ignore_dictionary_required_hanja=True).options.ignore_dictionary_required_hanja, bool)
assert_type(converter.stream(), ConversionStream)
assert_type(converter.stream(format=MarkdownOptions(gfm=True)).push("漢"), str)
assert_type(converter.stream().finish(), str)
assert_type(converter.convert_iter(["漢", "字"]), Iterator[str])
assert_type(CustomPunctuationProfile(comma=UNSET).comma, StopStyle | None | UnsetType)

def inspect_error(error: GukhanmunError) -> None:
    assert_type(error.code, ErrorCode)
    assert_type(error.message, str)
    assert_type(error.chain, tuple[ErrorCause, ...])

url_source = UrlDictionarySource("https://example.com/dict", DictionaryFormat.FST,
                                 max_bytes=1024, total_timeout=2.0)
assert_type(url_source.max_bytes, int)
assert_type(url_source.total_timeout, float)

from gukhanmun import FileDictionarySource
from gukhanmun.dictionaries import loanwords, opendict_dialect_bytes, stdict


def official_sources() -> None:
    assert_type(stdict(), FileDictionarySource)
    assert_type(stdict(format=DictionaryFormat.CDB), FileDictionarySource)
    assert_type(loanwords(format=DictionaryFormat.FST).format, DictionaryFormat)
    assert_type(opendict_dialect_bytes(), bytes)
    Converter(dictionaries=[stdict(), loanwords()])
