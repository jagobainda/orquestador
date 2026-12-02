use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use orq_server::{ServerOptions, bind};

const DEFAULT_PORT: u16 = 4317;

#[derive(Parser)]
#[command(
    name = "orq-server",
    version,
    about = "Servidor local de Orquestador Desktop en 127.0.0.1"
)]
struct Options {
    #[arg(long, help = "Puerto de 127.0.0.1; 0 elige uno libre")]
    port: Option<u16>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let options = Options::parse();
    let port = match options.port {
        Some(port) => port,
        None => match std::env::var("ORQ_PORT") {
            Ok(value) => match value.parse() {
                Ok(port) => port,
                Err(_) => {
                    eprintln!("ORQ_PORT no es un puerto válido.");
                    return ExitCode::from(2);
                }
            },
            Err(_) => DEFAULT_PORT,
        },
    };
    let server = match bind(ServerOptions {
        port,
        folder_picker: None,
    })
    .await
    {
        Ok(server) => server,
        Err(_) => {
            eprintln!("No se pudo abrir el puerto {port} en 127.0.0.1.");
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
