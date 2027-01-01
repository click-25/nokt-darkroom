#![forbid(unsafe_code)]

//! Automated source-size guard enforcing `AGENTS.md` Section 7:
//! - Production source files (`.rs`, `.slint`, `.wgsl`, excluding tests and `#[cfg(test)]`
//!   inline modules) have a hard cap of 500 lines.
//! - Individual Slint `component` definitions have a hard cap of 300 lines.
//! - Mechanical numbered slice filenames (`*_1.rs`, `*_part2.rs`, etc.) are rejected.
//!
//! Only genuinely single-responsibility exceptions may be listed in the allowlists below,
//! each with a tight ratchet cap and explicit architectural justification.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const MAX_PROD_FILE_LINES: usize = 500;
const MAX_SLINT_COMPONENT_LINES: usize = 300;

/// Ratcheted single-responsibility production file exceptions `(rel_path, max_lines, reason)`.
const FILE_ALLOWLIST: &[(&str, usize, &str)] = &[
    (
        "crates/nokt-gpu/shaders/develop.wgsl",
        900,
        "Single-source GPU develop shader shared by preview and export (AGENTS.md §3); WGSL lacks native includes and text concatenation is forbidden (§7).",
    ),
    (
        "crates/nokt-app/ui/app.slint",
        650,
        "Slint compilation root and DarkroomWindow assembler exporting Rust bindings and top-level shell overlays (AGENTS.md §7).",
    ),
];

/// Ratcheted Slint component exceptions `(rel_path, component_name, max_lines, reason)`.
const COMPONENT_ALLOWLIST: &[(&str, &str, usize, &str)] = &[
    (
        "crates/nokt-app/ui/app.slint",
        "DarkroomWindow",
        610,
        "Root window assembler binding Rust shell properties/callbacks, shortcuts, stages, rail, and overlays.",
    ),
    (
        "crates/nokt-app/ui/workspace/mask-gizmo.slint",
        "MaskGizmoOverlay",
        425,
        "Interactive pointer hit-testing and drag/rotate state machine for linear & radial masks (visuals already split to mask-gizmo-visuals.slint).",
    ),
    (
        "crates/nokt-app/ui/workspace/canvas.slint",
        "CanvasView",
        425,
        "Single cohesive viewport mat orchestrating zoom/pan, brush/dropper, split compare, and tool overlay mounting.",
    ),
    (
        "crates/nokt-app/ui/inspector/ai-grade.slint",
        "AiGradePanel",
        340,
        "Cohesive local/cloud AI grading control panel.",
    ),
    (
        "crates/nokt-app/ui/export-form.slint",
        "ExportFormBody",
        330,
        "Cohesive export configuration form (format, color space, sizing, naming, metadata).",
    ),
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn collect_sources(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if entry.file_type()?.is_dir() {
            if name_str == "target" || name_str == "tests" {
                continue;
            }
            collect_sources(&path, out)?;
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str());
        if !matches!(ext, Some("rs" | "slint" | "wgsl")) {
            continue;
        }
        if is_test_only_file(&path) {
            continue;
        }
        out.push(path);
    }
    Ok(())
}

fn is_test_only_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name == "tests.rs"
        || name.ends_with("_test.rs")
        || name.ends_with("_tests.rs")
        || name == "test_fixtures.rs"
}

fn relative_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Counts production lines in a Rust file by excluding `#[cfg(test)] mod <name> { ... }` blocks.
fn count_rust_prod_lines(src: &str) -> usize {
    let lines: Vec<&str> = src.lines().collect();
    let mut prod_lines = 0usize;
    let mut idx = 0usize;

    while idx < lines.len() {
        if is_cfg_test_attr(lines[idx])
            && let Some(mod_line_idx) = find_inline_test_mod_header(&lines, idx + 1)
        {
            idx = skip_braced_block(&lines, mod_line_idx);
            continue;
        }
        prod_lines += 1;
        idx += 1;
    }

    prod_lines
}

fn is_cfg_test_attr(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed == "#[cfg(test)]"
        || trimmed.starts_with("#[cfg(all(test,")
        || trimmed.starts_with("#[cfg(all(test ")
}

/// Returns the line index of `mod <name> {` if an inline test module immediately follows
/// `#[cfg(test)]` (allowing blank lines, comments, and additional `#[...]` attributes).
fn find_inline_test_mod_header(lines: &[&str], mut idx: usize) -> Option<usize> {
    while idx < lines.len() {
        let trimmed = lines[idx].trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("#[") {
            idx += 1;
            continue;
        }
        let is_mod = trimmed.starts_with("mod ")
            || trimmed.starts_with("pub mod ")
            || trimmed.starts_with("pub(crate) mod ")
            || trimmed.starts_with("pub(super) mod ");
        if is_mod && !trimmed.ends_with(';') {
            return Some(idx);
        }
        return None;
    }
    None
}

