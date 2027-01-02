---
links:
  '#104': https://github.com/dahlia/gukhanmun/pull/104
  '#93': https://github.com/dahlia/gukhanmun/issues/93
---
 -  Fixed the default lattice segmentation picking the wrong split when two
    segmentations scored the same.  Ties now prefer the path whose last
    segment starts later, and a single-hanja dictionary match whose reading
    equals its fallback reading now counts as uncovered.  `靑年代表` now
    converts to `청년대표` and `老年會` to `노년회`, instead of `청연대표` and
    `노연회`. Other input with equally scored splits may also convert
    differently.
    [[#93], [#104] by Lee ByeongJun\]
 -  Fixed streamed lattice readings and annotation spans that could change
    with chunk boundaries when overlapping matches competed. The engine can
    still emit prefixes shared by all viable paths. [[#104]]
