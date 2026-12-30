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
  onChanged: (fn) => window.__TAURI__.event.listen('changed', () => fn())
}
