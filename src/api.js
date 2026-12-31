// The page's only way to reach the app. Every call gives { value } or { error }.
const { invoke } = window.__TAURI__.core
const call = (name, args) => invoke(name, args).then(
  (value) => ({ value }),
  (e) => (e && e.error ? e : { error: String(e) })
)

window.api = {
  state: () => call('state'),
  chooseVideo: (screen) => call('choose_video', { screen }),
  reset: (screen) => call('reset', { screen }),
  setAutostart: (on) => call('set_autostart', { on }),
  addVideos: () => call('add_videos'),
  removeVideo: (file) => call('remove_video', { file }),
  useVideo: (file, screen) => call('use_video', { file, screen }),
  // `change` has `on`, or `x` and `y`. `keep` is false while a widget is being dragged.
  setWidget: (screen, kind, change, keep = true) => call('set_widget', { screen, kind, ...change, keep }),
  // `change` has one of `fit`, `sound`, `volume` and `speed`. `keep` is false while a slider is being moved.
  setOptions: (place, change, keep = true) => call('set_options', { place, ...change, keep }),
  setTurns: (place, minutes, random) => call('set_turns', { place, minutes, random }),
  // `change` has `at` ("08:30") or `program`, and `file` and `place`.
  addChange: (change) => call('add_change', change),
  removeChange: (number) => call('remove_change', { number }),
  programs: () => call('programs'),
  // `when` is "open" or "sound", `action` is "pause", "stop" or "mute".
  addRule: (program, when, action) => call('add_rule', { program, when, action }),
  removeRule: (number) => call('remove_rule', { number }),
  // The desktop's own icons.
  iconsState: () => call('icons_state'),
  iconsSize: (size) => call('icons_size', { size }),
  iconsHidden: (hidden) => call('icons_hidden', { hidden }),
  iconsSave: (name) => call('icons_save', { name }),
  iconsUse: (number) => call('icons_use', { number }),
  iconsForget: (number) => call('icons_forget', { number }),
  iconsBack: () => call('icons_back'),
  shortcutPicture: (shortcut) => call('shortcut_picture', { shortcut }),
  // Gives the bytes of a JPEG.
  picture: (file) => call('picture', { file }),
  onChanged: (fn) => window.__TAURI__.event.listen('changed', () => fn())
}
