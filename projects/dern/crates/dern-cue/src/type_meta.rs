//! Metadata extraction from CUE `#Type` definitions.
//!
//! Parses CUE type definitions across a vault module's source files to discover
//! field names, required/optional flags, derived interpolated fields, and
//! `@dern(...)` UI hints including `primary`, `secondary`, and `tertiary`
//! display priority tiers.

use std::collections::BTreeMap;

/// Display priority tier for a field inside a CUE `#Type` schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldTier {
    /// Shown by default in item views and editors.
    #[default]
    Primary,
    /// Shown behind an initial expansion toggle in item views and editors.
    Secondary,
    /// Shown behind a deeper expansion toggle in item views and editors.
    Tertiary,
}

impl FieldTier {
    /// Wire and attribute representation (`"primary"`, `"secondary"`, or `"tertiary"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
            Self::Tertiary => "tertiary",
        }
    }

    /// Parses a tier name (`primary`, `secondary`, or `tertiary`), ignoring case.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "primary" => Some(Self::Primary),
            "secondary" => Some(Self::Secondary),
            "tertiary" => Some(Self::Tertiary),
            _ => None,
        }
    }
}

/// Extracted metadata for a single field in a CUE `#Type` definition.
#[allow(clippy::struct_excessive_bools)] // Flat CUE field modifier flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueFieldMeta {
    /// Field name.
    pub key: String,
    /// Whether the field is required (`true`) or optional (`?`, `false`).
    pub required: bool,
    /// Display priority tier from `@dern(...)`, defaulting to [`FieldTier::Primary`].
    pub tier: FieldTier,
    /// Whether `@dern(...)` explicitly specified the field's tier.
    pub explicit_tier: bool,
    /// Whether `@dern(secret)` marked the field as sensitive.
    pub secret: bool,
    /// Whether `@dern(multiline)` marked the field as multi-line.
    pub multiline: bool,
    /// Whether the field value is derived via CUE string interpolation (`\(`).
    pub derived: bool,
    /// Optional editor hint from `@dern(hint="...")`.
    pub hint: Option<String>,
}

/// Extracted metadata for a CUE `#Type` definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueTypeMeta {
    /// Definition name without the leading `#` (for example, `"Login"`).
    pub name: String,
    /// Leading `//` doc comment lines immediately above `#Name:`, if any.
    pub description: Option<String>,
    /// Fields declared on the type in declaration order.
    pub fields: Vec<CueFieldMeta>,
    /// Whether the type uses open pattern constraints (`[...]: ...` or `...`).
    pub open: bool,
}

