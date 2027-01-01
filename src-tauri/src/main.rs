#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod behind;
mod export;
mod icons;
mod made;
mod model;
mod rule;
mod scene;
mod sound;
mod theme;
mod thumbs;
mod wallpaper;
mod web;
mod watch;
mod weather;
mod widgets;
mod winlook;

use pmm_common::{settings::Settings, store::Store};
use scene::{How, Look, Scenes};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    ipc::Response,
    AppHandle, Emitter, Manager, RunEvent, State, WebviewWindowBuilder, Wry,
};
use tauri_plugin_dialog::DialogExt;
use wallpaper::{Event, Fit, Options, Screen, Wallpaper, ALL};
use web::Web;
use widgets::{Chosen, Kind, Layout, Widgets};

/// An error, in words for the page.
#[derive(Serialize)]
struct Failure {
    error: String,
}

/// How far the video of a screen is.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// Not started yet, or its screen is not connected now.
    Waiting,
    Opening,
    Playing,
    /// Windows could not play the file.
    Failed,
    /// Taken away without being asked for. It is started again a few times.
    Stopped,
    /// The desktop could not be reached.
    Blocked,
}

/// The video that was chosen for a screen.
struct Video {
    file: PathBuf,
    stage: Stage,
    /// How often it was started again since it last played.
    tries: u8,
    /// The screens it was started on. When they change, it is started anew.
    on: Vec<Screen>,
}

impl Video {
    fn new(file: PathBuf) -> Self {
        Self { file, stage: Stage::Waiting, tries: 0, on: Vec::new() }
    }
}

/// How the video of a place changes by itself.
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Turns {
    /// After how many minutes the next one of "Your wallpapers" comes. 0 is never.
    minutes: u32,
    random: bool,
}

/// A change of video that was asked for ahead: at a time of day, or when a program opens.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Change {
    /// The time, as "08:30". One of this and `program` is there.
    at: Option<String>,
    /// The name of the program's file, in small letters.
    program: Option<String>,
    file: PathBuf,
    place: String,
}

/// What the videos do while a program is open or makes sound.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Rule {
    /// The name of the program's file, in small letters.
    program: String,
    /// "open" or "sound".
    when: String,
    /// "pause", "stop" or "mute".
    action: String,
}

/// What is kept about the desktop's icons.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct IconsKept {
    /// How the desktop was before this app first changed it, to put everything back. Nothing while it is as it was.
    before: Option<IconsBefore>,
    /// The arrangements that were saved, by name.
    saved: Vec<(String, icons::Look)>,
}

#[derive(Serialize, Deserialize)]
struct IconsBefore {
    look: icons::Look,
    /// The shortcuts that got another picture, each with the file its picture came from before, and which picture of that file.
    pictures: Vec<(PathBuf, String, i32)>,
}

/// What the rules ask for right now.
#[derive(Clone, Copy, Default, PartialEq)]
struct Ruled {
    pause: bool,
    stop: bool,
    mute: bool,
}

struct Shared {
    wallpaper: Wallpaper,
    /// The web pages that play as wallpaper. A place has a video or a page, never both.
    web: Web,
    /// The pictures that move as wallpaper. A place has one of the three kinds, never two.
    scenes: Scenes,
    /// The effects and colors of each picture, by its file. Kept in the settings file.
    looks: Mutex<HashMap<String, Look>>,
    /// The weather widget's place and measure. Kept in the settings file.
    weather: Mutex<WeatherKept>,
    /// When the weather was last asked for, and whether that worked.
    weather_tried: Mutex<Option<(Instant, bool)>>,
    weather_busy: AtomicBool,
    settings: Settings,
    /// The name of the settings folder and of the line that starts the app with Windows.
    name: &'static str,
    /// The chosen videos, by their place: the `id` of a screen, or `ALL` for one video over all screens
    /// together, which is then the only one. They are kept in the settings file.
    videos: Mutex<HashMap<String, Video>>,
    /// How the video of each place is shown and heard. Kept in the settings file too.
    options: Mutex<HashMap<String, Options>>,
    /// How the video of each place changes by itself, and the changes asked for ahead. Kept in the settings file.
    turns: Mutex<HashMap<String, Turns>>,
    changes: Mutex<Vec<Change>>,
    /// When the video of each place was last chosen, by hand or not.
    since: Mutex<HashMap<String, Instant>>,
    /// The change by time that each place last followed, so that a video chosen by hand stays until the next time.
    followed: Mutex<HashMap<String, String>>,
    /// The programs of the changes that were open at the last look.
    open_before: Mutex<Vec<String>>,
    /// The rules for programs. Kept in the settings file.
    rules: Mutex<Vec<Rule>>,
    /// The desktop's icons: how they were, and the saved arrangements. Kept in the settings file.
    icons: Mutex<IconsKept>,
    /// Whether a rule made the videos silent at the last look.
    muted_before: AtomicBool,
    /// "Your wallpapers": the videos that were added or chosen, oldest first. They are kept in a file of their own.
    library: Mutex<Vec<PathBuf>>,
    library_file: Store,
    /// The folder of their small pictures.
    pictures: PathBuf,
    widgets: Widgets,
    /// The widgets that were chosen for each screen, by the screen's `id`. They are kept in the settings file.
    chosen: Mutex<HashMap<String, Chosen>>,
    /// Paused by hand, from the icon near the clock.
    paused: AtomicBool,
    /// What the watcher saw last.
    seen: Mutex<watch::Seen>,
    /// Held by the one that is putting the videos in line with all of the above.
    syncing: Mutex<()>,
    quitting: AtomicBool,
    /// The menu line that says "Pause" or "Play".
    pause_line: Mutex<Option<MenuItem<Wry>>>,
}

impl Shared {
    /// Whether this rule holds now.
    fn holds(rule: &Rule, seen: &watch::Seen) -> bool {
        if rule.when == "sound" { seen.sounding.contains(&rule.program) } else { seen.open.contains(&rule.program) }
    }

    /// What the rules ask for, with what the watcher saw last.
    fn ruled(&self, seen: &watch::Seen) -> Ruled {
        let mut ruled = Ruled::default();
        for rule in self.rules.lock().unwrap().iter().filter(|rule| Self::holds(rule, seen)) {
            match rule.action.as_str() {
                "pause" => ruled.pause = true,
                "stop" => ruled.stop = true,
                "mute" => ruled.mute = true,
                _ => {}
            }
        }
        ruled
    }

    /// How the video of a place is to be shown and heard now: as chosen, but silent while a rule says so.
    fn options_now(&self, place: &str) -> Options {
        let mut options = self.options.lock().unwrap().get(place).copied().unwrap_or_default();
        let seen = self.seen.lock().unwrap();
        if self.ruled(&seen).mute {
            options.sound = false;
        }
        options
    }

