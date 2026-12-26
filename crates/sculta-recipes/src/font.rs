//! Embedded single-stroke font (one line per stroke, Hershey style), drawn for text().
//!
//! Font units: cap height = 12, x-height = 8, descenders down to -4, y up, baseline y = 0.
//! Each glyph = (character, advance, paths). Paths are separated by `|`, points `x,y` by
//! spaces:
//! - prefix `L`: polyline with sharp corners;
//! - otherwise a smooth curve: a line from the 1st point to the middle of the 1st segment,
//!   then one arc (quadratic Bezier) per inner point between the midpoints of its neighbour
//!   segments, then a line to the last point; a point followed by `!` is a sharp corner;
//! - suffix `z`: closed curve (every point is a control point).
use std::collections::HashMap;
use std::sync::OnceLock;

/// Cap height in font units.
pub const CAP: f32 = 12.0;
/// Maximum vertical extent of the glyphs (descenders, accents).
pub const Y_MIN: f32 = -4.5;
pub const Y_MAX: f32 = 15.0;
/// Space between two glyphs (stroke width excluded).
pub const GAP: f32 = 2.3;

const GLYPHS: &[(char, f32, &str)] = &[
    (' ', 3.5, ""),
    ('0', 7.0, "0,0 7,0 7,12 0,12 z"),
    ('1', 4.0, "L 0.3,9.3 3.2,12 3.2,0"),
    ('2', 7.0, "0.2,9.4 0.2,12 7,12 7,7 0,0! 7.2,0"),
    (
        '3',
        7.0,
        "0.4,10.4 1.4,12 6.8,12 6.8,6.5 2.6,6.5! 7.1,6.5 7.1,0 1.4,0 0.2,1.7",
    ),
    ('4', 7.4, "L 5.4,0 5.4,12 0,3.6 7.4,3.6"),
    (
        '5',
        7.0,
        "L 6.4,12 1,12 0.5,6.6|0.5,6.6! 2,7.7 7.1,7.7 7.1,0 1.4,0 0.1,1.7",
    ),
    ('6', 7.0, "6.4,10.8 5.4,12 0,12 0,0 7,0 7,7.5 0,7.5 0,4"),
    ('7', 7.0, "L 0,12 7,12 2.6,0"),
    (
        '8',
        7.0,
        "0.5,6.5 6.5,6.5 6.5,12 0.5,12 z|0,0 7,0 7,6.5 0,6.5 z",
    ),
    ('9', 7.0, "0.6,1.2 1.6,0 7,0 7,12 0,12 0,4.5 7,4.5 7,8"),
    ('A', 8.6, "L 0,0 4.3,12 8.6,0|L 1.6,4 7,4"),
    (
        'B',
        7.5,
        "0,6.5! 0,12! 7,12 7,6.5 0,6.5! 7.5,6.5 7.5,0 0,0! 0,6.5",
    ),
    ('C', 8.0, "8,9.4 8,12 0,12 0,0 8,0 8,2.6"),
    ('D', 8.0, "0,0! 0,12! 8,12 8,0 0,0"),
    ('E', 6.8, "L 6.8,12 0,12 0,0 6.8,0|L 0,6.4 5.6,6.4"),
    ('F', 6.6, "L 6.6,12 0,12 0,0|L 0,6.2 5.4,6.2"),
    ('G', 8.2, "8,9.4 8,12 0,12 0,0 8.2,0 8.2,5.6! 4.6,5.6"),
    ('H', 8.0, "L 0,0 0,12|L 8,0 8,12|L 0,6.4 8,6.4"),
    ('I', 0.0, "L 0,0 0,12"),
    ('J', 5.0, "5,12! 5,3 5,0 0,0 0,3.2"),
    ('K', 7.8, "L 0,0 0,12|L 7.4,12 0,5|L 2.7,7.6 7.8,0"),
    ('L', 6.4, "L 0,12 0,0 6.4,0"),
    ('M', 10.0, "L 0,0 0,12 5,3.2 10,12 10,0"),
    ('N', 8.0, "L 0,0 0,12 8,0 8,12"),
    ('O', 8.6, "0,0 8.6,0 8.6,12 0,12 z"),
    ('P', 7.4, "0,0! 0,12! 7.4,12 7.4,5.6 0,5.6"),
    ('Q', 8.6, "0,0 8.6,0 8.6,12 0,12 z|L 5.4,2.8 9,-1"),
    ('R', 7.6, "0,0! 0,12! 7.4,12 7.4,5.8 0,5.8|L 3.8,5.8 7.6,0"),
    (
        'S',
        7.6,
        "7.2,9.8 7,12 0.2,12 0.2,7.3 7.6,5 7.6,0 0.6,0 0,2.4",
    ),
    ('T', 8.0, "L 0,12 8,12|L 4,12 4,0"),
    ('U', 8.0, "0,12! 0,4 0,0 8,0 8,4 8,12"),
    ('V', 8.4, "L 0,12 4.2,0 8.4,12"),
    ('W', 11.6, "L 0,12 2.9,0 5.8,9.6 8.7,0 11.6,12"),
    ('X', 8.0, "L 0,0 8,12|L 0,12 8,0"),
    ('Y', 8.0, "L 0,12 4,5.6 8,12|L 4,5.6 4,0"),
    ('Z', 7.6, "L 0,12 7.6,12 0,0 7.6,0"),
    ('a', 6.5, "L 6.5,0 6.5,8|0,0 6.5,0 6.5,8 0,8 z"),
    ('b', 6.5, "L 0,0 0,12|0,0 6.5,0 6.5,8 0,8 z"),
    ('c', 6.0, "6,6 6,8 0,8 0,0 6,0 6,2"),
    ('d', 6.5, "L 6.5,0 6.5,12|0,0 6.5,0 6.5,8 0,8 z"),
    ('e', 6.5, "0,4.2! 6.5,4.2! 6.5,8 0,8 0,0 6,0 6.4,1.7"),
    ('f', 4.6, "4.6,12 1.8,12 1.8,9 1.8,0|L 0,8 4,8"),
    (
        'g',
        6.5,
        "0,0 6.5,0 6.5,8 0,8 z|6.5,8! 6.5,-1.5 6.5,-4 0.8,-4 0.3,-2.6",
    ),
    ('h', 6.5, "L 0,0 0,12|0,4! 0,8 6.5,8 6.5,4 6.5,0"),
    ('i', 0.0, "L 0,0 0,8|L 0,11 0,11.3"),
    ('j', 2.2, "2.2,8! 2.2,-2.4 2.2,-4 0,-4|L 2.2,11 2.2,11.3"),
    ('k', 6.2, "L 0,0 0,12|L 5.8,8 0,3|L 2.2,4.9 6.2,0"),
    ('l', 0.0, "L 0,0 0,12"),
    (
        'm',
        10.4,
        "L 0,0 0,8|0,4! 0,8 5.2,8 5.2,4 5.2,0|5.2,4! 5.2,8 10.4,8 10.4,4 10.4,0",
    ),
    ('n', 6.5, "L 0,0 0,8|0,4! 0,8 6.5,8 6.5,4 6.5,0"),
    ('o', 6.5, "0,0 6.5,0 6.5,8 0,8 z"),
    ('p', 6.5, "L 0,-4 0,8|0,0 6.5,0 6.5,8 0,8 z"),
    ('q', 6.5, "L 6.5,-4 6.5,8|0,0 6.5,0 6.5,8 0,8 z"),
    ('r', 4.6, "L 0,0 0,8|0,4! 0,8 4.6,8"),
    (
        's',
        5.8,
        "5.5,6.6 5.3,8 0.2,8 0.2,4.9 5.8,3.3 5.8,0 0.5,0 0,1.6",
    ),
    ('t', 4.6, "1.8,11! 1.8,2.4 1.8,0 4.6,0|L 0,8 4,8"),
    ('u', 6.5, "0,8! 0,4 0,0 6.5,0 6.5,4|L 6.5,0 6.5,8"),
    ('v', 6.4, "L 0,8 3.2,0 6.4,8"),
    ('w', 9.6, "L 0,8 2.4,0 4.8,6.6 7.2,0 9.6,8"),
    ('x', 6.0, "L 0,0 6,8|L 0,8 6,0"),
    ('y', 6.4, "L 0,8 3.3,0|L 6.4,8 1.7,-4"),
    ('z', 6.0, "L 0,8 6,8 0,0 6,0"),
    ('.', 0.6, "L 0.3,0.1 0.3,0.4"),
    (',', 1.2, "L 1,0.6 1,0 0,-2"),
    ('-', 4.2, "L 0,5 4.2,5"),
    ('+', 7.0, "L 0,5.5 7,5.5|L 3.5,2 3.5,9"),
    (':', 0.6, "L 0.3,0.1 0.3,0.4|L 0.3,6.6 0.3,6.9"),
    ('/', 5.0, "L 0,-1 5,13"),
    ('\'', 0.6, "L 0.5,12 0.1,9"),
    ('"', 3.2, "L 0.5,12 0.1,9|L 3.1,12 2.7,9"),
    ('!', 0.6, "L 0.3,12 0.3,3.6|L 0.3,0.1 0.3,0.4"),
    (
        '?',
        6.4,
        "0,9.4 0,12 6.4,12 6.4,7 3.2,6.4 3.2,3.6|L 3.2,0.1 3.2,0.4",
    ),
    ('(', 3.0, "3,13.5 0,9 0,3 3,-1.5"),
    (')', 3.0, "0,13.5 3,9 3,3 0,-1.5"),
    (
        '&',
        8.4,
        "8.4,0! 1.6,8.6 1.6,12 5.6,12 5.6,8.6 0,4.6 0,0 4.6,0 8.2,5.2",
    ),
    (
        '#',
        9.0,
        "L 2.4,0 3.6,12|L 5.6,0 6.8,12|L 0,4 8.4,4|L 0.6,8 9,8",
    ),
    ('°', 3.6, "0,8.4 3.6,8.4 3.6,12 0,12 z"),
    ('=', 7.0, "L 0,3.8 7,3.8|L 0,7.2 7,7.2"),
    ('_', 7.0, "L 0,-2 7,-2"),
    ('*', 6.0, "L 3,4 3,10|L 0.4,5.5 5.6,8.5|L 0.4,8.5 5.6,5.5"),
    (
        '%',
        9.0,
        "L 1,0 8,12|0,8.4 3.4,8.4 3.4,12 0,12 z|5.6,0 9,0 9,3.6 5.6,3.6 z",
    ),
    ('<', 6.4, "L 6.4,9.6 0,5.5 6.4,1.4"),
    // î ï: the stem of an i without its dot
    ('î', 0.0, "L 0,0 0,8|L -1.6,9.8 0,11.6 1.6,9.8"),
    (
        'ï',
        0.0,
        "L 0,0 0,8|L -1.6,10.2 -1.6,10.5|L 1.6,10.2 1.6,10.5",
    ),
    (';', 1.2, "L 1,0.6 1,0 0,-2|L 1,6.6 1,6.9"),
    ('[', 3.0, "L 3,13.5 0,13.5 0,-1.5 3,-1.5"),
    (']', 3.0, "L 0,13.5 3,13.5 3,-1.5 0,-1.5"),
    ('\\', 5.0, "L 0,13 5,-1"),
    ('^', 6.0, "L 0.6,8.4 3,12 5.4,8.4"),
    ('`', 2.0, "L 0,12 2,9.8"),
    (
        '{',
        4.0,
        "4,13.5 1.6,13.5 1.6,7.5 0,6! 1.6,4.5 1.6,-1.5 4,-1.5",
    ),
    (
        '}',
        4.0,
        "0,13.5 2.4,13.5 2.4,7.5 4,6! 2.4,4.5 2.4,-1.5 0,-1.5",
    ),
    ('|', 0.0, "L 0,-2 0,14"),
    ('~', 7.0, "0,5 1.5,7 3.5,6 5.5,5 7,7"),
    ('«', 7.0, "L 3,8.5 0,5.5 3,2.5|L 7,8.5 4,5.5 7,2.5"),
    ('»', 7.0, "L 0,8.5 3,5.5 0,2.5|L 4,8.5 7,5.5 4,2.5"),
    (
        '…',
        8.0,
        "L 0.3,0.1 0.3,0.4|L 4,0.1 4,0.4|L 7.7,0.1 7.7,0.4",
    ),
    (
        '@',
        11.0,
        "3.5,3 7.5,3 7.5,8 3.5,8 z|7.5,8! 7.5,4 7.5,3 10,3 10,8 10,12 0,12 0,0 9,0",
    ),
    (
        'œ',
        12.1,
        "0,0 5.6,0 5.6,8 0,8 z|5.6,4.2! 12.1,4.2! 12.1,8 5.6,8 5.6,0 11.6,0 12,1.7",
    ),
    (
        'Œ',
        13.0,
        "L 13,12 7,12 7,0 13,0|L 7,6.4 11.8,6.4|7,0 0,0 0,12 7,12",
    ),
    ('>', 6.4, "L 0,9.6 6.4,5.5 0,1.4"),
    (
        '$',
        7.6,
        "7.2,9.8 7,12 0.2,12 0.2,7.3 7.6,5 7.6,0 0.6,0 0,2.4|L 3.8,-1.6 3.8,13.6",
    ),
    (
        '€',
        8.0,
        "8,9.6 8,12 1.2,12 1.2,0 8,0 8,2.4|L 0,7.3 5.6,7.3|L 0,4.7 5.2,4.7",
    ),
    // keyboard legends and common symbols
    ('←', 10.0, "L 0,6 10,6|L 4,10 0,6 4,2"),
    ('→', 10.0, "L 0,6 10,6|L 6,10 10,6 6,2"),
    ('↑', 8.0, "L 4,0 4,12|L 0,8 4,12 8,8"),
    ('↓', 8.0, "L 4,12 4,0|L 0,4 4,0 8,4"),
    ('⇧', 9.0, "L 2.5,0 6.5,0 6.5,6 9,6 4.5,12 0,6 2.5,6 2.5,0"),
    ('⇥', 11.0, "L 0,6 9,6|L 5.5,9.5 9,6 5.5,2.5|L 11,10 11,2"),
    ('↵', 10.0, "L 10,11 10,5 0,5|L 3.5,8.5 0,5 3.5,1.5"),
    (
        '⌫',
        13.0,
        "L 4,1.5 13,1.5 13,10.5 4,10.5 0,6 4,1.5|L 6.5,3.8 10.5,8.2|L 10.5,3.8 6.5,8.2",
    ),
    (
        '⌘',
        12.0,
        "L 3.6,3.6 8.4,3.6 8.4,8.4 3.6,8.4 3.6,3.6|0,0 3.6,0 3.6,3.6 0,3.6 z|8.4,0 12,0 12,3.6 8.4,3.6 z|8.4,8.4 12,8.4 12,12 8.4,12 z|0,8.4 3.6,8.4 3.6,12 0,12 z",
    ),
    ('⌥', 12.0, "L 0,10 4,10 9,2 12,2|L 7.5,10 12,10"),
    ('⌃', 10.0, "L 0,7 5,12 10,7"),
    ('⎋', 12.0, "L 0,12 5,7|L 0,8 0,12 4,12|7,12 12,12 12,1 1,1 1,6"),
    ('⏏', 10.0, "L 0,5 10,5 5,12 0,5|L 0,1 10,1"),
    (
        '£',
        8.0,
        "7.2,10.6 6,12 2.4,12 2.4,6 2.4,2 0.4,0! 8,0|L 0,6.2 5.6,6.2",
    ),
    (
        '§',
        7.0,
        "6.4,11 5.4,12.4 0.8,12.4 0.8,8.6 6.6,6.8 6.6,3.4 1,5.6|0.4,9 0.4,5.4 6,3.2 6,-0.4 1.4,-0.4 0.4,1",
    ),
    ('±', 8.0, "L 4,4 4,12|L 0,8 8,8|L 0,1 8,1"),
    ('×', 7.0, "L 0,2 7,9|L 7,2 0,9"),
    ('÷', 8.0, "L 0,5.5 8,5.5|L 4,9 4,9.3|L 4,1.7 4,2"),
    ('©', 13.0, "0,0 13,0 13,12 0,12 z|9,7.6 9,9 4,9 4,3 9,3 9,4.4"),
    (
        '®',
        13.0,
        "0,0 13,0 13,12 0,12 z|L 4.4,3 4.4,9 8.4,9 8.4,6 4.4,6|L 6.4,6 8.6,3",
    ),
    ('™', 10.5, "L 0,12 4,12|L 2,12 2,8|L 5.5,8 5.5,12 8,9 10.5,12 10.5,8"),
    ('•', 4.6, "0.8,4.6 3.8,4.6 3.8,7.6 0.8,7.6 z"),
];