/// Parses every top-level `#Type` definition from the supplied CUE source files.
///
/// `#Secret` is returned first when present; remaining types are sorted
/// alphabetically by name. Duplicate definitions across files are merged in
/// encounter order so vault-level overlays can refine or annotate fields.
#[must_use]
pub fn parse_types<'a>(files: impl IntoIterator<Item = &'a str>) -> Vec<CueTypeMeta> {
    let mut by_name: BTreeMap<String, CueTypeMeta> = BTreeMap::new();
    let mut embeds_by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for src in files {
        for (parsed, embeds) in parse_file(src) {
            embeds_by_name
                .entry(parsed.name.clone())
                .or_default()
                .extend(embeds);
            match by_name.get_mut(&parsed.name) {
                Some(existing) => {
                    if existing.description.is_none() {
                        existing.description = parsed.description;
                    }
                    existing.open |= parsed.open;
                    for field in parsed.fields {
                        if let Some(prev) = existing.fields.iter_mut().find(|f| f.key == field.key)
                        {
                            prev.required |= field.required;
                            prev.secret |= field.secret;
                            prev.multiline |= field.multiline;
                            prev.derived |= field.derived;
                            if field.explicit_tier {
                                prev.tier = field.tier;
                                prev.explicit_tier = true;
                            }
                            if field.hint.is_some() {
                                prev.hint = field.hint;
                            }
                        } else {
                            existing.fields.push(field);
                        }
                    }
                }
                None => {
                    by_name.insert(parsed.name.clone(), parsed);
                }
            }
        }
    }

    // Propagate `open` across embedded definitions (e.g. `#MyEnv: #Env & { ... }`).
    loop {
        let mut changed = false;
        let open_names: std::collections::BTreeSet<String> = by_name
            .iter()
            .filter(|(_, m)| m.open)
            .map(|(n, _)| n.clone())
            .collect();
        for (name, embeds) in &embeds_by_name {
            if embeds.iter().any(|e| open_names.contains(e))
                && let Some(meta) = by_name.get_mut(name)
                && !meta.open
            {
                meta.open = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let mut out: Vec<CueTypeMeta> = by_name.into_values().collect();
    out.sort_by(|a, b| match (a.name == "Secret", b.name == "Secret") {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.cmp(&b.name),
    });
    out
}

fn parse_file(src: &str) -> Vec<(CueTypeMeta, Vec<String>)> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut depth: usize = 0;
    let mut out = Vec::new();
    let mut pending_doc: Vec<String> = Vec::new();
    let mut at_line_start = true;

    while i < len {
        let b = bytes[i];

        if depth == 0 {
            if at_line_start && (b == b' ' || b == b'\t') {
                while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
                    i += 1;
                }
                continue;
            }
            if b == b'\n' || b == b'\r' {
                if at_line_start {
                    pending_doc.clear();
                }
                i += 1;
                at_line_start = true;
                continue;
            }
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                let start = i + 2;
                let end = find_line_end(bytes, start);
                if at_line_start {
                    let comment = src[start..end].trim();
                    if !comment.is_empty() {
                        pending_doc.push(comment.to_owned());
                    }
                }
                i = end;
                at_line_start = false;
                continue;
            }
            if at_line_start
                && b == b'#'
                && let Some((def, embeds, next_i)) = try_parse_definition(src, i, &pending_doc)
            {
                out.push((def, embeds));
                pending_doc.clear();
                i = next_i;
                at_line_start = false;
                continue;
            }
            pending_doc.clear();
        }

        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i = find_line_end(bytes, i + 2);
            at_line_start = false;
            continue;
        }
        if b == b'"' || b == b'\'' {
            i = skip_string(bytes, i);
            at_line_start = false;
            continue;
        }
        match b {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        at_line_start = b == b'\n' || b == b'\r';
        i += 1;
    }

    out
}

fn try_parse_definition(
    src: &str,
    hash_idx: usize,
    doc_lines: &[String],
) -> Option<(CueTypeMeta, Vec<String>, usize)> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = hash_idx + 1;
    let name_start = i;
    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    let name = src[name_start..i].to_owned();
    while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i >= len || bytes[i] != b':' {
        return None;
    }
    let (fields, embeds, open, next_i) = parse_definition_rhs(src, i + 1);

    let description = if doc_lines.is_empty() {
        None
    } else {
        Some(doc_lines.join(" "))
    };

    Some((
        CueTypeMeta {
            name,
            description,
            fields,
            open,
        },
        embeds,
        next_i,
    ))
}

fn parse_definition_rhs(src: &str, mut i: usize) -> (Vec<CueFieldMeta>, Vec<String>, bool, usize) {
    let bytes = src.as_bytes();
    let len = bytes.len();

    // Scan the rest of the definition expression at depth 0, continuing across
    // newlines only when no expression token has appeared yet or right after `&`/`|`.
    let mut fields = Vec::new();
    let mut embeds = Vec::new();
    let mut open = false;
    let mut allow_newline = true;

    while i < len {
        let b = bytes[i];
        if b == b' ' || b == b'\t' {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i = find_line_end(bytes, i + 2);
            if !allow_newline {
                break;
            }
            continue;
        }
        if b == b'\n' || b == b'\r' {
            if allow_newline {
                i += 1;
                continue;
            }
            break;
        }
        if b == b'&' || b == b'|' {
            allow_newline = true;
            i += 1;
            continue;
        }
        if b == b'[' {
            open = true;
            allow_newline = false;
            i = skip_balanced(bytes, i, b'[', b']');
            continue;
        }
        if b == b'{' {
            allow_newline = false;
            let body_end = skip_balanced(bytes, i, b'{', b'}');
            let inner_end = if body_end > i + 1 && bytes.get(body_end - 1) == Some(&b'}') {
                body_end - 1
            } else {
                body_end
            };
            let body = &src[(i + 1)..inner_end.max(i + 1)];
            let (parsed_fields, body_open) = parse_struct_body(body);
            fields.extend(parsed_fields);
            open |= body_open;
            i = body_end;
            continue;
        }
        if b == b'"' || b == b'\'' {
            allow_newline = false;
            i = skip_string(bytes, i);
            continue;
        }
        if b == b'#'
            && i + 1 < len
            && (bytes[i + 1].is_ascii_alphanumeric() || bytes[i + 1] == b'_')
        {
            allow_newline = false;
            let ref_start = i + 1;
            let mut j = ref_start;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            embeds.push(src[ref_start..j].to_owned());
            i = j;
            continue;
        }
        allow_newline = false;
        i += 1;
    }

    (fields, embeds, open, i)
}

