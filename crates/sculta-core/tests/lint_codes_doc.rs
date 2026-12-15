//! Every lint code the source can emit has a row in the CLI reference, and every row is a real code.

const SOURCES: [&str; 3] = [
    include_str!("../src/boolean.rs"),
    include_str!("../src/invariants.rs"),
    include_str!("../src/scene.rs"),
];
const CLI_DOC: &str = include_str!("../../../docs/reference/cli.md");

fn emitted_codes() -> Vec<&'static str> {
    let mut codes: Vec<&str> = SOURCES
        .iter()
        .flat_map(|src| src.lines())
        .filter_map(|line| {
            let (_, value) = line
                .split_once("code: \"")
                .or_else(|| line.split_once("_CODE: &str = \""))?;
            value.split_once('"').map(|(code, _)| code)
        })
        .collect();
    codes.sort_unstable();
    codes.dedup();
    codes
}

fn documented_codes() -> Vec<&'static str> {
    let section = CLI_DOC
        .split("\n## Lint codes\n")
        .nth(1)
        .expect("a `## Lint codes` section in docs/reference/cli.md");
    let section = section.split("\n## ").next().unwrap_or(section);
    let mut codes: Vec<&str> = section
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|rest| rest.split('`').next())
        .collect();
    codes.sort_unstable();
    codes
}

#[test]
fn lint_codes_are_documented() {
    let emitted = emitted_codes();
    assert!(emitted.len() >= 13, "{emitted:?}");
    assert_eq!(documented_codes(), emitted);
}
