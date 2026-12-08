//! Long `thread()`s keep 8 rings per pitch (the old 128-ring cap under-sampled the helix past 16 turns).
use sculta_core::Scene;
use sculta_lang::{eval_script, Dialect};

#[test]
fn long_threads_keep_full_resolution() {
    use sculta_core::primitives::{make_thread, thread_ring_count, THREAD_MAX_RINGS};
    assert_eq!(thread_ring_count(4.0), 32);
    assert_eq!(thread_ring_count(86.0), 688); // was capped at 128 (1.5 rings per pitch)
    assert_eq!(thread_ring_count(1e6), THREAD_MAX_RINGS);
    let t = make_thread(4.4, 5.0, 1.0, 86.0, 28, 1).unwrap();
    assert!(t.verts.len() >= 689 * 28, "8 rings per pitch kept: {} verts", t.verts.len());
    assert!(sculta_core::MeshInvariants::compute(&t).watertight);
    // beyond 256 turns: still builds, but warns loudly
    let mut s = Scene::new();
    let obs = eval_script(&mut s, Dialect::Pipe, "t = thread(4.4, 5, 0.5, 300)").unwrap();
    assert!(obs.text.contains("under-sampled"), "{}", obs.text);
}