fn parse_struct_body(body: &str) -> (Vec<CueFieldMeta>, bool) {
    let mut fields = Vec::new();
    let mut open = false;
    let bytes = body.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n' | b',' | b';') {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i = find_line_end(bytes, i + 2);
            continue;
        }

        let stmt_start = i;
        let stmt_end = scan_statement_end(bytes, i);
        let stmt = body[stmt_start..stmt_end].trim();
        i = stmt_end;

        if stmt.is_empty() || stmt.starts_with("//") {
            continue;
        }
        if stmt == "..." {
            open = true;
            continue;
        }
        if stmt.starts_with('[') {
            open = true;
            continue;
        }
        if let Some(rest) = stmt.strip_prefix("let")
            && rest.starts_with(|c: char| c.is_ascii_whitespace())
        {
            continue;
        }
        if let Some(meta) = parse_field_statement(stmt) {
            fields.push(meta);
        }
    }

    (fields, open)
}

fn scan_statement_end(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    let mut i = start;
    let mut depth: usize = 0;

    while i < len {
        let b = bytes[i];
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i = find_line_end(bytes, i + 2);
            if depth == 0 {
                return i;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            i = skip_string(bytes, i);
            continue;
        }
        match b {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth = depth.saturating_sub(1),
            b'\n' | b'\r' | b';' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    len
}

fn parse_field_statement(stmt: &str) -> Option<CueFieldMeta> {
    let bytes = stmt.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let (key, next_i) = if bytes.first() == Some(&b'"') {
        let end = skip_string(bytes, 0);
        if end < 2 || bytes.get(end - 1) != Some(&b'"') {
            return None;
        }
        (unescape_basic_string(&stmt[1..(end - 1)]), end)
    } else {
        while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
        {
            i += 1;
        }
        if i == 0 {
            return None;
        }
        (stmt[..i].to_owned(), i)
    };

    // Hidden CUE fields (`_luhn`) and embedded definitions (`#Sub`) are not form fields.
    if key.is_empty() || key.starts_with('_') || key.starts_with('#') {
        return None;
    }

    i = next_i;
    while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }

    let mut required = true;
    if i < len && bytes[i] == b'?' {
        required = false;
        i += 1;
    } else if i < len && bytes[i] == b'!' {
        required = true;
        i += 1;
    }

    while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i >= len || bytes[i] != b':' {
        return None;
    }
    i += 1;
    if i < len && bytes[i] == b':' {
        return None;
    }

    let rhs = stmt[i..].trim();
    let (expr_part, dern_attrs) = extract_dern_attributes(rhs);

    let mut tier = FieldTier::Primary;
    let mut explicit_tier = false;
    let mut secret = false;
    let mut multiline = false;
    let mut hint = None;

    apply_dern_attributes(
        &dern_attrs,
        &mut tier,
        &mut explicit_tier,
        &mut secret,
        &mut multiline,
        &mut hint,
    );

    let derived = contains_string_interpolation(&expr_part);

    Some(CueFieldMeta {
        key,
        required,
        tier,
        explicit_tier,
        secret,
        multiline,
        derived,
        hint,
    })
}

fn apply_dern_attributes(
    dern_attrs: &[String],
    tier: &mut FieldTier,
    explicit_tier: &mut bool,
    secret: &mut bool,
    multiline: &mut bool,
    hint: &mut Option<String>,
) {
    for raw_arg in dern_attrs {
        for token in split_attr_args(raw_arg) {
            let t = token.trim();
            if t.is_empty() {
                continue;
            }
            if let Some(parsed_tier) = FieldTier::parse(t) {
                *tier = parsed_tier;
                *explicit_tier = true;
                continue;
            }
            if t.eq_ignore_ascii_case("secret") {
                *secret = true;
                continue;
            }
            if t.eq_ignore_ascii_case("multiline") {
                *multiline = true;
                continue;
            }
            if let Some((k, v)) = t.split_once('=') {
                let key_part = k.trim().to_ascii_lowercase();
                let val_part = unquote_attr_value(v.trim());
                match key_part.as_str() {
                    "tier" => {
                        if let Some(parsed_tier) = FieldTier::parse(&val_part) {
                            *tier = parsed_tier;
                            *explicit_tier = true;
                        }
                    }
                    "hint" if !val_part.is_empty() => {
                        *hint = Some(val_part);
                    }
                    _ => {}
                }
            }
        }
    }
}

fn extract_dern_attributes(rhs: &str) -> (String, Vec<String>) {
    let bytes = rhs.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut expr = String::with_capacity(rhs.len());
    let mut attrs = Vec::new();
    let mut depth: usize = 0;

    while i < len {
        let b = bytes[i];
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            break;
        }
        if b == b'"' || b == b'\'' {
            let end = skip_string(bytes, i);
            expr.push_str(&rhs[i..end]);
            i = end;
            continue;
        }
        if depth == 0 && rhs[i..].starts_with("@dern(") {
            let arg_start = i + "@dern(".len();
            let close_idx = skip_balanced(bytes, i + "@dern".len(), b'(', b')');
            if close_idx > arg_start {
                let inner_end = if bytes.get(close_idx.saturating_sub(1)) == Some(&b')') {
                    close_idx - 1
                } else {
                    close_idx
                };
                attrs.push(rhs[arg_start..inner_end].to_owned());
            }
            i = close_idx;
            continue;
        }
        match b {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        let ch = rhs[i..].chars().next().expect("valid UTF-8");
        expr.push(ch);
        i += ch.len_utf8();
    }

    (expr, attrs)
}

fn split_attr_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';
    let mut escaped = false;

    for ch in raw.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if in_quotes {
            if ch == '\\' {
                escaped = true;
                current.push(ch);
                continue;
            }
            if ch == quote_char {
                in_quotes = false;
            }
            current.push(ch);
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
            current.push(ch);
            continue;
        }
        if ch == ',' {
            out.push(current.trim().to_owned());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_owned());
    }
    out
}