    /// Why the video of this place is held still, if it is.
    fn why_paused(&self, place: &str) -> Option<&'static str> {
        let seen = self.seen.lock().unwrap();
        // A video over all screens goes on as long as one of them can be seen.
        let covered = if place == ALL {
            !seen.screens.is_empty() && seen.screens.iter().all(|screen| seen.covered.contains(&screen.id))
        } else {
            seen.covered.iter().any(|id| id == place)
        };
        if self.paused.load(Ordering::Relaxed) {
            Some("user")
        } else if seen.away {
            Some("away")
        } else if seen.full_screen {
            Some("fullscreen")
        } else if seen.battery {
            Some("battery")
        } else if self.ruled(&seen).pause {
            Some("rule")
        } else if covered {
            Some("covered")
        } else {
            None
        }
    }

    fn apply_pauses(&self) {
        let screens: Vec<String> = self.videos.lock().unwrap().keys().cloned().collect();
        for screen in screens {
            let paused = self.why_paused(&screen).is_some();
            self.wallpaper.pause(&screen, paused);
            self.web.pause(&screen, paused);
            self.scenes.pause(&screen, paused);
        }
    }

    /// Shows the widgets as they were chosen, on the screens that are connected now.
    fn show_widgets(&self) {
        let chosen = self.chosen.lock().unwrap().clone();
        // The screens that show a web page: the glass over those can't be blurred.
        let pages: Vec<String> = {
            let videos = self.videos.lock().unwrap();
            let all = videos.get(ALL).is_some_and(|video| is_page(&video.file));
            wallpaper::screens().into_iter().map(|screen| screen.id).filter(|id| all || (!videos.contains_key(ALL) && videos.get(id).is_some_and(|video| is_page(&video.file)))).collect()
        };
        let layouts = wallpaper::screens()
            .into_iter()
            .map(|screen| Layout {
                page: pages.contains(&screen.id),
                chosen: chosen.get(&screen.id).copied().unwrap_or_default(),
                // "Pause" in the menu is about the videos. All the rest that holds a video still lets the bars rest too.
                live: matches!(self.why_paused(&screen.id), None | Some("user")),
                screen,
            })
            .collect();
        self.widgets.show(layouts);
    }

    /// How a picture is shown in a place: its size and speed belong to the place, its effects and colors to the picture.
    fn how(&self, place: &str, picture: &Path) -> How {
        let options = self.options.lock().unwrap().get(place).copied().unwrap_or_default();
        let look = self.looks.lock().unwrap().get(&*picture.to_string_lossy()).copied().unwrap_or_default();
        How { fit: options.fit, speed: options.speed, look }
    }

    /// Fetches the weather when it is time: every half hour while a weather widget shows, and a place
    /// is chosen. After a try that did not work, again after five minutes.
    fn weather_due(&self, app: &AppHandle) {
        let kept = self.weather.lock().unwrap().clone();
        let Some(place) = kept.place.clone() else { return };
        if !self.chosen.lock().unwrap().values().any(|chosen| chosen.weather.on) {
            return;
        }
        let wait = |fine: bool| Duration::from_secs(if fine { 30 * 60 } else { 5 * 60 });
        if self.weather_tried.lock().unwrap().is_some_and(|(when, fine)| when.elapsed() < wait(fine)) {
            return;
        }
        // One at a time.
        if self.weather_busy.swap(true, Ordering::Relaxed) {
            return;
        }
        let app = app.clone();
        thread::spawn(move || {
            let shared = app.state::<Shared>();
            let got = weather::fetch(&place, kept.fahrenheit());
            *shared.weather_tried.lock().unwrap() = Some((Instant::now(), got.is_ok()));
            if let Ok(report) = got {
                // Only if the place was not changed meanwhile.
                if shared.weather.lock().unwrap().place.as_ref() == Some(&place) {
                    weather::set(Some(report));
                }
            }
            shared.weather_busy.store(false, Ordering::Relaxed);
            let _ = app.emit("changed", ());
        });
    }

    /// The folder that holds the scenes made in the editor, each in a folder of its own.
    fn scenes_folder(&self) -> PathBuf {
        self.pictures.with_file_name("scenes")
    }

    fn save(&self) {
        let files: HashMap<String, String> =
            self.videos.lock().unwrap().iter().map(|(screen, video)| (screen.clone(), video.file.to_string_lossy().into_owned())).collect();
        let _ = self.settings.set("videos", &serde_json::to_string(&files).unwrap_or_default());
    }

    /// Adds videos to "Your wallpapers". A video that is there already stays where it is.
    fn add_to_library(&self, files: impl IntoIterator<Item = PathBuf>) {
        let mut library = self.library.lock().unwrap();
        for file in files {
            if !library.contains(&file) {
                library.push(file);
            }
        }
        let _ = self.library_file.save(&serde_json::json!(*library));
    }

    /// Takes the videos of the last time out of the settings file. `sync` starts them.
    fn load(&self) {
        *self.library.lock().unwrap() = serde_json::from_value(self.library_file.load()).unwrap_or_default();
        *self.chosen.lock().unwrap() = self.settings.get("widgets").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.options.lock().unwrap() = self.settings.get("options").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.turns.lock().unwrap() = self.settings.get("turns").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.changes.lock().unwrap() = self.settings.get("changes").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.rules.lock().unwrap() = self.settings.get("rules").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.looks.lock().unwrap() = self.settings.get("looks").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.weather.lock().unwrap() = self.settings.get("weather").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.icons.lock().unwrap() = self.settings.get("icons").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        self.watch_programs();
        let files: HashMap<String, String> = self.settings.get("videos").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let mut videos = self.videos.lock().unwrap();
        for (place, file) in files {
            videos.insert(place, Video::new(file.into()));
        }
    }

    /// Chooses a video for a place. One video over all screens takes the place of all others, and a
    /// video for one screen ends a video that lay over all of them.
    fn choose(&self, place: String, file: PathBuf, app: &AppHandle) {
        self.since.lock().unwrap().insert(place.clone(), Instant::now());
        let ended: Vec<String> = {
            let mut videos = self.videos.lock().unwrap();
            let ended: Vec<String> = videos.keys().filter(|other| (place == ALL) != (**other == ALL)).cloned().collect();
            for other in &ended {
                videos.remove(other);
            }
            videos.insert(place, Video::new(file));
            ended
        };
        {
            let _one_at_a_time = self.syncing.lock().unwrap();
            for other in ended {
                self.wallpaper.reset(&other);
                self.web.reset(&other);
                self.scenes.reset(&other);
            }
        }
        self.save();
        self.sync(app);
    }

    /// Tells the watcher which programs matter.
    fn watch_programs(&self) {
        let mut programs: Vec<String> = self.changes.lock().unwrap().iter().filter_map(|change| change.program.clone()).collect();
        let rules = self.rules.lock().unwrap();
        programs.extend(rules.iter().map(|rule| rule.program.clone()));
        programs.sort();
        programs.dedup();
        watch::look_for(programs, rules.iter().any(|rule| rule.when == "sound"));
    }

    /// The changes that come by themselves. Called every few seconds.
    fn turn(&self, app: &AppHandle) {
        if self.quitting.load(Ordering::Relaxed) {
            return;
        }
        // After some minutes: the next of "Your wallpapers", or any other one.
        let library: Vec<PathBuf> = self.library.lock().unwrap().iter().filter(|file| is_there(file)).cloned().collect();
        let mut next = Vec::new();
        if library.len() > 1 {
            let turns = self.turns.lock().unwrap().clone();
            let videos = self.videos.lock().unwrap();
            let mut since = self.since.lock().unwrap();
            for (place, video) in videos.iter() {
                let Some(turn) = turns.get(place).filter(|turn| turn.minutes > 0) else { continue };
                // Not while nobody sees it, or while the PC should be left alone: a new video is work.
                if !matches!(self.why_paused(place), None | Some("user")) {
                    continue;
                }
                if since.entry(place.clone()).or_insert_with(Instant::now).elapsed() < Duration::from_secs(turn.minutes as u64 * 60) {
                    continue;
                }
                let now = library.iter().position(|file| *file == video.file);
                let step = if turn.random { 1 + chance() % (library.len() - 1) } else { 1 };
                next.push((place.clone(), library[now.map_or(0, |now| (now + step) % library.len())].clone()));
            }
        }
        // At a time of day: each place follows the last change whose time has come. On the first look
        // after the app started, that puts the right video for this time of day on the desktop.
        let time = time_now();
        let changes = self.changes.lock().unwrap().clone();
        let timed: Vec<(&String, &Change)> = changes.iter().filter_map(|change| Some((change.at.as_ref()?, change))).collect();
        {
            let mut followed = self.followed.lock().unwrap();
            let mut places: Vec<&String> = timed.iter().map(|(_, change)| &change.place).collect();
            places.sort();
            places.dedup();
            for place in places {
                let here = timed.iter().filter(|(_, change)| change.place == *place);
                // The latest one that is not after now, or else the last of yesterday.
                let due = here.clone().filter(|(at, _)| **at <= time).max_by_key(|(at, _)| *at).or_else(|| here.max_by_key(|(at, _)| *at));
                if let Some((at, change)) = due {
                    let mark = format!("{at} {}", change.file.display());
                    if followed.get(place) != Some(&mark) {
                        followed.insert(place.clone(), mark);
                        next.push((place.clone(), change.file.clone()));
                    }
                }
            }
        }
        for (place, file) in next {
            if is_there(&file) {
                self.choose(place, file, app);
            }
        }
    }

    /// When a program has just opened, the changes that wait for it are made.
    fn programs_opened(&self, open: &[String], app: &AppHandle) {
        let new: Vec<String> = {
            let mut before = self.open_before.lock().unwrap();
            let new = open.iter().filter(|name| !before.contains(name)).cloned().collect();
            *before = open.to_vec();
            new
        };
        let changes: Vec<Change> = self.changes.lock().unwrap().iter().filter(|change| change.program.as_ref().is_some_and(|name| new.contains(name))).cloned().collect();
        for change in changes {
            if is_there(&change.file) {
                self.choose(change.place, change.file, app);
            }
        }
    }

    /// Puts what plays in line with what was chosen, which screens are connected and what holds videos still.
    /// The lock on the videos is never held while a video is started or taken away: those wait for the
    /// video's own thread, which may be waiting for that lock to say what happened.
    fn sync(&self, app: &AppHandle) {
        let _one_at_a_time = self.syncing.lock().unwrap();
        if self.quitting.load(Ordering::Relaxed) {
            return;
        }
        let screens = wallpaper::screens();
        let ruled = self.ruled(&self.seen.lock().unwrap());
        let (mut start, mut take_away) = (Vec::new(), Vec::new());
        for (place, video) in self.videos.lock().unwrap().iter_mut() {
            let on: Vec<Screen> = screens.iter().filter(|screen| place == ALL || screen.id == *place).cloned().collect();
            // A rule stops the videos, which also frees their memory. They come back when the rule no longer holds.
            if on.is_empty() || ruled.stop {
                // Unplugged. The video comes back with the screen.
                if video.stage != Stage::Waiting {
                    video.stage = Stage::Waiting;
                    take_away.push(place.clone());
                }
                continue;
            }
            let again = video.stage == Stage::Stopped && video.tries < 3;
            // A screen was added or changed while it played.
            let moved = matches!(video.stage, Stage::Opening | Stage::Playing) && video.on != on;
            if video.stage == Stage::Waiting || again || moved {
                video.tries += u8::from(again);
                video.stage = Stage::Opening;
                video.on = on.clone();
                start.push((place.clone(), on, video.file.clone()));
            }
        }
        for place in take_away {
            self.wallpaper.reset(&place);
            self.web.reset(&place);
            self.scenes.reset(&place);
        }
        // When a rule starts or stops making the videos silent, those that play are told.
        if self.muted_before.swap(ruled.mute, Ordering::Relaxed) != ruled.mute {
            let places: Vec<String> = self.videos.lock().unwrap().keys().cloned().collect();
            for place in places {
                let options = self.options_now(&place);
                self.wallpaper.set(&place, options);
                self.web.set_sound(&place, options.sound);
            }
        }
        for (place, on, file) in start {
            let options = self.options_now(&place);
            // A place has a video, a web page or a picture. Whichever it had before goes away.
            let started = if is_page(&file) {
                self.wallpaper.reset(&place);
                self.scenes.reset(&place);
                address_of(&file).ok_or(()).and_then(|address| self.web.play(&place, &on, &address, &thumbs::kept(&file, &self.pictures), options.sound))
            } else if is_picture(&file) || made::is_scene(&file) {
                self.wallpaper.reset(&place);
                self.web.reset(&place);
                self.scenes.play(&place, &on, &file, self.how(&place, &file))
            } else {
                self.web.reset(&place);
                self.scenes.reset(&place);
                self.wallpaper.play(&place, &on, &file, options)
            };
            if started.is_err() {
                if let Some(video) = self.videos.lock().unwrap().get_mut(&place) {
                    video.stage = Stage::Blocked;
                }
            }
        }
        self.apply_pauses();
        self.show_widgets();
        let _ = app.emit("changed", ());
    }
}

/// One screen and what it shows, for the page.
#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    screen: Screen,
    video: Option<Shown>,
    /// The place whose video this screen shows, or would show: the screen itself, or `ALL`.
    place: String,
    options: Options,
    turns: Turns,
    widgets: Vec<Widget>,
    /// Whether this screen's widgets lie on plates of glass.
    glass: bool,
}

/// A change that was asked for ahead, for the page.
#[derive(Serialize)]
struct Planned {
    at: Option<String>,
    program: Option<String>,
    name: String,
    place: String,
}

/// One widget of a screen, for the page. The place and the size are parts of the screen, from 0 to 1.
#[derive(Serialize)]
struct Widget {
    kind: &'static str,
    on: bool,
    /// Which of its designs it has on this screen, and how many there are.
    design: u8,
    designs: u8,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

const KINDS: [(&str, Kind); 4] = [("clock", Kind::Clock), ("bars", Kind::Bars), ("meter", Kind::Meter), ("weather", Kind::Weather)];

/// What is kept about the weather widget: the place it shows, and in which measure. Without a choice,
/// the measure is the one Windows is set to.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct WeatherKept {
    place: Option<weather::Place>,
    fahrenheit: Option<bool>,
}

impl WeatherKept {
    fn fahrenheit(&self) -> bool {
        self.fahrenheit.unwrap_or_else(windows_measures_in_fahrenheit)
    }
}

/// Whether Windows is set to a place that measures in feet, pounds and degrees Fahrenheit.
fn windows_measures_in_fahrenheit() -> bool {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IMEASURE, LOCALE_RETURN_NUMBER};
    let mut measure = [0u16; 2];
    // SAFETY: the answer is a number that fits the two units it is given.
    let told = unsafe { GetLocaleInfoEx(None, LOCALE_IMEASURE | LOCALE_RETURN_NUMBER, Some(&mut measure)) };
    told > 0 && measure[0] == 1
}

/// The weather, for the page.
#[derive(Serialize)]
struct WeatherShown {
    place: Option<String>,
    fahrenheit: bool,
    now: Option<weather::Report>,
    /// The last try to fetch it did not work.
    failed: bool,
}

#[derive(Serialize)]
struct Shown {
    file: String,
    name: String,
    /// A web page, not a video.
    page: bool,
    /// A scene that was made in the editor.
    scene: bool,
    /// A picture that moves, with its effects and colors.
    look: Option<Look>,
    stage: &'static str,
    paused: Option<&'static str>,
}

