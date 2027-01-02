---
links:
  '#103': https://github.com/dahlia/gukhanmun/pull/103
  '#106': https://github.com/dahlia/gukhanmun/pull/106
  '#94': https://github.com/dahlia/gukhanmun/issues/94
  '#97': https://github.com/dahlia/gukhanmun/pull/97
  '#98': https://github.com/dahlia/gukhanmun/issues/98
  '#99': https://github.com/dahlia/gukhanmun/issues/99
---
 -  Changed 96 default readings in the general *Open Korean Dictionary* data.
    When this dictionary supplies the entry, `保安` now reads `보안` and
    `橫濱` reads `요코하마`. Other readings remain available as candidates.
    [[#99], [#106]]
 -  Fixed the general *Open Korean Dictionary* reading of `東市` to `동시`.
    [[#98], [#103]]
 -  Changed the extractor to check the original spelling before excluding the
    partial `饂飩` key for `카레우동`. Complete dump audits can detect when a
    coverage decision no longer matches the source.
    [[#94], [#98], [#103]]
 -  Fixed the general *Open Korean Dictionary* reading of `豚骨` to `돈골` and
    removed the partial `醤油` entry for `쇼유라멘`.
    [[#98], [#103]]
 -  Fixed the general *Open Korean Dictionary* reading of `饂飩` to `우동`.
    Mixed text such as `카레饂飩` now converts to `카레우동`.
    [[#94], [#97]]
 -  Added coverage auditing for verified complete dumps, including when
    extracting alias data alongside the category TSVs. [[#103]]