/// Advances past a `{ ... }` block starting at `start_line`, respecting comments and string
/// literals, and returns the first line index after the matching `}`.
fn skip_braced_block(lines: &[&str], start_line: usize) -> usize {
    let mut depth = 0i32;
    let mut seen_open = false;
    let mut block_comment_depth = 0usize;
    let mut in_string = false;
    let mut raw_hashes: Option<usize> = None;

    for (offset, line) in lines[start_line..].iter().enumerate() {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if block_comment_depth > 0 {
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    block_comment_depth += 1;
                    i += 2;
                } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    block_comment_depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if let Some(hashes) = raw_hashes {
                if bytes[i] == b'"' && has_n_hashes(bytes, i + 1, hashes) {
                    raw_hashes = None;
                    i += 1 + hashes;
                } else {
                    i += 1;
                }
                continue;
            }
            if in_string {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'"' {
                    in_string = false;
                    i += 1;
                } else {
                    i += 1;
                }
                continue;
            }

            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                break;
            }
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                block_comment_depth += 1;
                i += 2;
                continue;
            }
            if let Some((hashes, advance)) = match_raw_string_start(bytes, i) {
                raw_hashes = Some(hashes);
                i += advance;
                continue;
            }
            if bytes[i] == b'"' {
                in_string = true;
                i += 1;
                continue;
            }
            if bytes[i] == b'\''
                && let Some(char_len) = match_char_literal(bytes, i)
            {
                i += char_len;
                continue;
            }
            if bytes[i] == b'{' {
                depth += 1;
                seen_open = true;
            } else if bytes[i] == b'}' {
                depth -= 1;
                if seen_open && depth == 0 {
                    return start_line + offset + 1;
                }
            }
            i += 1;
        }
    }
    lines.len()
}

fn has_n_hashes(bytes: &[u8], start: usize, n: usize) -> bool {
    start + n <= bytes.len() && bytes[start..start + n].iter().all(|&b| b == b'#')
}

fn match_raw_string_start(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return None;
    }
    let prefix = if bytes[i] == b'r' {
        1
    } else if i + 1 < bytes.len() && (bytes[i] == b'b' || bytes[i] == b'c') && bytes[i + 1] == b'r'
    {
        2
    } else {
        return None;
    };
    let mut j = i + prefix;
    while j < bytes.len() && bytes[j] == b'#' {
        j += 1;
    }
    if j < bytes.len() && bytes[j] == b'"' {
        Some((j - (i + prefix), j - i + 1))
    } else {
        None
    }
}

fn match_char_literal(bytes: &[u8], i: usize) -> Option<usize> {
    let next = i + 1;
    if next >= bytes.len() {
        return None;
    }
    if bytes[next] == b'\\' {
        let mut j = next + 1;
        if j >= bytes.len() {
            return None;
        }
        if bytes[j] == b'u' && j + 1 < bytes.len() && bytes[j + 1] == b'{' {
            j += 2;
            while j < bytes.len() && bytes[j] != b'}' {
                j += 1;
            }
            if j + 1 < bytes.len() && bytes[j] == b'}' && bytes[j + 1] == b'\'' {
                return Some(j + 2 - i);
            }
            return None;
        }
        if bytes[j] == b'x' {
            if j + 3 < bytes.len() && bytes[j + 3] == b'\'' {
                return Some(j + 4 - i);
            }
            return None;
        }
        if j + 1 < bytes.len() && bytes[j + 1] == b'\'' {
            return Some(j + 2 - i);
        }
        return None;
    }
    // Single UTF-8 scalar value (1..=4 bytes) followed immediately by closing `'`.
    for width in 1..=4 {
        if next + width < bytes.len()
            && bytes[next + width] == b'\''
            && std::str::from_utf8(&bytes[next..next + width]).is_ok_and(|s| s.chars().count() == 1)
        {
            return Some(width + 2);
        }
    }
    None
}

fn parse_slint_components(src: &str) -> Vec<(String, usize)> {
    let lines: Vec<&str> = src.lines().collect();
    let mut components = Vec::new();
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = lines[idx];
        let rest = line
            .strip_prefix("export component ")
            .or_else(|| line.strip_prefix("component "));
        if let Some(rest) = rest {
            let name = rest
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                .next()
                .unwrap_or_default()
                .to_owned();
            let end = skip_braced_block(&lines, idx);
            components.push((name, end - idx));
            idx = end;
            continue;
        }
        idx += 1;
    }

    components
}