/// One of "Your wallpapers", for the page.
#[derive(Serialize)]
struct Item {
    file: String,
    name: String,
    /// A web page, not a video.
    page: bool,
    /// A picture, not a video.
    picture: bool,
    /// A scene that was made in the editor.
    scene: bool,
    /// The file was deleted or moved, or its drive is not connected.
    missing: bool,
}

/// The kinds of file that are a picture.
const PICTURES: [&str; 5] = ["jpg", "jpeg", "png", "bmp", "webp"];

/// A wallpaper that is a picture, which can move.
fn is_picture(wallpaper: &Path) -> bool {
    !is_link(wallpaper) && wallpaper.extension().is_some_and(|kind| PICTURES.iter().any(|picture| kind.eq_ignore_ascii_case(picture)))
}

/// The kinds of file that are a web page.
const PAGES: [&str; 2] = ["html", "htm"];

/// A wallpaper that is a link to a page on the web, not a file.
fn is_link(wallpaper: &Path) -> bool {
    let text = wallpaper.to_string_lossy();
    text.starts_with("https://") || text.starts_with("http://")
}

/// A wallpaper that is a web page: a link, or a page in a file.
fn is_page(wallpaper: &Path) -> bool {
    is_link(wallpaper) || wallpaper.extension().is_some_and(|kind| PAGES.iter().any(|page| kind.eq_ignore_ascii_case(page)))
}

/// Whether a wallpaper can be used now. A link is always taken to be there.
fn is_there(wallpaper: &Path) -> bool {
    is_link(wallpaper) || wallpaper.is_file()
}

/// What the web view is given to open a page: the link itself, or the file's place written as a link.
fn address_of(page: &Path) -> Option<String> {
    if is_link(page) {
        return Some(page.to_string_lossy().into_owned());
    }
    url::Url::from_file_path(page).ok().map(|address| address.to_string())
}

#[derive(Serialize)]
struct Everything {
    weather: WeatherShown,
    screens: Vec<Row>,
    library: Vec<Item>,
    changes: Vec<Planned>,
    rules: Vec<RuleShown>,
    autostart: bool,
}

/// A rule for a program, for the page.
#[derive(Serialize)]
struct RuleShown {
    #[serde(flatten)]
    rule: Rule,
    /// It holds right now.
    now: bool,
}

fn name_of(file: &Path) -> String {
    if made::is_scene(file) {
        return made::name(file);
    }
    // A link is known by its site and what comes after, without the "https://".
    if let Some(address) = is_link(file).then(|| url::Url::parse(&file.to_string_lossy()).ok()).flatten() {
        return format!("{}{}", address.host_str().unwrap_or_default(), address.path().trim_end_matches('/'));
    }
    file.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

#[tauri::command]
fn state(shared: State<Shared>) -> Everything {
    let videos = shared.videos.lock().unwrap();
    let chosen = shared.chosen.lock().unwrap();
    let options = shared.options.lock().unwrap();
    let turns = shared.turns.lock().unwrap();
    let looks = shared.looks.lock().unwrap();
    let (stopped, rules) = {
        let seen = shared.seen.lock().unwrap();
        let rules = shared.rules.lock().unwrap().iter().map(|rule| RuleShown { rule: rule.clone(), now: Shared::holds(rule, &seen) }).collect();
        (shared.ruled(&seen).stop, rules)
    };
    let screens = wallpaper::screens()
        .into_iter()
        .map(|screen| {
            let place = if videos.contains_key(ALL) { ALL.to_string() } else { screen.id.clone() };
            let video = videos.get(&place).map(|video| Shown {
                file: video.file.to_string_lossy().into_owned(),
                name: name_of(&video.file),
                page: is_page(&video.file),
                scene: made::is_scene(&video.file),
                look: is_picture(&video.file).then(|| looks.get(&*video.file.to_string_lossy()).copied().unwrap_or_default()),
                stage: match video.stage {
                    Stage::Waiting if stopped => "held",
                    Stage::Waiting | Stage::Opening => "opening",
                    Stage::Playing => "playing",
                    Stage::Failed => "failed",
                    Stage::Stopped => "stopped",
                    Stage::Blocked => "blocked",
                },
                paused: shared.why_paused(&place),
            });
            let mut these = chosen.get(&screen.id).copied().unwrap_or_default();
            let widgets = KINDS
                .iter()
                .map(|(name, kind)| {
                    let place = *these.of(*kind);
                    let design = these.design(*kind);
                    let [x, y, width, height] = widgets::shape(*kind, design, place, &screen, these.glass);
                    Widget { kind: name, on: place.on, design, designs: widgets::designs(*kind), x, y, width, height }
                })
                .collect();
            let options = options.get(&place).copied().unwrap_or_default();
            let turns = turns.get(&place).copied().unwrap_or_default();
            Row { screen, video, place, options, turns, widgets, glass: these.glass }
        })
        .collect();
    let library = shared.library.lock().unwrap();
    let library = library.iter().map(|file| Item { file: file.to_string_lossy().into_owned(), name: name_of(file), page: is_page(file), picture: is_picture(file), scene: made::is_scene(file), missing: !is_there(file) }).collect();
    let changes = shared.changes.lock().unwrap();
    let changes = changes.iter().map(|change| Planned { at: change.at.clone(), program: change.program.clone(), name: name_of(&change.file), place: change.place.clone() }).collect();
    let kept = shared.weather.lock().unwrap().clone();
    let weather = WeatherShown {
        fahrenheit: kept.fahrenheit(),
        place: kept.place.map(|place| place.name),
        now: weather::now(),
        failed: shared.weather_tried.lock().unwrap().is_some_and(|(_, fine)| !fine),
    };
    Everything { weather, screens, library, changes, rules, autostart: autostart::is_on(shared.name) }
}

/// The kinds of video that Windows itself can play.
const VIDEOS: [&str; 7] = ["mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm"];

/// Takes files that were dropped on the window: the videos among them are added to "Your wallpapers",
/// and when they were dropped on a place, the first one plays there.
#[tauri::command(async)]
fn drop_videos(files: Vec<String>, place: Option<String>, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    let is_video = |file: &PathBuf| file.is_file() && file.extension().is_some_and(|kind| VIDEOS.iter().chain(&PAGES).chain(&PICTURES).any(|video| kind.eq_ignore_ascii_case(video)));
    let videos: Vec<PathBuf> = files.into_iter().map(PathBuf::from).filter(is_video).collect();
    let Some(first) = videos.first().cloned() else {
        return Err(Failure { error: "None of these files is a video, a picture or a web page that MMWallpaper can show.".into() });
    };
    shared.add_to_library(videos);
    match place {
        Some(place) => shared.choose(place, first, &app),
        None => {
            let _ = app.emit("changed", ());
        }
    }
    Ok(())
}

/// Asks for videos and adds them to "Your wallpapers".
#[tauri::command(async)]
fn add_videos(window: tauri::WebviewWindow, shared: State<Shared>) {
    let app = window.app_handle();
    let kinds: Vec<&str> = VIDEOS.iter().chain(&PICTURES).chain(&PAGES).copied().collect();
    let picked = app.dialog().file().set_parent(&window).add_filter("Videos, pictures and web pages", &kinds).blocking_pick_files();
    shared.add_to_library(picked.unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()));
    let _ = app.emit("changed", ());
}

/// Takes a video out of "Your wallpapers". The file itself stays, and so does a screen that plays it.
#[tauri::command(async)]
fn remove_video(file: String, app: AppHandle, shared: State<Shared>) {
    let file = PathBuf::from(file);
    let mut library = shared.library.lock().unwrap();
    library.retain(|other| *other != file);
    let _ = shared.library_file.save(&serde_json::json!(*library));
    drop(library);
    thumbs::forget(&file, &shared.pictures);
    // A scene lives in the app's own folder: it goes away from the screens that show it, and is deleted.
    if made::is_scene(&file) && file.starts_with(shared.scenes_folder()) {
        let places: Vec<String> = {
            let mut videos = shared.videos.lock().unwrap();
            let places: Vec<String> = videos.iter().filter(|(_, video)| video.file == file).map(|(place, _)| place.clone()).collect();
            for place in &places {
                videos.remove(place);
            }
            places
        };
        {
            let _one_at_a_time = shared.syncing.lock().unwrap();
            for place in &places {
                shared.scenes.reset(place);
            }
        }
        if !places.is_empty() {
            shared.save();
        }
        made::delete(&file);
    }
    // Its effects and colors are kept while a screen still shows it.
    let shown = shared.videos.lock().unwrap().values().any(|video| video.file == file);
    if !shown {
        let mut looks = shared.looks.lock().unwrap();
        if looks.remove(&*file.to_string_lossy()).is_some() {
            let _ = shared.settings.set("looks", &serde_json::to_string(&*looks).unwrap_or_default());
        }
    }
    let _ = app.emit("changed", ());
}

const NOT_IN_LIST: &str = "That video is not in your list any more.";

// ---- Themes ----

impl Shared {
    /// The folder that holds the themes, each in a folder of its own.
    fn themes_folder(&self) -> PathBuf {
        self.pictures.with_file_name("themes")
    }

    /// The look of Windows: the real one, or a pretended one for a copy that was made for testing.
    fn windows(&self) -> winlook::Windows {
        winlook::Windows::new(self.name != "MMWallpaper")
    }

    /// Where it is written down how Windows looked before the first theme.
    fn before_file(&self) -> PathBuf {
        self.pictures.with_file_name("windows-before.json")
    }

    /// The icons and pointers that Windows shows now come from here, so that a theme can be removed while it is in use.
    fn in_use_folder(&self) -> PathBuf {
        self.pictures.with_file_name("theme-in-use")
    }
}

/// A theme, for the page.
#[derive(Serialize)]
struct ThemeShown {
    id: String,
    /// One of the three that come with the app. It can't be removed or saved as a file.
    ready: bool,
    #[serde(flatten)]
    theme: theme::Theme,
    /// Its small picture, as text for the page.
    picture: Option<String>,
}

#[derive(Serialize)]
struct ThemesShown {
    themes: Vec<ThemeShown>,
    /// A theme has changed Windows' look, and it is written down how it was before.
    changed: bool,
    /// This copy was made for testing: it changes a pretended Windows, not the real one.
    pretend: bool,
    now: winlook::Now,
}

/// The themes that come with the app: a background the app makes by itself, a clock, and colors.
fn ready_themes() -> Vec<(String, theme::Theme)> {
    let with = |name: &str, kind: &str, color: &str, design: u8| {
        let mut widgets = Chosen::default();
        widgets.clock.on = true;
        widgets.clock_design = design;
        let theme = theme::Theme { name: name.into(), wallpaper: Some(theme::Wallpaper::Ready(kind.into())), widgets: Some(widgets), color: Some(color.into()), dark: Some(true), ..Default::default() };
        (format!("ready-{kind}"), theme)
    };
    vec![with("Night sky", "stars", "#7f77dd", 1), with("Aurora", "aurora", "#1d9e75", 3), with("Floating dots", "dots", "#d4537e", 2)]
}

