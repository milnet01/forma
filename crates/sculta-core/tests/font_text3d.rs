//! Tests for custom `.ttf`/`.otf` font loading in `text3d`.
//! Uses a self-contained minimal TrueType font builder so tests are 100% deterministic
//! and do not depend on OS-installed system fonts.

use sculta_core::boolean::{boolean_op, BoolOp};
use sculta_core::math::Vec3;
use sculta_core::primitives::{make_box, make_text_3d_with_font};
use sculta_core::{MeshInvariants, Scene};

/// A single TrueType contour point: `(x, y, on_curve)`.
type TtfPt = (i16, i16, bool);

struct SimpleGlyphSpec {
    ch: char,
    advance: u16,
    contours: Vec<Vec<TtfPt>>,
}

/// Build a valid, minimal TrueType (`.ttf`) font binary containing the given glyphs
/// (supporting BMP Unicode characters, quadratic Bezier curves, and multi-contour holes).
fn build_minimal_ttf(glyphs: &[SimpleGlyphSpec]) -> Vec<u8> {
    build_minimal_ttf_with_tables(glyphs, Vec::new())
}

/// As `build_minimal_ttf`, with extra tables (such as GPOS) added to the font.
fn build_minimal_ttf_with_tables(
    glyphs: &[SimpleGlyphSpec],
    extra_tables: Vec<([u8; 4], Vec<u8>)>,
) -> Vec<u8> {
    let upem: u16 = 1000;
    let num_glyphs = (1 + glyphs.len()) as u16; // glyph 0 = .notdef

    // Encode glyf entries + loca offsets (format 1 = u32 byte offsets).
    let mut glyf = Vec::<u8>::new();
    let mut loca_offsets = Vec::<u32>::with_capacity(num_glyphs as usize + 1);

    // Glyph 0: empty .notdef
    loca_offsets.push(0);
    // Glyphs 1..=N
    for spec in glyphs {
        loca_offsets.push(glyf.len() as u32);
        if spec.contours.is_empty() {
            continue;
        }
        let mut x_min = i16::MAX;
        let mut y_min = i16::MAX;
        let mut x_max = i16::MIN;
        let mut y_max = i16::MIN;
        let mut total_pts = 0usize;
        for c in &spec.contours {
            for &(x, y, _) in c {
                x_min = x_min.min(x);
                y_min = y_min.min(y);
                x_max = x_max.max(x);
                y_max = y_max.max(y);
                total_pts += 1;
            }
        }
        // Simple glyph header
        glyf.extend_from_slice(&(spec.contours.len() as i16).to_be_bytes());
        glyf.extend_from_slice(&x_min.to_be_bytes());
        glyf.extend_from_slice(&y_min.to_be_bytes());
        glyf.extend_from_slice(&x_max.to_be_bytes());
        glyf.extend_from_slice(&y_max.to_be_bytes());

        // endPtsOfContours
        let mut end_pt: i32 = -1;
        for c in &spec.contours {
            end_pt += c.len() as i32;
            glyf.extend_from_slice(&(end_pt as u16).to_be_bytes());
        }
        // instructionLength = 0
        glyf.extend_from_slice(&0u16.to_be_bytes());

        // Flags (1 byte per point: bit 0 = ON_CURVE_POINT; full 16-bit deltas for simplicity)
        for c in &spec.contours {
            for &(_, _, on_curve) in c {
                glyf.push(if on_curve { 0x01 } else { 0x00 });
            }
        }
        // xCoordinates (16-bit signed deltas)
        let mut prev_x = 0i16;
        for c in &spec.contours {
            for &(x, _, _) in c {
                let dx = x - prev_x;
                glyf.extend_from_slice(&dx.to_be_bytes());
                prev_x = x;
            }
        }
        // yCoordinates (16-bit signed deltas)
        let mut prev_y = 0i16;
        for c in &spec.contours {
            for &(_, y, _) in c {
                let dy = y - prev_y;
                glyf.extend_from_slice(&dy.to_be_bytes());
                prev_y = y;
            }
        }
        // 4-byte align each glyph record
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
        let _ = total_pts;
    }
    loca_offsets.push(glyf.len() as u32);
    if glyf.is_empty() {
        glyf.extend_from_slice(&[0u8; 4]);
    }

    // loca (indexToLocFormat = 1 -> u32 offsets)
    let mut loca = Vec::with_capacity(loca_offsets.len() * 4);
    for off in &loca_offsets {
        loca.extend_from_slice(&off.to_be_bytes());
    }

    // head (54 bytes)
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // major/minor
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
    head[18..20].copy_from_slice(&upem.to_be_bytes());
    head[36..38].copy_from_slice(&0i16.to_be_bytes()); // xMin
    head[38..40].copy_from_slice(&(-200i16).to_be_bytes()); // yMin
    head[40..42].copy_from_slice(&1000i16.to_be_bytes()); // xMax
    head[42..44].copy_from_slice(&1000i16.to_be_bytes()); // yMax
    head[50..52].copy_from_slice(&1i16.to_be_bytes()); // indexToLocFormat = 1 (long)

    // hhea (36 bytes)
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes()); // ascender
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes()); // descender
    hhea[34..36].copy_from_slice(&num_glyphs.to_be_bytes()); // numberOfHMetrics

    // maxp (version 0.5 -> 6 bytes, or 1.0 -> 32 bytes)
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());

    // hmtx (4 bytes per glyph: u16 advanceWidth + i16 lsb)
    let mut hmtx = Vec::with_capacity(num_glyphs as usize * 4);
    hmtx.extend_from_slice(&500u16.to_be_bytes());
    hmtx.extend_from_slice(&0i16.to_be_bytes());
    for spec in glyphs {
        hmtx.extend_from_slice(&spec.advance.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
    }

    // OS/2 (version 2, 96 bytes) so capital_height = 700 is explicit
    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&2u16.to_be_bytes()); // version 2
    os2[88..90].copy_from_slice(&700i16.to_be_bytes()); // sCapHeight

    // cmap (format 4 BMP mapping: one segment per char + 0xFFFF sentinel)
    let mut sorted: Vec<(u16, u16)> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| (g.ch as u16, (i + 1) as u16))
        .collect();
    sorted.sort_by_key(|&(cp, _)| cp);
    let seg_count = (sorted.len() + 1) as u16;
    let seg_count_x2 = seg_count * 2;
    let mut fmt4 = Vec::<u8>::new();
    fmt4.extend_from_slice(&4u16.to_be_bytes()); // format = 4
    let fmt4_len_pos = fmt4.len();
    fmt4.extend_from_slice(&0u16.to_be_bytes()); // length placeholder
    fmt4.extend_from_slice(&0u16.to_be_bytes()); // language
    fmt4.extend_from_slice(&seg_count_x2.to_be_bytes());
    fmt4.extend_from_slice(&2u16.to_be_bytes()); // searchRange
    fmt4.extend_from_slice(&0u16.to_be_bytes()); // entrySelector
    fmt4.extend_from_slice(&0u16.to_be_bytes()); // rangeShift
    // endCode
    for &(cp, _) in &sorted {
        fmt4.extend_from_slice(&cp.to_be_bytes());
    }
    fmt4.extend_from_slice(&0xFFFFu16.to_be_bytes());
    // reservedPad
    fmt4.extend_from_slice(&0u16.to_be_bytes());
    // startCode
    for &(cp, _) in &sorted {
        fmt4.extend_from_slice(&cp.to_be_bytes());
    }
    fmt4.extend_from_slice(&0xFFFFu16.to_be_bytes());
    // idDelta
    for &(cp, gid) in &sorted {
        let delta = gid.wrapping_sub(cp) as i16;
        fmt4.extend_from_slice(&delta.to_be_bytes());
    }
    fmt4.extend_from_slice(&1i16.to_be_bytes());
    // idRangeOffset (all 0)
    for _ in 0..seg_count {
        fmt4.extend_from_slice(&0u16.to_be_bytes());
    }
    let fmt4_len = fmt4.len() as u16;
    fmt4[fmt4_len_pos..fmt4_len_pos + 2].copy_from_slice(&fmt4_len.to_be_bytes());

    let mut cmap = Vec::<u8>::new();
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
    cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID = Unicode BMP
    cmap.extend_from_slice(&12u32.to_be_bytes()); // offset to subtable
    cmap.extend_from_slice(&fmt4);

    // Assemble SFNT table directory (sorted by tag)
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
    ];
    tables.extend(extra_tables);
    tables.sort_by_key(|(tag, _)| *tag);

    let num_tables = tables.len() as u16;
    let header_size = 12 + 16 * tables.len();
    let mut out = Vec::<u8>::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // sfntVersion (TrueType)
    out.extend_from_slice(&num_tables.to_be_bytes());
    out.extend_from_slice(&128u16.to_be_bytes()); // searchRange
    out.extend_from_slice(&3u16.to_be_bytes()); // entrySelector
    out.extend_from_slice(&0u16.to_be_bytes()); // rangeShift

    let mut offset = header_size as u32;
    for (tag, data) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&0u32.to_be_bytes()); // checksum (not checked by ttf-parser)
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let padded = (data.len() + 3) & !3;
        offset += padded as u32;
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

