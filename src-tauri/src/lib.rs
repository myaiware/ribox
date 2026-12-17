use std::sync::Mutex;

use tauri::{
    webview::WebviewBuilder, window::WindowBuilder, LogicalPosition, LogicalSize, Manager,
    WebviewUrl, WindowEvent,
};

mod accounts;
mod background;
mod badges;
mod cache;
mod commands;
mod focus;
mod links;
mod mailto;
mod menu;
mod notify;
mod profiles;
mod shell;
mod sound;
mod user_agent;
mod window_state;

use accounts::Store;
use shell::{Shell, SIDEBAR, SIDEBAR_WIDTH};
use window_state::WindowState;

pub const MAIN_WINDOW: &str = "main";

pub struct Ribox {
    pub store: Mutex<Store>,
    pub shell: Mutex<Shell>,
    pub focus: Mutex<focus::Focus>,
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
            commands::focus_menu,
            commands::set_quiet_hours,
            commands::answer_mail_links,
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
                focus: Mutex::default(),
            });

            #[cfg(target_os = "macos")]
            app.set_menu(menu::app_menu(app.handle())?)?;

            let window_state = WindowState::load(app.path().app_data_dir()?.join("window.json"));
            let placement = window_state.placement(&window_state::screens(app.handle()));
            app.manage(window_state);
            let (width, height) = placement
                .as_ref()
                .map_or(window_state::DEFAULT_SIZE, |p| p.size);
            let mut builder = WindowBuilder::new(app.handle(), MAIN_WINDOW)
                .title("Ribox")
                .inner_size(width, height)
                .min_inner_size(window_state::MIN_SIZE.0, window_state::MIN_SIZE.1);
            if let Some(placement) = &placement {
                builder = match placement.position {
                    Some((x, y)) => builder.position(x, y),
                    None => builder.center(),
                }
                .prevent_overflow();
            }
            let window = builder.build()?;
            #[cfg(not(target_os = "macos"))]
            if let Some(placement) = &placement {
                if let Err(e) = window_state::place_in_pixels(&window, placement) {
                    eprintln!("could not place the window: {e}");
                }
            }
            window_state::track(&window);
            if placement.as_ref().is_some_and(|p| p.maximized) {
                if let Err(e) = window.maximize() {
                    eprintln!("could not maximize the window: {e}");
                }
            }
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
            shell::wake_after_launch(&window);
            notify::init(app.handle());
            if let Err(e) = background::init(app.handle()) {
                eprintln!("no tray icon, closing the window quits Ribox: {e}");
            }
            tauri::async_runtime::spawn(profiles::remove_orphans(app.handle().clone()));
            let main = window.clone();
            window.on_window_event(move |event| match event {
                WindowEvent::Resized(_) => {
                    let _ = shell::relayout(&main);
                    window_state::track_soon(&main);
                }
                WindowEvent::Moved(_) => window_state::track_soon(&main),
                WindowEvent::Focused(false) => window_state::save(main.app_handle()),
                WindowEvent::CloseRequested { api, .. } => {
                    window_state::track(&main);
                    window_state::save(main.app_handle());
                    if background::on_close(&main) {
                        api.prevent_close();
                    }
                }
                _ => {}
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Ribox")
        .run(background::on_run_event);
}