/// A theme by its name among the folders, with its folder, or one of those that come with the app.
fn find_theme(shared: &Shared, id: &str) -> Option<(theme::Theme, Option<PathBuf>)> {
    if let Some((_, theme)) = ready_themes().into_iter().find(|(ready, _)| ready == id) {
        return Some((theme, None));
    }
    let all = shared.themes_folder();
    theme::read(&all, id).map(|theme| (theme, Some(all.join(id))))
}

#[tauri::command(async)]
fn themes_state(shared: State<Shared>) -> ThemesShown {
    use base64::Engine;
    let all = shared.themes_folder();
    let mut themes: Vec<ThemeShown> = theme::list(&all)
        .into_iter()
        .map(|(id, theme)| {
            let small = std::fs::read(all.join(&id).join(theme::PREVIEW)).ok().filter(|bytes| !bytes.is_empty() && bytes.len() <= 1024 * 1024);
            let picture = small.map(|bytes| format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)));
            ThemeShown { id, ready: false, theme, picture }
        })
        .collect();
    themes.extend(ready_themes().into_iter().map(|(id, theme)| ThemeShown { id, ready: true, theme, picture: None }));
    let windows = shared.windows();
    ThemesShown { themes, changed: shared.before_file().is_file(), pretend: windows.is_pretend(), now: windows.now() }
}

/// A small picture as a file that every program can show: the rows as they are, with a few numbers before them.
fn small_picture(pixels: &[u8], wide: u32, high: u32) -> Vec<u8> {
    let mut file = Vec::with_capacity(54 + pixels.len());
    file.extend(b"BM");
    file.extend((54 + pixels.len() as u32).to_le_bytes());
    file.extend([0u8; 4]);
    file.extend(54u32.to_le_bytes());
    file.extend(40u32.to_le_bytes());
    file.extend((wide as i32).to_le_bytes());
    // A height below nothing: the first row is the top one.
    file.extend((-(high as i32)).to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(32u16.to_le_bytes());
    file.extend([0u8; 24]);
    file.extend(pixels);
    file
}

/// Gets a theme's wallpaper ready to be used, and gives its file. The theme keeps its own copy, so
/// the theme can be removed afterwards without the wallpaper going away.
fn theme_wallpaper(shared: &Shared, id: &str, wallpaper: &theme::Wallpaper, folder: Option<&Path>, look: Option<Look>) -> Option<PathBuf> {
    match wallpaper {
        theme::Wallpaper::Link(address) => Some(PathBuf::from(address)),
        theme::Wallpaper::Ready(kind) => {
            let scenes = shared.scenes_folder();
            let scene = format!("ready-{kind}");
            let file = scenes.join(&scene).join("scene.mmscene");
            if file.is_file() {
                return Some(file);
            }
            let name = match kind.as_str() {
                "aurora" => "Aurora",
                "stars" => "Stars",
                _ => "Floating dots",
            };
            let layer = made::Layer { name: name.into(), kind: kind.clone(), shape: 1080.0 / 1920.0, ..Default::default() };
            let file = made::write(&scenes, Some(&scene), made::Made { name: name.into(), size: (1920, 1080), look: Look::default(), layers: vec![layer] }, &HashMap::new()).ok()?;
            // Its small picture for "Your wallpapers": the scene, drawn once.
            let _ = std::fs::create_dir_all(&shared.pictures);
            let kept = thumbs::kept(&file, &shared.pictures);
            let _ = scene::render(&file, How { speed: 1.0, ..Default::default() }, (320, 180), 1, 1.0, |_, pixels| {
                let _ = std::fs::write(&kept, small_picture(pixels, 320, 180));
                true
            });
            Some(file)
        }
        theme::Wallpaper::Scene => {
            let folder = folder?;
            let to = shared.scenes_folder().join(format!("from-{id}"));
            theme::copy_scene(&folder.join(theme::SCENE), &to).ok()?;
            let file = to.join("scene.mmscene");
            let _ = std::fs::create_dir_all(&shared.pictures);
            let _ = std::fs::copy(folder.join(theme::PREVIEW), thumbs::kept(&file, &shared.pictures));
            file.is_file().then_some(file)
        }
        theme::Wallpaper::File(name) => {
            let from = folder?.join(name);
            let kept = shared.pictures.with_file_name("theme-wallpapers");
            std::fs::create_dir_all(&kept).ok()?;
            let to = kept.join(format!("{id}-{name}"));
            let length = |file: &Path| std::fs::metadata(file).ok().map(|about| about.len());
            if length(&from).is_none() || length(&from) != length(&to) {
                std::fs::copy(&from, &to).ok()?;
            }
            if let Some(look) = look.filter(|_| theme::is_picture(name)) {
                let mut looks = shared.looks.lock().unwrap();
                looks.insert(to.to_string_lossy().into_owned(), look);
                let _ = shared.settings.set("looks", &serde_json::to_string(&*looks).unwrap_or_default());
            }
            Some(to)
        }
    }
}

/// Uses a theme: its wallpaper and widgets on every screen, and Windows' look. `parts` says which of
/// its parts are wanted. Gives what could not be done, in words for the page.
#[tauri::command(async)]
fn theme_use(id: String, parts: Vec<String>, app: AppHandle, shared: State<Shared>) -> Result<Vec<String>, Failure> {
    let Some((theme, folder)) = find_theme(&shared, &id) else {
        return Err(Failure { error: "That theme is not there any more.".into() });
    };
    let wanted = |part: &str| parts.iter().any(|one| one == part);
    let mut notes: Vec<String> = Vec::new();
    if let (true, Some(wallpaper)) = (wanted("wallpaper"), &theme.wallpaper) {
        match theme_wallpaper(&shared, &id, wallpaper, folder.as_deref(), theme.look) {
            Some(file) => {
                shared.add_to_library([file.clone()]);
                for screen in wallpaper::screens() {
                    shared.choose(screen.id, file.clone(), &app);
                }
            }
            None => notes.push("The theme's wallpaper could not be set up.".into()),
        }
    }
    if let (true, Some(widgets)) = (wanted("widgets"), theme.widgets) {
        let text = {
            let mut chosen = shared.chosen.lock().unwrap();
            for screen in wallpaper::screens() {
                chosen.insert(screen.id, widgets);
            }
            serde_json::to_string(&*chosen).unwrap_or_default()
        };
        let _ = shared.settings.set("widgets", &text);
        shared.show_widgets();
        shared.weather_due(&app);
    }

    // Windows itself. Before the first change, it is written down how everything was.
    let windows = shared.windows();
    let color = theme.color.as_deref().filter(|_| wanted("color")).and_then(winlook::color);
    let dark = theme.dark.filter(|_| wanted("dark"));
    let taskbar = theme.taskbar.as_deref().filter(|_| wanted("taskbar"));
    let icons = wanted("icons") && !theme.icons.is_empty();
    let pointers = wanted("pointers") && !theme.pointers.is_empty();
    if color.is_some() || dark.is_some() || taskbar.is_some() || icons || pointers {
        if !windows.keep_before(&shared.before_file()) {
            notes.push("Windows' look was left as it is, because it could not be written down first how it was.".into());
        } else {
            if let Some(dark) = dark {
                windows.set_dark(dark);
            }
            if let Some(color) = color {
                windows.set_color(color);
            }
            if let Some(place) = taskbar {
                windows.set_taskbar(place == "middle");
            }
            // What Windows is to show: one of its own, or the theme's file, copied to where it can stay.
            let in_use = shared.in_use_folder();
            let placed = |written: &str| -> Option<String> {
                if let Some(own) = written.strip_prefix("win:") {
                    return Some(own.to_string());
                }
                std::fs::create_dir_all(&in_use).ok()?;
                let to = in_use.join(format!("{id}-{written}"));
                std::fs::copy(folder.as_deref()?.join(written), &to).ok()?;
                Some(to.to_string_lossy().into_owned())
            };
            let mut missed = false;
            if icons {
                for (which, written) in &theme.icons {
                    match placed(written) {
                        // Nothing written means Windows' own icon, which is what it shows without a word.
                        Some(path) if !path.is_empty() => windows.set_icon(which, &path),
                        Some(_) => {}
                        None => missed = true,
                    }
                }
            }
            if pointers {
                for (which, written) in &theme.pointers {
                    match placed(written) {
                        Some(path) => windows.set_pointer(which, &path),
                        None => missed = true,
                    }
                }
            }
            if missed {
                notes.push("Some of the theme's icons or pointers could not be copied, and were left as they are.".into());
            }
            windows.tell(winlook::Told { colors: color.is_some() || dark.is_some(), icons, pointers, taskbar: taskbar.is_some() });
        }
    }
    let _ = app.emit("changed", ());
    Ok(notes)
}

/// Puts Windows' look back as it was before the first theme. Says whether there was anything to put back.
#[tauri::command(async)]
fn theme_back(shared: State<Shared>) -> bool {
    let back = shared.windows().put_back(&shared.before_file());
    if back {
        // Windows shows its own icons and pointers again: the copies are not needed any more.
        let _ = std::fs::remove_dir_all(shared.in_use_folder());
    }
    back
}

#[tauri::command(async)]
fn theme_remove(id: String, shared: State<Shared>) {
    theme::remove(&shared.themes_folder(), &id);
}

/// Brings in a theme from a file. Without `file`, it asks for one. Gives the new theme's name among
/// the folders, or nothing when the owner chose no file.
#[tauri::command(async)]
fn theme_bring(file: Option<String>, window: tauri::WebviewWindow, shared: State<Shared>) -> Result<Option<String>, Failure> {
    let file = match file {
        Some(file) => PathBuf::from(file),
        None => {
            let picked = window.app_handle().dialog().file().set_parent(&window).add_filter("Themes of MMWallpaper", &[theme::KIND]).blocking_pick_file();
            let Some(file) = picked.and_then(|picked| picked.into_path().ok()) else { return Ok(None) };
            file
        }
    };
    if !file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case(theme::KIND)) {
        return Err(Failure { error: theme::Wrong::NotATheme.words().into() });
    }
    theme::unpack(&file, &shared.themes_folder()).map(Some).map_err(|wrong| Failure { error: wrong.words().into() })
}

/// Saves a theme as one file, to hand it to somebody. Without `to`, it asks where. Gives the file
/// that was written, or nothing when the owner chose none.
#[tauri::command(async)]
fn theme_export(id: String, to: Option<String>, window: tauri::WebviewWindow, shared: State<Shared>) -> Result<Option<String>, Failure> {
    let all = shared.themes_folder();
    let Some(theme) = theme::read(&all, &id) else {
        return Err(Failure { error: "That theme is not there any more.".into() });
    };
    let to = match to {
        Some(to) => PathBuf::from(to),
        None => {
            // The theme's name, without what a file's name may not have.
            let name: String = theme.name.chars().filter(|letter| !r#"\/:*?"<>|"#.contains(*letter)).collect();
            let asked = window.app_handle().dialog().file().set_parent(&window).add_filter("Themes of MMWallpaper", &[theme::KIND]).set_file_name(format!("{}.{}", name.trim(), theme::KIND)).blocking_save_file();
            let Some(to) = asked.and_then(|asked| asked.into_path().ok()) else { return Ok(None) };
            to
        }
    };
    let to = if to.extension().is_some_and(|kind| kind.eq_ignore_ascii_case(theme::KIND)) { to } else { to.with_extension(theme::KIND) };
    match theme::pack(&all.join(&id), &to) {
        Ok(()) => Ok(Some(to.to_string_lossy().into_owned())),
        Err(_) => {
            let _ = std::fs::remove_file(&to);
            Err(Failure { error: "The theme could not be saved there.".into() })
        }
    }
}

/// Asks for an icon file, for a theme.
#[tauri::command(async)]
fn pick_icon(window: tauri::WebviewWindow) -> Option<String> {
    let picked = window.app_handle().dialog().file().set_parent(&window).add_filter("Icons", &["ico"]).blocking_pick_file();
    picked.and_then(|picked| picked.into_path().ok()).filter(|file| file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("ico"))).map(|file| file.to_string_lossy().into_owned())
}

