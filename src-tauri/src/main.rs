#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod wallpaper;

use serde::Serialize;
use tauri::{Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use wallpaper::{Event, Screen, Wallpaper};

/// An error, in words for the page.
#[derive(Serialize)]
struct Failure {
    error: String,
}

/// What happened to the video of one screen.
#[derive(Clone, Serialize)]
struct News<'a> {
    screen: &'a str,
    state: &'static str,
}

/// The kinds of video that Windows itself can play.
const VIDEOS: [&str; 7] = ["mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm"];

#[tauri::command]
fn screens() -> Vec<Screen> {
    wallpaper::screens()
}

/// Asks for a video and plays it behind the icons of one screen. Gives the file's name, or nothing when no file was chosen.
#[tauri::command(async)]
fn choose_video(screen: String, window: tauri::WebviewWindow, wallpaper: State<Wallpaper>) -> Result<Option<String>, Failure> {
    let picked = window.app_handle().dialog().file().set_parent(&window).add_filter("Videos", &VIDEOS).blocking_pick_file();
    let Some(file) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    // Looked for only now, because a screen can be unplugged while the file is being chosen.
    let screen = wallpaper::screens().into_iter().find(|s| s.id == screen);
    let screen = screen.ok_or_else(|| Failure { error: "That screen is not connected any more.".into() })?;
    wallpaper.play(&screen, &file).map_err(|_| Failure { error: "MMWallpaper could not reach the desktop.".into() })?;
    Ok(file.file_name().map(|name| name.to_string_lossy().into_owned()))
}

/// Takes the video away from one screen, which shows its old background again.
#[tauri::command(async)]
fn reset(screen: String, wallpaper: State<Wallpaper>) {
    wallpaper.reset(&screen);
}

fn main() {
    tauri::Builder::default()
        // A second MMWallpaper would put its videos over the first one's, so it only brings this window forward.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let page = app.handle().clone();
            app.manage(Wallpaper::new(move |screen, event| {
                let state = match event {
                    Event::Playing => "playing",
                    Event::Failed => "failed",
                    Event::Stopped => "stopped",
                };
                let _ = page.emit("wallpaper", News { screen, state });
            }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![screens, choose_video, reset])
        .on_window_event(|window, event| {
            // The old backgrounds come back when the app is closed.
            if let tauri::WindowEvent::Destroyed = event {
                window.state::<Wallpaper>().stop();
            }
        })
        .run(tauri::generate_context!())
        .expect("MMWallpaper could not start");
}
