// The Editor tab: a scene is made from pictures that lie over each other as layers. Each layer has
// its own waves and colors, and a brush paints where its waves move. Light, rain, snow and the like
// lie over the whole scene.
//
// The preview is drawn by the graphics card with the same programs as the desktop's drawing in
// `src-tauri/src/scene.rs`, written here in the browser's language. What changes there changes here.

const edCanvas = $('edCanvas')
// What lies over the whole scene, and a look with nothing in it.
const ED_WHOLE = ['light', 'rain', 'snow', 'depth', 'music', 'mouse']
const ED_PLAIN = { waves: 0, light: 0, rain: 0, snow: 0, depth: 0, music: 0, mouse: 0, brightness: 0, contrast: 0, color: 0, hue: 0 }
const ED_KINDS = { jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', bmp: 'image/bmp', webp: 'image/webp' }

const ed = {
  // The scene's folder, once it was saved.
  id: null,
  // The scene as it is written in its file: name, size, look, and the layers with the bottom one first.
  doc: null,
  // For each layer, what the graphics card holds: its picture, and what was painted on it.
  parts: [],
  // The number of the chosen layer, or -1 for the whole scene.
  chosen: 0,
  tool: 'move',
  // The scene after each change, to step back and forward.
  history: [],
  future: [],
  changed: false,
  busy: false,
  gl: null,
  // What the mouse is doing in the preview right now.
  drag: null,
  // Where the mouse is over the preview, from -1 to 1 each way, and that place gliding after it.
  pointer: null,
  feel: [0, 0],
  running: false,
  last: 0,
  startKey: ''
}

// ---- The programs for the graphics card ----

const ED_CORNERS = `#version 300 es
out vec2 at;
void main() {
  vec2 corner = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  at = corner;
  gl_Position = vec4(corner * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
}`

const ED_SHARED = `#version 300 es
precision highp float;
uniform sampler2D picture;
uniform sampler2D painted;
uniform vec4 from, place, effects, colors, clock, more, feel, show;
in vec2 at;
out vec4 result;

float chance(vec2 seed) {
  seed = fract(seed * vec2(123.34, 456.21));
  seed += dot(seed, seed + 45.32);
  return fract(seed.x * seed.y);
}

float cloud(vec2 seed) {
  vec2 whole = floor(seed);
  vec2 part = fract(seed);
  part = part * part * (3.0 - 2.0 * part);
  float above = mix(chance(whole), chance(whole + vec2(1.0, 0.0)), part.x);
  float below = mix(chance(whole + vec2(0.0, 1.0)), chance(whole + vec2(1.0, 1.0)), part.x);
  return mix(above, below, part.y);
}
`

// One layer, onto the sheet. While the brush is in use, what was painted shows in a color.
const ED_LAYER = `${ED_SHARED}
void main() {
  float seconds = clock.x;
  vec2 here = place.xy + at * place.zw;
  vec2 spot = at;
  float marked = texture(painted, at).r;
  if (effects.x > 0.0) {
    vec2 reach = effects.x * 0.011 / place.zw * marked;
    vec2 flow = here * 4.5;
    vec2 push = vec2(cloud(flow + vec2(0.0, seconds * 0.33)), cloud(flow * 1.3 + vec2(31.7, -seconds * 0.27))) - 0.5;
    push += 0.3 * vec2(sin(here.y * 19.0 + seconds * 1.3), cos(here.x * 15.0 + seconds * 1.05));
    spot = 0.5 + (spot - 0.5) * (1.0 - 2.0 * reach) + push * reach;
  }
  vec4 color = texture(picture, spot);
  if (colors.w != 0.0) {
    float turn = radians(colors.w);
    vec3 axis = vec3(0.57735);
    color.rgb = color.rgb * cos(turn) + cross(axis, color.rgb) * sin(turn) + axis * dot(axis, color.rgb) * (1.0 - cos(turn));
  }
  float grey = dot(color.rgb, vec3(0.299, 0.587, 0.114));
  color.rgb = mix(vec3(grey), color.rgb, 1.0 + colors.z);
  color.rgb = (color.rgb - 0.5 * color.a) * (1.0 + colors.y) + 0.5 * color.a;
  color.rgb = clamp(color.rgb * (1.0 + colors.x), vec3(0.0), vec3(color.a));
  color *= clock.z;
  result = mix(color, vec4(1.0, 0.45, 0.3, 1.0), marked * 0.42 * show.x);
}`

// The sheet onto the screen, with what lies over the whole scene.
const ED_PAINT = `${ED_SHARED}
void main() {
  float seconds = clock.x;
  vec2 here = place.xy + at * place.zw;
  vec2 per = from.zw / place.zw;
  vec2 start = from.xy - place.xy * per;
  vec2 mouse = feel.xy * more.z;
  float beat = feel.z * more.y;

  vec2 seen = here;
  if (more.x > 0.0) {
    vec2 middle = vec2(clock.y, 1.0) * 0.5;
    vec2 off = (here - middle) / middle;
    vec2 lean = more.x * 0.08 * (0.5 * vec2(sin(seconds * 0.31), cos(seconds * 0.23)) + mouse);
    float most = more.x * 0.08 * (1.0 + 2.0 * more.z);
    seen = middle + off / (1.0 + dot(off, lean)) * (1.0 - most) * middle;
  }
  vec2 spot = start + seen * per;
  vec2 room = more.z * 0.02 * per;
  spot = 0.5 + (spot - 0.5) * (1.0 - 2.0 * room) * (1.0 - 0.03 * beat);
  spot += mouse * 0.02 * per;
  // The sheet was drawn with its first row at the bottom.
  vec3 color = clamp(texture(picture, vec2(spot.x, 1.0 - spot.y)).rgb * (1.0 + 0.22 * beat), 0.0, 1.0);

  if (effects.y > 0.0) {
    vec2 away = here - vec2(clock.y * (0.2 + 0.1 * mouse.x), -0.32);
    float turn = atan(away.x, away.y);
    float beams = cloud(vec2(turn * 7.0 + seconds * 0.045, seconds * 0.09)) * 0.65 + cloud(vec2(turn * 19.0 - seconds * 0.06, 9.0 + seconds * 0.15)) * 0.35;
    beams = smoothstep(0.36, 0.84, beams);
    float near = clamp(1.0 - length(away) / 1.75, 0.0, 1.0);
    float glow = (beams * near * near + 0.22 * near * near * near) * (0.86 + 0.14 * sin(seconds * 0.55));
    vec3 shine = vec3(1.0, 0.92, 0.76) * clamp(glow * effects.y * 0.75 * (1.0 + 1.5 * beat), 0.0, 1.0);
    color = 1.0 - (1.0 - color) * (1.0 - shine);
  }

  if (effects.z > 0.0) {
    float wet = 0.0;
    for (int sheet = 0; sheet < 3; sheet++) {
      float size = 1.6 - 0.4 * float(sheet);
      vec2 aside = here + mouse * 0.035 * size;
      vec2 grid = vec2(aside.x + aside.y * 0.09, aside.y) * vec2(105.0, 4.0) / size;
      float column = floor(grid.x);
      float lane = chance(vec2(column, 3.0 + float(sheet)));
      grid.y -= seconds * 5.5 * (0.75 + 0.5 * lane) + 17.0 * fract(lane * 91.7);
      vec2 box = floor(grid);
      vec2 inside = fract(grid);
      float drop = chance(box + 37.0 * float(sheet));
      float there = step(drop, 0.08 + 0.42 * effects.z);
      float middle = 0.5 + 0.6 * (fract(drop * 61.3) - 0.5);
      float streak = 1.0 - smoothstep(0.02, 0.08, abs(inside.x - middle));
      float tail = smoothstep(0.58, 1.0, inside.y) * (1.0 - smoothstep(0.97, 1.0, inside.y));
      wet += streak * tail * there * (0.6 - 0.14 * float(sheet));
    }
    color = mix(color, vec3(0.80, 0.86, 0.93), clamp(wet, 0.0, 1.0) * (0.4 + 0.35 * effects.z));
  }

  if (effects.w > 0.0) {
    float white = 0.0;
    for (int sheet = 0; sheet < 4; sheet++) {
      float boxes = 13.0 + 9.0 * float(sheet);
      vec2 grid = here * boxes + mouse * 0.5;
      grid.y -= seconds * (1.5 + 0.3 * float(sheet));
      float row = floor(grid.y);
      grid.x += 0.37 * row + 0.22 * sin(seconds * 0.7 + row * 2.1 + float(sheet) * 1.3);
      vec2 box = floor(grid);
      vec2 inside = fract(grid);
      float pick = chance(box + 17.0 * float(sheet));
      vec2 middle = 0.5 + 0.56 * (vec2(fract(pick * 57.13), fract(pick * 113.71)) - 0.5);
      float radius = 0.06 + 0.10 * fract(pick * 271.9);
      float there = step(pick, 0.10 + 0.5 * effects.w);
      white += (1.0 - smoothstep(radius * 0.35, radius, length(inside - middle))) * there * (0.95 - 0.16 * float(sheet));
    }
    color = mix(color, vec3(1.0), clamp(white, 0.0, 1.0) * 0.92);
  }
  result = vec4(color, 1.0);
}`

function edTexture(gl) {
  const texture = gl.createTexture()
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  return texture
}

// Gets the graphics card ready, the first time a scene is opened. Nothing when it can't be used.
function edGl() {
  if (ed.gl) return ed.gl
  const gl = edCanvas.getContext('webgl2', { alpha: false, antialias: false })
  if (!gl) return null
  let fine = true
  const program = (paint) => {
    const made = gl.createProgram()
    for (const [kind, text] of [[gl.VERTEX_SHADER, ED_CORNERS], [gl.FRAGMENT_SHADER, paint]]) {
      const shader = gl.createShader(kind)
      gl.shaderSource(shader, text)
      gl.compileShader(shader)
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
        fine = false
        console.error(gl.getShaderInfoLog(shader))
      }
      gl.attachShader(made, shader)
    }
    gl.linkProgram(made)
    const at = {}
    for (const name of ['picture', 'painted', 'from', 'place', 'effects', 'colors', 'clock', 'more', 'feel', 'show']) at[name] = gl.getUniformLocation(made, name)
    return { made, at }
  }
  ed.layerer = program(ED_LAYER)
  ed.painter = program(ED_PAINT)
  if (!fine) return null
  gl.bindVertexArray(gl.createVertexArray())
  // One white point: "the waves move everywhere", for a layer that nothing was painted on.
  ed.white = edTexture(gl)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([255, 255, 255, 255]))
  ed.sheet = { texture: edTexture(gl), buffer: gl.createFramebuffer(), wide: 0, high: 0 }
  ed.gl = gl
  return gl
}

