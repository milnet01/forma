use sculta_core::import::read_stl_bytes;

#[test]
fn ascii_stl_does_not_join_vertices_across_facets() {
    let input = b"solid demo\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 1 0\nendloop\nendfacet\nendsolid demo";
    assert_eq!(
        read_stl_bytes(input).unwrap_err(),
        "ASCII STL facet must contain three vertices"
    );
}

#[test]
fn ascii_stl_ignores_triangles_with_repeated_vertices_like_binary_stl() {
    let input = b"solid demo\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 0 0 0\nvertex 1 0 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid demo";
    assert_eq!(read_stl_bytes(input).unwrap().faces.len(), 1);
}

#[test]
fn ascii_stl_keywords_are_read_in_any_case() {
    let input = b"SOLID demo\nFACET normal 0 0 1\nOUTER LOOP\nVERTEX 0 0 0\nVERTEX 1 0 0\nVERTEX 0 1 0\nENDLOOP\nENDFACET\nENDSOLID demo";
    assert_eq!(read_stl_bytes(input).unwrap().faces.len(), 1);
}
