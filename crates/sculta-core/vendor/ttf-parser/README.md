# ttf-parser

`src/` is from [ttf-parser](https://github.com/harfbuzz/ttf-parser) 0.25.1 on
crates.io, with two changes.

A CFF or CFF2 glyph may take at most
`MAX_CHAR_STRING_STEPS` steps to draw, and one that needs more gives
`CFFError::TooManySteps`. Search `src/tables/cff/` for either name to find the change.

`Face::parse_tables` in `src/lib.rs` reads only the tables Sculta uses to draw and space
letters. The bitmap, color, name, vertical and other tables are always `None`, which keeps
their readers out of the program.

The licenses are in [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

When updating, copy `src/` and the licenses from the new release and make both
changes again. `text3d_refuses_a_cff_letter_whose_subroutines_multiply` in
`../../tests/font_text3d.rs` fails without the first. No test covers the second: without it the
program is only larger.