fn rect_cw(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<TtfPt> {
    vec![
        (x0, y0, true),
        (x0, y1, true),
        (x1, y1, true),
        (x1, y0, true),
    ]
}

fn rect_ccw(x0: i16, y0: i16, x1: i16, y1: i16) -> Vec<TtfPt> {
    vec![
        (x0, y0, true),
        (x1, y0, true),
        (x1, y1, true),
        (x0, y1, true),
    ]
}

/// Quadratic Bezier circle-like ring contour (8 points: 4 on-curve + 4 off-curve).
fn quad_circle(cx: i16, cy: i16, r: i16, cw: bool) -> Vec<TtfPt> {
    let mut pts = vec![
        (cx, cy + r, true),
        (cx + r, cy + r, false),
        (cx + r, cy, true),
        (cx + r, cy - r, false),
        (cx, cy - r, true),
        (cx - r, cy - r, false),
        (cx - r, cy, true),
        (cx - r, cy + r, false),
    ];
    if !cw {
        pts.reverse();
    }
    pts
}

fn test_font_bytes() -> Vec<u8> {
    build_minimal_ttf(&[
        SimpleGlyphSpec {
            ch: ' ',
            advance: 300,
            contours: vec![],
        },
        // 'A' with triangular hole
        SimpleGlyphSpec {
            ch: 'A',
            advance: 700,
            contours: vec![
                vec![
                    (50, 0, true),
                    (320, 700, true),
                    (380, 700, true),
                    (650, 0, true),
                    (520, 0, true),
                    (460, 180, true),
                    (240, 180, true),
                    (180, 0, true),
                ],
                vec![(280, 290, true), (420, 290, true), (350, 520, true)],
            ],
        },
        // 'O' with quadratic Bezier outer & inner hole
        SimpleGlyphSpec {
            ch: 'O',
            advance: 760,
            contours: vec![quad_circle(380, 350, 340, true), quad_circle(380, 350, 190, false)],
        },
        // 'H' simple polygon
        SimpleGlyphSpec {
            ch: 'H',
            advance: 700,
            contours: vec![vec![
                (80, 0, true),
                (80, 700, true),
                (200, 700, true),
                (200, 410, true),
                (500, 410, true),
                (500, 700, true),
                (620, 700, true),
                (620, 0, true),
                (500, 0, true),
                (500, 290, true),
                (200, 290, true),
                (200, 0, true),
            ]],
        },
        // Ukrainian Cyrillic "ПРИВІТ"
        SimpleGlyphSpec {
            ch: 'П',
            advance: 700,
            contours: vec![vec![
                (80, 0, true),
                (80, 700, true),
                (620, 700, true),
                (620, 0, true),
                (500, 0, true),
                (500, 580, true),
                (200, 580, true),
                (200, 0, true),
            ]],
        },
        SimpleGlyphSpec {
            ch: 'Р',
            advance: 680,
            contours: vec![
                vec![
                    (80, 0, true),
                    (80, 700, true),
                    (580, 700, true),
                    (580, 320, true),
                    (200, 320, true),
                    (200, 0, true),
                ],
                rect_ccw(200, 430, 460, 590),
            ],
        },
        SimpleGlyphSpec {
            ch: 'И',
            advance: 700,
            contours: vec![rect_cw(80, 0, 200, 700), rect_cw(500, 0, 620, 700)],
        },
        // 'В' with 2 holes
        SimpleGlyphSpec {
            ch: 'В',
            advance: 680,
            contours: vec![
                rect_cw(80, 0, 580, 700),
                rect_ccw(200, 420, 460, 590),
                rect_ccw(200, 110, 460, 300),
            ],
        },
        SimpleGlyphSpec {
            ch: 'І',
            advance: 320,
            contours: vec![rect_cw(100, 0, 220, 700)],
        },
        SimpleGlyphSpec {
            ch: 'Т',
            advance: 660,
            contours: vec![vec![
                (270, 0, true),
                (270, 580, true),
                (60, 580, true),
                (60, 700, true),
                (600, 700, true),
                (600, 580, true),
                (390, 580, true),
                (390, 0, true),
            ]],
        },
        // Nested island '◎': outer (depth 0) -> hole (depth 1) -> island (depth 2)
        SimpleGlyphSpec {
            ch: '◎',
            advance: 760,
            contours: vec![
                quad_circle(380, 350, 340, true),
                quad_circle(380, 350, 220, false),
                quad_circle(380, 350, 100, true),
            ],
        },
    ])
}

#[test]
fn custom_font_latin_and_curved_holes_are_watertight() {
    let font = test_font_bytes();
    let mesh = make_text_3d_with_font("A O H", 0.5, 0.1, &font, 1).expect("text3d with font");
    let inv = MeshInvariants::compute(&mesh);
    assert!(
        inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0,
        "expected watertight mesh, got {inv:?}"
    );
    assert!(inv.volume > 1e-4, "expected positive volume, got {}", inv.volume);
    // 'A' has 1 hole and 'O' has 1 hole => Euler genus across components >= 2.
    assert!(inv.genus >= 2, "expected holes in A and O, got genus {}", inv.genus);

    let bb = mesh.aabb();
    assert!((bb.min.z).abs() < 1e-6 && (bb.max.z - 0.1).abs() < 1e-6, "z bounds: {:?}", bb);
    assert!((bb.min.x + bb.max.x).abs() < 1e-6, "expected XY-centered X: {:?}", bb);
    assert!((bb.min.y + bb.max.y).abs() < 1e-6, "expected XY-centered Y: {:?}", bb);
    let actual_h = bb.max.y - bb.min.y;
    assert!((actual_h - 0.5).abs() < 0.02, "expected height ~0.5, got {actual_h}");
}

#[test]
fn custom_font_cyrillic_ukrainian_is_watertight() {
    let font = test_font_bytes();
    let mesh = make_text_3d_with_font("ПРИВІТ", 0.6, 0.08, &font, 1).expect("Cyrillic text3d");
    let inv = MeshInvariants::compute(&mesh);
    assert!(
        inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0,
        "Cyrillic mesh must be watertight: {inv:?}"
    );
    assert!(inv.volume > 1e-4);
    // 'Р' (1 hole) + 'В' (2 holes) => genus >= 3.
    assert!(inv.genus >= 3, "expected >= 3 holes across ПРИВІТ, got genus {}", inv.genus);
}

#[test]
fn custom_font_nested_island_is_watertight() {
    let font = test_font_bytes();
    let mesh = make_text_3d_with_font("◎", 0.5, 0.1, &font, 1).expect("nested island glyph");
    let inv = MeshInvariants::compute(&mesh);
    assert!(
        inv.watertight && inv.non_manifold_edges == 0 && inv.boundary_edges == 0,
        "nested island must be watertight: {inv:?}"
    );
    assert!(inv.components == 2, "outer ring + inner island = 2 components, got {}", inv.components);
    assert!(inv.genus >= 1, "outer ring must have a hole: {inv:?}");
}

#[test]
fn custom_font_boolean_emboss_and_engrave_on_plaque() {
    let font = test_font_bytes();
    let mut plaque = make_box(2.0, 1.0, 0.2, 1);
    plaque.translate(Vec3::new(0.0, 0.0, -0.1));

    let mut letters = make_text_3d_with_font("AO", 0.4, 0.08, &font, 2).expect("AO");
    letters.translate(Vec3::new(0.0, 0.0, -0.02));

    let embossed = boolean_op(&plaque, &letters, BoolOp::Union, None, 3).expect("emboss union");
    let einv = MeshInvariants::compute(&embossed);
    assert!(einv.watertight && einv.non_manifold_edges == 0, "embossed inv={einv:?}");

    let engraved = boolean_op(&plaque, &letters, BoolOp::Difference, None, 4).expect("engrave diff");
    let ginv = MeshInvariants::compute(&engraved);
    assert!(ginv.watertight && ginv.non_manifold_edges == 0, "engraved inv={ginv:?}");
    assert!(ginv.volume < MeshInvariants::compute(&plaque).volume);
}

#[test]
fn custom_font_missing_glyph_and_invalid_bytes_errors() {
    let font = test_font_bytes();
    let err = make_text_3d_with_font("A?Z", 0.5, 0.1, &font, 1).unwrap_err();
    assert!(err.contains("font does not contain glyph"), "{err}");
    assert!(err.contains("'?'") && err.contains("'Z'"), "{err}");

    let bad = make_text_3d_with_font("A", 0.5, 0.1, b"not a font", 1).unwrap_err();
    assert!(bad.contains("failed to parse font"), "{bad}");
}

#[test]
fn scene_load_asset_bytes_supports_in_memory_and_respects_sandbox() {
    let font = test_font_bytes();
    let mut scene = Scene::new();
    scene.allow_fs_import = false;

    let err = scene.load_asset_bytes("missing.ttf").unwrap_err();
    assert!(err.contains("filesystem import disabled"), "{err}");

    scene.insert_asset("custom.ttf", font.clone());
    let loaded = scene.load_asset_bytes("custom.ttf").expect("in-memory asset");
    assert_eq!(loaded, font);
}

#[test]
fn scene_load_asset_bytes_stays_inside_the_import_roots() {
    // A font is read like load()/import(): a --root limit refuses one outside it.
    let base = std::env::temp_dir().join(format!("sculta_font_roots_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let inside = root.join("in.ttf");
    let outside = base.join("out.ttf");
    std::fs::write(&inside, test_font_bytes()).unwrap();
    std::fs::write(&outside, test_font_bytes()).unwrap();

    let mut scene = Scene::new();
    scene.set_fs_import_roots(vec![root]);
    assert!(scene.load_asset_bytes(inside.to_str().unwrap()).is_ok());
    let err = scene
        .load_asset_bytes(outside.to_str().unwrap())
        .expect_err("a font outside the roots must be refused");
    assert!(err.contains("outside the allowed --root"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn custom_font_glyph_over_the_point_cap_fails_fast() {
    // One glyph whose bottom edge is thousands of tiny curves: a real font never
    // needs this, and extruding it would stall the call.
    let mut contour: Vec<TtfPt> = vec![(0, 0, true), (0, 1000, true), (24_000, 1000, true)];
    let mut x: i16 = 24_000;
    while x > 0 {
        contour.push((x, 0, true));
        contour.push((x - 2, -20, false));
        x -= 4;
    }
    let font = build_minimal_ttf(&[SimpleGlyphSpec {
        ch: 'Z',
        advance: 24_000,
        contours: vec![contour],
    }]);
    let err = make_text_3d_with_font("Z", 0.5, 0.1, &font, 1).expect_err("over the cap");
    assert!(err.contains("too complex"), "{err}");
}

#[test]
fn scene_load_asset_bytes_respects_the_single_import_root() {
    let base = std::env::temp_dir().join(format!("sculta_font_root1_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let inside = root.join("in.ttf");
    let outside = base.join("out.ttf");
    std::fs::write(&inside, test_font_bytes()).unwrap();
    std::fs::write(&outside, test_font_bytes()).unwrap();

    let mut scene = Scene::new();
    scene.fs_import_root = Some(root);
    assert!(scene.load_asset_bytes(inside.to_str().unwrap()).is_ok());
    let err = scene
        .load_asset_bytes(outside.to_str().unwrap())
        .expect_err("a font outside fs_import_root must be refused");
    assert!(err.contains("escapes allowed directory"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn scene_load_asset_bytes_refuses_a_file_over_the_size_cap() {
    // Sparse, so the test writes no real 32 MiB.
    let base = std::env::temp_dir().join(format!("sculta_font_big_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let big = base.join("big.ttf");
    std::fs::File::create(&big).unwrap().set_len(32 * 1024 * 1024 + 1).unwrap();

    let scene = Scene::new();
    let err = scene
        .load_asset_bytes(big.to_str().unwrap())
        .expect_err("a file over the import size cap must be refused");
    assert!(err.contains("exceeds max size"), "{err}");
    let _ = std::fs::remove_dir_all(&base);
}

// FORMA-0030: a CFF2 (variable OpenType) font, as CJK system fonts ship, must
// give outlines. The fixture is Noto Sans CJK JP cut down to these two characters.
#[test]
fn text3d_reads_cff2_variable_font_outlines() {
    let bytes = include_bytes!("fixtures/noto-sans-cjk-jp-2-glyphs.otf");
    let mesh = make_text_3d_with_font("日本", 10.0, 2.0, bytes, 1)
        .unwrap_or_else(|e| panic!("CFF2 font: {e}"));
    assert!(!mesh.faces.is_empty());
}

// FORMA-0030 review (hearth): a separate contour wound against the largest one
// is still solid ('i' dot in clacon.ttf); an island inside a hole, wound like the
// hole, is solid ('©' in Poppins); letters that only touch stay watertight.
#[test]
fn text3d_fills_by_nonzero_winding_and_keeps_touching_letters_watertight() {
    let font = build_minimal_ttf(&[
        SimpleGlyphSpec {
            ch: 'i',
            advance: 400,
            contours: vec![rect_cw(100, 0, 300, 500), rect_ccw(100, 600, 300, 700)],
        },
        SimpleGlyphSpec {
            ch: 'C',
            advance: 800,
            contours: vec![
                rect_cw(0, 0, 700, 700),
                rect_ccw(100, 100, 600, 600),
                rect_ccw(250, 250, 450, 450),
            ],
        },
        // Exactly as wide as its advance, so "BB" touches along a whole side.
        SimpleGlyphSpec {
            ch: 'B',
            advance: 500,
            contours: vec![rect_cw(0, 0, 500, 700)],
        },
    ]);
    // The builder sets a 700-unit cap height, so height 7 makes 1 unit = 0.01.
    for (text, area_units) in [
        ("i", 200.0 * 500.0 + 200.0 * 100.0),
        ("C", 700.0 * 700.0 - 500.0 * 500.0 + 200.0 * 200.0),
        ("BB", 1000.0 * 700.0),
    ] {
        let mesh = make_text_3d_with_font(text, 7.0, 1.0, &font, 1)
            .unwrap_or_else(|e| panic!("{text}: {e}"));
        let inv = MeshInvariants::compute(&mesh);
        assert!(
            inv.watertight && inv.non_manifold_edges == 0,
            "{text}: {inv:?}"
        );
        let want = area_units * 1e-4;
        assert!(
            (inv.volume - want).abs() < want * 1e-3,
            "{text}: volume {} != {want}",
            inv.volume
        );
    }
}

// FORMA-0030: script fonts draw letters that run into the next one, and
// strokes inside one letter that cross. Each must come out as one solid,
// not overlapping shells that fail the scene's overlap check.
#[test]
fn text3d_unions_glyphs_and_strokes_that_overlap() {
    let font = build_minimal_ttf(&[
        // Wider than its advance, so "WW" overlaps by 200 units.
        SimpleGlyphSpec {
            ch: 'W',
            advance: 400,
            contours: vec![rect_cw(0, 0, 600, 700)],
        },
        // Two crossing bars drawn as separate outer contours.
        SimpleGlyphSpec {
            ch: 'X',
            advance: 700,
            contours: vec![rect_cw(0, 250, 600, 450), rect_cw(200, 0, 400, 700)],
        },
    ]);
    // The builder sets a 700-unit cap height, so height 7 makes 1 unit = 0.01.
    for (text, area_units) in [
        ("WW", 1000.0 * 700.0),
        ("X", 600.0 * 200.0 + 200.0 * 700.0 - 200.0 * 200.0),
    ] {
        let mesh = make_text_3d_with_font(text, 7.0, 1.0, &font, 1)
            .unwrap_or_else(|e| panic!("{text}: {e}"));
        let inv = MeshInvariants::compute(&mesh);
        assert!(
            inv.watertight && inv.non_manifold_edges == 0,
            "{text}: {inv:?}"
        );
        assert_eq!(
            inv.components, 1,
            "{text}: overlapping shells were not joined"
        );
        let want = area_units * 1e-4;
        assert!(
            (inv.volume - want).abs() < want * 1e-3,
            "{text}: volume {} != {want}",
            inv.volume
        );
    }
}

// FORMA-0036: SyrCOM fonts draw extra contours that share edges with the main
// outline. One wound against it cuts that corner off (non-zero fill), and the
// letter must stay one closed solid.
#[test]
fn text3d_contours_sharing_edges_with_the_outline_stay_one_solid() {
    let font = build_minimal_ttf(&[SimpleGlyphSpec {
        ch: 'x',
        advance: 700,
        contours: vec![
            vec![
                (0, 0, true),
                (0, 700, true),
                (600, 700, true),
                (600, 300, true),
                (600, 0, true),
                (300, 0, true),
            ],
            vec![(300, 0, true), (600, 0, true), (600, 300, true)],
        ],
    }]);
    // The builder sets a 700-unit cap height, so height 7 makes 1 unit = 0.01.
    let mesh = make_text_3d_with_font("x", 7.0, 1.0, &font, 1).unwrap_or_else(|e| panic!("{e}"));
    let inv = MeshInvariants::compute(&mesh);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!(inv.components, 1, "{inv:?}");
    let want = (600.0 * 700.0 - 300.0 * 300.0 / 2.0) * 1e-4;
    assert!((inv.volume - want).abs() < want * 1e-6, "volume {} != {want}", inv.volume);
}

/// A GPOS table. Each script's default language names features by index; every
/// feature is `kern` and lists lookups by index; each lookup is (type, subtables).
fn gpos_table(
    scripts: &[(&[u8; 4], &[u16])],
    features: &[&[u16]],
    lookups: &[(u16, Vec<Vec<u8>>)],
) -> Vec<u8> {
    let be = |v: u16| v.to_be_bytes();
    // ScriptList: records, then each Script table with its default LangSys.
    let mut script_list = be(scripts.len() as u16).to_vec();
    let mut script_tables = Vec::new();
    let records_len = 2 + 6 * scripts.len();
    for (tag, feats) in scripts {
        script_list.extend(**tag);
        script_list.extend(be((records_len + script_tables.len()) as u16));
        script_tables.extend(be(4)); // defaultLangSys offset
        script_tables.extend(be(0)); // langSysCount
        script_tables.extend(be(0)); // LangSys: lookupOrder
        script_tables.extend(be(0xFFFF)); // requiredFeatureIndex
        script_tables.extend(be(feats.len() as u16));
        for &f in *feats {
            script_tables.extend(be(f));
        }
    }
    script_list.extend(script_tables);
    // FeatureList.
    let mut feature_list = be(features.len() as u16).to_vec();
    let mut feature_tables = Vec::new();
    let records_len = 2 + 6 * features.len();
    for lks in features {
        feature_list.extend(*b"kern");
        feature_list.extend(be((records_len + feature_tables.len()) as u16));
        feature_tables.extend(be(0)); // featureParams
        feature_tables.extend(be(lks.len() as u16));
        for &l in *lks {
            feature_tables.extend(be(l));
        }
    }
    feature_list.extend(feature_tables);
    // LookupList.
    let mut lookup_list = be(lookups.len() as u16).to_vec();
    let mut lookup_tables = Vec::new();
    let records_len = 2 + 2 * lookups.len();
    for (kind, subs) in lookups {
        lookup_list.extend(be((records_len + lookup_tables.len()) as u16));
        let mut table = Vec::new();
        table.extend(be(*kind));
        table.extend(be(0)); // lookupFlag
        table.extend(be(subs.len() as u16));
        let mut at = 6 + 2 * subs.len();
        for s in subs {
            table.extend(be(at as u16));
            at += s.len();
        }
        for s in subs {
            table.extend_from_slice(s);
        }
        lookup_tables.extend(table);
    }
    lookup_list.extend(lookup_tables);

    let script_off = 10u16;
    let feature_off = script_off + script_list.len() as u16;
    let lookup_off = feature_off + feature_list.len() as u16;
    let mut out = Vec::new();
    out.extend(be(1));
    out.extend(be(0));
    out.extend(be(script_off));
    out.extend(be(feature_off));
    out.extend(be(lookup_off));
    out.extend(script_list);
    out.extend(feature_list);
    out.extend(lookup_list);
    out
}

/// One pair-adjustment lookup (type 2) holding the given subtables.
fn pair_lookup(subtables: Vec<Vec<u8>>) -> (u16, Vec<Vec<u8>>) {
    (2, subtables)
}

/// A format 1 pair-adjustment subtable: for each (first, second, value), the first
/// glyph's advance changes by value before the second.
fn pair_format1(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let full: Vec<(u16, u16, i16, i16)> = pairs.iter().map(|&(a, b, v)| (a, b, v, 0)).collect();
    pair_format1_values(&full, false)
}

/// As `pair_format1`, each pair also changing the second glyph's advance when
/// `with_second` (valueFormat2 = XAdvance).
fn pair_format1_values(pairs: &[(u16, u16, i16, i16)], with_second: bool) -> Vec<u8> {
    let be = |v: u16| v.to_be_bytes();
    let mut by_first: std::collections::BTreeMap<u16, Vec<(u16, i16, i16)>> = Default::default();
    for &(a, b, v1, v2) in pairs {
        by_first.entry(a).or_default().push((b, v1, v2));
    }
    let n = by_first.len();
    let mut sets = Vec::new();
    let mut set_offsets = Vec::new();
    let header = 10 + 2 * n;
    for seconds in by_first.values_mut() {
        seconds.sort_by_key(|s| s.0);
        set_offsets.push((header + sets.len()) as u16);
        sets.extend(be(seconds.len() as u16));
        for &(b, v1, v2) in seconds.iter() {
            sets.extend(be(b));
            sets.extend(v1.to_be_bytes());
            if with_second {
                sets.extend(v2.to_be_bytes());
            }
        }
    }
    let mut out = Vec::new();
    out.extend(be(1)); // format
    out.extend(be((header + sets.len()) as u16)); // coverage offset
    out.extend(be(0x0004)); // valueFormat1: XAdvance
    out.extend(be(if with_second { 0x0004 } else { 0 })); // valueFormat2
    out.extend(be(n as u16));
    for o in set_offsets {
        out.extend(be(o));
    }
    out.extend(sets);
    out.extend(be(1)); // Coverage format 1, glyphs ascending
    out.extend(be(n as u16));
    for &a in by_first.keys() {
        out.extend(be(a));
    }
    out
}

/// A format 2 pair-adjustment subtable (first glyph's XAdvance only): `coverage`
/// glyphs ascending; class definitions as (glyph, class); `matrix` row-major,
/// `class1_count` rows of `class2_count`.
fn pair_format2(
    coverage: &[u16],
    class1: &[(u16, u16)],
    class2: &[(u16, u16)],
    class1_count: u16,
    class2_count: u16,
    matrix: &[i16],
) -> Vec<u8> {
    let be = |v: u16| v.to_be_bytes();
    let class_def = |pairs: &[(u16, u16)]| {
        let mut d = Vec::new();
        d.extend(be(2)); // ClassDef format 2: ranges
        d.extend(be(pairs.len() as u16));
        let mut sorted = pairs.to_vec();
        sorted.sort();
        for (g, c) in sorted {
            d.extend(be(g));
            d.extend(be(g));
            d.extend(be(c));
        }
        d
    };
    let cd1 = class_def(class1);
    let cd2 = class_def(class2);
    let cov_off = 16 + 2 * matrix.len();
    let cov_len = 4 + 2 * coverage.len();
    let mut out = Vec::new();
    out.extend(be(2)); // format
    out.extend(be(cov_off as u16));
    out.extend(be(0x0004)); // valueFormat1: XAdvance
    out.extend(be(0)); // valueFormat2
    out.extend(be((cov_off + cov_len) as u16)); // classDef1
    out.extend(be((cov_off + cov_len + cd1.len()) as u16)); // classDef2
    out.extend(be(class1_count));
    out.extend(be(class2_count));
    for v in matrix {
        out.extend(v.to_be_bytes());
    }
    out.extend(be(1)); // Coverage format 1
    out.extend(be(coverage.len() as u16));
    for &g in coverage {
        out.extend(be(g));
    }
    out.extend(cd1);
    out.extend(cd2);
    out
}

/// An extension subtable (lookup type 9) naming `kind` at `offset` from its start;
/// the target, if any, follows it.
fn extension(kind: u16, offset: u32, target: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(1u16.to_be_bytes());
    out.extend(kind.to_be_bytes());
    out.extend(offset.to_be_bytes());
    out.extend_from_slice(target);
    out
}

/// A legacy `kern` table (version 0, one format 0 horizontal subtable).
fn legacy_kern_table(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let be = |v: u16| v.to_be_bytes();
    let n = pairs.len() as u16;
    let mut sub = Vec::new();
    sub.extend(be(0)); // version
    sub.extend(be(14 + 6 * n)); // length
    sub.extend(be(0x0001)); // coverage: horizontal, format 0
    // Binary-search fields as the spec defines them (ttf-parser does not read them).
    let entry_selector = 15 - n.max(1).leading_zeros() as u16;
    let search_range = 6 * (1u16 << entry_selector);
    sub.extend(be(n));
    sub.extend(be(search_range));
    sub.extend(be(entry_selector));
    sub.extend(be(6 * n - search_range));
    for &(l, r, v) in pairs {
        sub.extend(be(l));
        sub.extend(be(r));
        sub.extend(v.to_be_bytes());
    }
    let mut out = Vec::new();
    out.extend(be(0));
    out.extend(be(1));
    out.extend(sub);
    out
}

/// 'A' (glyph 1), 'V' (glyph 2) and 'Д' (glyph 3): full-height bars 600 wide on a
/// 700 advance.
fn av_glyphs() -> Vec<SimpleGlyphSpec> {
    vec![
        SimpleGlyphSpec {
            ch: 'A',
            advance: 700,
            contours: vec![rect_cw(50, 0, 650, 700)],
        },
        SimpleGlyphSpec {
            ch: 'V',
            advance: 700,
            contours: vec![rect_cw(50, 0, 650, 700)],
        },
        SimpleGlyphSpec {
            ch: 'Д',
            advance: 700,
            contours: vec![rect_cw(50, 0, 650, 700)],
        },
    ]
}

fn text_width(text: &str, font: &[u8]) -> f64 {
    // Cap height 700 and height 7: one font unit is 0.01.
    let mesh = make_text_3d_with_font(text, 7.0, 1.0, font, 1).expect("text3d");
    let bb = mesh.aabb();
    bb.max.x - bb.min.x
}

#[test]
fn text3d_applies_gpos_pair_kerning() {
    let gpos_font = |lookups: Vec<(u16, Vec<Vec<u8>>)>| {
        build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos_table(&[(b"DFLT", &[0])], &[&[0]], &lookups))])
    };
    let plain = build_minimal_ttf(&av_glyphs());
    assert!((text_width("AV", &plain) - 13.0).abs() < 1e-6);

    // Format 1 (glyph pairs): A then V, first glyph's advance -200.
    let font1 = gpos_font(vec![pair_lookup(vec![pair_format1(&[(1, 2, -200)])])]);
    let w = text_width("AV", &font1);
    assert!((w - 11.0).abs() < 1e-6, "format 1 kerned width {w}, want 11");
    // The pair is ordered: V then A is not kerned.
    assert!((text_width("VA", &font1) - 13.0).abs() < 1e-6);

    // Format 2 (classes): class 1 (A) then class 1 (V), first glyph's advance -150.
    let f2 = pair_format2(&[1], &[(1, 1)], &[(2, 1)], 2, 2, &[0, 0, 0, -150]);
    let font2 = gpos_font(vec![pair_lookup(vec![f2])]);
    let w = text_width("AV", &font2);
    assert!((w - 11.5).abs() < 1e-6, "format 2 kerned width {w}, want 11.5");

    // In one lookup the first subtable that applies wins: format 1 lists A V, so the
    // class subtable after it is not used for A V, but is for A A, which format 1 misses.
    let class_aa = pair_format2(&[1], &[(1, 1)], &[(1, 1), (2, 1)], 2, 2, &[0, 0, 0, -150]);
    let font3 = gpos_font(vec![pair_lookup(vec![pair_format1(&[(1, 2, -200)]), class_aa])]);
    let w = text_width("AV", &font3);
    assert!((w - 11.0).abs() < 1e-6, "first subtable width {w}, want 11");
    let w = text_width("AA", &font3);
    assert!((w - 11.5).abs() < 1e-6, "fall-through width {w}, want 11.5");

    // A class past the matrix (class 1 of 1) does not apply; the next subtable does.
    let short = pair_format2(&[1], &[(1, 1)], &[(2, 1)], 1, 2, &[0, -999]);
    let font4 = gpos_font(vec![pair_lookup(vec![short, pair_format1(&[(1, 2, -200)])])]);
    let w = text_width("AV", &font4);
    assert!((w - 11.0).abs() < 1e-6, "out-of-range class width {w}, want 11");

    // A value on the second glyph moves the glyphs after it, and uses that glyph up
    // for this lookup: in A V A the V A pair is not looked up (as HarfBuzz does).
    let both = pair_format1_values(&[(1, 2, -200, 100), (2, 1, -300, 0)], true);
    let font5 = gpos_font(vec![pair_lookup(vec![both])]);
    let w = text_width("AVA", &font5);
    assert!((w - 19.0).abs() < 1e-6, "A V A width {w}, want 19 (20 - 2 + 1)");

    // An extension lookup (type 9) pointing at a pair subtable kerns like one.
    let ext = extension(2, 8, &pair_format1(&[(1, 2, -200)]));
    let font6 = gpos_font(vec![(9, vec![ext])]);
    let w = text_width("AV", &font6);
    assert!((w - 11.0).abs() < 1e-6, "extension width {w}, want 11");
}

#[test]
fn text3d_kerns_by_the_script_of_the_text() {
    // As in DejaVu Sans: DFLT's kern feature names lookup 1 and latn's names lookup 0;
    // the Latin pair is only in lookup 0 and the Cyrillic pair only in lookup 1.
    let gpos = gpos_table(
        &[(b"DFLT", &[0]), (b"latn", &[1])],
        &[&[1], &[0]],
        &[
            pair_lookup(vec![pair_format1(&[(1, 2, -200)])]),
            pair_lookup(vec![pair_format1(&[(1, 3, -100), (3, 3, -100)])]),
        ],
    );
    let font = build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos)]);
    let w = text_width("AV", &font);
    assert!((w - 11.0).abs() < 1e-6, "Latin pair width {w}, want 11 (latn lookups)");
    // Cyrillic is not in the font, so it falls back to DFLT, not latn.
    let w = text_width("ДД", &font);
    assert!((w - 12.0).abs() < 1e-6, "Cyrillic pair width {w}, want 12 (DFLT lookups)");
    // A pair across a change of script is not kerned, though DFLT lists A Д; the Latin
    // pair after the Cyrillic letter is.
    let w = text_width("AД", &font);
    assert!((w - 13.0).abs() < 1e-6, "cross-script pair width {w}, want 13");
    let w = text_width("ДAV", &font);
    assert!((w - 18.0).abs() < 1e-6, "Д A V width {w}, want 18 (20 - 2)");

    // A font whose only script is the lowercase 'dflt' some fonts use.
    let gpos = gpos_table(&[(b"dflt", &[0])], &[&[0]], &[pair_lookup(vec![pair_format1(&[(1, 2, -200)])])]);
    let font = build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos)]);
    let w = text_width("AV", &font);
    assert!((w - 11.0).abs() < 1e-6, "dflt script width {w}, want 11");
}

#[test]
fn text3d_reads_the_legacy_kern_table_only_where_gpos_has_no_kern() {
    // GPOS kerns Latin only; DFLT has no kern feature, so Cyrillic uses the kern table.
    let gpos = gpos_table(
        &[(b"DFLT", &[]), (b"latn", &[0])],
        &[&[0]],
        &[pair_lookup(vec![pair_format1(&[(1, 2, -200)])])],
    );
    let kern = legacy_kern_table(&[(1, 2, -50), (3, 3, -100)]);
    let font = build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos), (*b"kern", kern)]);
    let w = text_width("AV", &font);
    assert!((w - 11.0).abs() < 1e-6, "GPOS pair width {w}, want 11 (kern table ignored)");
    let w = text_width("ДД", &font);
    assert!((w - 12.0).abs() < 1e-6, "legacy pair width {w}, want 12");
}

#[test]
fn text3d_survives_an_extension_lookup_that_names_itself() {
    // An extension whose target is an extension at offset 0, itself: ttf-parser 0.25
    // follows it until the stack overflows. Such a lookup is not used.
    let looped = vec![0, 1, 0, 9, 0, 0, 0, 0];
    let gpos = gpos_table(&[(b"DFLT", &[0])], &[&[0, 1]], &[(9, vec![looped]), pair_lookup(vec![pair_format1(&[(1, 2, -200)])])]);
    let font = build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos)]);
    let w = text_width("AV", &font);
    assert!((w - 11.0).abs() < 1e-6, "width {w}, want 11 (the good lookup still kerns)");
}