fn is_numbered_slice_stem(stem: &str) -> bool {
    if let Some((_, suffix)) = stem.rsplit_once('_')
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if let Some(idx) = stem.rfind("part") {
        let tail = &stem[idx + 4..];
        if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    false
}

#[test]
fn production_files_respect_size_limit_and_allowlist_ratchet() -> io::Result<()> {
    let root = workspace_root();
    let mut files = Vec::new();
    collect_sources(&root.join("crates"), &mut files)?;
    files.sort();

    let mut seen_allowlisted = HashSet::new();
    let mut failures = Vec::new();

    for path in &files {
        let rel = relative_posix(&root, path);
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && is_numbered_slice_stem(stem)
        {
            failures.push(format!(
                "{rel}: numbered slice filename is forbidden by AGENTS.md §7; name modules by responsibility."
            ));
        }

        let src = fs::read_to_string(path)?;
        let prod_lines = if path.extension().is_some_and(|e| e == "rs") {
            count_rust_prod_lines(&src)
        } else {
            src.lines().count()
        };

        if let Some(&(_, cap, _reason)) = FILE_ALLOWLIST.iter().find(|&&(p, _, _)| p == rel) {
            seen_allowlisted.insert(rel.clone());
            if prod_lines > cap {
                failures.push(format!(
                    "{rel}: {prod_lines} prod lines exceeds allowlist cap {cap}. Split new responsibilities instead of raising the cap."
                ));
            } else if prod_lines <= MAX_PROD_FILE_LINES {
                failures.push(format!(
                    "{rel}: {prod_lines} prod lines is now <= {MAX_PROD_FILE_LINES}; remove it from FILE_ALLOWLIST to tighten the ratchet."
                ));
            }
        } else if prod_lines > MAX_PROD_FILE_LINES {
            failures.push(format!(
                "{rel}: {prod_lines} prod lines exceeds hard limit {MAX_PROD_FILE_LINES} (AGENTS.md §7). Split by cohesive responsibility before committing."
            ));
        }
    }

    for &(rel, _, _) in FILE_ALLOWLIST {
        if !seen_allowlisted.contains(rel) {
            failures.push(format!(
                "FILE_ALLOWLIST entry '{rel}' no longer exists; remove the stale entry."
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "AGENTS.md §7 production file size guard failed:\n- {}",
        failures.join("\n- ")
    );
    Ok(())
}

#[test]
fn slint_components_respect_size_limit_and_allowlist_ratchet() -> io::Result<()> {
    let root = workspace_root();
    let mut files = Vec::new();
    collect_sources(&root.join("crates/nokt-app/ui"), &mut files)?;
    files.sort();

    let mut seen_allowlisted = HashSet::new();
    let mut failures = Vec::new();

    for path in &files {
        if path.extension().and_then(|e| e.to_str()) != Some("slint") {
            continue;
        }
        let rel = relative_posix(&root, path);
        let src = fs::read_to_string(path)?;
        for (name, lines) in parse_slint_components(&src) {
            if let Some(&(_, _, cap, _reason)) = COMPONENT_ALLOWLIST
                .iter()
                .find(|&&(p, c, _, _)| p == rel && c == name)
            {
                seen_allowlisted.insert((rel.clone(), name.clone()));
                if lines > cap {
                    failures.push(format!(
                        "{rel} :: {name}: {lines} lines exceeds allowlist cap {cap}. Extract subcomponents instead of raising the cap."
                    ));
                } else if lines <= MAX_SLINT_COMPONENT_LINES {
                    failures.push(format!(
                        "{rel} :: {name}: {lines} lines is now <= {MAX_SLINT_COMPONENT_LINES}; remove it from COMPONENT_ALLOWLIST to tighten the ratchet."
                    ));
                }
            } else if lines > MAX_SLINT_COMPONENT_LINES {
                failures.push(format!(
                    "{rel} :: {name}: {lines} lines exceeds hard limit {MAX_SLINT_COMPONENT_LINES} (AGENTS.md §7). Split into independent interaction subcomponents."
                ));
            }
        }
    }

    for &(rel, name, _, _) in COMPONENT_ALLOWLIST {
        if !seen_allowlisted.contains(&(rel.to_owned(), name.to_owned())) {
            failures.push(format!(
                "COMPONENT_ALLOWLIST entry '{rel} :: {name}' no longer exists; remove the stale entry."
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "AGENTS.md §7 Slint component size guard failed:\n- {}",
        failures.join("\n- ")
    );
    Ok(())
}

#[test]
fn rust_prod_line_counter_excludes_only_inline_test_modules() {
    let sample = concat!(
        "fn prod_a<'a, 'b>(s: &'a str, _t: &'b str) -> &'a str { s }\n",
        "#[cfg(test)]\n",
        "#[allow(dead_code)]\n",
        "mod tests {\n",
        "    const RAW: &str = r#\"\n",
        "}\n",
        "\"#;\n",
        "    fn helper<'a, 'b>() { let _ = ('}', '中', '\\u{7d}', '\\x7d'); }\n",
        "}\n",
        "fn prod_b() {}\n",
    );
    assert_eq!(count_rust_prod_lines(sample), 2);
}
