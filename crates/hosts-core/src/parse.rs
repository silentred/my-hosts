use std::net::IpAddr;

use crate::{Diagnostic, ParsedLine, ParsedRecord, ParsedSet, RecordSet};

pub fn parse(set: &RecordSet) -> Result<ParsedSet, Vec<Diagnostic>> {
    let mut lines = Vec::new();
    let mut diagnostics = Vec::new();

    for (index, raw_line) in set.content.lines().enumerate() {
        let line_number = index + 1;
        let raw_line = if index == 0 {
            raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line)
        } else {
            raw_line
        };
        if raw_line.contains('\0') {
            diagnostics.push(diagnostic(
                set,
                line_number,
                "NUL bytes are not allowed in hosts content",
            ));
            continue;
        }
        let (mapping, comment) = match raw_line.split_once('#') {
            Some((mapping, comment)) => (mapping, Some(comment.trim().to_owned())),
            None => (raw_line, None),
        };
        let fields: Vec<_> = mapping.split_whitespace().collect();

        if fields.is_empty() {
            match comment {
                Some(comment) => lines.push(ParsedLine::Comment {
                    line: line_number,
                    comment,
                }),
                None => lines.push(ParsedLine::Blank { line: line_number }),
            }
            continue;
        }

        let Ok(ip) = fields[0].parse::<IpAddr>() else {
            diagnostics.push(diagnostic(
                set,
                line_number,
                "expected a valid IP address (IPv4 or IPv6)",
            ));
            continue;
        };
        if fields.len() == 1 {
            diagnostics.push(diagnostic(
                set,
                line_number,
                "expected at least one hostname after the IP address",
            ));
            continue;
        }

        let mut invalid = None;
        for domain in &fields[1..] {
            if let Err(message) = validate_domain(domain) {
                invalid = Some(message);
                break;
            }
        }
        if let Some(message) = invalid {
            diagnostics.push(diagnostic(set, line_number, message));
            continue;
        }

        lines.push(ParsedLine::Record(ParsedRecord {
            line: line_number,
            ip,
            domains: fields[1..]
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
            comment,
        }));
    }

    if diagnostics.is_empty() {
        Ok(ParsedSet { lines })
    } else {
        Err(diagnostics)
    }
}

fn validate_domain(domain: &str) -> Result<(), String> {
    let canonical = domain.strip_suffix('.').unwrap_or(domain);
    if canonical.is_empty() {
        return Err(hostname_message());
    }
    if !canonical.is_ascii() {
        return Err(
            "expected an ASCII hostname; enter international names in Punycode form".to_owned(),
        );
    }
    if canonical.len() > 253 {
        return Err("hostname must not exceed 253 bytes".to_owned());
    }

    for label in canonical.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            if label.len() > 63 {
                return Err("hostname labels must not exceed 63 bytes".to_owned());
            }
            return Err(hostname_message());
        }
    }

    Ok(())
}

fn hostname_message() -> String {
    "expected an ASCII hostname using letters, digits, hyphens, underscores, and dots".to_owned()
}

fn diagnostic(set: &RecordSet, line: usize, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        set_id: set.id.clone(),
        line,
        message: message.into(),
    }
}