#[test]
fn text3d_kerning_work_is_bounded_on_a_hostile_font() {
    // 10,000 kern lookups (all one table of 30,000 copies of a subtable that never
    // applies), named by a feature its LangSys lists 10,000 times: 3e8 subtable reads
    // per pair if nothing bounds the work, and 1e8 lookup indices if features repeat.
    let be = |v: u16| v.to_be_bytes();
    let (n_feat_refs, n_lookups, n_subs) = (10_000usize, 10_000usize, 30_000usize);
    let mut scripts = Vec::new();
    scripts.extend(be(1));
    scripts.extend(*b"DFLT");
    scripts.extend(be(8));
    scripts.extend(be(4));
    scripts.extend(be(0));
    scripts.extend(be(0));
    scripts.extend(be(0xFFFF));
    scripts.extend(be(n_feat_refs as u16));
    for _ in 0..n_feat_refs {
        scripts.extend(be(0));
    }
    let mut features = Vec::new();
    features.extend(be(1));
    features.extend(*b"kern");
    features.extend(be(8));
    features.extend(be(0));
    features.extend(be(n_lookups as u16));
    for i in 0..n_lookups {
        features.extend(be(i as u16));
    }
    let mut lookups = Vec::new();
    lookups.extend(be(n_lookups as u16));
    let table_at = 2 + 2 * n_lookups;
    for _ in 0..n_lookups {
        lookups.extend(be(table_at as u16));
    }
    lookups.extend(be(2));
    lookups.extend(be(0));
    lookups.extend(be(n_subs as u16));
    let sub_at = 6 + 2 * n_subs;
    for _ in 0..n_subs {
        lookups.extend(be(sub_at as u16));
    }
    lookups.extend(pair_format1(&[(3, 3, -100)])); // Д Д: never in the text below
    let mut gpos = Vec::new();
    let script_off = 10;
    let feature_off = script_off + scripts.len();
    let lookup_off = feature_off + features.len();
    assert!(lookup_off < 65_536);
    for v in [1, 0, script_off as u16, feature_off as u16, lookup_off as u16] {
        gpos.extend(be(v));
    }
    gpos.extend(scripts);
    gpos.extend(features);
    gpos.extend(lookups);
    let font = build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos)]);
    let text: String = "AV".repeat(32);
    let start = std::time::Instant::now();
    let mesh = make_text_3d_with_font(&text, 7.0, 1.0, &font, 1).expect("text3d");
    assert!(MeshInvariants::compute(&mesh).watertight);
    // Generous for a slow runner; unbounded, this takes hours.
    assert!(start.elapsed().as_secs() < 30, "kerning took {:?}", start.elapsed());
}

