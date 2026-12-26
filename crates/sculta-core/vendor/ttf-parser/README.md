# ttf-parser

`src/` is from [ttf-parser](https://github.com/harfbuzz/ttf-parser) 0.25.1 on
crates.io, with one change: a CFF or CFF2 glyph may take at most
`MAX_CHAR_STRING_STEPS` steps to draw, and one that needs more gives
`CFFError::TooManySteps`. Search `src/tables/cff/` for either name to find the change.
The licenses are in [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

When updating, copy `src/` and the licenses from the new release and make the
change again; `text3d_refuses_a_cff_letter_whose_subroutines_multiply` in
`../../tests/font_text3d.rs` fails without it.
