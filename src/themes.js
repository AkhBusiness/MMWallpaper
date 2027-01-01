// The Themes tab: a theme sets a wallpaper, the widgets, and the look of Windows. The themes are at
// the left, the chosen one with its parts beside them, and the buttons in a row at the top.

const th = {
  // What the app said last: the themes, how Windows looks now, and whether a theme has changed it.
  state: null,
  // The theme that shows beside the list, by its id.
  chosen: null,
  // The parts of each theme that were unticked, by the theme's id.
  left: new Map(),
  // For a new theme: the icon files and the pointer files that were chosen.
  icons: {},
  pointers: [],
  busy: false
}

// The parts a theme can set, each with what says so in the list.
const TH_PARTS = [
  ['wallpaper', (theme) => (theme.wallpaper ? 'Wallpaper' : null)],
  ['widgets', (theme) => (theme.widgets ? 'Widgets and their designs' : null)],
  ['color', (theme) => (theme.color ? 'Windows color' : null)],
  ['dark', (theme) => (theme.dark === true ? 'Dark' : theme.dark === false ? 'Light' : null)],
  ['icons', (theme) => (Object.keys(theme.icons).length ? `Icons: ${thIconNames(theme)}` : null)],
  ['pointers', (theme) => (Object.keys(theme.pointers).length ? `Mouse pointers (${Object.keys(theme.pointers).length} of 15)` : null)],
  ['taskbar', (theme) => (theme.taskbar ? `Taskbar buttons ${theme.taskbar === 'left' ? 'at the left' : 'in the middle'}` : null)]
]

function thIconNames(theme) {
  const names = []
  if (theme.icons.computer) names.push('This PC')
  if (theme.icons.bin_empty || theme.icons.bin_full) names.push('Recycle Bin')
  return names.join(', ')
}

const thTheme = () => th.state?.themes.find((theme) => theme.id === th.chosen)

function thSay(text) {
  $('thSaid').textContent = text ?? ''
}

async function themesRefresh() {
  const { value } = await api.themesState()
  if (!value) return
  th.state = value
  if (!thTheme()) th.chosen = value.themes[0]?.id ?? null
  thShow()
}

// The kind of background of a ready-made theme, for its small picture.
const thReadyKind = (theme) => (theme.wallpaper && typeof theme.wallpaper === 'object' ? theme.wallpaper.ready : null)

function thTile(theme) {
  const picture = el('span', 'picture')
  if (theme.picture) picture.style.backgroundImage = `url("${theme.picture}")`
  else if (thReadyKind(theme)) picture.classList.add(`ready-${thReadyKind(theme)}`)
  if (theme.color) {
    const color = el('span', 'color')
    color.style.background = theme.color
    picture.append(color)
  }
  const tile = el('button', 'edTile thTile')
  tile.title = theme.name
  tile.dir = 'auto'
  tile.setAttribute('aria-pressed', String(theme.id === th.chosen))
  tile.append(picture, el('span', 'title', theme.name))
  tile.addEventListener('click', () => {
    th.chosen = theme.id
    thSay()
    thShow()
  })
  const item = el('li')
  item.append(tile)
  return item
}