/// Volume and shell count of glyph `x` (one unit = 0.01 at height 7, depth 1).
fn glyph_solid(contours: Vec<Vec<TtfPt>>) -> MeshInvariants {
    let font = build_minimal_ttf(&[SimpleGlyphSpec { ch: 'x', advance: 700, contours }]);
    let mesh = make_text_3d_with_font("x", 7.0, 1.0, &font, 1).unwrap_or_else(|e| panic!("{e}"));
    MeshInvariants::compute(&mesh)
}

#[test]
fn text3d_fills_a_self_crossing_outline_once() {
    // One contour that curls over itself: the square [200,400]^2 is inside it twice
    // (winding 2) and is filled once. Filled: [0,600]x[0,400] and [0,400]x[400,600].
    let curl: Vec<TtfPt> = [(0, 0), (0, 600), (400, 600), (400, 200), (200, 200), (200, 400), (600, 400), (600, 0)]
        .iter()
        .map(|&(x, y)| (x, y, true))
        .collect();
    let inv = glyph_solid(vec![curl]);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!(inv.components, 1, "{inv:?}");
    let want = (600.0 * 400.0 + 400.0 * 200.0) * 1e-4;
    assert!((inv.volume - want).abs() < want * 1e-6, "volume {} != {want}", inv.volume);
}

