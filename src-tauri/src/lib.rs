use std::sync::Mutex;

use tauri::{
    webview::WebviewBuilder, window::WindowBuilder, LogicalPosition, LogicalSize, Manager,
    WebviewUrl, WindowEvent,
};

mod accounts;
mod background;
mod badges;
mod commands;
mod links;
mod menu;
mod notify;
#[cfg(feature = "probe")]
mod probe;
mod profiles;
mod shell;
mod user_agent;

use accounts::Store;
use shell::{Shell, SIDEBAR, SIDEBAR_WIDTH};

pub const MAIN_WINDOW: &str = "main";

pub struct Ribox {
    pub store: Mutex<Store>,
    pub shell: Mutex<Shell>,
}

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::switch_account,
            commands::add_account,
            commands::update_account,
            commands::reorder_accounts,
            commands::reload_account,
            commands::remove_account,
            commands::account_menu,
            commands::set_overlay,
            commands::quit,
        ])
        .on_menu_event(menu::handle)
        .setup(|app| {
            let store = Store::load(app.path().app_data_dir()?.join("accounts.json"));
            let first = store.accounts().first().cloned();
            let awake: Vec<_> = store
                .accounts()
                .iter()
                .filter(|a| a.keep_awake)
                .cloned()
                .collect();
            app.manage(Ribox {
                store: Mutex::new(store),
                shell: Mutex::default(),
            });

            #[cfg(target_os = "macos")]
            app.set_menu(menu::app_menu(app.handle())?)?;

            let window = WindowBuilder::new(app.handle(), MAIN_WINDOW)
                .title("Ribox")
                .inner_size(1200.0, 800.0)
                .min_inner_size(480.0, 320.0)
                .build()?;
            let (_, size) = shell::content_area(&window)?;
            window.add_child(
                WebviewBuilder::new(SIDEBAR, WebviewUrl::App("index.html".into())),
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(SIDEBAR_WIDTH, size.height),
            )?;
            if let Some(first) = first {
                shell::activate(&window, &first)?;
            }
            for account in &awake {
                if let Err(e) = shell::wake(&window, account) {
                    eprintln!("could not load {}: {e}", account.name);
                }
            }
            notify::init(app.handle());
            if let Err(e) = background::init(app.handle()) {
                eprintln!("no tray icon, closing the window quits Ribox: {e}");
            }
            tauri::async_runtime::spawn(profiles::remove_orphans(app.handle().clone()));
            let main = window.clone();
            window.on_window_event(move |event| match event {
                WindowEvent::Resized(_) => {
                    let _ = shell::relayout(&main);
                }
                WindowEvent::CloseRequested { api, .. } if background::on_close(&main) => {
                    api.prevent_close();
                }
                _ => {}
            });

            #[cfg(feature = "probe")]
            probe::spawn(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Ribox")
        .run(background::on_run_event);
}
