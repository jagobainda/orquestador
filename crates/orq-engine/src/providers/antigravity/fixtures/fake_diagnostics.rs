use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let response = match args.as_slice() {
        [version] if version == "--version" => {
            println!("agy 9.9.9 (falso)");
            return ExitCode::SUCCESS;
        }
        [models] if models == "models" => "agy-models.tsv",
        [prompt, usage, output, json]
            if prompt == "-p"
                && usage == "/usage"
                && output == "--output-format"
                && json == "json" =>
        {
            "agy-usage.jsonl"
        }
        _ => return ExitCode::FAILURE,
    };
    let dir = PathBuf::from(env::var_os("ORQ_A13_RESPUESTAS").unwrap());
    match fs::read_to_string(dir.join(response)) {
        Ok(body) => {
            println!("{body}");
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}