// ---- Pictures ----

// Reads a picture's file and puts it on the graphics card.
async function edPart(file) {
  const gl = edGl()
  if (!gl) throw new Error("The preview can't be drawn with this PC's graphics.")
  const { value, error } = await api.readPicture(file)
  if (!value) throw new Error(error ?? "The picture can't be read.")
  const kind = ED_KINDS[file.split('.').pop().toLowerCase()] ?? ''
  const blob = new Blob([value], { type: kind })
  const how = { premultiplyAlpha: 'premultiply' }
  let image = await createImageBitmap(blob, how)
  const size = [image.width, image.height]
  // A very large picture is made smaller for the preview. The desktop gets it as it is.
  const most = 2048
  if (Math.max(...size) > most) {
    const smaller = most / Math.max(...size)
    image.close()
    image = await createImageBitmap(blob, { ...how, resizeWidth: Math.round(size[0] * smaller), resizeHeight: Math.round(size[1] * smaller), resizeQuality: 'high' })
  }
  const texture = edTexture(gl)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image)
  image.close()
  return { texture, size, shape: size[1] / size[0], mask: null, maskTexture: edTexture(gl), stale: false, version: 0 }
}

// The sheet that is painted on for a layer: white where its waves move.
function edMask(part, white) {
  const long = 768
  const mask = document.createElement('canvas')
  mask.width = part.shape <= 1 ? long : Math.max(1, Math.round(long / part.shape))
  mask.height = part.shape <= 1 ? Math.max(1, Math.round(long * part.shape)) : long
  const pen = mask.getContext('2d')
  pen.fillStyle = white ? '#fff' : '#000'
  pen.fillRect(0, 0, mask.width, mask.height)
  return mask
}