fn unquote_attr_value(raw: &str) -> String {
    if raw.len() >= 2
        && ((raw.starts_with('"') && raw.ends_with('"'))
            || (raw.starts_with('\'') && raw.ends_with('\'')))
    {
        unescape_basic_string(&raw[1..(raw.len() - 1)])
    } else {
        raw.to_owned()
    }
}

fn unescape_basic_string(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn contains_string_interpolation(expr: &str) -> bool {
    let bytes = expr.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let end = skip_string(bytes, i);
            let slice = &expr[i..end];
            if has_cue_interpolation_escape(slice) {
                return true;
            }
            i = end;
            continue;
        }
        i += 1;
    }
    false
}

fn has_cue_interpolation_escape(slice: &str) -> bool {
    let b = slice.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            let mut j = i + 1;
            while j < b.len() && b[j] == b'#' {
                j += 1;
            }
            if j < b.len() && b[j] == b'(' {
                return true;
            }
            i = (i + 2).min(b.len());
            continue;
        }
        i += 1;
    }
    false
}

fn find_line_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
        i += 1;
    }
    i
}

/// Where [`skip`] is: inside brackets, or inside a string.
enum ScanFrame {
    /// Between `open` and `close`, `depth` levels deep.
    Balanced { open: u8, close: u8, depth: usize },
    /// Inside a string opened by `quote`, once or three times.
    Str { quote: u8, triple: bool },
}

/// Index just past the bracketed group that opens at or after `start`.
fn skip_balanced(bytes: &[u8], start: usize, open: u8, close: u8) -> usize {
    skip(
        bytes,
        start,
        ScanFrame::Balanced {
            open,
            close,
            depth: 0,
        },
    )
}

/// Index just past the string that opens at `start`.
fn skip_string(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let triple = start + 2 < bytes.len() && bytes[start + 1] == quote && bytes[start + 2] == quote;
    skip(
        bytes,
        start + if triple { 3 } else { 1 },
        ScanFrame::Str { quote, triple },
    )
}

