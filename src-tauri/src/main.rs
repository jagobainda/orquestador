#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::env;
use std::io;
use std::path::PathBuf;
use std::ptr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use orq_server::{FolderPicker, ServerActivity, ServerOptions, bind};
use tauri::async_runtime::{self, JoinHandle, Sender};
use tauri::menu::MenuBuilder;
use tauri::tray::TrayIconBuilder;
use tauri::webview::NewWindowResponse;
use tauri::{
    App, AppHandle, Manager, RunEvent, Theme, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};

const APP_NAME: &str = "Orquestador Desktop";
const MAIN_WINDOW: &str = "main";
const SHOW_ITEM: &str = "show";
const QUIT_ITEM: &str = "quit";
const TITLE_BAR_COLOR: u32 = 0x001F_1F1F;
const WEBVIEW_PROFILE_ENV: &str = "WEBVIEW2_USER_DATA_FOLDER";
const WINDOW_ERROR: &str =
    "No se pudo abrir la ventana. Comprueba que WebView2 Runtime está instalado.";
const TRAY_ERROR: &str = "No se pudo crear el icono de la bandeja del sistema.";
const QUIT_QUESTION: &str =
    "Se detendrán las ejecuciones activas. ¿Quieres salir de Orquestador Desktop?";

struct RunningServer {
    activity: ServerActivity,
    shutdown: Sender<()>,
    task: JoinHandle<io::Result<()>>,
}

#[derive(Default)]
struct Server(Mutex<Option<RunningServer>>);

impl Server {
    fn running(&self) -> MutexGuard<'_, Option<RunningServer>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn has_active_run(&self) -> bool {
        self.running()
            .as_ref()
            .is_some_and(|server| server.activity.has_active_run())
    }
}

struct NativeFolderPicker(AppHandle);

impl FolderPicker for NativeFolderPicker {
    fn pick_folder(&self) -> Option<PathBuf> {
        let mut dialog = self
            .0
            .dialog()
            .file()
            .set_title("Elige la carpeta del proyecto");
        if let Some(window) = self.0.get_webview_window(MAIN_WINDOW) {
            dialog = dialog.set_parent(&window);
        }
        dialog.blocking_pick_folder()?.into_path().ok()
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
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<Server>().has_active_run()
            {
                api.prevent_close();
                let _ = window.hide();
            }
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
    let picker = Arc::new(NativeFolderPicker(app.handle().clone()));
    let server = async_runtime::block_on(bind(ServerOptions {
        folder_picker: Some(picker),
        ..ServerOptions::default()
    }))
    .map_err(|error| error.to_string())?;
    let launch: Url = server
        .launch_url()
        .parse()
        .map_err(|_| WINDOW_ERROR.to_string())?;
    let activity = server.activity();
    let (shutdown, mut stopped) = async_runtime::channel(1);
    let task = async_runtime::spawn(server.serve(async move {
        let _ = stopped.recv().await;
    }));
    *app.state::<Server>().running() = Some(RunningServer {
        activity,
        shutdown,
        task,
    });
    open_window(app, launch).map_err(|_| WINDOW_ERROR.to_string())?;
    create_tray(app).map_err(|_| TRAY_ERROR.to_string())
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

fn paint_title_bar(window: &WebviewWindow) -> tauri::Result<()> {
    let hwnd = window.hwnd()?;
    unsafe {
        DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_CAPTION_COLOR as u32,
            ptr::from_ref(&TITLE_BAR_COLOR).cast(),
            size_of::<u32>() as u32,
        );
    }
    Ok(())
}

fn create_tray(app: &App) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text(SHOW_ITEM, "Mostrar")
        .text(QUIT_ITEM, "Salir")
        .build()?;
    let mut tray = TrayIconBuilder::new()
        .tooltip(APP_NAME)
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            SHOW_ITEM => show_window(app),
            QUIT_ITEM if app.state::<Server>().has_active_run() => confirm_quit(app),
            QUIT_ITEM => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn confirm_quit(app: &AppHandle) {
    let handle = app.clone();
    app.dialog()
        .message(QUIT_QUESTION)
        .title(APP_NAME)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Salir".to_string(),
            "Cancelar".to_string(),
        ))
        .show(move |confirmed| {
            if confirmed {
                handle.exit(0);
            }
        });
}

fn stop_server(app: &AppHandle) {
    let running = app.state::<Server>().running().take();
    if let Some(RunningServer { shutdown, task, .. }) = running {
        drop(shutdown);
        let _ = async_runtime::block_on(task);
    }
}
