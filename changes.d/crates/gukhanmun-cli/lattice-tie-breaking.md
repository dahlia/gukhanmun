---
links:
  '#104': https://github.com/dahlia/gukhanmun/pull/104
  '#93': https://github.com/dahlia/gukhanmun/issues/93
---
 -  Fixed compounds being split in the wrong place when two segmentations
    scored the same.  `靑年代表` now converts to `청년대표` and `老年會` to
    `노년회`, instead of `청연대표` and `노연회`.
    [[#93], [#104] by Lee ByeongJun]
 -  Made lattice readings and annotation spans independent of input chunk
    boundaries within a conversion span when streaming plain text.  Long
    spans with hanja and no spaces can take longer to emit and use more
    memory.  [[#104]]
