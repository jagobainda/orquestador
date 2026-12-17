#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::io;
use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use orq_server::{ServerOptions, bind};
use tauri::async_runtime::{self, JoinHandle, Sender};
use tauri::webview::NewWindowResponse;
use tauri::{
    App, AppHandle, Manager, RunEvent, Theme, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use windows_sys::Win32::Foundation::COLORREF;
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};
use windows_sys::core::HRESULT;

const APP_NAME: &str = "Orquestador Desktop";
const MAIN_WINDOW: &str = "main";
const TITLE_BAR_COLOR: COLORREF = 0x001F_1F1F;
const WEBVIEW_PROFILE_ENV: &str = "WEBVIEW2_USER_DATA_FOLDER";
const WINDOW_ERROR: &str =
    "No se pudo abrir la ventana. Comprueba que WebView2 Runtime está instalado.";

struct RunningServer {
    shutdown: Sender<()>,
    task: JoinHandle<io::Result<()>>,
}

#[derive(Default)]
struct Server(Mutex<Option<RunningServer>>);

impl Server {
    fn running(&self) -> MutexGuard<'_, Option<RunningServer>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_window(app)
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(Server::default())
        .setup(|app| {
            if let Err(message) = start(app) {
                let handle = app.handle().clone();
                app.dialog()
                    .message(message)
                    .title(APP_NAME)
                    .kind(MessageDialogKind::Error)
                    .show(move |_| handle.exit(1));
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("no se pudo iniciar Orquestador Desktop")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                stop_server(app);
            }
        });
}

fn start(app: &App) -> Result<(), String> {
    let server = async_runtime::block_on(bind(ServerOptions::default()))
        .map_err(|error| error.to_string())?;
    let launch: Url = server
        .launch_url()
        .parse()
        .map_err(|_| WINDOW_ERROR.to_string())?;
    let (shutdown, mut stopped) = async_runtime::channel(1);
    let task = async_runtime::spawn(server.serve(async move {
        let _ = stopped.recv().await;
    }));
    *app.state::<Server>().running() = Some(RunningServer { shutdown, task });
    open_window(app, launch).map_err(|_| WINDOW_ERROR.to_string())
}

fn open_window(app: &App, launch: Url) -> tauri::Result<()> {
    let origin = launch.origin();
    let mut window = WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::External(launch))
        .title(APP_NAME)
        .theme(Some(Theme::Dark))
        .inner_size(1280.0, 820.0)
        .on_navigation(move |url| url.origin() == origin)
        .on_new_window(|_, _| NewWindowResponse::Deny);
    if let Some(profile) = env::var_os(WEBVIEW_PROFILE_ENV) {
        window = window.data_directory(profile.into());
    }
    paint_title_bar(&window.build()?)
}

#[allow(unsafe_code)]
fn paint_title_bar(window: &WebviewWindow) -> tauri::Result<()> {
    let hwnd = window.hwnd()?;
    let color = TITLE_BAR_COLOR;
    let _: HRESULT = unsafe {
        DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_CAPTION_COLOR.cast_unsigned(),
            ptr::from_ref(&color).cast(),
            size_of::<COLORREF>() as u32,
        )
    };
    Ok(())
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn stop_server(app: &AppHandle) {
    let running = app.state::<Server>().running().take();
    if let Some(RunningServer { shutdown, task }) = running {
        drop(shutdown);
        let _ = async_runtime::block_on(task);
    }
}
