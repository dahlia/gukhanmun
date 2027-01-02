---
links:
  '#103': https://github.com/dahlia/gukhanmun/pull/103
  '#104': https://github.com/dahlia/gukhanmun/pull/104
  '#106': https://github.com/dahlia/gukhanmun/pull/106
  '#93': https://github.com/dahlia/gukhanmun/issues/93
  '#94': https://github.com/dahlia/gukhanmun/issues/94
  '#97': https://github.com/dahlia/gukhanmun/pull/97
  '#98': https://github.com/dahlia/gukhanmun/issues/98
  '#99': https://github.com/dahlia/gukhanmun/issues/99
---
 -  Changed 96 default readings in the general *Open Korean Dictionary* data.
    When this dictionary supplies the entry, `保安` now reads `보안` and
    `橫濱` reads `요코하마`. Other readings remain available as candidates.
    [[#99], [#106]]
 -  Fixed Markdown output changing link destinations when multiple links
    have the same text.
 -  Fixed compounds being split in the wrong place when two segmentations
    scored the same.  `靑年代表` now converts to `청년대표` and `老年會` to
    `노년회`, instead of `청연대표` and `노연회`.
    [[#93], [#104] by Lee ByeongJun\]
 -  Made lattice readings and annotation spans independent of input chunk
    boundaries within a conversion span when streaming plain text.  Long
    spans with hanja and no spaces can take longer to emit and use more
    memory.  [[#104]]
 -  Fixed the general *Open Korean Dictionary* reading of `東市` to `동시`.
    [[#98], [#103]]
 -  Fixed the general *Open Korean Dictionary* reading of `豚骨` to `돈골` and
    removed the partial `醤油` entry for `쇼유라멘`.
    [[#98], [#103]]
 -  Fixed the general *Open Korean Dictionary* reading of `饂飩` to `우동`.
    Mixed text such as `카레饂飩` now converts to `카레우동`.
    [[#94], [#97]]
