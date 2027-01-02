# MMWallpaper roadmap

The goal is everything Wallpaper Engine does. Rows marked *to decide* wait for the owner's answer.

Everything here is planned before 1.0.0. Fixes in between raise the last number (0.3.1, 0.3.2).

| Version | What | Status |
|---|---|---|
| 0.0.1 | Choose one video, it plays behind the desktop icons on the main screen, in a loop, without sound. Closing the app brings the old background back. | Done |
| 0.1.0 | Several screens: choose a video for each screen, see which video is on which screen, and "Reset old background" for a screen | Done |
| 0.2.0 | Icon near the clock with pause, play and quit. The videos are remembered. Switch: start with Windows. Pauses by itself: game or full-screen app, a maximized window, laptop on battery, screen off or locked. | Done |
| 0.3.0 | Your wallpapers: a list with small pictures, add and remove, one click to use one | Done |
| 0.4.0 | Widgets on top of the wallpaper: a clock with the date, and sound bars that move with what the PC plays. Each one can be switched on or off for a screen and dragged to its place. More widgets come in 0.16.0. | Done |
| 0.5.0 | How the video fills the screen: fill, fit, stretch, or one video stretched over all screens. Sound: on, off, volume. Playback speed. | Done |
| 0.6.0 | Videos that change by themselves: after some minutes, in order or random; at a time of day; when a program opens | Done |
| 0.7.0 | Rules for programs: while a chosen program is open or plays sound, pause, stop or mute the videos | Done |
| 0.8.0 | Desktop icons: their size, saved arrangements that can be put back, hide them, another picture for a shortcut. With a way to put everything back as it was. | Done |
| 0.9.0 | The window in order: five tabs (Wallpapers, Widgets, Changes and rules, Desktop icons, Settings), a picture of the screens, and dragging a video onto a screen. Drop video files on the window to add them. | Done |
| 0.10.0 | Web pages as a background, from a file or a link. They react to the mouse. | Done |
| 0.11.0 | Scenes, part 1: a picture that moves, with effects such as rain, snow, light and waves. Change its colors. | Done |
| 0.12.0 | Scenes, part 2: a picture follows the mouse, and leans in space for a 3D look. Following the music was taken out again in 0.15.1, as the owner asked. Scenes made of real 3D models come in 0.17.0. | Done |
| 0.13.0 | Editor, part 1: make a scene from a picture with layers and effects, paint where the waves move, and save it | Done |
| 0.14.0 | Editor, part 2: particles (sparks and smoke as layers; rain and snow lie over the whole scene), rules that move a layer (small formulas; their `beat` was taken out in 0.15.1), save a scene as a video or GIF. Ready-made moving backgrounds: aurora, stars and floating dots. | Done |
| 0.15.0 | Widgets, part 2: a glass plate behind each widget, see-through and blurred (over a web page only see-through), and clock digits that roll softly when the time changes | Done |
| 0.16.0 | Widgets, part 3: more widgets: processor and memory, and the weather for a typed city (from Open-Meteo, as the owner chose). Song name *(to decide: the owner took music out of the app in 0.15.1)* | Done |
| 0.17.0 | Scenes, part 3: real 3D models in a scene. A model is a GLB file and becomes a layer: it can turn by itself, show any side, be seen from above or below, and be lit from the left or the right. Its own colors, pictures, glass and cut-out parts are shown. Not read: a model's own movement, how shiny it is, and models packed with Draco or Meshopt. | Done |
| 0.18.0 | Widgets, part 4: several designs to choose from, for each screen. Clock: digits, hands, cards, day. Processor and memory: bars, rings, graph. Weather: words, picture of the sky, one line. Asked for by the owner, so themes moved down by one. | Done |
| 0.19.0 | Themes, on a tab of their own: one file (.mmtheme) that sets a wallpaper, the widgets with their designs, Windows' color (also for the Start menu and the taskbar), dark or light, the icons of This PC and the Recycle Bin, the mouse pointers, and whether the taskbar's buttons sit at the left or in the middle. Every part can be left out. "Save my look as a theme" makes one, "Bring in a theme" and "Save as a file" pass them on, and "Put everything back" restores Windows as it was before the first theme. Three ready-made themes come along, without icons or pointers of their own. Left out: the icon of all folders (Windows asks for administrator rights), and a web page from a file as a theme's wallpaper. | Built, waiting for the owner's test |
| 0.20.0 | Editor, part 3: a small AI finds a part of a picture. Click on the sea, a waterfall or a lamp and the whole part is marked; the brush can correct the mark. The AI works only when asked, not while the wallpaper plays, and is downloaded at its first use so the setup stays small. Two new effects for a marked part: water that flows in one direction (waterfall), and light that flashes. Asked for by the owner, so the later rows moved down by one. | Planned |
| 0.21.0 | Online library: browse, search, download, and share your own wallpapers, scenes and themes *(to decide: where it lives)* | Planned |
| 0.22.0 | Screensaver, and the Windows lock screen | Planned |
| 0.23.0 | Keyboard and mouse lights follow the wallpaper (Corsair, Razer) | Planned |
| 0.24.0 | Android app: send wallpapers to a phone *(to decide)* | Planned |
| 0.25.0 | Arabic and English, light and dark, settings, a notice about new versions | Planned |
| 0.26.0 | Speed and comfort: lowest processor and memory use, free the memory while stopped. Softer movement in the window: tabs, tiles and dragging glide instead of jumping. | Planned |
| 1.0.0 | First public release, once all of the above work | Planned |

## Left out

- Opening Wallpaper Engine's own wallpapers. Their file format and their library belong to them.
- Languages other than Arabic and English
- Mac and Linux
