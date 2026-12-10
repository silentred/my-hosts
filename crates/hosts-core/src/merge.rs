use std::collections::{HashMap, hash_map::Entry};

use crate::{Diagnostic, MergeResult, Origin, Override, ParsedLine, ParsedSet, RecordSet, parse};

pub type OriginKey = (String, bool);
pub type OriginIndex = HashMap<OriginKey, Origin>;
type ConflictKey = OriginKey;
type Occurrence = (usize, usize);

struct EnabledSet<'a> {
    source: &'a RecordSet,
    parsed: ParsedSet,
    last_occurrences: HashMap<ConflictKey, Occurrence>,
}

pub fn merge(sets: &[RecordSet]) -> Result<MergeResult, Vec<Diagnostic>> {
    merge_with_origins(sets).map(|(result, _)| result)
}

pub fn merge_with_origins(
    sets: &[RecordSet],
) -> Result<(MergeResult, OriginIndex), Vec<Diagnostic>> {
    let mut enabled = Vec::new();
    let mut diagnostics = Vec::new();

    for set in sets.iter().filter(|set| set.enabled) {
        match parse(set) {
            Ok(parsed) => {
                let last_occurrences = last_occurrences(&parsed);
                enabled.push(EnabledSet {
                    source: set,
                    parsed,
                    last_occurrences,
                });
            }
            Err(mut errors) => diagnostics.append(&mut errors),
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let mut winners = HashMap::<ConflictKey, Origin>::new();
    let mut overrides = Vec::new();

    for set in &enabled {
        for (line_index, line) in set.parsed.lines.iter().enumerate() {
            let ParsedLine::Record(record) = line else {
                continue;
            };
            for (domain_index, domain) in record.domains.iter().enumerate() {
                let key = conflict_key(domain, record.ip.is_ipv6());
                if set.last_occurrences.get(&key) != Some(&(line_index, domain_index)) {
                    continue;
                }

                let origin = Origin {
                    set_id: set.source.id.clone(),
                    set_name: set.source.name.clone(),
                    line: record.line,
                    ip: record.ip.to_string(),
                };
                match winners.entry(key) {
                    Entry::Vacant(slot) => {
                        slot.insert(origin);
                    }
                    Entry::Occupied(slot) => overrides.push(Override {
                        domain: canonical_domain(domain),
                        winner: slot.get().clone(),
                        loser: origin,
                    }),
                }
            }
        }
    }

    let mut content = String::new();
    for set in &enabled {
        render_set(set, &winners, &mut content);
    }

    Ok((MergeResult { content, overrides }, winners))
}

fn last_occurrences(parsed: &ParsedSet) -> HashMap<ConflictKey, Occurrence> {
    let mut occurrences = HashMap::new();
    for (line_index, line) in parsed.lines.iter().enumerate() {
        let ParsedLine::Record(record) = line else {
            continue;
        };
        for (domain_index, domain) in record.domains.iter().enumerate() {
            occurrences.insert(
                conflict_key(domain, record.ip.is_ipv6()),
                (line_index, domain_index),
            );
        }
    }
    occurrences
}

fn render_set(set: &EnabledSet<'_>, winners: &HashMap<ConflictKey, Origin>, output: &mut String) {
    for (line_index, line) in set.parsed.lines.iter().enumerate() {
        match line {
            ParsedLine::Blank { .. } => output.push('\n'),
            ParsedLine::Comment { comment, .. } => {
                output.push('#');
                if !comment.is_empty() {
                    output.push(' ');
                    output.push_str(comment);
                }
                output.push('\n');
            }
            ParsedLine::Record(record) => {
                let mut domains = Vec::new();
                for (domain_index, domain) in record.domains.iter().enumerate() {
                    let key = conflict_key(domain, record.ip.is_ipv6());
                    if set.last_occurrences.get(&key) != Some(&(line_index, domain_index)) {
                        continue;
                    }
                    let Some(winner) = winners.get(&key) else {
                        continue;
                    };
                    if winner.set_id == set.source.id
                        && winner.line == record.line
                        && winner.ip == record.ip.to_string()
                    {
                        domains.push(domain.as_str());
                    }
                }
                if domains.is_empty() {
                    continue;
                }

                output.push_str(&record.ip.to_string());
                output.push(' ');
                output.push_str(&domains.join(" "));
                if let Some(comment) = &record.comment {
                    output.push_str(" #");
                    if !comment.is_empty() {
                        output.push(' ');
                        output.push_str(comment);
                    }
                }
                output.push('\n');
            }
        }
    }
}

pub fn origin_key(domain: &str, is_ipv6: bool) -> OriginKey {
    (canonical_domain(domain), is_ipv6)
}

fn conflict_key(domain: &str, is_ipv6: bool) -> ConflictKey {
    origin_key(domain, is_ipv6)
}

fn canonical_domain(domain: &str) -> String {
    domain
        .strip_suffix('.')
        .unwrap_or(domain)
        .to_ascii_lowercase()
}
