Gukhanmun logo
==============

<img src="logo-autocolor.svg" width="128" height="128" alt="Gukhanmun glyph">
<img src="logo-square-autocolor.svg" width="128" height="128"
     alt="Gukhanmun glyph cut out of a square">

*Also available in [Korean](README.ko-Kore.md).*

I drew the logo by superimposing the hanja “漢” and the hangul syllable
“한”. I lined up the “廿” in “漢” with the “ㅗ”-shaped top of “ㅎ”. The logo
keeps two vertical strokes from “廿”, both ending at the horizontal bar,
giving the top a shape closer to “龷”.
The modern Japanese form “<span lang="ja">漢</span>” has a similar shape. On
the left, I added the water radical “氵”. I left out the usual tapered strokes
and kept the shapes simple so the two scripts would read as one mark.

I still don't think the overlap comes through clearly, and I'd like to
refine the logo.


SVG variants
------------

| Shape                     | Inherits text color when inline        | Adapts to light and dark mode                              |
| ------------------------- | -------------------------------------- | ---------------------------------------------------------- |
| Glyph                     | [*logo.svg*](./logo.svg)               | [*logo-autocolor.svg*](./logo-autocolor.svg)               |
| Square with glyph cut out | [*logo-square.svg*](./logo-square.svg) | [*logo-square-autocolor.svg*](./logo-square-autocolor.svg) |

All four SVGs draw with `currentColor`. Inline the SVG from the middle
column to inherit the surrounding text color. Use an autocolor variant
in an `<img>`, as in the previews above, to follow the browser's light
or dark color scheme. When inlining an autocolor variant, you can set
`--gukhanmun-logo-color` to override its color.


License
-------

The logo is © 2026 [Hong Minhee] (洪民憙) and is
licensed under [CC BY-SA 4.0].
Every SVG contains the copyright and license information in its metadata.

[Hong Minhee]: https://hongminhee.org/
[CC BY-SA 4.0]: https://creativecommons.org/licenses/by-sa/4.0/
