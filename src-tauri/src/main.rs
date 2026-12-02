#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use orq_server::{ServerOptions, bind};
use tauri::{WebviewUrl, WebviewWindowBuilder};

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let server = tauri::async_runtime::block_on(bind(ServerOptions::default()))?;
            let url = server.launch_url().parse()?;
            tauri::async_runtime::spawn(server.serve(std::future::pending()));
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("Orquestador Desktop")
                .inner_size(1280.0, 820.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("no se pudo iniciar Orquestador Desktop");
}