const ACUTE: &str = "L 2.2,9.8 4.4,11.9";
const GRAVE: &str = "L 2,11.9 4.2,9.8";
const CIRC: &str = "L 1.3,9.8 3.2,11.8 5.1,9.8";
const DIA: &str = "L 1.6,10.2 1.6,10.5|L 4.9,10.2 4.9,10.5";
/// Accented glyphs: (character, base, added path).
const ACCENTS: &[(char, char, &str)] = &[
    ('é', 'e', ACUTE),
    ('è', 'e', GRAVE),
    ('ê', 'e', CIRC),
    ('à', 'a', GRAVE),
    ('â', 'a', CIRC),
    ('ù', 'u', GRAVE),
    ('û', 'u', CIRC),
    ('ô', 'o', CIRC),
    ('ç', 'c', "L 3.2,0 2.6,-2.4"),
    ('É', 'E', "L 2.4,13.2 4.8,14.6"),
    ('È', 'E', "L 2,14.6 4.4,13.2"),
    ('ë', 'e', DIA),
    ('ä', 'a', DIA),
    ('ü', 'u', DIA),
    ('ö', 'o', DIA),
    ('Ê', 'E', "L 1.5,13 3.4,14.8 5.3,13"),
    ('Ë', 'E', "L 1.6,13.6 1.6,13.9|L 5.2,13.6 5.2,13.9"),
    ('À', 'A', "L 3.1,14.8 5.5,13.2"),
    ('Â', 'A', "L 2.4,13 4.3,14.8 6.2,13"),
    ('Ù', 'U', "L 2.8,14.8 5.2,13.2"),
    ('Û', 'U', "L 2.1,13 4,14.8 5.9,13"),
    ('Ô', 'O', "L 2.4,13 4.3,14.8 6.2,13"),
    ('Î', 'I', "L -1.9,13 0,14.8 1.9,13"),
    ('Ï', 'I', "L -1.6,13.6 -1.6,13.9|L 1.6,13.6 1.6,13.9"),
    ('Ç', 'C', "L 4,0 3.4,-2.4"),
];