const edLayer = (name, file) => ({ name, file, x: 0.5, y: 0.5, wide: 1, opacity: 1, hidden: false, waves: 0, brightness: 0, contrast: 0, color: 0, hue: 0, painted: null })
const edNameOf = (file) => file.split(/[\\/]/).pop().replace(/\.[^.]+$/, '')

// ---- Opening and closing ----

function edSay(text) {
  $('edSaid').textContent = text ?? ''
}

// A new scene from a picture.
async function edStartFrom(file) {
  if (ed.busy) return
  ed.busy = true
  say()
  try {
    const part = await edPart(file)
    const name = edNameOf(file)
    ed.id = null
    ed.doc = { name, size: part.size, look: { ...ED_PLAIN }, layers: [edLayer(name, file)] }
    ed.parts = [part]
    edBegin(0)
  } catch (e) {
    say(String(e.message ?? e))
  }
  ed.busy = false
}

// A scene that was saved before, to change it.
async function edOpenScene(file) {
  if (ed.busy) return
  ed.busy = true
  say()
  try {
    const { value, error } = await api.sceneOpen(file)
    if (!value) throw new Error(error)
    const parts = []
    for (const layer of value.made.layers) {
      const part = await edPart(layer.file)
      if (layer.painted) {
        const painted = await api.readPicture(layer.painted)
        if (painted.value) {
          const image = await createImageBitmap(new Blob([painted.value], { type: 'image/png' }))
          part.mask = edMask(part, false)
          part.mask.getContext('2d').drawImage(image, 0, 0, part.mask.width, part.mask.height)
          part.stale = true
          image.close()
        }
      }
      parts.push(part)
    }
    ed.id = value.id
    ed.doc = { ...value.made, look: { ...ED_PLAIN, ...value.made.look } }
    ed.parts = parts
    edBegin(ed.doc.layers.length - 1)
  } catch (e) {
    say(String(e.message ?? e))
  }
  ed.busy = false
}

function edBegin(chosen) {
  ed.chosen = chosen
  ed.tool = 'move'
  ed.history = []
  ed.future = []
  ed.drag = null
  $('edStart').hidden = true
  $('edWork').hidden = false
  $('edName').value = ed.doc.name
  edSay()
  edFit()
  edCommit()
  ed.changed = false
  edRun()
}

