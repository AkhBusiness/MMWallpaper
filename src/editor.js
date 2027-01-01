// The Editor tab: a scene is made from pictures that lie over each other as layers. Each layer has
// its own waves and colors, and a brush paints where its waves move. Light, rain, snow and the like
// lie over the whole scene.
//
// The preview is drawn by the graphics card with the same programs as the desktop's drawing in
// `src-tauri/src/scene.rs`, written here in the browser's language. What changes there changes here.

const edCanvas = $('edCanvas')
// What lies over the whole scene, and a look with nothing in it.
const ED_WHOLE = ['light', 'rain', 'snow', 'depth', 'mouse']
const ED_PLAIN = { waves: 0, light: 0, rain: 0, snow: 0, depth: 0, mouse: 0, brightness: 0, contrast: 0, color: 0, hue: 0 }
const ED_FILES = { jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', bmp: 'image/bmp', webp: 'image/webp' }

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
  // The scene's file once it was saved, where the mouse is for the rules, and whether "rules of your own" is open.
  file: null,
  ruleMouse: [0, 0],
  ownRules: false,
  exporting: null,
  last: 0,
  startKey: ''
}

// ---- The programs for the graphics card ----

// The desktop's own drawing programs, asked for once. The preview runs the very same text, changed
// word for word into the browser's language: the two are alike but for a few names.
const edSource = api.scenePrograms()