/// A segment: origin, direction, 1/|direction|^2.
#[derive(Clone, Copy, Debug)]
pub struct Seg {
    a: [f32; 2],
    d: [f32; 2],
    inv: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Glyph {
    /// Advance width (spacing excluded).
    pub w: f32,
    pub segs: Vec<Seg>,
    /// Bounding box of the stroke axes: [xmin, ymin, xmax, ymax].
    pub bb: [f32; 4],
}

pub struct Font {
    pub glyphs: Vec<Glyph>,
    map: HashMap<char, u16>,
    pub digits: [u16; 10],
    pub minus: u16,
}

/// A placed glyph: (index, x of its origin).
pub type Placed = (u16, f32);

fn flatten(path: &str, out: &mut Vec<[f32; 4]>) {
    let mut toks: Vec<&str> = path.split_whitespace().collect();
    let sharp = toks.first() == Some(&"L");
    if sharp {
        toks.remove(0);
    }
    let closed = toks.last() == Some(&"z");
    if closed {
        toks.pop();
    }
    let pts: Vec<([f32; 2], bool)> = toks
        .iter()
        .filter_map(|t| {
            let corner = t.ends_with('!');
            let (x, y) = t.trim_end_matches('!').split_once(',')?;
            Some(([x.parse().ok()?, y.parse().ok()?], corner || sharp))
        })
        .collect();
    let mid = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let mut line = |a: [f32; 2], b: [f32; 2]| {
        if a != b {
            out.push([a[0], a[1], b[0], b[1]]);
        }
    };
    let mut arc = |a: [f32; 2], c: [f32; 2], b: [f32; 2]| {
        let cross = (c[0] - a[0]) * (b[1] - a[1]) - (c[1] - a[1]) * (b[0] - a[0]);
        let n = if cross.abs() < 1e-4 { 1 } else { 10 };
        let mut p = a;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let q = [
                u * u * a[0] + 2.0 * u * t * c[0] + t * t * b[0],
                u * u * a[1] + 2.0 * u * t * c[1] + t * t * b[1],
            ];
            line(p, q);
            p = q;
        }
    };
    let n = pts.len();
    if n < 2 {
        return;
    }
    if closed {
        for i in 0..n {
            let (a, c, b) = (pts[(i + n - 1) % n].0, pts[i].0, pts[(i + 1) % n].0);
            arc(mid(a, c), c, mid(c, b));
        }
        return;
    }
    // sous-courbes entre angles vifs
    let mut s = 0;
    while s + 1 < n {
        let mut e = s + 1;
        while e + 1 < n && !pts[e].1 {
            e += 1;
        }
        let sub: Vec<[f32; 2]> = pts[s..=e].iter().map(|p| p.0).collect();
        if sub.len() == 2 {
            arc(sub[0], mid(sub[0], sub[1]), sub[1]);
        } else {
            let m = sub.len();
            arc(
                sub[0],
                mid(sub[0], mid(sub[0], sub[1])),
                mid(sub[0], sub[1]),
            );
            for i in 1..m - 1 {
                arc(mid(sub[i - 1], sub[i]), sub[i], mid(sub[i], sub[i + 1]));
            }
            arc(
                mid(sub[m - 2], sub[m - 1]),
                mid(mid(sub[m - 2], sub[m - 1]), sub[m - 1]),
                sub[m - 1],
            );
        }
        s = e;
    }
}

