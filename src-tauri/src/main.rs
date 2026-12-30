#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod wallpaper;

use serde::Serialize;
use tauri::{Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use wallpaper::{Event, Wallpaper};

/// An error, in words for the page.
#[derive(Serialize)]
struct Failure {
    error: String,
}

/// The kinds of video that Windows itself can play.
const VIDEOS: [&str; 7] = ["mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm"];

/// Asks for a video and plays it behind the desktop icons. Gives the file's name, or nothing when no file was chosen.
#[tauri::command(async)]
fn choose_video(window: tauri::WebviewWindow, wallpaper: State<Wallpaper>) -> Result<Option<String>, Failure> {
    let picked = window.app_handle().dialog().file().set_parent(&window).add_filter("Videos", &VIDEOS).blocking_pick_file();
    let Some(file) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    wallpaper.play(&file).map_err(|_| Failure { error: "MMWallpaper could not reach the desktop.".into() })?;
    Ok(file.file_name().map(|name| name.to_string_lossy().into_owned()))
}

fn main() {
    tauri::Builder::default()
        // A second MMWallpaper would put its video over the first one's, so it only brings this window forward.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let page = app.handle().clone();
            app.manage(Wallpaper::new(move |event| {
                let state = match event {
                    Event::Playing => "playing",
                    Event::Failed => "failed",
                    Event::Stopped => "stopped",
                };
                let _ = page.emit("wallpaper", state);
            }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![choose_video])
        .on_window_event(|window, event| {
            // The old background comes back when the app is closed.
            if let tauri::WindowEvent::Destroyed = event {
                window.state::<Wallpaper>().stop();
            }
        })
        .run(tauri::generate_context!())
        .expect("MMWallpaper could not start");
}