// Back to the choice of pictures and scenes. Asks first when something was not saved.
function edClose() {
  if (!ed.doc) return true
  if (ed.changed && !confirm('Close this scene without saving its last changes?')) return false
  const gl = ed.gl
  for (const part of new Set([...ed.history, ...ed.future].flatMap((then) => then.parts))) {
    gl.deleteTexture(part.texture)
    gl.deleteTexture(part.maskTexture)
  }
  ed.doc = null
  ed.parts = []
  ed.history = []
  ed.future = []
  ed.id = null
  ed.startKey = ''
  $('edWork').hidden = true
  $('edStart').hidden = false
  editorUpdate()
  return true
}

// Opens a scene from another tab, as from "Edit this scene".
async function editorOpen(file) {
  showTab('editor')
  if (edClose()) await edOpenScene(file)
}

// ---- Steps back and forward ----

function edSnap() {
  const before = ed.history.at(-1)
  return {
    doc: JSON.stringify(ed.doc),
    parts: ed.parts.slice(),
    // What was painted is copied only when it changed since the step before.
    masks: ed.parts.map((part) => {
      const same = before?.parts.indexOf(part) ?? -1
      if (same >= 0 && before.masks[same].version === part.version) return before.masks[same]
      return { version: part.version, copy: edCopy(part.mask) }
    }),
    chosen: ed.chosen
  }
}

function edCopy(canvas) {
  if (!canvas) return null
  const copy = document.createElement('canvas')
  copy.width = canvas.width
  copy.height = canvas.height
  copy.getContext('2d').drawImage(canvas, 0, 0)
  return copy
}

// Called after every finished change.
function edCommit() {
  ed.history.push(edSnap())
  if (ed.history.length > 25) ed.history.shift()
  ed.future = []
  ed.changed = true
  edShow()
}

function edBackTo(then) {
  // A slider that was just used would keep its place: it is let go of first.
  if (document.activeElement?.matches?.('#edSide input')) document.activeElement.blur()
  ed.doc = JSON.parse(then.doc)
  ed.parts = then.parts.slice()
  ed.parts.forEach((part, at) => {
    part.mask = edCopy(then.masks[at].copy)
    part.version = then.masks[at].version
    part.stale = true
  })
  ed.chosen = Math.min(then.chosen, ed.doc.layers.length - 1)
  ed.changed = true
  $('edName').value = ed.doc.name
  edShow()
}

function edUndo() {
  if (ed.history.length < 2 || ed.drag) return
  ed.future.push(ed.history.pop())
  edBackTo(ed.history.at(-1))
}

function edRedo() {
  if (!ed.future.length || ed.drag) return
  ed.history.push(ed.future.pop())
  edBackTo(ed.history.at(-1))
}

// ---- Drawing ----

// Where a layer lies in the scene, with the scene's width and height as 1.
function edRect(at) {
  const layer = ed.doc.layers[at]
  const wide = layer.wide
  const high = layer.wide * ed.parts[at].shape * ed.doc.size[0] / ed.doc.size[1]
  return { left: layer.x - wide / 2, top: layer.y - high / 2, wide, high }
}

// Gives the preview its place: as large as fits beside the layers and above the window's lower edge.
function edFit() {
  if (!ed.doc) return
  const shape = ed.doc.size[0] / ed.doc.size[1]
  const view = $('edView')
  const room = view.clientWidth
  const tall = Math.max(180, innerHeight - view.getBoundingClientRect().top - 56)
  const wide = Math.max(120, Math.min(room, tall * shape))
  $('edFrame').style.width = `${wide}px`
  $('edFrame').style.height = `${wide / shape}px`
  const sharp = Math.min(devicePixelRatio, 1600 / wide)
  const [w, h] = [Math.round(wide * sharp), Math.round(wide / shape * sharp)]
  if (edCanvas.width !== w || edCanvas.height !== h) {
    edCanvas.width = w
    edCanvas.height = h
  }
  edMarks()
}