fn glyph(w: f32, paths: &[&str]) -> Glyph {
    let mut raw = vec![];
    for p in paths.iter().flat_map(|p| p.split('|')) {
        flatten(p, &mut raw);
    }
    let mut bb = [0.0, 0.0, w, 0.0];
    let segs = raw
        .iter()
        .map(|s| {
            bb[0] = bb[0].min(s[0]).min(s[2]);
            bb[1] = bb[1].min(s[1]).min(s[3]);
            bb[2] = bb[2].max(s[0]).max(s[2]);
            bb[3] = bb[3].max(s[1]).max(s[3]);
            let d = [s[2] - s[0], s[3] - s[1]];
            Seg {
                a: [s[0], s[1]],
                d,
                inv: 1.0 / (d[0] * d[0] + d[1] * d[1]).max(1e-12),
            }
        })
        .collect();
    Glyph { w, segs, bb }
}

pub fn font() -> &'static Font {
    static F: OnceLock<Font> = OnceLock::new();
    F.get_or_init(|| {
        let mut glyphs = vec![];
        let mut map = HashMap::new();
        for &(ch, w, p) in GLYPHS {
            map.insert(ch, glyphs.len() as u16);
            glyphs.push(glyph(w, &[p]));
        }
        for &(ch, base, extra) in ACCENTS {
            if let Some(&(_, w, p)) = GLYPHS.iter().find(|g| g.0 == base) {
                map.insert(ch, glyphs.len() as u16);
                glyphs.push(glyph(w, &[p, extra]));
            }
        }
        let mut digits = [0u16; 10];
        for (i, d) in digits.iter_mut().enumerate() {
            *d = map[&char::from(b'0' + i as u8)];
        }
        let minus = map[&'-'];
        Font {
            glyphs,
            map,
            digits,
            minus,
        }
    })
}

