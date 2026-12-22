use super::records::Record;

/// Reads the `|Kind|Key:Value|...` lines of a `.nwctxt` document; `!` header lines are skipped.
pub fn parse(text: &str) -> Vec<Record> {
    text.lines()
        .take_while(|line| !line.starts_with("!NoteWorthyComposer-End"))
        .filter_map(parse_line)
        .collect()
}

fn parse_line(line: &str) -> Option<Record> {
    let mut parts = split_unescaped(line.trim().strip_prefix('|')?).into_iter();
    let mut record = Record::new(parts.next()?);
    for part in parts {
        let (key, value) = part.split_once(':').unwrap_or((part, ""));
        record.fields.push((key.to_string(), unescape(value)));
    }
    Some(record)
}

/// Splits on `|`, ignoring escaped (`\|`) and quoted ones.
fn split_unescaped(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '|' if !quoted => {
                parts.push(&line[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&line[start..]);
    parts
}

fn unescape(value: &str) -> String {
    let inner = value
        .strip_prefix('"')
        .map(|v| v.strip_suffix('"').unwrap_or(v));
    let Some(inner) = inner else {
        return value.to_string();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            },
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_escaped_and_quoted_separators_inside_values() {
        let records = parse("!NoteWorthyComposer(2.75)\r\n|Text|Text:\"a\\|b: \\\"c\\\"|d\\n\"|Pos:8\r\n");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].get("Text"), Some("a|b: \"c\"|d\n"));
        assert_eq!(records[0].number::<i32>("Pos"), Some(8));
    }

    #[test]
    fn reads_flags_and_stops_at_the_footer() {
        let records = parse("|Note|Dur:8th,Triplet=First|Pos:0\n!NoteWorthyComposer-End\n|Bar");
        assert_eq!(records.len(), 1);
        assert!(records[0].has("Dur", "Triplet"));
        assert!(!records[0].has("Dur", "Slur"));
    }
}
