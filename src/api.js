// The page's only way to reach the app. Every call gives { value } or { error }.
const { invoke } = window.__TAURI__.core
const { listen } = window.__TAURI__.event
const call = (name, args) => invoke(name, args).then(
  (value) => ({ value }),
  (e) => (e && e.error ? e : { error: String(e) })
)

window.api = {
  state: () => call('state'),
  // A place is the id of a screen, or "*" for all screens together.
  reset: (screen) => call('reset', { screen }),
  setAutostart: (on) => call('set_autostart', { on }),
  addVideos: () => call('add_videos'),
  // A page on the web, by its link.
  addPage: (address) => call('add_page', { address }),
  removeVideo: (file) => call('remove_video', { file }),
  useVideo: (file, place) => call('use_video', { file, screen: place }),
  // Files that were dropped on the window. With a place, the first video plays there.
  dropVideos: (files, place) => call('drop_videos', { files, place }),
  // `change` has `on`, or `x` and `y`. `keep` is false while a widget is being dragged.
  setWidget: (screen, kind, change, keep = true) => call('set_widget', { screen, kind, ...change, keep }),
  // `change` has one of `fit`, `sound`, `volume` and `speed`. `keep` is false while a slider is being moved.
  setOptions: (place, change, keep = true) => call('set_options', { place, ...change, keep }),
  // The effects and colors of a picture. `change` has the ones to change, by name.
  setLook: (file, change, keep = true) => call('set_look', { file, change, keep }),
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
  // The editor: choose pictures, read one as it is, open a saved scene, and save one. `painted` has what was
  // painted on a layer, by the layer's number, and `picture` the small picture for the list, both as text.
  pickPictures: () => call('pick_pictures'),
  readPicture: (file) => call('read_picture', { file }),
  // A 3D model for a scene: choose one, and read it as the preview needs it.
  pickModel: () => call('pick_model'),
  readModel: (file) => call('read_model', { file }),
  sceneOpen: (file) => call('scene_open', { file }),
  sceneSave: (id, made, painted, picture) => call('scene_save', { id, made, painted, picture }),
  // The drawing programs, which the preview runs as the desktop does.
  scenePrograms: () => call('scene_programs'),
  // Saves a scene as it moves: `kind` is 'video' or 'gif'. It asks where to save it, and tells how far it is.
  sceneExport: (file, kind, seconds, to = null) => call('scene_export', { file, kind, seconds, to }),
  onExport: (fn) => listen('export', (e) => fn(e.payload)),
  // The weather widget: the places that have a name, and choosing one of them or the measure.
  weatherFind: (name) => call('weather_find', { name }),
  weatherSet: (change) => call('weather_set', { place: null, fahrenheit: null, ...change }),
  // Themes: the list with how Windows looks now, using one (`parts` says which of its parts), putting
  // Windows' look back, removing, bringing one in from a file, saving one as a file, and making one.
  themesState: () => call('themes_state'),
  themeUse: (id, parts) => call('theme_use', { id, parts }),
  themeBack: () => call('theme_back'),
  themeRemove: (id) => call('theme_remove', { id }),
  themeBring: (file = null) => call('theme_bring', { file }),
  themeExport: (id, to = null) => call('theme_export', { id, to }),
  themeSave: (asked) => call('theme_save', { asked }),
  pickIcon: () => call('pick_icon'),
  pickPointers: () => call('pick_pointers'),
  pointerFiles: (files) => call('pointer_files', { files }),
  onChanged: (fn) => listen('changed', () => fn()),
  // A picture of a web page was taken and can be fetched now.
  onPictured: (fn) => listen('pictured', () => fn()),
  // Files from Explorer that are held over the window, or let go there. `at` is where, in the page's own measure.
  onFilesOver: (fn) => {
    const at = ({ x, y }) => ({ x: x / devicePixelRatio, y: y / devicePixelRatio })
    listen('tauri://drag-over', (e) => fn('over', at(e.payload.position)))
    listen('tauri://drag-leave', () => fn('leave'))
    listen('tauri://drag-drop', (e) => fn('drop', at(e.payload.position), e.payload.paths))
  }
}