impl Font {
    /// Glyph index (unknown character -> `?`).
    pub fn index(&self, ch: char) -> u16 {
        let ch = match ch {
            '’' => '\'',
            '–' | '—' => '-',
            '\u{a0}' => ' ',
            c => c,
        };
        self.map.get(&ch).copied().unwrap_or(self.map[&'?'])
    }

    /// Places the glyphs of a string; `gap` = space between glyphs. Returns the total width.
    pub fn layout(&self, s: &str, gap: f32) -> (Vec<Placed>, f32) {
        let mut x = 0.0;
        let mut out = vec![];
        for ch in s.chars() {
            let g = self.index(ch);
            out.push((g, x));
            x += self.glyphs[g as usize].w + gap;
        }
        (out, (x - gap).max(0.0))
    }

    /// Distance from (x, y) to the nearest stroke, capped at `reach`.
    pub fn dist(&self, items: &[Placed], x: f32, y: f32, reach: f32) -> f32 {
        let mut best = reach * reach;
        for &(gi, x0) in items {
            let g = &self.glyphs[gi as usize];
            let lx = x - x0;
            if lx < g.bb[0] - reach
                || lx > g.bb[2] + reach
                || y < g.bb[1] - reach
                || y > g.bb[3] + reach
            {
                continue;
            }
            for s in &g.segs {
                let (px, py) = (lx - s.a[0], y - s.a[1]);
                let t = ((px * s.d[0] + py * s.d[1]) * s.inv).clamp(0.0, 1.0);
                let (ex, ey) = (px - t * s.d[0], py - t * s.d[1]);
                let d2 = ex * ex + ey * ey;
                if d2 < best {
                    best = d2;
                }
            }
        }
        best.sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_covers_required_chars() {
        let f = font();
        let q = f.index('?');
        for ch in
            "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz.,-+:/'!()&#°éèà".chars()
        {
            assert!(f.index(ch) != q, "missing glyph: {ch}");
            assert!(!f.glyphs[f.index(ch) as usize].segs.is_empty(), "{ch}");
        }
        // all of printable ASCII and the common French accents
        let all: String = (32u8..127)
            .map(char::from)
            .chain("éèêëàâäùûüôöîïçœÉÈÊËÀÂÙÛÔÎÏÇŒ€«»’…".chars())
            // keyboard legends and common symbols
            .chain("←→↑↓⇧⇥↵⌫⌘⌥⌃⎋⏏£§±×÷©®™•".chars())
            .collect();
        let missing: String = all
            .chars()
            .filter(|&c| c != '?' && f.index(c) == q)
            .collect();
        assert!(missing.is_empty(), "missing glyphs: {missing}");
        // every glyph fits in the declared extent
        for g in &f.glyphs {
            assert!(g.bb[1] >= Y_MIN && g.bb[3] <= Y_MAX);
        }
    }

    #[test]
    fn font_dist() {
        let f = font();
        let (items, w) = f.layout("1", GAP);
        assert!((w - 4.0).abs() < 1e-6);
        // on the stem of the 1 (x = 3.2)
        assert!(f.dist(&items, 3.2, 6.0, 3.0) < 1e-4);
        assert!((f.dist(&items, 4.2, 6.0, 3.0) - 1.0).abs() < 1e-4);
        assert_eq!(f.dist(&items, 30.0, 6.0, 3.0), 3.0);
    }
}
