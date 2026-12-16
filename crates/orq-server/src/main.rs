use std::io::Write;
use std::process::ExitCode;

use clap::{ArgAction, Parser};
use orq_server::{ServerOptions, bind};

const DEFAULT_PORT: u16 = 4317;
const PORT_ENV: &str = "ORQ_PORT";

#[derive(Parser)]
#[command(
    name = "orq-server",
    version,
    about = "Servidor local de Orquestador Desktop en 127.0.0.1",
    help_template = "{about-with-newline}\nUso: {usage}\n\n{all-args}",
    override_usage = "orq-server [OPCIONES]",
    next_help_heading = "Opciones",
    disable_help_flag = true,
    disable_version_flag = true
)]
struct Options {
    #[arg(
        long,
        value_name = "PUERTO",
        help = "Puerto de 127.0.0.1; 0 elige uno libre"
    )]
    port: Option<u16>,
    #[arg(short, long, action = ArgAction::Help, help = "Muestra esta ayuda")]
    help: Option<bool>,
    #[arg(short = 'V', long, action = ArgAction::Version, help = "Muestra la versión")]
    version: Option<bool>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let options = match Options::try_parse() {
        Ok(options) => options,
        Err(error) if error.use_stderr() => {
            eprintln!("Argumentos no válidos. Uso: orq-server [--port <puerto>]");
            return ExitCode::from(2);
        }
        Err(error) => {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
    };
    let explicit = match options.port {
        Some(port) => Some(port),
        None => match std::env::var(PORT_ENV) {
            Ok(value) => match value.parse() {
                Ok(port) => Some(port),
                Err(_) => {
                    eprintln!("{PORT_ENV} no es un puerto válido.");
                    return ExitCode::from(2);
                }
            },
            Err(std::env::VarError::NotPresent) => None,
            Err(std::env::VarError::NotUnicode(_)) => {
                eprintln!("{PORT_ENV} no es un puerto válido.");
                return ExitCode::from(2);
            }
        },
    };
    let server = match bind(ServerOptions {
        port: explicit.unwrap_or(DEFAULT_PORT),
        fall_back_to_free_port: explicit.is_none(),
        ..ServerOptions::default()
    })
    .await
    {
        Ok(server) => server,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(1);
        }
    };
    let mut stdout = std::io::stdout();
    if writeln!(stdout, "URL: {}", server.launch_url())
        .and_then(|()| stdout.flush())
        .is_err()
    {
        return ExitCode::from(1);
    }
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    match server.serve(shutdown).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("El servidor se detuvo por un error.");
            ExitCode::from(1)
        }
    }
}
