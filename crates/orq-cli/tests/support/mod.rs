use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

#[allow(dead_code)]
pub fn clean_orq_command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orq"));
    command.env_clear();
    for key in ["SYSTEMROOT", "PATHEXT", "TEMP", "TMP"] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    command
}

#[allow(dead_code)]
pub fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[allow(dead_code)]
pub fn fixture(folder: &str, name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(folder)
        .join(name)
}

#[allow(dead_code)]
pub fn compile_fake(dir_name: &str, exe_name: &str, source: &Path) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(dir_name);
    fs::create_dir_all(&dir).unwrap();
    let executable = dir.join(format!("{exe_name}{}", env::consts::EXE_SUFFIX));
    let status = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .args(["--edition", "2024", "-o"])
        .arg(&executable)
        .arg(source)
        .status()
        .unwrap();
    assert!(status.success());
    executable
}

#[allow(dead_code)]
pub fn compile_fake_source(dir_name: &str, exe_name: &str, source_text: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(dir_name);
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("fake.rs");
    fs::write(&source, source_text).unwrap();
    compile_fake(dir_name, exe_name, &source)
}

#[allow(dead_code)]
pub struct ChildGuard(Option<Child>);

#[allow(dead_code)]
impl ChildGuard {
    pub fn new(child: Child) -> Self {
        Self(Some(child))
    }

    pub fn as_mut(&mut self) -> &mut Child {
        self.0.as_mut().expect("child guard still owns child")
    }

    pub fn into_inner(mut self) -> Child {
        self.0.take().expect("child guard still owns child")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