/// Scans from `start` in `frame` to where that frame ends. Strings and their
/// `\(...)` interpolations nest in each other to any depth, so the nesting is
/// kept on a heap stack rather than the call stack: a config nested deeply
/// enough cannot overflow the stack, and every definition after it is still
/// seen.
fn skip(bytes: &[u8], start: usize, frame: ScanFrame) -> usize {
    let len = bytes.len();
    let mut stack = vec![frame];
    let mut i = start;
    while i < len {
        let Some(top) = stack.last_mut() else {
            return i;
        };
        match top {
            ScanFrame::Balanced { open, close, depth } => {
                let b = bytes[i];
                if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                    i = find_line_end(bytes, i + 2);
                    continue;
                }
                if b == b'"' || b == b'\'' {
                    let triple = i + 2 < len && bytes[i + 1] == b && bytes[i + 2] == b;
                    stack.push(ScanFrame::Str { quote: b, triple });
                    i += if triple { 3 } else { 1 };
                    continue;
                }
                i += 1;
                if b == *open {
                    *depth += 1;
                } else if b == *close {
                    *depth = depth.saturating_sub(1);
                    if *depth == 0 {
                        stack.pop();
                    }
                }
            }
            ScanFrame::Str { quote, triple } => {
                let (quote, triple) = (*quote, *triple);
                if bytes[i] == b'\\' {
                    if i + 1 < len && bytes[i + 1] == b'(' {
                        stack.push(ScanFrame::Balanced {
                            open: b'(',
                            close: b')',
                            depth: 0,
                        });
                        i += 1;
                    } else {
                        i = (i + 2).min(len);
                    }
                    continue;
                }
                if triple {
                    if i + 2 < len
                        && bytes[i] == quote
                        && bytes[i + 1] == quote
                        && bytes[i + 2] == quote
                    {
                        stack.pop();
                        i += 3;
                        continue;
                    }
                } else if bytes[i] == quote {
                    stack.pop();
                    i += 1;
                    continue;
                } else if bytes[i] == b'\n' {
                    // A single-line string ends, unterminated, at the newline.
                    stack.pop();
                    continue;
                }
                i += 1;
            }
        }
    }
    if stack.is_empty() { i } else { len }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_types;

    #[test]
    fn parses_core_type_field_tiers_and_derived_fields() {
        let module = core_types::module_with(&core_types::names()).unwrap();
        let parsed = parse_types(module.values().map(String::as_str));

        assert_eq!(parsed.first().map(|t| t.name.as_str()), Some("Secret"));
        assert_eq!(parsed.len(), core_types::names().len());

        let login = parsed.iter().find(|t| t.name == "Login").unwrap();
        let login_tiers: Vec<(&str, bool, FieldTier)> = login
            .fields
            .iter()
            .map(|f| (f.key.as_str(), f.required, f.tier))
            .collect();
        assert_eq!(
            login_tiers,
            vec![
                ("username", false, FieldTier::Primary),
                ("password", true, FieldTier::Primary),
                ("url", false, FieldTier::Secondary),
                ("totp", false, FieldTier::Primary),
            ]
        );

        let passport = parsed.iter().find(|t| t.name == "Passport").unwrap();
        let tier_of = |key: &str| {
            passport
                .fields
                .iter()
                .find(|f| f.key == key)
                .map(|f| f.tier)
                .unwrap()
        };
        assert_eq!(tier_of("givenNames"), FieldTier::Primary);
        assert_eq!(tier_of("surname"), FieldTier::Primary);
        assert_eq!(tier_of("number"), FieldTier::Primary);
        assert_eq!(tier_of("expires"), FieldTier::Primary);
        assert_eq!(tier_of("country"), FieldTier::Secondary);
        assert_eq!(tier_of("dateOfBirth"), FieldTier::Secondary);
        assert_eq!(tier_of("issued"), FieldTier::Tertiary);

        let identity = parsed.iter().find(|t| t.name == "Identity").unwrap();
        assert_eq!(
            identity
                .fields
                .iter()
                .filter(|f| f.tier == FieldTier::Primary)
                .map(|f| f.key.as_str())
                .collect::<Vec<_>>(),
            vec!["firstName", "lastName", "email", "phone"]
        );
        assert_eq!(
            identity
                .fields
                .iter()
                .filter(|f| f.tier == FieldTier::Tertiary)
                .map(|f| f.key.as_str())
                .collect::<Vec<_>>(),
            vec!["middleName", "birthDate", "company", "jobTitle", "website"]
        );

        let database = parsed.iter().find(|t| t.name == "Database").unwrap();
        let url = database.fields.iter().find(|f| f.key == "url").unwrap();
        assert!(url.derived);
        assert_eq!(url.tier, FieldTier::Primary);
        let port = database.fields.iter().find(|f| f.key == "port").unwrap();
        assert!(!port.derived);
        assert_eq!(port.tier, FieldTier::Secondary);

        let env = parsed.iter().find(|t| t.name == "Env").unwrap();
        assert!(env.open);
        assert_eq!(env.fields, []);
    }

    #[test]
    fn parses_custom_types_with_dern_attributes_and_defaults_to_primary() {
        let cue = r#"
package vault

// A custom hardware token schema.
#HardwareToken: {
	serial: string & !=""
	pin?: =~"^[0-9]{4,8}$" @dern(secondary, secret, hint="4-8 digits")
	recoveryKey?: string @dern(tier=tertiary, secret, multiline)
	_internal: string
}
"#;
        let parsed = parse_types([cue]);
        assert_eq!(parsed.len(), 1);
        let token = &parsed[0];
        assert_eq!(token.name, "HardwareToken");
        assert_eq!(
            token.description.as_deref(),
            Some("A custom hardware token schema.")
        );
        assert!(!token.open);
        assert_eq!(
            token.fields,
            vec![
                CueFieldMeta {
                    key: "serial".into(),
                    required: true,
                    tier: FieldTier::Primary,
                    explicit_tier: false,
                    secret: false,
                    multiline: false,
                    derived: false,
                    hint: None,
                },
                CueFieldMeta {
                    key: "pin".into(),
                    required: false,
                    tier: FieldTier::Secondary,
                    explicit_tier: true,
                    secret: true,
                    multiline: false,
                    derived: false,
                    hint: Some("4-8 digits".into()),
                },
                CueFieldMeta {
                    key: "recoveryKey".into(),
                    required: false,
                    tier: FieldTier::Tertiary,
                    explicit_tier: true,
                    secret: true,
                    multiline: true,
                    derived: false,
                    hint: None,
                },
            ]
        );
    }

    #[test]
    fn handles_regex_braces_and_ignores_comments() {
        let cue = r#"
// #Commented: { a: string }
#CustomBadge: {
	code: =~"^[A-Z]{3}[0-9]{4}$" @dern(primary)
	note?: string @dern(tertiary)
}
"#;
        let parsed = parse_types([cue]);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "CustomBadge");
        assert_eq!(parsed[0].fields.len(), 2);
        assert_eq!(parsed[0].fields[0].key, "code");
        assert_eq!(parsed[0].fields[0].tier, FieldTier::Primary);
        assert_eq!(parsed[0].fields[1].key, "note");
        assert_eq!(parsed[0].fields[1].tier, FieldTier::Tertiary);
    }

    #[test]
    fn deeply_nested_interpolations_do_not_overflow_the_stack() {
        // Each level is a string holding an interpolation that opens the
        // next string. The scanner once recursed per level and aborted the
        // process on a small stack.
        let levels = 100_000;
        let cue = format!(
            "#Deep: {{\n\tx: \"{}y{}\"\n}}\n#After: {{\n\ta: string\n}}\n",
            "\\(\"".repeat(levels),
            "\")".repeat(levels)
        );
        let parsed = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(move || parse_types([cue.as_str()]))
            .unwrap()
            .join()
            .unwrap();
        assert!(parsed.iter().any(|t| t.name == "Deep"));
        // Every definition after the deep one is still found.
        assert!(parsed.iter().any(|t| t.name == "After"));
    }

    #[test]
    fn additive_merge_raw_interpolation_embedded_open_and_unclosed_utf8_safe() {
        let base = r"
#Env: {
    [string]: string
}
#Base: {
    token: string @dern(secret, secondary)
    note?: string @dern(multiline)
}
";
        let overlay = r##"
#Base: {
    token: string @dern(hint="rotated")
}
#MyEnv:
    #Env & {
        raw_derived: #"prefix \#(items.foo.token)"#
    }
"##;
        let parsed = parse_types([base, overlay]);
        let base_meta = parsed.iter().find(|t| t.name == "Base").unwrap();
        let token = base_meta.fields.iter().find(|f| f.key == "token").unwrap();
        assert!(token.secret);
        assert_eq!(token.tier, FieldTier::Secondary);
        assert_eq!(token.hint.as_deref(), Some("rotated"));

        let my_env = parsed.iter().find(|t| t.name == "MyEnv").unwrap();
        assert!(my_env.open);
        let raw_derived = my_env
            .fields
            .iter()
            .find(|f| f.key == "raw_derived")
            .unwrap();
        assert!(raw_derived.derived);

        // Unclosed UTF-8 block or quoted field key must not panic.
        let _ = parse_types(["#Broken: {\n\t\"clé: string\n", "#Broken2: {\n\tx: \"é"]);
    }
}