/// A pointer file that was chosen for a theme, with the pointer it is taken for.
#[derive(Serialize)]
struct PointerFile {
    file: String,
    name: String,
    /// One of `winlook::POINTERS`, or nothing when its name says no pointer.
    pointer: Option<&'static str>,
}

/// Which pointer a file is for, by its name. Sets of pointers name their files in a few common ways.
fn pointer_for(file: &Path) -> Option<&'static str> {
    let name: String = file.file_stem()?.to_string_lossy().to_lowercase().chars().filter(|letter| letter.is_alphanumeric()).collect();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    let is = |words: &[&str]| words.iter().any(|word| name == *word || name.ends_with(&format!("size{word}")));
    // The more telling names first: "handwriting" is the pen, not the hand.
    Some(if has(&["help", "question"]) {
        "Help"
    } else if has(&["working", "appstart", "background", "progress"]) {
        "AppStarting"
    } else if has(&["busy", "wait"]) {
        "Wait"
    } else if has(&["cross", "precision"]) {
        "Crosshair"
    } else if has(&["beam", "text"]) {
        "IBeam"
    } else if has(&["pen", "handwrit"]) {
        "NWPen"
    } else if has(&["unavail", "forbid", "notallowed"]) || is(&["no"]) {
        "No"
    } else if has(&["nesw", "dgn2", "diagonal2"]) {
        "SizeNESW"
    } else if has(&["nwse", "dgn1", "diagonal1"]) {
        "SizeNWSE"
    } else if has(&["vert"]) || is(&["ns"]) {
        "SizeNS"
    } else if has(&["horz", "horiz"]) || is(&["we", "ew"]) {
        "SizeWE"
    } else if has(&["move", "sizeall"]) {
        "SizeAll"
    } else if has(&["alternate", "uparrow"]) || is(&["up"]) {
        "UpArrow"
    } else if has(&["link", "hand"]) {
        "Hand"
    } else if has(&["arrow", "normal", "pointer", "default"]) {
        "Arrow"
    } else {
        return None;
    })
}

/// Asks for pointer files, for a theme, and says which pointer each is taken for.
#[tauri::command(async)]
fn pick_pointers(window: tauri::WebviewWindow) -> Vec<PointerFile> {
    let picked = window.app_handle().dialog().file().set_parent(&window).add_filter("Mouse pointers", &["cur", "ani"]).blocking_pick_files();
    let files: Vec<PathBuf> = picked.unwrap_or_default().into_iter().filter_map(|picked| picked.into_path().ok()).collect();
    pointer_files(files.iter().map(|file| file.to_string_lossy().into_owned()).collect())
}

/// Says for each of these pointer files which pointer it is taken for.
#[tauri::command(async)]
fn pointer_files(files: Vec<String>) -> Vec<PointerFile> {
    let is_pointer = |file: &PathBuf| file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("cur") || kind.eq_ignore_ascii_case("ani"));
    files
        .into_iter()
        .map(PathBuf::from)
        .filter(is_pointer)
        .map(|file| PointerFile { name: file.file_name().unwrap_or_default().to_string_lossy().into_owned(), pointer: pointer_for(&file), file: file.to_string_lossy().into_owned() })
        .collect()
}

/// What Windows writes for an icon or a pointer, with the names of folders written out.
fn written_out(written: &str) -> String {
    let mut out = String::new();
    let mut rest = written;
    while let Some(start) = rest.find('%') {
        let Some(length) = rest[start + 1..].find('%') else { break };
        out.push_str(&rest[..start]);
        let name = &rest[start + 1..start + 1 + length];
        match std::env::var(name) {
            Ok(folder) => out.push_str(&folder),
            Err(_) => out.push_str(&rest[start..start + length + 2]),
        }
        rest = &rest[start + length + 2..];
    }
    out + rest
}

/// Takes what Windows shows now for an icon or a pointer into a theme that is being made: one of
/// Windows' own is only named, and any other file is copied into the theme's folder under `name`.
fn theme_takes(written: &str, folder: &Path, name: &str, kinds: &[&str]) -> Option<String> {
    // An icon may be written with the number of a picture in its file after it.
    let file = match written.rsplit_once(',') {
        Some((file, number)) if number.trim().parse::<i32>().is_ok() => file,
        _ => written,
    };
    let whole = PathBuf::from(written_out(file));
    // A file in Windows' own folder is named the way that is right on every PC.
    let own = std::env::var("SystemRoot").ok().and_then(|windows| {
        let inside = whole.to_string_lossy().to_lowercase().strip_prefix(&format!("{}\\", windows.to_lowercase())).map(|inside| inside.len())?;
        let text = whole.to_string_lossy();
        Some(format!(r"%SystemRoot%\{}{}", &text[text.len() - inside..], &written[file.len()..]))
    });
    if let Some(own) = own.filter(|own| winlook::is_windows_own(own)) {
        return Some(format!("win:{own}"));
    }
    if winlook::is_windows_own(written) {
        return Some(format!("win:{written}"));
    }
    let kind = whole.extension()?.to_string_lossy().to_lowercase();
    if !kinds.contains(&kind.as_str()) || std::fs::metadata(&whole).ok()?.len() > 8 * 1024 * 1024 {
        return None;
    }
    let name = format!("{name}.{kind}");
    std::fs::copy(&whole, folder.join(&name)).ok()?;
    Some(name)
}

/// A theme that was just made, with what could not go into it.
#[derive(Serialize)]
struct ThemeSaved {
    id: String,
    notes: Vec<String>,
}

/// What the owner chose for a new theme. A part that is missing is not in the theme.
#[derive(Deserialize)]
struct ThemeAsked {
    name: String,
    /// The screen whose wallpaper and widgets are taken.
    screen: String,
    wallpaper: bool,
    widgets: bool,
    color: Option<String>,
    dark: Option<bool>,
    taskbar: Option<String>,
    /// The icons, by the names in `winlook::ICONS`: a file that was chosen, or nothing for what Windows shows now.
    icons: Option<HashMap<String, String>>,
    /// The pointer files that were chosen. None at all means what Windows shows now.
    pointers: Option<Vec<String>>,
    /// The small picture of the theme, as text.
    picture: String,
}

/// Makes a theme from how things are now, and from what the owner chose in the form.
#[tauri::command(async)]
fn theme_save(asked: ThemeAsked, shared: State<Shared>) -> Result<ThemeSaved, Failure> {
    const FAILED: &str = "The theme could not be saved.";
    let failed = || Failure { error: FAILED.into() };
    let all = shared.themes_folder();
    std::fs::create_dir_all(&all).map_err(|_| failed())?;
    let (id, folder) = theme::new_folder(&all).map_err(|_| failed())?;
    let mut notes: Vec<String> = Vec::new();
    let mut made = theme::Theme { name: asked.name, color: asked.color, dark: asked.dark, taskbar: asked.taskbar, ..Default::default() };

    if asked.wallpaper {
        let file = {
            let videos = shared.videos.lock().unwrap();
            videos.get(ALL).or_else(|| videos.get(&asked.screen)).map(|video| video.file.clone())
        };
        match file {
            None => notes.push("This screen has no wallpaper of MMWallpaper, so the theme has none.".into()),
            Some(file) if is_link(&file) => made.wallpaper = Some(theme::Wallpaper::Link(file.to_string_lossy().into_owned())),
            Some(file) if is_page(&file) => notes.push("A web page from a file can't go into a theme, so the theme has no wallpaper.".into()),
            Some(file) if made::is_scene(&file) => match file.parent().map(|scene| theme::copy_scene(scene, &folder.join(theme::SCENE))) {
                Some(Ok(())) => made.wallpaper = Some(theme::Wallpaper::Scene),
                _ => notes.push("The scene could not be copied into the theme.".into()),
            },
            Some(file) => {
                let kind = file.extension().map(|kind| kind.to_string_lossy().to_lowercase()).unwrap_or_default();
                let name = format!("wallpaper.{kind}");
                if std::fs::copy(&file, folder.join(&name)).is_ok() {
                    made.look = shared.looks.lock().unwrap().get(&*file.to_string_lossy()).copied();
                    made.wallpaper = Some(theme::Wallpaper::File(name));
                } else {
                    notes.push("The wallpaper could not be copied into the theme.".into());
                }
            }
        }
    }
    if asked.widgets {
        made.widgets = Some(shared.chosen.lock().unwrap().get(&asked.screen).copied().unwrap_or_default());
    }
    let windows = shared.windows();
    if let Some(icons) = asked.icons {
        for (which, _, _) in winlook::ICONS {
            let taken = match icons.get(which).map(String::as_str).filter(|file| !file.is_empty()) {
                // A file that was chosen.
                Some(file) if Path::new(file).extension().is_some_and(|kind| kind.eq_ignore_ascii_case("ico")) => theme_takes(file, &folder, which, &["ico"]).filter(|taken| !taken.starts_with("win:")),
                Some(_) => None,
                // What Windows shows now. Its own icon, which it shows without a word, is not written into the theme.
                None => windows.icon(which).and_then(|written| theme_takes(&written, &folder, which, &["ico"])),
            };
            if let Some(taken) = taken {
                made.icons.insert(which.to_string(), taken);
            }
        }
        if made.icons.is_empty() {
            notes.push("Windows shows its own icons for This PC and the Recycle Bin, so the theme sets no icons.".into());
        }
    }
    if let Some(files) = asked.pointers {
        if files.is_empty() {
            for which in winlook::POINTERS {
                if let Some(taken) = windows.pointer(which).and_then(|written| theme_takes(&written, &folder, &which.to_lowercase(), &["cur", "ani"])) {
                    made.pointers.insert(which.to_string(), taken);
                }
            }
        } else {
            for file in pointer_files(files) {
                if let Some(taken) = file.pointer.and_then(|which| theme_takes(&file.file, &folder, &which.to_lowercase(), &["cur", "ani"]).filter(|taken| !taken.starts_with("win:")).map(|taken| (which, taken))) {
                    made.pointers.entry(taken.0.to_string()).or_insert(taken.1);
                }
            }
        }
        if made.pointers.is_empty() {
            notes.push("No mouse pointers could be taken, so the theme sets none.".into());
        }
    }
    if let Some(small) = from_text(&asked.picture).filter(|small| !small.is_empty() && small.len() <= 1024 * 1024) {
        let _ = std::fs::write(folder.join(theme::PREVIEW), small);
    }
    let made = made.tidy();
    if made.is_empty() {
        let _ = std::fs::remove_dir_all(&folder);
        return Err(Failure { error: notes.first().cloned().unwrap_or_else(|| "Choose at least one thing for the theme to set.".into()) });
    }
    if theme::write(&folder, &made).is_err() {
        let _ = std::fs::remove_dir_all(&folder);
        return Err(failed());
    }
    Ok(ThemeSaved { id, notes })
}