function thShow() {
  if (!th.state) return
  const own = th.state.themes.filter((theme) => !theme.ready)
  $('thList').replaceChildren(...own.map(thTile))
  $('thNone').hidden = own.length > 0
  $('thReady').replaceChildren(...th.state.themes.filter((theme) => theme.ready).map(thTile))
  $('thPretend').hidden = !th.state.pretend
  $('thBack').classList.toggle('waiting', th.state.changed)

  const theme = thTheme()
  $('thMain').hidden = !theme
  if (!theme) return
  $('thName').textContent = theme.name
  // A theme that comes with the app stays, and has no file of its own to hand on.
  $('thExport').hidden = $('thRemove').hidden = theme.ready
  for (const button of [$('thUse'), $('thExport'), $('thRemove'), $('thBring'), $('thBack')]) button.disabled = th.busy

  // A small picture of a desktop with the theme on it.
  const preview = $('thPreview')
  preview.className = thReadyKind(theme) && !theme.picture ? `ready-${thReadyKind(theme)}` : ''
  preview.style.backgroundImage = theme.picture ? `url("${theme.picture}")` : ''
  const dark = theme.dark ?? th.state.now.dark
  const bar = $('thPrBar')
  bar.style.background = theme.color && dark ? theme.color : dark ? '#1c1c22' : '#e8e8ee'
  bar.style.justifyContent = (theme.taskbar ?? th.state.now.taskbar) === 'left' ? 'flex-start' : 'center'
  bar.style.setProperty('--mark', theme.color && !dark ? theme.color : dark ? '#ffffff' : '#30303a')
  const clock = theme.widgets?.clock
  $('thPrClock').hidden = !clock?.on
  if (clock?.on) {
    $('thPrClock').style.left = `${clock.x * 100}%`
    $('thPrClock').style.top = `${clock.y * 100}%`
  }
  $('thPrIcons').hidden = !Object.keys(theme.icons).length
  $('thPrPointer').hidden = !Object.keys(theme.pointers).length

  const left = th.left.get(theme.id) ?? new Set()
  const parts = TH_PARTS.map(([part, words]) => [part, words(theme)]).filter(([, words]) => words)
  $('thParts').replaceChildren(...parts.map(([part, words]) => {
    const check = el('input')
    check.type = 'checkbox'
    check.dataset.part = part
    check.checked = !left.has(part)
    check.addEventListener('change', () => {
      const now = th.left.get(theme.id) ?? new Set()
      if (check.checked) now.delete(part)
      else now.add(part)
      th.left.set(theme.id, now)
    })
    const line = el('label', 'check')
    const text = el('span', '', words)
    if (part === 'color') {
      const color = el('span', 'swatch')
      color.style.background = theme.color
      text.append(' ', color)
    }
    line.append(check, text)
    return line
  }))
}

async function thUse() {
  const theme = thTheme()
  if (!theme || th.busy) return
  const parts = [...$('thParts').querySelectorAll('input:checked')].map((check) => check.dataset.part)
  if (!parts.length) return thSay('Tick at least one thing for the theme to set.')
  th.busy = true
  thShow()
  thSay('Setting up the theme\u2026')
  const { value, error } = await api.themeUse(theme.id, parts)
  th.busy = false
  say(error)
  thSay(error ? '' : [`"${theme.name}" is in use.`, ...(value ?? [])].join(' '))
  await refresh()
  fetchPictures()
  await themesRefresh()
}
$('thUse').addEventListener('click', thUse)

// `file` is only given by tests, which can't answer the window that asks for a file.
async function thBring(file = null) {
  if (th.busy) return null
  th.busy = true
  const { value, error } = await api.themeBring(file)
  th.busy = false
  say(error)
  if (value) {
    th.chosen = value
    thSay('The theme was brought in. Click "Use this theme" to use it.')
  }
  await themesRefresh()
  return value ?? null
}
$('thBring').addEventListener('click', () => thBring())

// `to` is only given by tests.
async function thExport(to = null) {
  const theme = thTheme()
  if (!theme || theme.ready || th.busy) return null
  th.busy = true
  thShow()
  const { value, error } = await api.themeExport(theme.id, to)
  th.busy = false
  say(error)
  thSay(value ? `Saved as ${value}` : '')
  thShow()
  return value ?? null
}
$('thExport').addEventListener('click', () => thExport())

$('thRemove').addEventListener('click', async () => {
  const theme = thTheme()
  if (!theme || theme.ready || th.busy) return
  if (!confirm(`Remove the theme "${theme.name}"? What it has set stays as it is.`)) return
  await api.themeRemove(theme.id)
  th.left.delete(theme.id)
  th.chosen = null
  thSay()
  await themesRefresh()
})

$('thBack').addEventListener('click', async () => {
  if (th.busy) return
  const { value } = await api.themeBack()
  thSay(value ? 'Windows looks as it did before the first theme. Your wallpaper and widgets stay as they are.' : 'There is nothing to put back: no theme has changed the look of Windows.')
  await themesRefresh()
})

// ---- A new theme, from how things are now ----

