use sculta_core::import::read_obj_bytes;

#[test]
fn imports_face_records_with_inline_comments() {
    let obj = b"# triangle\nv 0 0 0\nv 1 0 0 # right\nv 0 1 0\nf -3 -2 -1 # face\n";
    let mesh = read_obj_bytes(obj).expect("import OBJ");
    assert_eq!(mesh.verts.len(), 3);
    assert_eq!(mesh.faces.len(), 1);
}

#[test]
fn imports_continued_obj_records_as_one_face() {
    let obj = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0 # corner \\\n\
                f -4 -3 \\\r\n -2 \\\r\n -1 # quad\n";
    let mesh = read_obj_bytes(obj).expect("import OBJ");
    assert_eq!(mesh.faces.len(), 1);
    assert_eq!(mesh.faces[0].verts.as_slice(), &[0, 1, 2, 3]);
}

#[test]
fn imports_vertex_split_across_lines() {
    let obj = b"v 0 0 \\\n0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    let mesh = read_obj_bytes(obj).expect("import OBJ");
    assert_eq!(mesh.verts.len(), 3);
}

#[test]
fn rejects_unfinished_obj_continuation() {
    let obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3 \\\n";
    assert!(read_obj_bytes(obj).is_err());
}