// ---- The editor ----

/// Asks for pictures, for a scene in the editor. Gives their files.
#[tauri::command(async)]
fn pick_pictures(window: tauri::WebviewWindow) -> Vec<String> {
    let app = window.app_handle();
    let picked = app.dialog().file().set_parent(&window).add_filter("Pictures", &PICTURES).blocking_pick_files();
    picked.unwrap_or_default().into_iter().filter_map(|picked| picked.into_path().ok()).filter(|file| is_picture(file)).map(|file| file.to_string_lossy().into_owned()).collect()
}

/// A picture's file as it is, for the editor's preview. Only pictures are given out.
#[tauri::command(async)]
fn read_picture(file: String) -> Result<Response, Failure> {
    let file = PathBuf::from(file);
    let read = if is_picture(&file) { std::fs::read(&file).ok() } else { None };
    read.map(Response::new).ok_or_else(|| Failure { error: format!("{} can't be read.", file.file_name().unwrap_or_default().to_string_lossy()) })
}

fn is_model(file: &Path) -> bool {
    file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("glb"))
}

/// Asks for a 3D model, for a scene in the editor. Gives its file.
#[tauri::command(async)]
fn pick_model(window: tauri::WebviewWindow) -> Option<String> {
    let app = window.app_handle();
    let picked = app.dialog().file().set_parent(&window).add_filter("3D models (GLB)", &["glb"]).blocking_pick_file();
    picked.and_then(|picked| picked.into_path().ok()).filter(|file| is_model(file)).map(|file| file.to_string_lossy().into_owned())
}

/// A 3D model for the editor's preview: its points, triangles and pictures, laid out as
/// `model::Model::packed` says. Only models are given out.
#[tauri::command(async)]
fn read_model(file: String) -> Result<Response, Failure> {
    let file = PathBuf::from(file);
    if !is_model(&file) {
        return Err(Failure { error: model::Wrong::NotAModel.words().into() });
    }
    model::read(&file).map(|model| Response::new(model.packed())).map_err(|wrong| Failure { error: wrong.words().into() })
}

/// A scene for the editor: which one it is, and what is in it. Its files come with their whole path.
#[derive(Serialize)]
struct Opened {
    id: String,
    made: made::Made,
}

#[tauri::command(async)]
fn scene_open(file: String) -> Result<Opened, Failure> {
    let file = PathBuf::from(file);
    let (Some(mut made), Some(id), Some(folder)) = (made::read(&file).filter(|_| made::is_scene(&file)), made::id_of(&file), file.parent()) else {
        return Err(Failure { error: "This scene can't be opened.".into() });
    };
    for layer in &mut made.layers {
        layer.file = folder.join(&layer.file).to_string_lossy().into_owned();
        layer.painted = layer.painted.take().map(|painted| folder.join(painted).to_string_lossy().into_owned());
    }
    Ok(Opened { id, made })
}

/// The second part of the drawing programs, which the editor's preview runs too.
#[tauri::command]
fn scene_programs() -> &'static str {
    scene::programs()
}

/// Saves a picture or a scene of "Your wallpapers" as it moves: as a video, or as a GIF. Without `to`,
/// it asks where to save it. Gives the file that was written, or nothing when the owner chose none.
/// While it works, the page is told how far it is, in hundredths.
#[tauri::command(async)]
fn scene_export(file: String, kind: String, seconds: u32, to: Option<String>, window: tauri::WebviewWindow, shared: State<Shared>) -> Result<Option<String>, Failure> {
    let file = PathBuf::from(file);
    if !shared.library.lock().unwrap().contains(&file) || !(is_picture(&file) || made::is_scene(&file)) {
        return Err(Failure { error: NOT_IN_LIST.into() });
    }
    let app = window.app_handle().clone();
    let (kind, label, ending) = if kind == "gif" { (export::Kind::Gif, "GIF", "gif") } else { (export::Kind::Video, "Video", "mp4") };
    let to = match to {
        Some(to) => PathBuf::from(to),
        None => {
            // The scene's name, without what a file's name can't have.
            let name: String = name_of(&file).chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
            let picked = app.dialog().file().set_parent(&window).add_filter(label, &[ending]).set_file_name(format!("{name}.{ending}")).blocking_save_file();
            match picked.and_then(|picked| picked.into_path().ok()) {
                Some(to) => to,
                None => return Ok(None),
            }
        }
    };
    let to = if to.extension().is_some_and(|has| has.eq_ignore_ascii_case(ending)) { to } else { to.with_extension(ending) };
    // As it shows on a screen that it fills, with a picture's own effects and colors.
    let look = shared.looks.lock().unwrap().get(&*file.to_string_lossy()).copied().unwrap_or_default();
    let how = How { fit: Fit::Fill, speed: 1.0, look };
    let mut told = u32::MAX;
    let saved = export::save(&file, how, &to, kind, seconds, |done, of| {
        let part = done * 100 / of.max(1);
        if part != told {
            told = part;
            let _ = app.emit("export", part);
        }
    });
    match saved {
        Ok(()) => Ok(Some(to.to_string_lossy().into_owned())),
        Err(()) => Err(Failure { error: if kind == export::Kind::Gif { "The GIF could not be saved." } else { "The video could not be saved." }.into() }),
    }
}

#[derive(Serialize)]
struct Saved {
    id: String,
    file: String,
}

