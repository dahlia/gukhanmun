gukhanmun-mkdict
================

[![crates.io][crates.io badge]][crates.io]
[![License: GPL-3.0-only][GPL badge]][GPL]

Command-line tool that compiles hanja dictionary source data into Gukhanmun's
binary dictionary formats (FST or CDB). The typical input is a tab-separated
file with a hanja key in the first column and a hangul reading in the second.

[crates.io badge]: https://img.shields.io/crates/v/gukhanmun-mkdict?logo=rust
[crates.io]: https://crates.io/crates/gukhanmun-mkdict
[GPL badge]: https://img.shields.io/crates/l/gukhanmun-mkdict
[GPL]: https://www.gnu.org/licenses/gpl-3.0.html


Installation
------------

The `gukhanmun-mkdict` binary is bundled alongside `gukhanmun`, so installing
the CLI via mise, WinGet, npm (`@gukhanmun/cli`), pipx or uv
(`gukhanmun-cli`), or from a prebuilt release archive installs the builder too,
with no Rust toolchain required:

<https://github.com/dahlia/gukhanmun/releases>

With a Rust toolchain, you can also install it from crates.io:

~~~~ sh
cargo install gukhanmun-mkdict
~~~~


Input format
------------

The input TSV must have a header row with `hanja` and `hangul` columns:

~~~~ tsv
hanja	hangul	require_hanja	require_hangul
漢字	한자	false	false
北京	베이징	false	false
學校	학교	true	false
~~~~

The `require_hanja` and `require_hangul` columns are optional and default to
`false`. Set `require_hanja` to `true` to keep the source hanja visible, or
`require_hangul` to `true` to include a hangul gloss in the original-script
rendering mode.

CSV and JSON Lines input are also accepted; the tool infers the input format
from the file extension. `--format` selects the output format, `fst` or `cdb`.


Usage
-----

~~~~ sh
# Compile to FST (default):
gukhanmun-mkdict --output stdict.gukfst words.tsv

# Compile to CDB:
gukhanmun-mkdict --format cdb --output stdict.gukcdb words.tsv

# Multiple input files (merged in order):
gukhanmun-mkdict --output combined.gukfst base.tsv overrides.tsv

# Attach metadata:
gukhanmun-mkdict --output stdict.gukfst \
    --metadata source="Standard Korean Language Dictionary" \
    --metadata built=$(date -I) \
    words.tsv

# Write the dictionary and verify every entry round-trips:
gukhanmun-mkdict --validate --output stdict.gukfst words.tsv
~~~~


Merge policies
--------------

When two input files contain the same key, `--merge` controls the outcome:
`error` (the default) rejects duplicates, `last-wins` keeps the last value,
and `first-wins` keeps the first.


License
-------

GPL-3.0-only. See *LICENSE* at the repository root.
