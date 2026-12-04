use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use hosts_core::{ParsedLine, RecordSet, digest, parse};

fn record_set(content: &str) -> RecordSet {
    RecordSet {
        id: "set-1".into(),
        name: "Development".into(),
        content: content.into(),
        enabled: true,
    }
}

#[test]
fn parses_bom_crlf_ipv4_ipv6_aliases_and_inline_comments() {
    let parsed = parse(&record_set(
        "\u{feff}127.0.0.1 localhost api_test # local services\r\n\r\n# IPv6\r\n::1 localhost.\r\n",
    ))
    .unwrap();

    assert_eq!(parsed.lines.len(), 4);
    let ParsedLine::Record(ipv4) = &parsed.lines[0] else {
        panic!("expected an IPv4 record");
    };
    assert_eq!(ipv4.line, 1);
    assert_eq!(ipv4.ip, IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    assert_eq!(ipv4.domains, ["localhost", "api_test"]);
    assert_eq!(ipv4.comment.as_deref(), Some("local services"));

    let ParsedLine::Record(ipv6) = &parsed.lines[3] else {
        panic!("expected an IPv6 record");
    };
    assert_eq!(ipv6.line, 4);
    assert_eq!(ipv6.ip, IpAddr::V6(Ipv6Addr::LOCALHOST));
    assert_eq!(ipv6.domains, ["localhost."]);
}

#[test]
fn reports_every_invalid_line_with_preserved_line_numbers() {
    let parsed = parse(&record_set(
        "127.0.0.1 good.test\nnot-an-ip bad.test\n127.0.0.1 https://bad.test\n127.0.0.1\n",
    ));

    let diagnostics = parsed.unwrap_err();
    assert_eq!(
        diagnostics.iter().map(|item| item.line).collect::<Vec<_>>(),
        [2, 3, 4]
    );
    assert!(diagnostics[0].message.contains("IP address"));
    assert!(diagnostics[1].message.contains("ASCII hostname"));
    assert!(diagnostics[2].message.contains("hostname"));
    assert!(diagnostics.iter().all(|item| item.set_id == "set-1"));
}

#[test]
fn rejects_unsafe_or_unsupported_hostnames() {
    let cases = [
        "127.0.0.1 *.test",
        "127.0.0.1 example.test:8080",
        "127.0.0.1 café.test",
        "127.0.0.1 -bad.test",
        "127.0.0.1 bad-.test",
        "127.0.0.1 two..dots",
    ];

    for content in cases {
        let diagnostics = parse(&record_set(content)).unwrap_err();
        assert_eq!(diagnostics[0].line, 1, "input: {content:?}");
        assert!(
            diagnostics[0].message.contains("ASCII hostname"),
            "input: {content:?}, diagnostic: {:?}",
            diagnostics[0]
        );
    }
}

#[test]
fn rejects_nul_even_inside_a_comment() {
    let diagnostics = parse(&record_set("127.0.0.1 safe.test # bad\0comment")).unwrap_err();

    assert_eq!(diagnostics[0].line, 1);
    assert!(diagnostics[0].message.contains("NUL"));
}

#[test]
fn enforces_dns_name_and_label_byte_limits() {
    let long_label = "a".repeat(64);
    let long_name = [
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(62),
    ]
    .join(".");

    let label_error = parse(&record_set(&format!("127.0.0.1 {long_label}"))).unwrap_err();
    assert!(label_error[0].message.contains("63"));

    let name_error = parse(&record_set(&format!("127.0.0.1 {long_name}"))).unwrap_err();
    assert!(name_error[0].message.contains("253"));
}

#[test]
fn digest_is_sha256_hex() {
    assert_eq!(
        digest(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