function edDraw(seconds, still) {
  const gl = ed.gl
  const [wide, high] = [edCanvas.width, edCanvas.height]
  const shape = ed.doc.size[0] / ed.doc.size[1]
  const set = (program, name, values) => gl.uniform4f(program.at[name], ...values)

  // The sheet is as large as the preview.
  if (ed.sheet.wide !== wide || ed.sheet.high !== high) {
    gl.bindTexture(gl.TEXTURE_2D, ed.sheet.texture)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, wide, high, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
    gl.bindFramebuffer(gl.FRAMEBUFFER, ed.sheet.buffer)
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, ed.sheet.texture, 0)
    ed.sheet.wide = wide
    ed.sheet.high = high
  }

  // The layers onto the sheet, each over the ones below it.
  gl.bindFramebuffer(gl.FRAMEBUFFER, ed.sheet.buffer)
  gl.viewport(0, 0, wide, high)
  gl.clearColor(0, 0, 0, 1)
  gl.clear(gl.COLOR_BUFFER_BIT)
  gl.enable(gl.BLEND)
  gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA)
  gl.useProgram(ed.layerer.made)
  gl.uniform1i(ed.layerer.at.picture, 0)
  gl.uniform1i(ed.layerer.at.painted, 1)
  const painting = ed.tool !== 'move' && !still
  ed.doc.layers.forEach((layer, at) => {
    if (layer.hidden || layer.opacity <= 0) return
    const part = ed.parts[at]
    const rect = edRect(at)
    const [left, top, w, h] = [rect.left * wide, rect.top * high, rect.wide * wide, rect.high * high]
    gl.viewport(left, high - top - h, w, h)
    set(ed.layerer, 'place', [left / high, top / high, w / high, h / high])
    set(ed.layerer, 'effects', [layer.waves, 0, 0, 0])
    set(ed.layerer, 'colors', [layer.brightness, layer.contrast, layer.color, layer.hue])
    set(ed.layerer, 'clock', [seconds, shape, layer.opacity, 0])
    set(ed.layerer, 'show', [painting && at === ed.chosen ? 1 : 0, 0, 0, 0])
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, part.mask ? part.maskTexture : ed.white)
    if (part.mask && part.stale) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, part.mask)
      part.stale = false
    }
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, part.texture)
    gl.drawArrays(gl.TRIANGLES, 0, 3)
  })

  // The sheet onto the screen, with what lies over the whole scene. While a layer is moved or painted
  // on, the scene holds still, so that the mouse is where it seems to be.
  const look = ed.doc.look
  const quiet = still || painting || ed.drag
  const aim = look.mouse > 0 && ed.pointer && !quiet ? ed.pointer : [0, 0]
  ed.feel = ed.feel.map((now, at) => now + (aim[at] - now) * 0.14)
  gl.bindFramebuffer(gl.FRAMEBUFFER, null)
  gl.viewport(0, 0, wide, high)
  gl.disable(gl.BLEND)
  gl.useProgram(ed.painter.made)
  gl.uniform1i(ed.painter.at.picture, 0)
  set(ed.painter, 'from', [0, 0, 1, 1])
  set(ed.painter, 'place', [0, 0, shape, 1])
  set(ed.painter, 'effects', [0, look.light, look.rain, look.snow])
  set(ed.painter, 'clock', [seconds, shape, 0, 0])
  set(ed.painter, 'more', quiet ? [0, 0, 0, 0] : [look.depth, 0, look.mouse, 0])
  set(ed.painter, 'feel', [ed.feel[0], ed.feel[1], 0, 0])
  gl.bindTexture(gl.TEXTURE_2D, ed.sheet.texture)
  gl.drawArrays(gl.TRIANGLES, 0, 3)
}

// About thirty drawings a second, and only while the Editor tab shows a scene.
function edLoop(time) {
  ed.running = Boolean(ed.doc) && !$('tab-editor').hidden
  if (!ed.running) return
  requestAnimationFrame(edLoop)
  if (time - ed.last < 30) return
  ed.last = time
  edDraw(time / 1000 % 3600)
}

function edRun() {
  if (ed.running || !ed.doc || $('tab-editor').hidden) return
  ed.running = true
  requestAnimationFrame(edLoop)
}

// ---- The window's parts ----

// The frame and the corners of the chosen layer, and the brush's ring.
function edMarks() {
  const layer = ed.doc?.layers[ed.chosen]
  const shown = Boolean(layer) && ed.tool === 'move'
  $('edOutline').hidden = !shown
  for (const corner of document.querySelectorAll('.edHandle')) corner.hidden = !shown
  if (shown) {
    const rect = edRect(ed.chosen)
    const box = $('edOutline').style
    box.left = `${rect.left * 100}%`
    box.top = `${rect.top * 100}%`
    box.width = `${rect.wide * 100}%`
    box.height = `${rect.high * 100}%`
    for (const corner of document.querySelectorAll('.edHandle')) {
      corner.style.left = `${(rect.left + (corner.dataset.corner.includes('r') ? rect.wide : 0)) * 100}%`
      corner.style.top = `${(rect.top + (corner.dataset.corner.includes('b') ? rect.high : 0)) * 100}%`
    }
  }
}

function edRing(e) {
  const ring = $('edRing')
  const box = edCanvas.getBoundingClientRect()
  const over = e && ed.tool !== 'move' && e.clientX >= box.left && e.clientX <= box.right && e.clientY >= box.top && e.clientY <= box.bottom
  ring.hidden = !over
  if (!over) return
  const across = Number($('edSize').value) / 100 * box.width
  ring.style.width = ring.style.height = `${across}px`
  ring.style.left = `${e.clientX - box.left}px`
  ring.style.top = `${e.clientY - box.top}px`
}