/// The bytes of a picture that the page wrote as text ("data:image/png;base64,...").
fn from_text(picture: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let data = picture.split_once("base64,").map_or(picture, |(_, data)| data);
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

/// Saves a scene from the editor and puts it into "Your wallpapers". id says which scene it is when it
/// was saved before. painted has what was painted on a layer, by the layer's number, and picture
/// is the small picture for the list; both come as text.
#[tauri::command(async)]
fn scene_save(id: Option<String>, made: made::Made, painted: HashMap<usize, String>, picture: String, app: AppHandle, shared: State<Shared>) -> Result<Saved, Failure> {
    const FAILED: &str = "The scene could not be saved.";
    let all = shared.scenes_folder();
    let painted: HashMap<usize, Vec<u8>> = painted.iter().filter_map(|(layer, text)| Some((*layer, from_text(text)?))).collect();
    if let Some(id) = &id {
        // The small picture of the scene as it was before.
        thumbs::forget(&all.join(id).join("scene.mmscene"), &shared.pictures);
    }
    let file = made::write(&all, id.as_deref(), made, &painted).map_err(|_| Failure { error: FAILED.into() })?;
    if let Some(small) = from_text(&picture) {
        let _ = std::fs::create_dir_all(&shared.pictures);
        let _ = std::fs::write(thumbs::kept(&file, &shared.pictures), small);
    }
    shared.add_to_library([file.clone()]);
    // A screen that shows this scene shows it anew.
    for video in shared.videos.lock().unwrap().values_mut().filter(|video| video.file == file) {
        video.stage = Stage::Waiting;
    }
    shared.sync(&app);
    Ok(Saved { id: made::id_of(&file).ok_or_else(|| Failure { error: FAILED.into() })?, file: file.to_string_lossy().into_owned() })
}

/// Adds a page on the web to "Your wallpapers", by its link.
#[tauri::command(async)]
fn add_page(address: String, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    let typed = address.trim();
    // "example.com" is taken as "https://example.com".
    let full = if typed.contains("://") { typed.to_string() } else { format!("https://{typed}") };
    let link = url::Url::parse(&full).ok().filter(|link| matches!(link.scheme(), "https" | "http") && link.host_str().is_some_and(|site| site.contains('.') || site == "localhost"));
    let Some(link) = link else {
        return Err(Failure { error: "That is not a link to a web page. A link looks like https://example.com".into() });
    };
    shared.add_to_library([PathBuf::from(link.to_string())]);
    let _ = app.emit("changed", ());
    Ok(())
}

/// Plays one of "Your wallpapers" behind the icons of a place: one screen, or `ALL` of them together.
#[tauri::command(async)]
fn use_video(file: String, screen: String, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    let file = PathBuf::from(file);
    if !shared.library.lock().unwrap().contains(&file) {
        return Err(Failure { error: NOT_IN_LIST.into() });
    }
    shared.choose(screen, file, &app);
    Ok(())
}

/// The small picture of one of "Your wallpapers", as a JPEG.
#[tauri::command(async)]
fn picture(file: String, shared: State<Shared>) -> Result<Response, Failure> {
    let file = PathBuf::from(file);
    if !shared.library.lock().unwrap().contains(&file) {
        return Err(Failure { error: NOT_IN_LIST.into() });
    }
    // The picture of a web page is taken by the app itself, once the page has been shown.
    let picture = if is_page(&file) || made::is_scene(&file) { std::fs::read(thumbs::kept(&file, &shared.pictures)).ok() } else { thumbs::jpeg(&file, &shared.pictures) };
    picture.map(Response::new).ok_or_else(|| Failure { error: "There is no picture of this one yet.".into() })
}

/// Takes the video away from one screen, which shows its old background again. A video that lies over
/// all screens goes away from all of them.
#[tauri::command(async)]
fn reset(screen: String, app: AppHandle, shared: State<Shared>) {
    let _one_at_a_time = shared.syncing.lock().unwrap();
    let place = {
        let mut videos = shared.videos.lock().unwrap();
        let place = if videos.contains_key(ALL) { ALL.to_string() } else { screen };
        videos.remove(&place);
        place
    };
    shared.wallpaper.reset(&place);
    shared.web.reset(&place);
    shared.scenes.reset(&place);
    shared.save();
    let _ = app.emit("changed", ());
}

/// Changes how the video of a place is shown and heard. While a slider is being moved, `keep` is false:
/// the video follows at once, and the settings file is only written when the slider is let go.
// Not on a thread of its own: while a slider or a widget is moved, its steps come quickly, and they must be taken in the order they came.
#[tauri::command]
fn set_options(place: String, fit: Option<Fit>, sound: Option<bool>, volume: Option<f32>, speed: Option<f32>, keep: bool, app: AppHandle, shared: State<Shared>) {
    let mut all = shared.options.lock().unwrap();
    let options = all.entry(place.clone()).or_default();
    options.fit = fit.unwrap_or(options.fit);
    options.sound = sound.unwrap_or(options.sound);
    options.volume = volume.filter(|v| v.is_finite()).map_or(options.volume, |v| v.clamp(0.0, 1.0));
    options.speed = speed.filter(|v| v.is_finite()).map_or(options.speed, |v| v.clamp(0.25, 2.0));
    let text = serde_json::to_string(&*all).unwrap_or_default();
    drop(all);
    let now = shared.options_now(&place);
    shared.wallpaper.set(&place, now);
    shared.web.set_sound(&place, now.sound);
    let picture = shared.videos.lock().unwrap().get(&place).map(|video| video.file.clone()).filter(|file| is_picture(file) || made::is_scene(file));
    if let Some(picture) = picture {
        shared.scenes.set(&place, shared.how(&place, &picture));
    }
    if keep {
        let _ = shared.settings.set("options", &text);
        let _ = app.emit("changed", ());
    }
}

/// Changes the effects and colors of a picture, wherever it is shown. change has only what is to change.
/// While a slider is being moved, keep is false: the picture follows at once, and the settings file
/// is only written when the slider is let go.
// Not on a thread of its own: while a slider or a widget is moved, its steps come quickly, and they must be taken in the order they came.
#[tauri::command]
fn set_look(file: String, change: HashMap<String, f32>, keep: bool, app: AppHandle, shared: State<Shared>) {
    let text = {
        let mut looks = shared.looks.lock().unwrap();
        // Through its written form, so that a name is matched to its number in one place only.
        let mut written = serde_json::to_value(looks.get(&file).copied().unwrap_or_default()).unwrap_or_default();
        if let Some(numbers) = written.as_object_mut() {
            for (name, value) in change {
                if numbers.contains_key(&name) && value.is_finite() {
                    numbers.insert(name, value.into());
                }
            }
        }
        let look = serde_json::from_value::<Look>(written).unwrap_or_default().tidy();
        if look == Look::default() {
            looks.remove(&file);
        } else {
            looks.insert(file.clone(), look);
        }
        serde_json::to_string(&*looks).unwrap_or_default()
    };
    let picture = PathBuf::from(&file);
    let places: Vec<String> = shared.videos.lock().unwrap().iter().filter(|(_, video)| video.file == picture).map(|(place, _)| place.clone()).collect();
    for place in places {
        shared.scenes.set(&place, shared.how(&place, &picture));
    }
    if keep {
        let _ = shared.settings.set("looks", &text);
        let _ = app.emit("changed", ());
    }
}

/// Sets how the video of a place changes by itself.
#[tauri::command(async)]
fn set_turns(place: String, minutes: u32, random: bool, app: AppHandle, shared: State<Shared>) {
    let mut turns = shared.turns.lock().unwrap();
    turns.insert(place.clone(), Turns { minutes: minutes.min(24 * 60), random });
    let _ = shared.settings.set("turns", &serde_json::to_string(&*turns).unwrap_or_default());
    drop(turns);
    // The minutes count from now.
    shared.since.lock().unwrap().insert(place, Instant::now());
    let _ = app.emit("changed", ());
}

/// Asks for a change ahead: at a time of day ("08:30") or when a program opens, one of "Your wallpapers" goes to a place.
#[tauri::command(async)]
fn add_change(at: Option<String>, program: Option<String>, file: String, place: String, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    let file = PathBuf::from(file);
    if !shared.library.lock().unwrap().contains(&file) {
        return Err(Failure { error: NOT_IN_LIST.into() });
    }
    let is_time = |text: &String| {
        let parts: Vec<&str> = text.split(':').collect();
        text.len() == 5 && parts.len() == 2 && parts[0].parse::<u32>().is_ok_and(|hour| hour < 24) && parts[1].parse::<u32>().is_ok_and(|minute| minute < 60)
    };
    let program = program.map(|name| name.trim().to_lowercase()).filter(|name| !name.is_empty());
    let at = at.filter(is_time);
    if at.is_some() == program.is_some() {
        return Err(Failure { error: "Choose a time or a program.".into() });
    }
    let mut changes = shared.changes.lock().unwrap();
    changes.push(Change { at, program, file, place });
    let _ = shared.settings.set("changes", &serde_json::to_string(&*changes).unwrap_or_default());
    drop(changes);
    shared.watch_programs();
    let _ = app.emit("changed", ());
    Ok(())
}

/// Takes back a change that was asked for ahead. `number` counts them from 0, in the order they are shown.
#[tauri::command(async)]
fn remove_change(number: usize, app: AppHandle, shared: State<Shared>) {
    let mut changes = shared.changes.lock().unwrap();
    if number < changes.len() {
        changes.remove(number);
    }
    let _ = shared.settings.set("changes", &serde_json::to_string(&*changes).unwrap_or_default());
    drop(changes);
    shared.watch_programs();
    let _ = app.emit("changed", ());
}

/// Adds a rule: while a program is open ("open") or makes sound ("sound"), the videos pause, stop or go silent ("mute").
#[tauri::command(async)]
fn add_rule(program: String, when: String, action: String, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    let program = program.trim().to_lowercase();
    if program.is_empty() || !["open", "sound"].contains(&when.as_str()) || !["pause", "stop", "mute"].contains(&action.as_str()) {
        return Err(Failure { error: "Choose a program first.".into() });
    }
    let rule = Rule { program, when, action };
    let mut rules = shared.rules.lock().unwrap();
    if !rules.contains(&rule) {
        rules.push(rule);
    }
    let _ = shared.settings.set("rules", &serde_json::to_string(&*rules).unwrap_or_default());
    drop(rules);
    shared.watch_programs();
    shared.sync(&app);
    Ok(())
}

/// Takes a rule away. `number` counts them from 0, in the order they are shown.
#[tauri::command(async)]
fn remove_rule(number: usize, app: AppHandle, shared: State<Shared>) {
    let mut rules = shared.rules.lock().unwrap();
    if number < rules.len() {
        rules.remove(number);
    }
    let _ = shared.settings.set("rules", &serde_json::to_string(&*rules).unwrap_or_default());
    drop(rules);
    shared.watch_programs();
    shared.sync(&app);
}

const NO_DESKTOP: &str = "Windows did not let MMWallpaper reach the desktop's icons.";

/// Changes something about the desktop's icons. Before the first change, how the desktop is now is
/// kept, so that everything can be put back. What is kept is written to the settings file afterwards.
fn change_icons(shared: &Shared, app: &AppHandle, change: impl FnOnce(&mut IconsKept) -> Result<(), ()>) -> Result<(), Failure> {
    let mut kept = shared.icons.lock().unwrap();
    if kept.before.is_none() {
        let look = icons::read().map_err(|_| Failure { error: NO_DESKTOP.into() })?;
        kept.before = Some(IconsBefore { look, pictures: Vec::new() });
        // Written at once: a change that is cut short must still be undoable.
        let _ = shared.settings.set("icons", &serde_json::to_string(&*kept).unwrap_or_default());
    }
    let done = change(&mut kept);
    let _ = shared.settings.set("icons", &serde_json::to_string(&*kept).unwrap_or_default());
    drop(kept);
    let _ = app.emit("changed", ());
    done.map_err(|_| Failure { error: NO_DESKTOP.into() })
}

/// The desktop's icons, for the page.
#[derive(Serialize)]
struct IconsShown {
    /// Nothing when the desktop could not be asked.
    size: Option<i32>,
    hidden: bool,
    /// Something was changed, so there is something to put back.
    changed: bool,
    /// The names of the saved arrangements.
    saved: Vec<String>,
    shortcuts: Vec<ShortcutShown>,
}

#[derive(Serialize)]
struct ShortcutShown {
    file: String,
    name: String,
    /// It has a picture that this app gave it.
    changed: bool,
}

#[tauri::command(async)]
fn icons_state(shared: State<Shared>) -> IconsShown {
    let now = icons::glance().ok();
    let kept = shared.icons.lock().unwrap();
    let changed = |file: &Path| kept.before.as_ref().is_some_and(|before| before.pictures.iter().any(|(other, _, _)| other == file));
    IconsShown {
        size: now.as_ref().map(|look| look.size),
        hidden: now.is_some_and(|look| look.hidden),
        changed: kept.before.is_some(),
        saved: kept.saved.iter().map(|(name, _)| name.clone()).collect(),
        shortcuts: icons::shortcuts()
            .iter()
            .map(|file| ShortcutShown { file: file.to_string_lossy().into_owned(), name: file.file_stem().unwrap_or_default().to_string_lossy().into_owned(), changed: changed(file) })
            .collect(),
    }
}

#[tauri::command(async)]
fn icons_size(size: i32, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    change_icons(&shared, &app, |_| icons::set_size(size))
}

#[tauri::command(async)]
fn icons_hidden(hidden: bool, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    change_icons(&shared, &app, |_| icons::set_hidden(hidden))
}

/// Saves where the icons are now, and their size, under a name. A name that is there already gets the new arrangement.
#[tauri::command(async)]
fn icons_save(name: String, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    let name = name.trim().chars().take(40).collect::<String>();
    if name.is_empty() {
        return Err(Failure { error: "Give the arrangement a name first.".into() });
    }
    let look = icons::read().map_err(|_| Failure { error: NO_DESKTOP.into() })?;
    let mut kept = shared.icons.lock().unwrap();
    kept.saved.retain(|(other, _)| *other != name);
    kept.saved.push((name, look));
    let _ = shared.settings.set("icons", &serde_json::to_string(&*kept).unwrap_or_default());
    drop(kept);
    let _ = app.emit("changed", ());
    Ok(())
}

/// Puts the icons where a saved arrangement has them. `number` counts the arrangements from 0, in the order they are shown.
#[tauri::command(async)]
fn icons_use(number: usize, app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    change_icons(&shared, &app, |kept| kept.saved.get(number).map_or(Err(()), |(_, look)| icons::apply(look)))
}

#[tauri::command(async)]
fn icons_forget(number: usize, app: AppHandle, shared: State<Shared>) {
    let mut kept = shared.icons.lock().unwrap();
    if number < kept.saved.len() {
        kept.saved.remove(number);
    }
    let _ = shared.settings.set("icons", &serde_json::to_string(&*kept).unwrap_or_default());
    drop(kept);
    let _ = app.emit("changed", ());
}

/// Puts everything back as it was before this app first changed the desktop's icons: size, places, whether they show, and the pictures of shortcuts.
#[tauri::command(async)]
fn icons_back(app: AppHandle, shared: State<Shared>) -> Result<(), Failure> {
    let mut kept = shared.icons.lock().unwrap();
    let Some(before) = kept.before.as_ref() else { return Ok(()) };
    let mut done = icons::apply(&before.look);
    for (shortcut, from, number) in &before.pictures {
        if shortcut.is_file() {
            done = done.and(icons::set_picture(shortcut, from, *number));
        }
    }
    // Kept until all of it worked, so that it can be tried again.
    if done.is_ok() {
        kept.before = None;
        let _ = shared.settings.set("icons", &serde_json::to_string(&*kept).unwrap_or_default());
    }
    drop(kept);
    let _ = app.emit("changed", ());
    done.map_err(|_| Failure { error: NO_DESKTOP.into() })
}

/// Asks for a picture and gives it to a shortcut on the desktop.
#[tauri::command(async)]
fn shortcut_picture(shortcut: String, window: tauri::WebviewWindow, shared: State<Shared>) -> Result<(), Failure> {
    let app = window.app_handle();
    let shortcut = PathBuf::from(shortcut);
    // Only shortcuts in this person's own Desktop folder.
    if !icons::shortcuts().contains(&shortcut) {
        return Err(Failure { error: "That shortcut is not on the desktop any more.".into() });
    }
    let picked = app.dialog().file().set_parent(&window).add_filter("Pictures and icons", &["ico", "png", "jpg", "jpeg", "bmp", "gif", "webp"]).blocking_pick_file();
    let Some(picture) = picked.and_then(|p| p.into_path().ok()) else { return Ok(()) };
    let cannot = || Failure { error: "Windows could not use that picture.".into() };
    let icon = if picture.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("ico")) {
        picture
    } else {
        // Windows takes icon files only, so other pictures are made into one, kept with the app's own files.
        let folder = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join(shared.name).join("icons");
        std::fs::create_dir_all(&folder).map_err(|_| cannot())?;
        let icon = folder.join(shortcut.file_stem().unwrap_or_default()).with_extension("ico");
        icons::make_icon(&picture, &icon).map_err(|_| cannot())?;
        icon
    };
    let was = icons::picture_of(&shortcut).map_err(|_| cannot())?;
    change_icons(&shared, app, |kept| {
        let pictures = &mut kept.before.as_mut().ok_or(())?.pictures;
        if !pictures.iter().any(|(other, _, _)| *other == shortcut) {
            pictures.push((shortcut.clone(), was.0, was.1));
        }
        icons::set_picture(&shortcut, &icon.to_string_lossy(), 0)
    })
}