#[test]
fn text3d_joins_a_same_wound_contour_sharing_edges_with_the_outline() {
    // The triangle is wound like the outline and lies on its corner: it adds nothing,
    // and the two must not stay overlapping shells.
    let outline = vec![(0, 0, true), (0, 700, true), (600, 700, true), (600, 300, true), (600, 0, true), (300, 0, true)];
    let triangle = vec![(300, 0, true), (600, 300, true), (600, 0, true)];
    let inv = glyph_solid(vec![outline, triangle]);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    assert_eq!(inv.components, 1, "{inv:?}");
    let want = 600.0 * 700.0 * 1e-4;
    assert!((inv.volume - want).abs() < want * 1e-6, "volume {} != {want}", inv.volume);
}

#[test]
fn text3d_drops_a_zero_width_spike() {
    // The square's right side runs out to x = 900 and back along the same line, to a
    // point short of where it left: the spike has no area and adds nothing.
    let spiked = vec![
        (0, 0, true),
        (0, 600, true),
        (600, 600, true),
        (600, 300, true),
        (900, 300, true),
        (750, 300, true),
        (600, 300, true),
        (600, 0, true),
    ];
    let inv = glyph_solid(vec![spiked]);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    let want = 600.0 * 600.0 * 1e-4;
    assert!((inv.volume - want).abs() < want * 1e-6, "volume {} != {want}", inv.volume);
}

