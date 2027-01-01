<img src="icon.svg" alt="MMWallpaper icon" width="96" height="96">

# MMWallpaper

Play a video as your desktop background, behind the icons, on Windows.

This is an early version. What comes next is in [ROADMAP.md](ROADMAP.md).

## What it does now

- You drag a video onto a screen, and it plays behind the desktop icons
- The window draws your screens as they stand on your desk. Each one can have its own video, and shows which one it has
- A video repeats. For each one you choose its size (fill the screen, show all of it, or stretch), its sound (off at first, with a volume) and its speed
- One video can lie over all screens together, as one big picture
- **Your wallpapers** keeps the videos you add, each with a small picture. You can also drop video files on the window
- A screen's video can **change by itself**: to the next of your wallpapers every few minutes (in order or random), at a time of day, or when a program opens
- **Web pages** as a background, from a file on your PC or a link. They react to the mouse while it is over the desktop. A page cannot open windows, download files, or use the camera, microphone or your location
- **Pictures that move**: a picture as a background, with waves, light, rain and snow, each as strong as you like. You can also change its brightness, contrast, color and hue. With no effect it stands still and costs nothing. A picture can also lean in space for a 3D look, and follow the mouse
- **Editor**: make a scene from your own pictures. Put pictures on top of each other as layers, move and resize them, and give each its own waves and colors. A brush paints where the waves move, so that only the water moves and not the sky. A saved scene is used like any other wallpaper. The editor also has sparks and smoke to put on top, ready-made backgrounds (aurora, stars, floating dots), ways for a layer to move by itself (sway, float, follow the mouse, or small formulas of your own), and **Save as video**, which saves a few seconds of the scene as an MP4 or a GIF. A scene can also hold **3D models** (GLB files, as Blender and the model sites save them): a model turns by itself or shows the side you choose, is seen from above or below, and is lit from the left or the right
- **Rules for programs**: while a program you choose is open, or while it plays sound, the videos pause, stop or go silent
- **Desktop icons**: change their size, hide them, save where they are and put them back there with one click, and give a shortcut another picture. **Put everything back** undoes all of it
- **Widgets** on top of the wallpaper, for each screen: a clock with the date, sound bars that move with what the PC plays, how busy the processor and the memory are, and the weather for a city you choose (weather data by Open-Meteo.com). You drag them to their place on a small picture of the screen. They also work on your normal background, without a video. The clock, the processor and memory, and the weather each have several designs to choose from: the clock as digits, with hands, on cards, or saying the day; processor and memory as bars, rings or a graph; the weather in words, with a picture of the sky, or in one line. Each widget can lie on a plate of glass that shows the wallpaper behind it blurred, and the clock's digits roll when the time changes
- **Themes**: one file that sets a wallpaper, the widgets, and the look of Windows: its color, dark or light, the icons of This PC and the Recycle Bin, the mouse pointers, and where the taskbar's buttons sit. You choose which parts to use. **Save my look as a theme** makes one from how things are now, a theme can be saved as a file and brought in on another PC, and **Put everything back** makes Windows look as it did before the first theme
- **Reset old background** takes the video away from a screen
- The videos go on when you close the window. The MMWallpaper icon near the clock opens the window again, and its menu has **Pause**, **Play** and **Quit**
- Your videos are remembered for the next time
- **Start MMWallpaper with Windows** is a switch in the window
- A video pauses by itself while a maximized window covers its screen. All videos pause while a game or another full-screen app is open, on a laptop that is not plugged in, and while the screen is off or the PC is locked

It plays what Windows itself can play: MP4, MOV, WMV, AVI, and often MKV and WebM.

## Installing

Windows may show **"Windows protected your PC"**. It does that for every app it doesn't know yet, and MMWallpaper has no paid certificate that tells Windows who made it. To go on:

1. Click **More info**.
2. Click **Run anyway**.

MMWallpaper needs Windows 10 or 11 (64-bit) and no administrator password.

## Please note

MMWallpaper is built with [Tauri](https://github.com/tauri-apps/tauri). Windows itself plays the videos and shows the web pages, and the graphics card draws the pictures, so no other programs are inside.