// Puts the list of layers, the sliders and the buttons in line with the scene.
function edShow() {
  if (!ed.doc) return
  const layers = ed.doc.layers
  const rows = layers.map((layer, at) => {
    const row = el('li', at === ed.chosen ? 'chosen' : '')
    const seen = el('input')
    seen.type = 'checkbox'
    seen.checked = !layer.hidden
    seen.title = 'Show this layer'
    seen.setAttribute('aria-label', `Show ${layer.name}`)
    seen.addEventListener('change', () => {
      layer.hidden = !seen.checked
      edCommit()
    })
    const name = el('button', 'name', layer.name)
    name.dir = 'auto'
    name.title = `${layer.name}: click to choose it, drag up or down to change the order`
    edReorder(name, at)
    const gone = el('button', 'gone', '×')
    gone.title = `Remove ${layer.name}`
    gone.setAttribute('aria-label', `Remove ${layer.name}`)
    gone.hidden = layers.length < 2
    gone.addEventListener('click', () => {
      layers.splice(at, 1)
      ed.parts.splice(at, 1)
      ed.chosen = Math.min(ed.chosen, layers.length - 1)
      edCommit()
    })
    row.append(seen, name, gone)
    return row
  }).reverse()
  const whole = el('li', ed.chosen === -1 ? 'chosen whole' : 'whole')
  const wholeName = el('button', 'name', 'Whole scene')
  wholeName.title = 'Light, rain, snow and the like, over all layers'
  wholeName.addEventListener('click', () => {
    ed.chosen = -1
    edShow()
  })
  whole.append(wholeName)
  $('edLayers').replaceChildren(...rows, whole)

  const layer = layers[ed.chosen]
  $('edLayerBox').hidden = !layer
  $('edWholeBox').hidden = Boolean(layer)
  if (layer) {
    $('edLayerTitle').textContent = layer.name
    for (const slider of document.querySelectorAll('[data-ed]')) {
      if (document.activeElement === slider) continue
      const name = slider.dataset.ed
      slider.value = Math.round(name === 'opacity' ? (1 - layer.opacity) * 100 : name === 'hue' ? layer.hue : layer[name] * 100)
    }
    const painted = Boolean(ed.parts[ed.chosen].mask)
    $('edPainted').textContent = painted ? 'The waves move only where you painted.' : 'The waves move everywhere. Paint with the brush to keep them to one part.'
    $('edUnpaint').hidden = !painted
  } else {
    for (const slider of document.querySelectorAll('[data-whole]')) {
      if (document.activeElement !== slider) slider.value = Math.round(ed.doc.look[slider.dataset.whole] * 100)
    }
  }

  for (const [tool, id] of [['move', 'edMove'], ['brush', 'edBrush'], ['eraser', 'edEraser']]) $(id).setAttribute('aria-pressed', String(ed.tool === tool))
  $('edSize').disabled = ed.tool === 'move'
  $('edFrame').classList.toggle('painting', ed.tool !== 'move')
  $('edUndo').disabled = ed.history.length < 2
  $('edRedo').disabled = !ed.future.length
  $('edSave').disabled = ed.busy
  $('edTip').textContent = ed.tool === 'move'
    ? 'Drag a layer to move it, and a corner to change its size.'
    : layer ? `Paint on "${layer.name}" where its waves move. The painted part shows in a color.` : 'Choose a layer first: the brush paints where that layer\u2019s waves move.'
  edMarks()
}

// A layer's name is clicked to choose it, and dragged up or down to change the order.
function edReorder(handle, at) {
  handle.addEventListener('pointerdown', (down) => {
    if (down.button !== 0) return
    const rows = [...$('edLayers').children].slice(0, -1)
    let moved = false
    let over = -1
    const move = (e) => {
      if (!moved && Math.abs(e.clientY - down.clientY) < 6) return
      moved = true
      over = rows.findIndex((row) => {
        const box = row.getBoundingClientRect()
        return e.clientY >= box.top && e.clientY < box.bottom
      })
      rows.forEach((row, number) => row.classList.toggle('target', number === over && row !== handle.parentElement))
    }
    const up = () => {
      removeEventListener('pointermove', move)
      // The list shows the top layer first.
      const to = over < 0 ? at : rows.length - 1 - over
      if (moved && to !== at) {
        ed.doc.layers.splice(to, 0, ...ed.doc.layers.splice(at, 1))
        ed.parts.splice(to, 0, ...ed.parts.splice(at, 1))
        ed.chosen = to
        edCommit()
      } else {
        ed.chosen = at
        edShow()
      }
    }
    addEventListener('pointermove', move)
    addEventListener('pointerup', up, { once: true })
  })
}

// ---- The mouse in the preview ----