/// A minimal font's table directory with a second GPOS record moved to the end, as
/// ttf-parser reads the last GPOS while a binary search can find the first.
fn with_second_gpos_record_last(mut font: Vec<u8>, extra: &[u8]) -> Vec<u8> {
    let num_tables = u16::from_be_bytes([font[4], font[5]]) as usize;
    // Shift every table's data by one directory record, then append the extra table.
    let old_header = 12 + 16 * num_tables;
    let mut records: Vec<[u8; 16]> = (0..num_tables)
        .map(|i| font[12 + 16 * i..28 + 16 * i].try_into().expect("16-byte record"))
        .collect();
    for r in &mut records {
        let off = u32::from_be_bytes([r[8], r[9], r[10], r[11]]) + 16;
        r[8..12].copy_from_slice(&off.to_be_bytes());
    }
    let mut data = font.split_off(old_header);
    while data.len() % 4 != 0 {
        data.push(0);
    }
    let extra_off = (old_header + 16 + data.len()) as u32;
    let mut rec = [0u8; 16];
    rec[0..4].copy_from_slice(b"GPOS");
    rec[8..12].copy_from_slice(&extra_off.to_be_bytes());
    rec[12..16].copy_from_slice(&(extra.len() as u32).to_be_bytes());
    records.push(rec);
    let mut out = font[..4].to_vec();
    out.extend(((num_tables + 1) as u16).to_be_bytes());
    out.extend_from_slice(&font[6..12]);
    for r in records {
        out.extend(r);
    }
    out.extend(data);
    out.extend_from_slice(extra);
    out
}

