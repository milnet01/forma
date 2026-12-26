//! `.ftex` libraries for `use "name"`: defs written with the language itself, embedded so
//! they work everywhere a source does.

/// (name, source) of every library.
pub const LIBRARY: &[(&str, &str)] = &[
    ("wood", include_str!("../library/wood.ftex")),
    ("weave", include_str!("../library/weave.ftex")),
];

/// Source of the library `name`.
pub fn source(name: &str) -> Option<&'static str> {
    LIBRARY.iter().find(|x| x.0 == name).map(|x| x.1)
}