function edPrograms(text) {
  const body = text.replaceAll('[branch] ', '').replaceAll(' : SV_Target', '').replace(/(\w+)\.Sample\(smooth, /g, 'look($1, ')
  const start = `#version 300 es
precision highp float;
#define float2 vec2
#define float3 vec3
#define float4 vec4
#define frac fract
#define lerp mix
#define atan2 atan
#define saturate(x) clamp(x, 0.0, 1.0)
uniform sampler2D picture;
uniform sampler2D painted;
uniform vec4 from, place, effects, colors, clock, more, feel, show, turn0, turn1, turn2, lens, sun, tone;
in vec2 at;
out vec4 result;
struct Corner { vec2 at; };
`
  return {
    // One layer, onto the sheet. While the brush is in use, what was painted shows in a color.
    layer: `${start}#define look(sheet, spot) texture(sheet, spot)
${body}
void main() {
  result = layer(Corner(at));
  result = mix(result, vec4(1.0, 0.45, 0.3, 1.0), texture(painted, at).r * 0.42 * show.x);
}`,
    // The sheet onto the screen, with what lies over the whole scene. The sheet was drawn with its first row at the bottom.
    paint: `${start}vec4 look(sampler2D sheet, vec2 spot) { return texture(sheet, vec2(spot.x, 1.0 - spot.y)); }
${body}
void main() {
  result = paint(Corner(at));
}`,
    // A point of a 3D model, onto the model's own sheet.
    solid: `${start}#define look(sheet, spot) texture(sheet, spot)
${body}
in vec3 faced;
in vec2 lies;
void main() {
  result = solid(faced, lies);
}`
  }
}

// Where the points of a 3D model go: the same few lines as `placed` and `model_corners` on the desktop.
// Here the model is drawn with its top in the first row, as pictures lie on the graphics card.
const ED_MODEL_CORNERS = `#version 300 es
layout(location = 0) in vec3 spot;
layout(location = 1) in vec3 facing;
layout(location = 2) in vec2 onPicture;
uniform vec4 turn0, turn1, turn2, lens;
out vec2 at;
out vec3 faced;
out vec2 lies;
vec3 turned(vec3 way) {
  return vec3(dot(turn0.xyz, way), dot(turn1.xyz, way), dot(turn2.xyz, way));
}
void main() {
  vec3 there = turned(spot) + vec3(turn0.w, turn1.w, turn2.w);
  float away = lens.z - there.z;
  at = vec2(0.0);
  faced = turned(facing);
  lies = onPicture;
  gl_Position = vec4(there.x * lens.x, -there.y * lens.y, -there.z * away, away);
}`

const ED_CORNERS = `#version 300 es
out vec2 at;
void main() {
  vec2 corner = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  at = corner;
  gl_Position = vec4(corner * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0);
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
async function edGl() {
  if (ed.gl) return ed.gl
  const { value: source } = await edSource
  const gl = source ? edCanvas.getContext('webgl2', { alpha: false, antialias: false }) : null
  if (!gl) return null
  const programs = edPrograms(source)
  let fine = true
  const program = (paint, corners = ED_CORNERS) => {
    const made = gl.createProgram()
    for (const [kind, text] of [[gl.VERTEX_SHADER, corners], [gl.FRAGMENT_SHADER, paint]]) {
      const shader = gl.createShader(kind)
      gl.shaderSource(shader, text)
      gl.compileShader(shader)
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
        fine = false
        ed.wrong = gl.getShaderInfoLog(shader)
        console.error(ed.wrong)
      }
      gl.attachShader(made, shader)
    }
    gl.linkProgram(made)
    const at = {}
    for (const name of ['picture', 'painted', 'from', 'place', 'effects', 'colors', 'clock', 'more', 'feel', 'show', 'turn0', 'turn1', 'turn2', 'lens', 'sun', 'tone']) at[name] = gl.getUniformLocation(made, name)
    return { made, at }
  }
  ed.layerer = program(programs.layer)
  ed.painter = program(programs.paint)
  ed.solider = program(programs.solid, ED_MODEL_CORNERS)
  if (!fine) return null
  // What flat things are drawn with: no points of their own. A 3D model brings its own.
  ed.plain = gl.createVertexArray()
  gl.bindVertexArray(ed.plain)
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
  const gl = await edGl()
  if (!gl) throw new Error("The preview can't be drawn with this PC's graphics.")
  const { value, error } = await api.readPicture(file)
  if (!value) throw new Error(error ?? "The picture can't be read.")
  const kind = ED_FILES[file.split('.').pop().toLowerCase()] ?? ''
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

// What the graphics card draws by itself, without a picture: the number its programs know it by, and its name.
const ED_KINDS = { sparks: [1, 'Sparks'], smoke: [2, 'Smoke'], aurora: [3, 'Aurora'], stars: [4, 'Stars'], dots: [5, 'Floating dots'] }
const ED_WHOLE_KINDS = ['aurora', 'stars', 'dots']

// A layer of such a kind. A background fills the scene, and particles get a box of their own below the middle.
function edKindLayer(kind) {
  const fills = ED_WHOLE_KINDS.includes(kind)
  return { ...edLayer(ED_KINDS[kind][1], ''), kind, ...(fills ? { shape: ed.doc.size[1] / ed.doc.size[0] } : { wide: 0.25, shape: 1.4, y: 0.6 }) }
}

// Such a layer needs nothing of its own on the graphics card.
const edKindPart = (layer) => ({ kind: true, texture: ed.white, size: null, shape: layer.shape, mask: null, maskTexture: ed.white, stale: false, version: 0 })

// ---- 3D models ----

// Reads a 3D model's file and puts it on the graphics card: its points, its triangles, and the
// pictures that lie on it. The app hands it over as one row of bytes: the length of a note, the
// note, then the points, the corners of the triangles, and the pictures.
async function edModelPart(file) {
  const gl = await edGl()
  if (!gl) throw new Error("The preview can't be drawn with this PC's graphics.")
  const { value, error } = await api.readModel(file)
  if (!value) throw new Error(error ?? "The model can't be read.")
  const bytes = value instanceof ArrayBuffer ? value : new Uint8Array(value).buffer
  const noteLength = new DataView(bytes).getUint32(0, true)
  const note = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes, 4, noteLength)))
  const start = 4 + noteLength
  const shape = gl.createVertexArray()
  gl.bindVertexArray(shape)
  const held = [gl.createBuffer(), gl.createBuffer()]
  gl.bindBuffer(gl.ARRAY_BUFFER, held[0])
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(bytes, start, note.points * 8), gl.STATIC_DRAW)
  // Each point: where it is, which way its surface faces, and where it lies on its picture.
  for (const [at, count, from] of [[0, 3, 0], [1, 3, 12], [2, 2, 24]]) {
    gl.enableVertexAttribArray(at)
    gl.vertexAttribPointer(at, count, gl.FLOAT, false, 32, from)
  }
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, held[1])
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint32Array(bytes, start + note.points * 32, note.corners), gl.STATIC_DRAW)
  gl.bindVertexArray(ed.plain)
  const pictures = []
  for (const picture of note.pictures) {
    // A picture that can't be read leaves its part in its plain color.
    let texture = null
    try {
      const blob = new Blob([new Uint8Array(bytes, start + picture.at, picture.length)], { type: picture.kind })
      // Unlike other pictures here, its colors are not multiplied by how solid they are: the model's
      // program does that, once it knows whether the see-through part counts.
      const how = { premultiplyAlpha: 'none' }
      let image = await createImageBitmap(blob, how)
      const most = 2048
      if (Math.max(image.width, image.height) > most) {
        const smaller = most / Math.max(image.width, image.height)
        const [wide, high] = [Math.round(image.width * smaller), Math.round(image.height * smaller)]
        image.close()
        image = await createImageBitmap(blob, { ...how, resizeWidth: wide, resizeHeight: high, resizeQuality: 'high' })
      }
      texture = edTexture(gl)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.REPEAT)
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.REPEAT)
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image)
      image.close()
    } catch {
      texture = null
    }
    pictures.push(texture)
  }
  const model = { shape, held, pictures, parts: note.parts, middle: note.middle, reach: note.reach }
  return { kind: true, model, texture: ed.white, size: null, shape: 1, mask: null, maskTexture: ed.white, stale: false, version: 0 }
}

function edModelGone(gl, model) {
  gl.deleteVertexArray(model.shape)
  for (const buffer of model.held) gl.deleteBuffer(buffer)
  for (const texture of model.pictures) if (texture) gl.deleteTexture(texture)
}

// A layer that is a 3D model: in the middle, turning slowly, seen a little from above.
const edModelLayer = (file) => ({ ...edLayer(edNameOf(file), file), kind: 'model', wide: 0.45, turns: 0.2, above: 0.2 })

// The numbers a model is drawn with: turned as its layer says at this moment, seen by a camera whose
// picture has this shape, and lit from the side its layer says. Worked out as `Solid::numbers` does
// it in `src-tauri/src/scene.rs`.
function edModelNumbers(layer, model, seconds, wide, high) {
  const around = layer.angle * Math.PI / 180 + seconds * layer.turns * 0.8
  const over = layer.above * 0.6
  const [sa, ca, so, co] = [Math.sin(around), Math.cos(around), Math.sin(over), Math.cos(over)]
  const rows = [[ca, 0, sa], [so * sa, co, -so * ca], [-co * sa, so, co * ca]]
  const small = 1 / model.reach
  const turn = rows.map((row) => [row[0] * small, row[1] * small, row[2] * small, -(row[0] * model.middle[0] + row[1] * model.middle[1] + row[2] * model.middle[2]) * small])
  const away = 3.2
  const sees = 0.88 * Math.sqrt(away * away - 1)
  const shape = wide / Math.max(1, high)
  const lens = shape >= 1 ? [sees / shape, sees, away, 0] : [sees, sees * shape, away, 0]
  const side = layer.light * 1.2
  const from = [Math.sin(side), 0.6, Math.cos(side)]
  const long = Math.hypot(...from)
  return { turn, lens, sun: [from[0] / long, from[1] / long, from[2] / long, 0.3] }
}

// Draws a model by itself onto its own sheet, which has four points for every point so that edges
// come out smooth, and evens those out. Gives the picture that came of it and the part of it that is
// the model, to be laid onto the scene like any picture. `wide` and `high` are the layer's box.
function edModelDraw(part, layer, seconds, wide, high) {
  const gl = ed.gl
  const [roomWide, roomHigh] = [edCanvas.width, edCanvas.height]
  if (!ed.smoothed) ed.smoothed = { many: gl.createFramebuffer(), colors: gl.createRenderbuffer(), depths: gl.createRenderbuffer(), evened: gl.createFramebuffer(), texture: edTexture(gl), wide: 0, high: 0 }
  const room = ed.smoothed
  if (room.wide !== roomWide || room.high !== roomHigh) {
    const four = Math.min(4, gl.getParameter(gl.MAX_SAMPLES))
    gl.bindFramebuffer(gl.FRAMEBUFFER, room.many)
    for (const [buffer, kind, to] of [[room.colors, gl.RGBA8, gl.COLOR_ATTACHMENT0], [room.depths, gl.DEPTH_COMPONENT24, gl.DEPTH_ATTACHMENT]]) {
      gl.bindRenderbuffer(gl.RENDERBUFFER, buffer)
      gl.renderbufferStorageMultisample(gl.RENDERBUFFER, four, kind, roomWide, roomHigh)
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, to, gl.RENDERBUFFER, buffer)
    }
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, room.texture)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, roomWide, roomHigh, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
    gl.bindFramebuffer(gl.FRAMEBUFFER, room.evened)
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, room.texture, 0)
    room.wide = roomWide
    room.high = roomHigh
  }
  // As large as its box, or as large as the sheet lets it be.
  const fits = Math.min(1, room.wide / wide, room.high / high)
  const [smallWide, smallHigh] = [Math.max(1, Math.round(wide * fits)), Math.max(1, Math.round(high * fits))]
  const { turn, lens, sun } = edModelNumbers(layer, part.model, seconds, wide, high)
  gl.bindFramebuffer(gl.FRAMEBUFFER, room.many)
  gl.viewport(0, 0, smallWide, smallHigh)
  gl.disable(gl.BLEND)
  gl.enable(gl.DEPTH_TEST)
  gl.clearColor(0, 0, 0, 0)
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT)
  gl.useProgram(ed.solider.made)
  gl.uniform1i(ed.solider.at.picture, 0)
  turn.forEach((row, at) => gl.uniform4f(ed.solider.at[`turn${at}`], ...row))
  gl.uniform4f(ed.solider.at.lens, ...lens)
  gl.uniform4f(ed.solider.at.sun, ...sun)
  gl.bindVertexArray(part.model.shape)
  gl.activeTexture(gl.TEXTURE0)
  for (const piece of part.model.parts) {
    // Glass and the like come last: drawn over the rest, and hiding nothing themselves.
    const through = piece.mode === 0
    if (through) gl.enable(gl.BLEND)
    else gl.disable(gl.BLEND)
    gl.depthMask(!through)
    gl.uniform4f(ed.solider.at.tone, ...piece.color)
    gl.uniform4f(ed.solider.at.effects, piece.mode, piece.cutoff, 0, 0)
    gl.bindTexture(gl.TEXTURE_2D, part.model.pictures[piece.picture] ?? ed.white)
    gl.drawElements(gl.TRIANGLES, piece.count, gl.UNSIGNED_INT, piece.first * 4)
  }
  gl.bindVertexArray(ed.plain)
  gl.depthMask(true)
  gl.disable(gl.DEPTH_TEST)
  gl.bindFramebuffer(gl.READ_FRAMEBUFFER, room.many)
  gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, room.evened)
  gl.blitFramebuffer(0, 0, room.wide, room.high, 0, 0, room.wide, room.high, gl.COLOR_BUFFER_BIT, gl.NEAREST)
  // Back to the scene's sheet, and to what flat layers are drawn with.
  gl.bindFramebuffer(gl.FRAMEBUFFER, ed.sheet.buffer)
  gl.enable(gl.BLEND)
  gl.useProgram(ed.layerer.made)
  return { texture: room.texture, from: [0, 0, smallWide / room.wide, smallHigh / room.high] }
}

const edLayer = (name, file) => ({ name, kind: '', amount: 0.5, shape: 1, move_x: '', move_y: '', grow: '', turns: 0, angle: 0, above: 0, light: 0, file, x: 0.5, y: 0.5, wide: 1, opacity: 1, hidden: false, waves: 0, brightness: 0, contrast: 0, color: 0, hue: 0, painted: null })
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
    ed.file = null
    ed.doc = { name, size: part.size, look: { ...ED_PLAIN }, layers: [edLayer(name, file)] }
    ed.parts = [part]
    edBegin(0)
  } catch (e) {
    say(String(e.message ?? e))
  }
  ed.busy = false
}

// A new scene from a ready-made background: aurora, stars or floating dots.
async function edStartReady(kind) {
  if (ed.busy) return
  say()
  if (!(await edGl())) return say("The preview can't be drawn with this PC's graphics.")
  ed.id = null
  ed.file = null
  ed.doc = { name: ED_KINDS[kind][1], size: [1920, 1080], look: { ...ED_PLAIN }, layers: [] }
  ed.doc.layers.push(edKindLayer(kind))
  ed.parts = [edKindPart(ed.doc.layers[0])]
  edBegin(0)
}

// A new scene from a 3D model: the model before a sky of stars.
async function edStartModel(file) {
  if (ed.busy) return
  ed.busy = true
  say()
  try {
    const part = await edModelPart(file)
    ed.id = null
    ed.file = null
    ed.doc = { name: edNameOf(file), size: [1920, 1080], look: { ...ED_PLAIN }, layers: [] }
    ed.doc.layers.push(edKindLayer('stars'), edModelLayer(file))
    ed.parts = [edKindPart(ed.doc.layers[0]), part]
    edBegin(1)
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
    if (!(await edGl())) throw new Error("The preview can't be drawn with this PC's graphics.")
    for (const layer of value.made.layers) {
      const part = layer.kind === 'model' ? await edModelPart(layer.file) : layer.kind ? edKindPart(layer) : await edPart(layer.file)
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
    ed.file = file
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
    if (part.model) edModelGone(gl, part.model)
    if (part.kind) continue
    gl.deleteTexture(part.texture)
    gl.deleteTexture(part.maskTexture)
  }
  ed.doc = null
  ed.parts = []
  ed.history = []
  ed.future = []
  ed.id = null
  ed.file = null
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

// Rules are small formulas that move a layer, such as "0.02 * sin(t)". They are read here as the app
// reads them in `src-tauri/src/rule.rs`: numbers, + - * /, brackets, sin cos abs min max, and the names
// t, mouse_x, mouse_y and pi. Gives what works the rule out, or nothing when it is not written right.
const ED_CALLS = { sin: [Math.sin, 1], cos: [Math.cos, 1], abs: [Math.abs, 1], min: [Math.min, 2], max: [Math.max, 2] }
const edRules = new Map()

function edRule(text) {
  if (!edRules.has(text)) edRules.set(text, edReadRule(text))
  return edRules.get(text)
}

function edReadRule(text) {
  if (!text.trim() || text.length > 200) return null
  let at = 0
  const next = () => {
    while (/\s/.test(text[at] ?? '')) at++
    return text[at]
  }
  const take = (sign) => next() === sign && Boolean(++at)
  const two = (one, signs) => () => {
    let part = one()
    for (;;) {
      const sign = signs.find(take)
      if (!sign) return part
      const [left, right] = [part, one()]
      part = { '+': (v) => left(v) + right(v), '-': (v) => left(v) - right(v), '*': (v) => left(v) * right(v), '/': (v) => left(v) / right(v) }[sign]
    }
  }
  const one = () => {
    if (take('-')) {
      const inner = one()
      return (v) => -inner(v)
    }
    if (take('(')) {
      const inner = sum()
      if (!take(')')) throw new Error()
      return inner
    }
    next()
    const digits = /^[\d.]+/.exec(text.slice(at))
    if (digits) {
      at += digits[0].length
      const number = Number(digits[0])
      if (Number.isNaN(number)) throw new Error()
      return () => number
    }
    const word = /^[A-Za-z0-9_]+/.exec(text.slice(at))?.[0]
    if (!word) throw new Error()
    at += word.length
    if (Object.hasOwn(ED_CALLS, word)) {
      const [call, takes] = ED_CALLS[word]
      if (!take('(')) throw new Error()
      const numbers = [sum()]
      while (take(',')) numbers.push(sum())
      if (!take(')') || numbers.length !== takes) throw new Error()
      return (v) => call(...numbers.map((number) => number(v)))
    }
    if (word === 'pi') return () => Math.PI
    if (['t', 'mouse_x', 'mouse_y'].includes(word)) return (v) => v[word]
    throw new Error()
  }
  const product = two(one, ['*', '/'])
  const sum = two(product, ['+', '-'])
  try {
    const rule = sum()
    if (next() !== undefined) return null
    return (v) => {
      const result = rule(v)
      return Number.isFinite(result) ? result : 0
    }
  } catch {
    return null
  }
}

// Where a layer lies in the scene, with the scene's width and height as 1. With `values`, its rules
// move it: that is where it is drawn. Without, it is where it rests, which is where its frame shows.
function edRect(at, values) {
  const layer = ed.doc.layers[at]
  const by = (rule) => (values ? edRule(rule)?.(values) ?? 0 : 0)
  const wide = layer.wide * Math.min(8, Math.max(0.05, 1 + by(layer.grow)))
  const high = wide * ed.parts[at].shape * ed.doc.size[0] / ed.doc.size[1]
  return { left: layer.x + by(layer.move_x) - wide / 2, top: layer.y + by(layer.move_y) - high / 2, wide, high }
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
  // The rules rest while a layer is moved or painted on, so that it is where its frame shows.
  ed.ruleMouse = ed.ruleMouse.map((now, at) => now + ((ed.pointer?.[at] ?? 0) - now) * 0.14)
  const values = still || painting || ed.drag ? null : { t: seconds, mouse_x: ed.ruleMouse[0], mouse_y: ed.ruleMouse[1] }
  ed.doc.layers.forEach((layer, at) => {
    if (layer.hidden || layer.opacity <= 0) return
    const part = ed.parts[at]
    const rect = edRect(at, values)
    const [left, top, w, h] = [rect.left * wide, rect.top * high, rect.wide * wide, rect.high * high]
    // A 3D model is drawn by itself first, and then laid on like a picture.
    const solid = part.model ? edModelDraw(part, layer, seconds, w, h) : null
    gl.viewport(left, high - top - h, w, h)
    set(ed.layerer, 'from', solid?.from ?? [0, 0, 1, 1])
    set(ed.layerer, 'place', [left / high, top / high, w / high, h / high])
    set(ed.layerer, 'effects', [layer.waves, ED_KINDS[layer.kind]?.[0] ?? 0, layer.amount, 0])
    set(ed.layerer, 'colors', [layer.brightness, layer.contrast, layer.color, layer.hue])
    set(ed.layerer, 'clock', [seconds, shape, layer.opacity, 0])
    set(ed.layerer, 'show', [painting && at === ed.chosen && !layer.kind ? 1 : 0, 0, 0, 0])
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, part.mask ? part.maskTexture : ed.white)
    if (part.mask && part.stale) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, part.mask)
      part.stale = false
    }
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, solid?.texture ?? part.texture)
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
      slider.value = Math.round(name === 'opacity' ? (1 - layer.opacity) * 100 : name === 'hue' || name === 'angle' ? layer[name] : layer[name] * 100)
    }
    // A picture has waves, and can be painted on. What is drawn by itself has an amount. A 3D model
    // has neither: it can be turned, and lit from a side.
    const painted = Boolean(ed.parts[ed.chosen].mask)
    const drawn = Boolean(layer.kind)
    const solid = layer.kind === 'model'
    $('edWavesLine').hidden = $('edPainted').hidden = drawn
    $('edAmountLine').hidden = !drawn || solid
    $('edModelBox').hidden = !solid
    $('edPainted').textContent = painted ? 'The waves move only where you painted.' : 'The waves move everywhere. Paint with the brush to keep them to one part.'
    $('edUnpaint').hidden = !painted || drawn
    // How it moves: one of the ready-made ways, or rules of your own.
    const moves = edMoveOf(layer)
    $('edMoves').value = moves === 'none' && ed.ownRules ? 'own' : moves
    $('edRules').hidden = moves === 'none' && !ed.ownRules
    for (const box of document.querySelectorAll('[data-rule]')) {
      if (document.activeElement !== box) box.value = layer[box.dataset.rule]
    }
    $('edRuleWrong').hidden = [layer.move_x, layer.move_y, layer.grow].every((rule) => !rule.trim() || edRule(rule))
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
  $('edSave').disabled = $('edExportGo').disabled = ed.busy
  $('edTip').textContent = ed.tool === 'move'
    ? 'Drag a layer to move it, and a corner to change its size.'
    : layer?.kind === 'model' ? `"${layer.name}" is a 3D model and can't be painted on. Choose a picture.`
      : layer?.kind ? `"${layer.name}" is drawn by itself and can't be painted on. Choose a picture.`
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
    if (ed.chosen < 0 || ed.doc.layers[ed.chosen].kind) return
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
    layer[name] = name === 'opacity' ? 1 - value / 100 : name === 'hue' || name === 'angle' ? value : value / 100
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

// Puts a 3D model on top, as a new layer. Gives whether it could be read.
async function edAddModel(file) {
  if (ed.busy || !ed.doc) return false
  ed.busy = true
  say()
  let fine = false
  try {
    const part = await edModelPart(file)
    ed.doc.layers.push(edModelLayer(file))
    ed.parts.push(part)
    ed.chosen = ed.doc.layers.length - 1
    ed.tool = 'move'
    edCommit()
    fine = true
  } catch (e) {
    say(String(e.message ?? e))
  }
  ed.busy = false
  edShow()
  return fine
}

$('edAddModel').addEventListener('click', async () => {
  if (ed.busy || !ed.doc) return
  const { value } = await api.pickModel()
  if (value) edAddModel(value)
})

// Something that moves by itself is added from a list: particles, or a whole background.
$('edAddKind').addEventListener('change', () => {
  const kind = $('edAddKind').value
  $('edAddKind').value = ''
  if (!ed.doc || !Object.hasOwn(ED_KINDS, kind)) return
  const layer = edKindLayer(kind)
  ed.doc.layers.push(layer)
  ed.parts.push(edKindPart(layer))
  ed.chosen = ed.doc.layers.length - 1
  ed.tool = 'move'
  edCommit()
})

// How a layer moves. Each ready-made way is three rules: to the right, down, and how much it grows.
const ED_MOVES = {
  none: ['', '', ''],
  sway: ['0.02 * sin(t)', '', ''],
  float: ['', '0.02 * sin(t * 0.8)', ''],
  circle: ['0.03 * cos(t * 0.6)', '0.03 * sin(t * 0.6)', ''],
  breathe: ['', '', '0.04 * sin(t)'],
  mouse: ['0.03 * mouse_x', '0.03 * mouse_y', '']
}
const edMoveOf = (layer) => Object.keys(ED_MOVES).find((name) => ED_MOVES[name].every((rule, at) => rule === [layer.move_x, layer.move_y, layer.grow][at])) ?? 'own'

$('edMoves').addEventListener('change', () => {
  const layer = ed.doc?.layers[ed.chosen]
  if (!layer) return
  const way = $('edMoves').value
  // "Rules of your own" only opens the three boxes. They keep what they have.
  ed.ownRules = way === 'own'
  if (way !== 'own') {
    [layer.move_x, layer.move_y, layer.grow] = ED_MOVES[way]
    return edCommit()
  }
  edShow()
})

for (const box of document.querySelectorAll('[data-rule]')) {
  box.addEventListener('change', () => {
    const layer = ed.doc?.layers[ed.chosen]
    if (!layer) return
    layer[box.dataset.rule] = box.value.trim()
    edCommit()
  })
}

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

// Saves the scene into "Your wallpapers". Gives its file, or nothing when it could not be saved.
async function edSaveNow() {
  if (ed.busy || !ed.doc) return null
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
    ed.file = value.file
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
  return value ? value.file : null
}
$('edSave').addEventListener('click', edSaveNow)

// "Save as video": a few seconds of the scene as it moves, as a video or as a GIF. The scene itself is
// saved first, because the file is made from what is saved.
const ED_LENGTHS = { video: [5, 10, 20, 30], gif: [5, 10, 15] }
function edLengths() {
  fill($('edExportSeconds'), ED_LENGTHS[$('edExportKind').value].map((seconds) => [seconds, `${seconds} seconds`]))
}
edLengths()
$('edExportKind').addEventListener('change', edLengths)
$('edExport').addEventListener('click', () => {
  $('edExportRow').hidden = !$('edExportRow').hidden
  $('edExport').setAttribute('aria-expanded', String(!$('edExportRow').hidden))
})

// `to` is only given by tests, which can't answer the window that asks where to save.
async function edExportNow(to = null) {
  if (ed.busy || !ed.doc) return null
  const file = ed.changed || !ed.file ? await edSaveNow() : ed.file
  if (!file) return null
  ed.busy = true
  edShow()
  ed.exporting = $('edExportKind').value === 'gif' ? 'Making the GIF' : 'Making the video'
  edSay(`${ed.exporting}\u2026`)
  const { value, error } = await api.sceneExport(file, $('edExportKind').value, Number($('edExportSeconds').value), to)
  ed.exporting = null
  ed.busy = false
  say(error)
  edSay(value ? `Saved as ${value}` : '')
  edShow()
  return value ?? null
}
$('edExportGo').addEventListener('click', () => edExportNow())
api.onExport((part) => {
  if (ed.exporting) edSay(`${ed.exporting}\u2026 ${part}%`)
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

for (const tile of document.querySelectorAll('[data-ready]')) tile.addEventListener('click', () => edStartReady(tile.dataset.ready))

$('edOther').addEventListener('click', async () => {
  const { value } = await api.pickPictures()
  if (value?.length) edStartFrom(value[0])
})

$('edOtherModel').addEventListener('click', async () => {
  const { value } = await api.pickModel()
  if (value) edStartModel(value)
})

addEventListener('tab', () => {
  editorUpdate()
  edFit()
  edRun()
})
addEventListener('resize', edFit)