/// The programs that have a window open now, to choose one from.
#[tauri::command(async)]
fn programs() -> Vec<String> {
    watch::programs_with_windows()
}

/// The time of day now, as "08:30".
fn time_now() -> String {
    // SAFETY: only reads the clock.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}", now.wHour, now.wMinute)
}

/// A number that is different each time, for "random".
fn chance() -> usize {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() as usize
}

#[tauri::command(async)]
fn set_autostart(on: bool, shared: State<Shared>) -> Result<(), Failure> {
    autostart::set(shared.name, on).map_err(|_| Failure { error: "Windows did not let MMWallpaper change this.".into() })
}

/// Switches a widget of a screen on or off, moves it, or gives it another design. While it is being dragged, `keep` is false:
/// the widget follows at once, and the settings file is only written when it is let go.
// Not on a thread of its own: while a slider or a widget is moved, its steps come quickly, and they must be taken in the order they came.
#[tauri::command]
fn set_widget(screen: String, kind: String, on: Option<bool>, x: Option<f32>, y: Option<f32>, glass: Option<bool>, design: Option<u8>, keep: bool, app: AppHandle, shared: State<Shared>) {
    let Some((_, kind)) = KINDS.iter().find(|(name, _)| *name == kind) else { return };
    let part = |value: Option<f32>, now: f32| value.filter(|v| v.is_finite()).map_or(now, |v| v.clamp(0.0, 1.0));
    let mut chosen = shared.chosen.lock().unwrap();
    let these = chosen.entry(screen).or_default();
    // The glass is one choice for all widgets of the screen.
    these.glass = glass.unwrap_or(these.glass);
    if let Some(design) = design {
        these.set_design(*kind, design);
    }
    let place = these.of(*kind);
    *place = widgets::Place { on: on.unwrap_or(place.on), x: part(x, place.x), y: part(y, place.y) };
    let text = serde_json::to_string(&*chosen).unwrap_or_default();
    drop(chosen);
    shared.show_widgets();
    if keep {
        let _ = shared.settings.set("widgets", &text);
        // A weather widget that was just switched on gets its weather at once.
        shared.weather_due(&app);
        let _ = app.emit("changed", ());
    }
}

/// The places that have a name, for the weather widget. The name goes to the weather service.
#[tauri::command(async)]
fn weather_find(name: String) -> Result<Vec<weather::Found>, Failure> {
    if name.trim().is_empty() {
        return Err(Failure { error: "Type the name of a city first.".into() });
    }
    weather::find(&name).map_err(|_| Failure { error: "The weather service can't be reached. Check the internet connection.".into() })
}

/// Chooses the place of the weather widget, or its measure. The weather is fetched anew.
#[tauri::command(async)]
fn weather_set(place: Option<weather::Place>, fahrenheit: Option<bool>, app: AppHandle, shared: State<Shared>) {
    let text = {
        let mut kept = shared.weather.lock().unwrap();
        if place.is_some() {
            kept.place = place;
        }
        if fahrenheit.is_some() {
            kept.fahrenheit = fahrenheit;
        }
        serde_json::to_string(&*kept).unwrap_or_default()
    };
    let _ = shared.settings.set("weather", &text);
    // What shows now is for the place or the measure before.
    weather::set(None);
    *shared.weather_tried.lock().unwrap() = None;
    shared.weather_due(&app);
    let _ = app.emit("changed", ());
}

/// Shows the app's window. It is made anew each time, so that it uses no memory while it is closed.
fn open_window(app: &AppHandle) {
    let app = app.clone();
    // On a thread of its own, because making a window from inside an event can hang on Windows.
    thread::spawn(move || {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        } else if let Ok(maker) = WebviewWindowBuilder::from_config(&app, &app.config().app.windows[0]) {
            let _ = maker.build();
        }
    });
}

/// The line "Pause" or "Play" in the menu of the icon near the clock.
fn pause_or_play(app: &AppHandle) {
    let shared = app.state::<Shared>();
    let paused = !shared.paused.fetch_xor(true, Ordering::Relaxed);
    if let Some(line) = shared.pause_line.lock().unwrap().as_ref() {
        let _ = line.set_text(if paused { "Play" } else { "Pause" });
    }
    shared.apply_pauses();
    let _ = app.emit("changed", ());
}

/// The icon near the clock. A click opens the window, a right click the menu.
fn add_icon_near_clock(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open MMWallpaper", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Pause", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &pause, &PredefinedMenuItem::separator(app)?, &quit])?;
    *app.state::<Shared>().pause_line.lock().unwrap() = Some(pause);
    let mut icon = TrayIconBuilder::with_id("main")
        .tooltip("MMWallpaper")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => open_window(app),
            "pause" => pause_or_play(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|icon, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                open_window(icon.app_handle());
            }
        });
    if let Some(picture) = app.default_window_icon() {
        icon = icon.icon(picture.clone());
    }
    icon.build(app)?;
    Ok(())
}

fn main() {
    // Windows starts the app this way when it was asked to: only the icon near the clock, no window.
    let hidden = std::env::args().any(|arg| arg == autostart::HIDDEN);
    let app = tauri::Builder::default()
        // A second MMWallpaper would put its videos over the first one's, so it only opens this one's window.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| open_window(app)))
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            // A copy made for testing keeps its settings apart from the installed app's.
            let name = if app.config().identifier.ends_with(".test") { "MMWallpaper-Test" } else { "MMWallpaper" };
            // A test copy can be told to play as if no window covered the desktop, to be tested on a PC that is in use.
            if name != "MMWallpaper" && std::env::var_os("MMWALLPAPER_TEST").is_some_and(|what| what == "uncovered") {
                watch::SEES_NO_WINDOWS.store(true, Ordering::Relaxed);
            }
            // What a video or a web page tells about itself, from its own thread.
            fn told(events: &AppHandle, place: &str, event: Event) {
                let shared = events.state::<Shared>();
                let stage = match event {
                    Event::Playing => Stage::Playing,
                    Event::Failed => Stage::Failed,
                    Event::Stopped => Stage::Stopped,
                    // A new picture for the list of wallpapers. Nothing else has changed.
                    Event::Pictured => {
                        let _ = events.emit("pictured", ());
                        return;
                    }
                };
                if let Some(video) = shared.videos.lock().unwrap().get_mut(place) {
                    video.stage = stage;
                    if stage == Stage::Playing {
                        video.tries = 0;
                    }
                }
                if stage == Stage::Stopped {
                    // Explorer was started again, or the screen changed: wait until that has settled, then put it back.
                    let later = events.clone();
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(2));
                        later.state::<Shared>().sync(&later);
                    });
                }
                let _ = events.emit("changed", ());
            }
            let (videos, pages, pictures) = (handle.clone(), handle.clone(), handle.clone());
            let scenes = Scenes::new(move |place, event| told(&pictures, place, event));
            let wallpaper = Wallpaper::new(move |place, event| told(&videos, place, event));
            let folder = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join(name);
            let web = Web::new(folder.join("web"), move |place, event| told(&pages, place, event));
            app.manage(Shared {
                wallpaper,
                web,
                scenes,
                looks: Mutex::default(),
                weather: Mutex::default(),
                weather_tried: Mutex::default(),
                weather_busy: AtomicBool::new(false),
                settings: Settings::new(name),
                name,
                videos: Mutex::default(),
                options: Mutex::default(),
                turns: Mutex::default(),
                changes: Mutex::default(),
                since: Mutex::default(),
                followed: Mutex::default(),
                open_before: Mutex::default(),
                rules: Mutex::default(),
                icons: Mutex::default(),
                muted_before: AtomicBool::new(false),
                library: Mutex::default(),
                library_file: Store::new(name, "wallpapers"),
                pictures: std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join(name).join("pictures"),
                widgets: Widgets::start(),
                chosen: Mutex::default(),
                paused: AtomicBool::new(false),
                seen: Mutex::default(),
                syncing: Mutex::default(),
                quitting: AtomicBool::new(false),
                pause_line: Mutex::default(),
            });
            autostart::refresh(name);
            add_icon_near_clock(&handle)?;
            app.state::<Shared>().load();
            // Its first report starts the videos of the last time.
            let watcher = handle.clone();
            watch::start(move |seen| {
                let shared = watcher.state::<Shared>();
                let open = seen.open.clone();
                *shared.seen.lock().unwrap() = seen;
                shared.sync(&watcher);
                shared.programs_opened(&open, &watcher);
            });
            // The changes that come by themselves, by the clock.
            let clock = handle.clone();
            thread::spawn(move || loop {
                thread::sleep(Duration::from_secs(5));
                clock.state::<Shared>().turn(&clock);
                clock.state::<Shared>().weather_due(&clock);
            });
            if !hidden {
                open_window(&handle);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![state, drop_videos, add_page, set_look, themes_state, theme_use, theme_back, theme_remove, theme_bring, theme_export, theme_save, pick_icon, pick_pointers, pointer_files, pick_pictures, read_picture, pick_model, read_model, scene_open, scene_save, scene_programs, scene_export, weather_find, weather_set, reset, set_autostart, add_videos, remove_video, use_video, picture, set_widget, set_options, set_turns, add_change, remove_change, programs, add_rule, remove_rule, icons_state, icons_size, icons_hidden, icons_save, icons_use, icons_forget, icons_back, shortcut_picture])
        .build(tauri::generate_context!())
        .expect("MMWallpaper could not start");
    app.run(|app, event| match event {
        // Closing the window leaves the videos playing. Only "Quit" ends the app.
        RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
        // The old backgrounds come back when the app ends.
        RunEvent::Exit => {
            let shared = app.state::<Shared>();
            shared.quitting.store(true, Ordering::Relaxed);
            shared.wallpaper.stop();
            shared.web.stop();
            shared.scenes.stop();
            shared.widgets.stop();
        }
        _ => {}
    });
}
