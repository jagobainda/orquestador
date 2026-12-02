use std::io;
use std::path::{Path, PathBuf};

use super::CommandSpec;

#[cfg(windows)]
const CLAUDE_ENTRY: &str = r"@anthropic-ai\claude-code\bin\claude.exe";

pub fn resolve_executable(name: impl AsRef<Path>) -> io::Result<PathBuf> {
    find_executable(name.as_ref(), is_supported)
}

fn find_executable(name: &Path, supported: impl Fn(&Path) -> bool) -> io::Result<PathBuf> {
    which::which_all_global(name)
        .ok()
        .and_then(|mut paths| paths.find(|path| path.is_absolute() && supported(path)))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no se encuentra '{}' en PATH", name.display()),
            )
        })
}

pub fn resolve_claude_executable(name: impl AsRef<Path>) -> io::Result<PathBuf> {
    let candidate = resolve_executable(name)?;
    #[cfg(windows)]
    if is_batch(&candidate) {
        if !has_stem(&candidate, "claude") {
            return Err(unrecognized_shim(&candidate));
        }
        return npm_entry(&candidate, CLAUDE_ENTRY);
    }
    Ok(candidate)
}

pub fn validate_argv(executable: &Path, args: &[String]) -> io::Result<()> {
    #[cfg(windows)]
    if is_batch(executable)
        && let Some(arg) = args
            .iter()
            .find(|arg| arg.contains(['&', '|', '<', '>', '^', '%', '!', '"', '\r', '\n']))
    {
        return Err(invalid(format!(
            "argumento con metacaracteres de cmd.exe no permitido: {}",
            python_repr(arg)
        )));
    }
    if executable.as_os_str().as_encoded_bytes().contains(&0)
        || args.iter().any(|arg| arg.contains('\0'))
    {
        return Err(invalid("argumento con byte nulo"));
    }
    Ok(())
}

pub(super) fn launch_target(spec: &CommandSpec) -> io::Result<(PathBuf, Option<PathBuf>)> {
    validate_argv(&spec.executable, &spec.args)?;
    let candidate = resolve_executable(&spec.executable)?;
    #[cfg(windows)]
    if is_batch(&candidate) {
        validate_argv(&candidate, &spec.args)?;
        return npm_target(candidate);
    }
    Ok((candidate, None))
}

fn is_supported(path: &Path) -> bool {
    #[cfg(windows)]
    {
        has_extension(path, "exe") || is_batch(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        true
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[cfg(windows)]
fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|value| value.eq_ignore_ascii_case(extension))
}

#[cfg(windows)]
fn has_stem(path: &Path, stem: &str) -> bool {
    path.file_stem()
        .is_some_and(|value| value.eq_ignore_ascii_case(stem))
}

#[cfg(windows)]
fn is_batch(path: &Path) -> bool {
    has_extension(path, "cmd") || has_extension(path, "bat")
}

#[cfg(windows)]
fn npm_target(shim: PathBuf) -> io::Result<(PathBuf, Option<PathBuf>)> {
    if has_stem(&shim, "claude") {
        return npm_entry(&shim, CLAUDE_ENTRY).map(|program| (program, None));
    }
    let entry = if has_stem(&shim, "codex") {
        r"@openai\codex\bin\codex.js"
    } else if has_stem(&shim, "kimi") {
        r"@moonshot-ai\kimi-code\dist\main.mjs"
    } else {
        return Err(unrecognized_shim(&shim));
    };
    let entry = npm_entry(&shim, entry)?;
    let local_node = shim.with_file_name("node.exe");
    let node = if local_node.is_file() {
        local_node
    } else {
        find_executable(Path::new("node.exe"), |path| has_extension(path, "exe"))?
    };
    Ok((node, Some(entry)))
}

#[cfg(windows)]
fn npm_entry(shim: &Path, relative_path: &str) -> io::Result<PathBuf> {
    let entry = shim.with_file_name("node_modules").join(relative_path);
    if entry.is_file() {
        Ok(entry)
    } else {
        Err(unrecognized_shim(shim))
    }
}

#[cfg(windows)]
fn unrecognized_shim(shim: &Path) -> io::Error {
    invalid(format!("shim npm no reconocido: {}", shim.display()))
}

#[cfg(windows)]
fn python_repr(value: &str) -> String {
    use std::fmt::Write;
    use std::sync::LazyLock;

    static NON_PRINTABLE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[\p{C}\p{Z}]").unwrap());

    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut repr = String::new();
    repr.push(quote);
    for ch in value.chars() {
        match ch {
            '\\' => repr.push_str(r"\\"),
            '\r' => repr.push_str(r"\r"),
            '\n' => repr.push_str(r"\n"),
            '\t' => repr.push_str(r"\t"),
            ch if ch == quote => {
                repr.push('\\');
                repr.push(ch);
            }
            ch if ch != ' ' && NON_PRINTABLE.is_match(ch.encode_utf8(&mut [0; 4])) => {
                let code = u32::from(ch);
                if code <= 0xff {
                    write!(repr, "\\x{code:02x}").unwrap();
                } else if code <= 0xffff {
                    write!(repr, "\\u{code:04x}").unwrap();
                } else {
                    write!(repr, "\\U{code:08x}").unwrap();
                }
            }
            ch => repr.push(ch),
        }
    }
    repr.push(quote);
    repr
}