function edAt(e) {
  const box = edCanvas.getBoundingClientRect()
  return [(e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height]
}

// One stroke of the brush or the eraser, from where the mouse was to where it is.
function edPaint(u, v) {
  const part = ed.parts[ed.chosen]
  const rect = edRect(ed.chosen)
  const erase = ed.tool === 'eraser'
  // The first stroke of the brush starts from "nowhere", the first of the eraser from "everywhere".
  if (!part.mask) part.mask = edMask(part, erase)
  const pen = part.mask.getContext('2d')
  const [x, y] = [(u - rect.left) / rect.wide * part.mask.width, (v - rect.top) / rect.high * part.mask.height]
  const radius = Math.max(2, Number($('edSize').value) / 200 / rect.wide * part.mask.width)
  const last = ed.drag.last ?? [x, y]
  const steps = Math.max(1, Math.ceil(Math.hypot(x - last[0], y - last[1]) / (radius / 3)))
  const tone = erase ? '0,0,0' : '255,255,255'
  pen.globalCompositeOperation = erase ? 'source-over' : 'lighter'
  for (let step = 1; step <= steps; step++) {
    const [px, py] = [last[0] + (x - last[0]) * step / steps, last[1] + (y - last[1]) * step / steps]
    const soft = pen.createRadialGradient(px, py, radius * 0.45, px, py, radius)
    soft.addColorStop(0, `rgba(${tone},1)`)
    soft.addColorStop(1, `rgba(${tone},0)`)
    pen.fillStyle = soft
    pen.beginPath()
    pen.arc(px, py, radius, 0, 7)
    pen.fill()
  }
  ed.drag.last = [x, y]
  part.stale = true
  part.version++
}

edCanvas.addEventListener('pointerdown', (down) => {
  if (down.button !== 0 || !ed.doc || ed.busy) return
  const [u, v] = edAt(down)
  edSay()
  if (ed.tool === 'move') {
    // The topmost layer that lies under the mouse.
    let hit = -1
    for (let at = ed.doc.layers.length - 1; at >= 0 && hit < 0; at--) {
      const rect = edRect(at)
      if (!ed.doc.layers[at].hidden && u >= rect.left && u <= rect.left + rect.wide && v >= rect.top && v <= rect.top + rect.high) hit = at
    }
    if (hit < 0) return
    ed.chosen = hit
    ed.drag = { kind: 'move', dx: ed.doc.layers[hit].x - u, dy: ed.doc.layers[hit].y - v, moved: false }
    edShow()
  } else {
    if (ed.chosen < 0) return
    ed.drag = { kind: 'paint', last: null, moved: true }
    edPaint(u, v)
  }
  edCanvas.setPointerCapture(down.pointerId)
})

for (const corner of document.querySelectorAll('.edHandle')) {
  corner.addEventListener('pointerdown', (down) => {
    if (down.button !== 0 || !ed.doc?.layers[ed.chosen]) return
    ed.drag = { kind: 'size', moved: false }
    corner.setPointerCapture(down.pointerId)
    down.stopPropagation()
  })
}

addEventListener('pointermove', (e) => {
  if (!ed.doc || $('tab-editor').hidden) return
  const [u, v] = edAt(e)
  ed.pointer = u >= 0 && u <= 1 && v >= 0 && v <= 1 ? [u * 2 - 1, v * 2 - 1] : null
  edRing(e)
  const drag = ed.drag
  if (!drag) return
  const layer = ed.doc.layers[ed.chosen]
  if (drag.kind === 'move') {
    layer.x = Math.min(1.5, Math.max(-0.5, u + drag.dx))
    layer.y = Math.min(1.5, Math.max(-0.5, v + drag.dy))
    drag.moved = true
    edMarks()
  } else if (drag.kind === 'size') {
    // The layer keeps its middle and its shape, and its corner follows the mouse.
    const tall = ed.parts[ed.chosen].shape * ed.doc.size[0] / ed.doc.size[1]
    layer.wide = Math.min(4, Math.max(0.03, 2 * Math.abs(u - layer.x), 2 * Math.abs(v - layer.y) / tall))
    drag.moved = true
    edMarks()
  } else {
    edPaint(u, v)
  }
})

function edLetGo() {
  const drag = ed.drag
  ed.drag = null
  if (drag?.moved) edCommit()
}
addEventListener('pointerup', edLetGo)
addEventListener('pointercancel', edLetGo)

// ---- The bar and the sliders ----

for (const [tool, id] of [['move', 'edMove'], ['brush', 'edBrush'], ['eraser', 'edEraser']]) {
  $(id).addEventListener('click', () => {
    ed.tool = tool
    // The brush needs a layer to paint on.
    if (tool !== 'move' && ed.chosen < 0) ed.chosen = ed.doc.layers.length - 1
    edShow()
  })
}

for (const slider of document.querySelectorAll('[data-ed]')) {
  slider.setAttribute('aria-label', slider.previousElementSibling.textContent)
  const put = () => {
    const layer = ed.doc?.layers[ed.chosen]
    if (!layer) return
    const name = slider.dataset.ed
    const value = Number(slider.value)
    layer[name] = name === 'opacity' ? 1 - value / 100 : name === 'hue' ? value : value / 100
  }
  slider.addEventListener('input', put)
  slider.addEventListener('change', () => {
    put()
    edCommit()
  })
}

for (const slider of document.querySelectorAll('[data-whole]')) {
  slider.setAttribute('aria-label', slider.previousElementSibling.textContent)
  const put = () => {
    if (ed.doc) ed.doc.look[slider.dataset.whole] = Number(slider.value) / 100
  }
  slider.addEventListener('input', put)
  slider.addEventListener('change', () => {
    put()
    edCommit()
  })
}

$('edUnpaint').addEventListener('click', () => {
  const part = ed.parts[ed.chosen]
  if (!part?.mask) return
  part.mask = null
  part.version++
  edCommit()
})

$('edAdd').addEventListener('click', async () => {
  if (ed.busy || !ed.doc) return
  ed.busy = true
  const { value } = await api.pickPictures()
  try {
    for (const file of value ?? []) {
      const part = await edPart(file)
      // A new layer lies in the middle, at two fifths of the scene's width.
      ed.doc.layers.push({ ...edLayer(edNameOf(file), file), wide: 0.4 })
      ed.parts.push(part)
      ed.chosen = ed.doc.layers.length - 1
    }
    if (value?.length) {
      ed.tool = 'move'
      edCommit()
    }
  } catch (e) {
    say(String(e.message ?? e))
  }
  ed.busy = false
  edShow()
})

$('edUndo').addEventListener('click', edUndo)
$('edRedo').addEventListener('click', edRedo)
addEventListener('keydown', (e) => {
  if (!ed.doc || $('tab-editor').hidden || !e.ctrlKey || e.target.matches?.('input[type="text"]')) return
  const key = e.key.toLowerCase()
  if (key === 'z' && !e.shiftKey) edUndo()
  else if (key === 'y' || (key === 'z' && e.shiftKey)) edRedo()
  else return
  e.preventDefault()
})

$('edName').addEventListener('change', () => {
  ed.doc.name = $('edName').value.trim() || 'Scene'
  edCommit()
})

$('edNew').addEventListener('click', edClose)

$('edSave').addEventListener('click', async () => {
  if (ed.busy || !ed.doc) return
  ed.busy = true
  edShow()
  say()
  edSay('Saving\u2026')
  ed.doc.name = $('edName').value.trim() || 'Scene'
  const painted = {}
  ed.doc.layers.forEach((layer, at) => {
    const mask = ed.parts[at].mask
    if (mask) painted[at] = mask.toDataURL('image/png')
    else layer.painted = null
  })
  // The small picture for "Your wallpapers": the scene as it is, without the marks of the tools.
  edDraw(performance.now() / 1000 % 3600, true)
  const small = document.createElement('canvas')
  small.width = 320
  small.height = Math.max(1, Math.round(320 * ed.doc.size[1] / ed.doc.size[0]))
  small.getContext('2d').drawImage(edCanvas, 0, 0, small.width, small.height)
  const { value, error } = await api.sceneSave(ed.id, ed.doc, painted, small.toDataURL('image/jpeg', 0.85))
  if (value) {
    ed.id = value.id
    ed.changed = false
    // The pictures are in the scene's own folder now.
    const again = await api.sceneOpen(value.file)
    again.value?.made.layers.forEach((layer, at) => {
      if (!ed.doc.layers[at]) return
      ed.doc.layers[at].file = layer.file
      ed.doc.layers[at].painted = layer.painted
    })
    pictures.delete(value.file)
    await refresh()
    fetchPictures()
    edSay('Saved. The scene is in Your wallpapers.')
  } else {
    edSay()
    say(error)
  }
  ed.busy = false
  edShow()
})

// ---- The start: pictures and scenes to choose from ----

// Called whenever the app said how things are.
function editorUpdate() {
  if ($('tab-editor').hidden || ed.doc) return
  const from = (items) => items.filter((item) => !item.missing)
  const lists = [['edPictures', from(now.library.filter((item) => item.picture)), edStartFrom], ['edScenes', from(now.library.filter((item) => item.scene)), edOpenScene]]
  const key = JSON.stringify(lists.map(([, items]) => items.map(({ file, name }) => [file, name, pictures.get(file) ?? ''])))
  if (key === ed.startKey) return
  ed.startKey = key
  for (const [id, items, open] of lists) {
    $(id).replaceChildren(...items.map(({ file, name }) => {
      const picture = el('span', 'picture')
      const address = pictures.get(file)
      if (address) picture.style.backgroundImage = `url("${address}")`
      const tile = el('button', 'edTile')
      tile.title = name
      tile.dir = 'auto'
      tile.append(picture, el('span', 'title', name))
      tile.addEventListener('click', () => open(file))
      const item = el('li')
      item.append(tile)
      return item
    }))
  }
  $('edNoPictures').hidden = lists[0][1].length > 0
  $('edScenesHead').hidden = $('edScenes').hidden = lists[1][1].length === 0
}

$('edOther').addEventListener('click', async () => {
  const { value } = await api.pickPictures()
  if (value?.length) edStartFrom(value[0])
})

addEventListener('tab', () => {
  editorUpdate()
  edFit()
  edRun()
})
addEventListener('resize', edFit)
