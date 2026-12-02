use std::env;
use std::path::Path;
use std::process::Command;

#[test]
#[ignore = "requiere Python y ORQ_PYTHON_SKILL_DIR con una copia de solo lectura"]
fn python_cli_parity() {
    let Some(skill) = env::var_os("ORQ_PYTHON_SKILL_DIR") else {
        eprintln!("Paridad omitida: define ORQ_PYTHON_SKILL_DIR con una copia de solo lectura.");
        return;
    };
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity_cases/run.py");
    let temp = tempfile::tempdir().expect("no se pudo crear el directorio temporal");
    let status = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args(["-I", "-B", "-X", "utf8"])
        .arg(runner)
        .arg(skill)
        .arg(env!("CARGO_BIN_EXE_orq"))
        .arg(temp.path())
        .arg(env!("CARGO_PKG_VERSION"))
        .status()
        .expect("no se pudo iniciar Python para la suite diferencial");
    assert!(status.success(), "falló la suite diferencial ({status})");
}