#[test]
fn text3d_ignores_gpos_when_the_font_has_two() {
    // A harmless GPOS first and one whose extension names itself last: ttf-parser
    // parses the last. GPOS kerning is not used at all (and must not crash).
    let good = gpos_table(&[(b"DFLT", &[0])], &[&[0]], &[pair_lookup(vec![pair_format1(&[(1, 2, -200)])])]);
    let bad = gpos_table(&[(b"DFLT", &[0])], &[&[0]], &[(9, vec![vec![0, 1, 0, 9, 0, 0, 0, 0]])]);
    let font = build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", good)]);
    let font = with_second_gpos_record_last(font, &bad);
    let w = text_width("AV", &font);
    assert!((w - 13.0).abs() < 1e-6, "width {w}, want 13 (no GPOS kerning)");
}

#[test]
fn text3d_skips_unusable_pair_subtables_and_keeps_going() {
    let gpos_font = |subs: Vec<Vec<u8>>| {
        build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos_table(&[(b"DFLT", &[0])], &[&[0]], &[pair_lookup(subs)]))])
    };
    // A class subtable claiming a 65,535 x 65,535 matrix the table cannot hold is
    // dropped; the good subtable after it applies.
    let mut huge = pair_format2(&[1], &[(1, 1)], &[(2, 1)], 2, 2, &[0, 0, 0, -150]);
    huge[12..16].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    let w = text_width("AV", &gpos_font(vec![huge, pair_format1(&[(1, 2, -200)])]));
    assert!((w - 11.0).abs() < 1e-6, "after an oversized matrix: width {w}, want 11");
    // A subtable ttf-parser cannot parse (format 3) is skipped too.
    let mut broken = pair_format1(&[(1, 2, -999)]);
    broken[1] = 3;
    let w = text_width("AV", &gpos_font(vec![broken, pair_format1(&[(1, 2, -200)])]));
    assert!((w - 11.0).abs() < 1e-6, "after an unparseable subtable: width {w}, want 11");
}

#[test]
fn text3d_kerning_stops_when_pairs_use_up_the_budget() {
    // Five lookups of 30,000 subtables that never apply pass vetting (150,000 steps)
    // and then use up the budget on the first pair, before the sixth lookup, which
    // kerns A V, is reached: no pair is kerned.
    let be = |v: u16| v.to_be_bytes();
    let n_subs = 30_000usize;
    let mut table = Vec::new();
    table.extend(be(2));
    table.extend(be(0));
    table.extend(be(n_subs as u16));
    let sub_at = 6 + 2 * n_subs;
    for _ in 0..n_subs {
        table.extend(be(sub_at as u16));
    }
    table.extend(pair_format1(&[(3, 3, -100)])); // Д Д: never in the text below
    // A sixth lookup kerns A V: reached only if the budget does not stop pairs.
    let kerning: Vec<u8> = [be(2), be(0), be(1), be(8)].concat();
    let mut lookups = be(6).to_vec();
    for _ in 0..5 {
        lookups.extend(be(14)); // the five heavy ones share the table after the list
    }
    lookups.extend(be((14 + table.len()) as u16));
    lookups.extend(table);
    lookups.extend(kerning);
    lookups.extend(pair_format1(&[(1, 2, -200)]));
    let mut scripts = be(1).to_vec();
    scripts.extend(*b"DFLT");
    for v in [8u16, 4, 0, 0, 0xFFFF, 1, 0] {
        scripts.extend(be(v));
    }
    let mut features = be(1).to_vec();
    features.extend(*b"kern");
    for v in [8u16, 0, 6, 0, 1, 2, 3, 4, 5] {
        features.extend(be(v));
    }
    let script_off = 10;
    let feature_off = script_off + scripts.len();
    let lookup_off = feature_off + features.len();
    let mut gpos = Vec::new();
    for v in [1, 0, script_off as u16, feature_off as u16, lookup_off as u16] {
        gpos.extend(be(v));
    }
    gpos.extend(scripts);
    gpos.extend(features);
    gpos.extend(lookups);
    let font = build_minimal_ttf_with_tables(&av_glyphs(), vec![(*b"GPOS", gpos)]);
    let start = std::time::Instant::now();
    let w = text_width(&"AV".repeat(32), &font);
    assert!((w - (64.0 * 7.0 - 1.0)).abs() < 1e-6, "width {w}");
    assert!(start.elapsed().as_secs() < 30, "kerning took {:?}", start.elapsed());
}

/// A star polygon {n/k} around (350, 350) as one contour: each edge crosses
/// 2(k - 1) others.
fn star(n: usize, k: usize) -> Vec<TtfPt> {
    (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * ((i * k) % n) as f64 / n as f64;
            ((350.0 + 300.0 * a.cos()).round() as i16, (350.0 + 300.0 * a.sin()).round() as i16, true)
        })
        .collect()
}

#[test]
fn text3d_fills_a_bow_tie_as_two_touching_triangles() {
    // One contour crossing itself once: both lobes are filled (winding +1 and -1).
    let bow: Vec<TtfPt> = [(0, 0), (600, 600), (600, 0), (0, 600)].iter().map(|&(x, y)| (x, y, true)).collect();
    let inv = glyph_solid(vec![bow]);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    let want = 2.0 * (600.0 * 300.0 / 2.0) * 1e-4;
    assert!((inv.volume - want).abs() < want * 1e-6, "volume {} != {want}", inv.volume);
}

#[test]
fn text3d_cuts_a_hole_that_touches_the_outline_at_a_point() {
    // A diamond hole whose bottom corner lies on the middle of the outline's bottom
    // edge: the filled area wraps around it and meets itself at that one point.
    let outline = vec![(0, 0, true), (0, 600, true), (600, 600, true), (600, 0, true)];
    let hole = vec![(300, 0, true), (400, 100, true), (300, 200, true), (200, 100, true)];
    let inv = glyph_solid(vec![outline, hole]);
    assert!(inv.watertight && inv.non_manifold_edges == 0, "{inv:?}");
    let want = (600.0 * 600.0 - 200.0 * 200.0 / 2.0) * 1e-4;
    assert!((inv.volume - want).abs() < want * 1e-6, "volume {} != {want}", inv.volume);
}

#[test]
fn text3d_falls_back_on_a_glyph_too_tangled_to_untangle() {
    // {101/50} crosses itself about 4,900 times, past the cut cap: the glyph keeps its
    // contours and takes the old path, which may give a mesh or an error but returns.
    // Cutting it at every crossing took about 50 s in a debug build; now it is refused.
    let font = build_minimal_ttf(&[SimpleGlyphSpec { ch: 'x', advance: 700, contours: vec![star(101, 50)] }]);
    let start = std::time::Instant::now();
    let _ = make_text_3d_with_font("x", 7.0, 1.0, &font, 1);
    assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
}