function thFormShow() {
  const open = !$('thForm').hidden
  $('thNew').setAttribute('aria-expanded', String(open))
  if (!open) return
  const screens = now.screens
  fill($('thFormScreen'), screens.map((screen) => [screen.id, `${label(screen)}${screen.main ? ' \u00b7 Main' : ''}`]))
  $('thFormScreen').hidden = screens.length < 2
  const chosen = Object.keys(th.icons)
  $('thIconsSaid').textContent = chosen.length ? `${chosen.length} chosen, the rest as Windows shows them now` : 'as Windows shows them now'
  const fit = th.pointers.filter((file) => file.pointer)
  const pointers = new Set(fit.map((file) => file.pointer)).size
  $('thPointersSaid').textContent = th.pointers.length
    ? `${pointers} of 15 pointers from ${th.pointers.length} files${fit.length < th.pointers.length ? `. Not taken, because the name says no pointer: ${th.pointers.filter((file) => !file.pointer).map((file) => file.name).join(', ')}` : ''}`
    : 'as Windows shows them now'
}

$('thNew').addEventListener('click', () => {
  $('thForm').hidden = !$('thForm').hidden
  if (!$('thForm').hidden && th.state) {
    // It starts as Windows is now.
    $('thFormColor').value = th.state.now.color ?? '#0078d4'
    $('thFormDark').value = th.state.now.dark ? 'dark' : 'light'
    $('thFormTaskbar').value = th.state.now.taskbar
    th.icons = {}
    th.pointers = []
  }
  thFormShow()
  // It starts with the main screen. The list of screens was filled just now.
  if (!$('thForm').hidden && mainScreen()) $('thFormScreen').value = mainScreen().id
})
$('thFormCancel').addEventListener('click', () => {
  $('thForm').hidden = true
  thFormShow()
})

for (const button of document.querySelectorAll('[data-icon]')) {
  button.addEventListener('click', async () => {
    const { value } = await api.pickIcon()
    if (!value) return
    th.icons[button.dataset.icon] = value
    $('thWantIcons').checked = true
    thFormShow()
  })
}

// `files` is only given by tests.
async function thPickPointers(files = null) {
  const { value } = files ? await api.pointerFiles(files) : await api.pickPointers()
  if (!value?.length) return
  th.pointers = value
  $('thWantPointers').checked = true
  thFormShow()
}
$('thPickPointers').addEventListener('click', () => thPickPointers())

// The small picture of a new theme: that of the screen's wallpaper, made small.
async function thSmallPicture(screen) {
  const address = screen?.video && pictures.get(screen.video.file)
  if (!address) return ''
  try {
    const image = new Image()
    image.src = address
    await image.decode()
    const small = document.createElement('canvas')
    small.width = 320
    small.height = Math.max(1, Math.round(320 * image.naturalHeight / Math.max(1, image.naturalWidth)))
    small.getContext('2d').drawImage(image, 0, 0, small.width, small.height)
    return small.toDataURL('image/jpeg', 0.85)
  } catch {
    return ''
  }
}

async function thSave() {
  if (th.busy) return null
  const screen = screenOf($('thFormScreen').value) ?? mainScreen()
  const want = (id) => $(id).checked
  const asked = {
    name: $('thFormName').value.trim() || 'My theme',
    screen: screen?.id ?? '',
    wallpaper: want('thWantWallpaper'),
    widgets: want('thWantWidgets'),
    color: want('thWantColor') ? $('thFormColor').value : null,
    dark: want('thWantDark') ? $('thFormDark').value === 'dark' : null,
    taskbar: want('thWantTaskbar') ? $('thFormTaskbar').value : null,
    icons: want('thWantIcons') ? { ...th.icons } : null,
    pointers: want('thWantPointers') ? th.pointers.filter((file) => file.pointer).map((file) => file.file) : null,
    picture: want('thWantWallpaper') ? await thSmallPicture(screen) : ''
  }
  th.busy = true
  thSay('Saving the theme\u2026')
  const { value, error } = await api.themeSave(asked)
  th.busy = false
  say(error)
  thSay()
  if (value) {
    th.chosen = value.id
    $('thForm').hidden = true
    $('thFormName').value = ''
    thFormShow()
    thSay(['The theme was saved.', ...value.notes].join(' '))
  }
  await themesRefresh()
  return value ?? null
}
$('thForm').addEventListener('submit', (e) => {
  e.preventDefault()
  thSave()
})

addEventListener('tab', (e) => {
  if (e.detail === 'themes') themesRefresh()
})
api.onChanged(() => {
  if (!$('tab-themes').hidden && !th.busy) themesRefresh()
})
