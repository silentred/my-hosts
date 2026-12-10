use hosts_core::{RecordSet, merge, merge_with_origins, origin_key};

fn set(id: &str, name: &str, content: &str, enabled: bool) -> RecordSet {
    RecordSet {
        id: id.into(),
        name: name.into(),
        content: content.into(),
        enabled,
    }
}

#[test]
fn priority_splits_aliases_and_preserves_ipv6() {
    let sets = vec![
        set(
            "high",
            "High priority",
            "10.0.0.2 EXAMPLE.test.\n::1 example.test\n",
            true,
        ),
        set(
            "low",
            "Low priority",
            "10.0.0.1 example.test alias.test\n",
            true,
        ),
    ];

    let result = merge(&sets).unwrap();
    assert_eq!(
        result.content,
        "10.0.0.2 EXAMPLE.test.\n::1 example.test\n10.0.0.1 alias.test\n"
    );
    assert_eq!(result.overrides.len(), 1);
    let overridden = &result.overrides[0];
    assert_eq!(overridden.domain, "example.test");
    assert_eq!(overridden.winner.set_id, "high");
    assert_eq!(overridden.winner.set_name, "High priority");
    assert_eq!(overridden.winner.line, 1);
    assert_eq!(overridden.winner.ip, "10.0.0.2");
    assert_eq!(overridden.loser.set_id, "low");
    assert_eq!(overridden.loser.set_name, "Low priority");
    assert_eq!(overridden.loser.line, 1);
    assert_eq!(overridden.loser.ip, "10.0.0.1");
}

#[test]
fn same_set_last_occurrence_wins_and_duplicate_aliases_emit_once() {
    let result = merge(&[set(
        "one",
        "One",
        "10.0.0.1 repeated.test keep.test keep.test\n10.0.0.2 REPEATED.test\n",
        true,
    )])
    .unwrap();

    assert_eq!(
        result.content,
        "10.0.0.1 keep.test\n10.0.0.2 REPEATED.test\n"
    );
}

#[test]
fn exposes_exact_winning_origins_for_native_consumers() {
    let (result, origins) = merge_with_origins(&[
        set(
            "high",
            "High priority",
            "10.0.0.1 repeated.test\n10.0.0.2 REPEATED.test alias.test\n",
            true,
        ),
        set("low", "Low priority", "10.0.0.3 alias.test\n", true),
    ])
    .unwrap();

    assert_eq!(result.content, "10.0.0.2 REPEATED.test alias.test\n");
    let repeated = &origins[&origin_key("repeated.test.", false)];
    assert_eq!(repeated.set_id, "high");
    assert_eq!(repeated.line, 2);
    assert_eq!(repeated.ip, "10.0.0.2");
    assert_eq!(origins[&origin_key("ALIAS.TEST", false)].set_id, "high");
}

#[test]
fn preserves_comments_blank_lines_and_inline_comments() {
    let result = merge(&[set(
        "one",
        "One",
        "# heading\n\n127.0.0.1 localhost # loopback\n",
        true,
    )])
    .unwrap();

    assert_eq!(
        result.content,
        "# heading\n\n127.0.0.1 localhost # loopback\n"
    );
}

#[test]
fn disabled_malformed_sets_are_ignored() {
    let result = merge(&[
        set("off", "Off", "not-an-ip bad.test", false),
        set("on", "On", "127.0.0.1 good.test", true),
    ])
    .unwrap();

    assert_eq!(result.content, "127.0.0.1 good.test\n");
}

#[test]
fn enabled_malformed_sets_return_their_diagnostics() {
    let diagnostics = merge(&[
        set("bad-a", "Bad A", "not-an-ip bad.test", true),
        set("bad-b", "Bad B", "127.0.0.1 *.test", true),
    ])
    .unwrap_err();

    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].set_id, "bad-a");
    assert_eq!(diagnostics[1].set_id, "bad-b");
}

#[test]
fn empty_input_has_empty_output() {
    assert_eq!(merge(&[]).unwrap().content, "");
    assert_eq!(
        merge(&[set("empty", "Empty", "", true)]).unwrap().content,
        ""
    );
}

#[test]
fn output_is_deterministic() {
    let sets = [
        set("a", "A", "127.0.0.1 a.test b.test\n", true),
        set("b", "B", "127.0.0.2 b.test c.test\n", true),
    ];

    let first = merge(&sets).unwrap();
    let second = merge(&sets).unwrap();
    assert_eq!(first, second);
}