#[test]
fn text3d_untangling_work_is_bounded_per_text() {
    // 48 different {511/6} stars (about 2,500 crossings each, under the cut cap), so
    // the per-glyph cache does not help. A time lock only: the whole budget takes well
    // under a second, so this cannot tell one budget per text from one per glyph
    // (font.rs passing one budget to every glyph is not pinned by any test).
    let chars: Vec<char> = ('a'..='z').chain('A'..='V').collect();
    let glyphs: Vec<SimpleGlyphSpec> = chars
        .iter()
        .map(|&ch| SimpleGlyphSpec { ch, advance: 700, contours: vec![star(511, 6)] })
        .collect();
    let font = build_minimal_ttf(&glyphs);
    let text: String = chars.iter().collect();
    let start = std::time::Instant::now();
    let _ = make_text_3d_with_font(&text, 7.0, 1.0, &font, 1);
    assert!(start.elapsed().as_secs() < 30, "took {:?}", start.elapsed());
}

#[test]
fn text3d_counts_untangled_points_against_the_text_cap() {
    // 100 thin bars crossed by one bar (404 points) untangle to one outline of about
    // 800 points, under both glyph caps. 64 copies (the most a text takes) stay under
    // the text cap counted before untangling (25,856 of 32,768) but not after.
    let mut contours: Vec<Vec<TtfPt>> = vec![vec![(0, 300, true), (0, 310, true), (600, 310, true), (600, 300, true)]];
    for i in 0..100i16 {
        let a = 1 + 6 * i;
        contours.push(vec![(a, 0, true), (a, 600, true), (a + 3, 600, true), (a + 3, 0, true)]);
    }
    let font = build_minimal_ttf(&[SimpleGlyphSpec { ch: 'x', advance: 700, contours }]);
    let Err(e) = make_text_3d_with_font(&"x".repeat(64), 7.0, 1.0, &font, 1) else {
        panic!("a text over the cap once untangled is accepted");
    };
    assert!(e.contains("text is too complex"), "{e}");
}

#[test]
fn text3d_refuses_a_glyph_untangled_past_the_contour_cap() {
    // A comb of 200 teeth crossed by one bar: untangling cuts it into about 200 loops
    // (about 1,600 points, under the point cap), past the 128-contour cap.
    let mut comb: Vec<TtfPt> = vec![(0, 0, true)];
    for t in 0..200i16 {
        let x = 10 + 2 * t;
        comb.extend([(x, 0, true), (x, 600, true), (x + 1, 600, true), (x + 1, 0, true)]);
    }
    comb.push((420, 0, true));
    comb.push((420, -10, true));
    comb.push((0, -10, true));
    let comb: Vec<TtfPt> = comb.into_iter().rev().collect();
    let bar = vec![(0, 300, true), (0, 310, true), (420, 310, true), (420, 300, true)];
    let font = build_minimal_ttf(&[SimpleGlyphSpec { ch: 'x', advance: 700, contours: vec![comb, bar] }]);
    let start = std::time::Instant::now();
    let r = make_text_3d_with_font("x", 7.0, 1.0, &font, 1);
    assert!(start.elapsed().as_secs() < 10, "took {:?}", start.elapsed());
    let Err(e) = r else {
        panic!("an untangled glyph over the cap is accepted");
    };
    assert!(e.contains("too complex"), "{e}");
}

/// A CFF INDEX: item count (2 bytes, or 4 for CFF2), 2-byte offsets, then the items.
fn cff_index(items: &[Vec<u8>], cff2: bool) -> Vec<u8> {
    let count = items.len() as u32;
    let mut out = if cff2 { count.to_be_bytes().to_vec() } else { (count as u16).to_be_bytes().to_vec() };
    if items.is_empty() {
        return out;
    }
    out.push(2);
    let mut end = 1u16;
    out.extend(end.to_be_bytes());
    for item in items {
        end += item.len() as u16;
        out.extend(end.to_be_bytes());
    }
    items.iter().for_each(|item| out.extend(item));
    out
}

/// A font whose only letter, 'A', is a CFF or CFF2 outline drawn by `letter`, with the
/// global subroutines `subrs`.
fn cff_font(letter: &[u8], subrs: &[Vec<u8>], cff2: bool) -> Vec<u8> {
    let offset = |at: usize, op: u8| {
        let mut v = vec![29];
        v.extend((at as u32).to_be_bytes());
        v.push(op);
        v
    };
    let subrs = cff_index(subrs, cff2);
    let glyphs = cff_index(&[vec![14], letter.to_vec()], cff2);
    let mut table;
    if cff2 {
        let at = 5 + 12 + subrs.len();
        table = vec![2, 0, 5, 0, 12];
        table.extend(offset(at, 17));
        table.extend(offset(at + glyphs.len(), 24));
        table.extend(subrs);
        table.extend(glyphs);
        // A variation store with one empty data block and no regions.
        table.extend([0, 22, 0, 1, 0, 0, 0, 12, 0, 1, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    } else {
        let top_dict = |at| cff_index(&[offset(at, 17)], false);
        let at = 4 + 2 + top_dict(0).len() + 2 + subrs.len();
        table = vec![1, 0, 4, 1, 0, 0];
        table.extend(top_dict(at));
        table.extend([0, 0]);
        table.extend(subrs);
        table.extend(glyphs);
    }
    let blank = SimpleGlyphSpec { ch: 'A', advance: 500, contours: Vec::new() };
    let tag = if cff2 { *b"CFF2" } else { *b"CFF " };
    let mut font = build_minimal_ttf_with_tables(&[blank], vec![(tag, table)]);
    // Outlines are read from glyf first, so hide it.
    let at = font.windows(4).position(|w| w == b"glyf").expect("glyf record");
    font[at..at + 4].copy_from_slice(b"none");
    font
}

/// CFF drawing steps for a 100-unit square.
const CFF_SQUARE: [u8; 9] = [139, 139, 21, 239, 239, 39, 6, 39, 7];

#[test]
fn text3d_refuses_a_cff_letter_whose_subroutines_multiply() {
    // Nine subroutines call the next one six times each: 12 million calls in a few bytes.
    let mut subrs: Vec<Vec<u8>> = (0..9u8).map(|k| [139 - 107 + k + 1, 29].repeat(6)).collect();
    subrs.push(Vec::new());
    for cff2 in [false, true] {
        let mut subrs = subrs.clone();
        if !cff2 {
            subrs.iter_mut().for_each(|s| s.push(11));
        }
        let end: &[u8] = if cff2 { &[] } else { &[14] };
        let square = [&CFF_SQUARE[..], end].concat();
        let plain = make_text_3d_with_font("A", 1.0, 1.0, &cff_font(&square, &subrs, cff2), 1);
        assert!(plain.is_ok(), "cff2={cff2}: {plain:?}");
        let hostile = [&[139 - 107, 29][..], &square].concat();
        let err = make_text_3d_with_font("A", 1.0, 1.0, &cff_font(&hostile, &subrs, cff2), 1)
            .expect_err("a letter with no end of drawing steps is accepted");
        assert!(err.contains("too complex"), "cff2={cff2}: {err}");
    }
}

#[test]
fn text3d_refuses_a_damaged_cff_letter() {
    // Operator 2 is reserved, so the letter cannot be drawn: an error, not a gap.
    let broken = [&CFF_SQUARE[..], &[2, 14]].concat();
    let err = make_text_3d_with_font("A", 1.0, 1.0, &cff_font(&broken, &[], false), 1)
        .expect_err("a damaged letter is left out");
    assert!(err.contains("'A'"), "{err}");
    // A letter that draws nothing is not damaged.
    let err = make_text_3d_with_font("A", 1.0, 1.0, &cff_font(&[14], &[], false), 1)
        .expect_err("nothing to draw");
    assert!(err.contains("no visible glyphs"), "{err}");
}
