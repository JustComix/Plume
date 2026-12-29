# Plume

A lightweight taskbar, dock and Start menu for Windows 11, written in Rust.

## Download

Get `Plume-Setup.exe` from the [latest release](https://github.com/JustComix/Plume/releases/latest) and run it. Windows 11 may say that the publisher is unknown, because the file is not signed: pick More info > Run anyway.

## Updates

- When a new version is out, Plume asks whether you want it: Update now, Not now, or Skip this version. It never updates without asking.
- It looks shortly after it starts and once in a while after that. Settings > Behavior > Updates has the switch, and a button to look right now.
- Only the program is replaced. Settings, themes, pinned apps and widgets are separate files and stay as they are.
- The download is checked against the SHA-256 that GitHub lists for it. If the new version does not start, the old one comes back.
- Versions before 0.5.0 cannot update themselves. Run the new setup file once over the old version; your settings stay.

## Basics

- **Start:** run `Plume.exe`. Run it again, or right-click the bar, to open settings.
- **Quit:** right-click an empty part of the bar > Quit Plume. The Windows taskbar comes back.
- **If Plume is force-closed** the Windows taskbar stays hidden. Start Plume again or run `Restore Windows taskbar.cmd`.
- **Files:** `plume.ini` holds settings, `themes\*.txt` holds saved themes, `pins\` holds shortcut copies, `icons\` holds pictures you chose as icons. All sit beside the exe.

## Sharing

Run `Make setup.cmd` to build `Plume-Setup.exe`, a single file to give to someone else. It installs for their account under `%LOCALAPPDATA%\Programs\Plume`, adds Start menu entries, and can be removed in Windows Settings > Apps. It contains none of your settings.

## Start menu

- Settings > Start and menus has four ready layouts, and a setting for each part: the search box at the top, at the bottom or only while typing; the app list on the left, on the right, below or behind a button; pinned apps and widgets on or off.
- Right-click inside the Start menu to pin or unpin an app, or to add, restyle, move or remove a widget. Drag pinned apps to reorder them. Until you change them there, they are the same apps as on the bar.
- The feather opens Plume's settings, the gear opens Windows Settings.
- "Windows key opens the Plume menu" makes the key open this menu instead of the one of Windows.

## Plume Files

A fast file window to use instead of Windows File Explorer. It is off until you turn it on in Settings > Files. While it is on, folders and zip files you open from the bar, the Start menu, search and Plume's own menus open in it too. File Explorer stays on the PC, stays the Windows default for folders and works as before.

- **Turning it on** adds a folder button to the bar and lets Windows key + E open Plume Files. Both can be changed in the same place, along with columns, row height, text size, single or double click and colors. It follows the colors of your theme unless you pick your own.
- **Nothing runs until you open it.** It is a program of its own that ends when you close the window, after finishing copies that are still running.
- **Tabs and two folders side by side:** Ctrl + T opens a tab, middle-click opens a folder in a new one, and files can be dragged between tabs, sides and other programs.
- **Finding things:** start typing to jump to a name, Ctrl + F filters the folder, and the search can include the folders inside it.
- **File actions are done by Windows,** with its own progress, "Replace or Skip" and permission windows. Delete goes to the Recycle Bin. Ctrl + Z takes back moves, copies, renames and deletes, as long as the window is open.
- **More from Windows** in the right-click menu opens the menu of Windows with everything other programs have added.

Known limits:

- When you drag files from Plume Files into File Explorer and a name already exists there, File Explorer shows its "Replace or Skip" question, sometimes behind other windows. Nothing is copied until you answer it.
- Files that replaced others, or folders that joined others, are left out of undo. Plume Files says so when that happens.
- An undo that is blocked, because a file with the old name is in the way, stays first in line until that file is gone.
- Names ending in a dot or a space are shown, but Windows cannot handle them safely, so Plume Files leaves them alone.
- Zip files open like folders. Extract all makes a new folder next to the zip, Extract to asks for a place, and both can be undone. Nothing that is already there is ever replaced: a second copy gets a number.
- Inside a zip file nothing can be changed. A file opened there is a read-only copy that goes away after some days, and programs and scripts have to be extracted before they start. Copy works, dragging out does not. Zip files with a password cannot be extracted.
- Phones, cameras and the Recycle Bin open in File Explorer.

## Layout and fonts

- Settings > Layout has every item of the bar. Drag them between the sections, and add the same item more than once, up to 8 times, such as extra dividers or a second clock. Right-clicking an item on the bar also adds a divider after it or removes it.
- Settings > Icons > Indicator > "Move closer to the app" brings the glow, dot or line of open apps closer to their icons.
- 51 fonts are built in, next to the ones that come with Windows. The bar, the menus and each widget can use a different one.
- Type anywhere in the settings window to find a setting. Point at a changed setting and click its arrow to set it back.

## Full screen

The bar steps aside while a game, a video or a browser fills its screen, and comes back when you switch to another app, also when that app sits on top of the game. The Windows key brings the bar up over the game together with the Start menu, and both leave again when you close it. While an app that runs as administrator is in use, Windows does not pass the key on to Plume, so the Start menu of Windows opens instead.

## Widgets

Settings > Widgets adds audio visualizers, clocks, weather, calendars, a system monitor, now playing, timers and script launchers to the desktop. Settings > Layout puts a small visualizer, weather or now playing on the bar.

Widgets snap to a grid, the taskbar, the screen and each other while you drag them. Hold Shift to move freely. Right-click a widget and pick "Line up", or open it in Settings > Widgets, to align it exactly. A visualizer can match the taskbar's width and follows it as the bar grows or shrinks.

- Drag to move, right-click for options, Ctrl + scroll to resize.
- Visualizers pause during silence and when a window covers them.
- Weather data by [Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0, free for non-commercial use).

## Looks

Settings > Themes has looks (glass, macOS, Linux, Windows, materials, color schemes) that change only colors and materials on the bar, menus and widgets. Full themes below them also change shape, size and animations. Pick a material yourself under Bar > Color. A widget follows the bar while "Card looks like the taskbar" is on.

## Icons

Right-click a pinned app, the Plume Files button or the Start button and pick Edit icon. Choose one of:

- the other icons that come with the app
- a built-in symbol
- a picture from your PC (PNG, JPG, BMP, GIF, WebP, ICO and whatever else Windows can show), or an icon inside a program. Files can also be dropped on the window

Any of them can be made gray, tinted or one solid color, get a rounded or round background, and be resized. "Back to the original" undoes it all. The Start button can also be set under Settings > Icons, and the color of the Plume Files folder under Settings > Files > "Icon color".

Plume keeps its own small copy of a picture, so the file can be moved or deleted afterwards. Choices stay after restarts, Plume updates and app updates, and themes do not change them. If a stored picture is lost or damaged, the app's own icon comes back. Pictures up to 32 MB and 64 megapixels work. SVG drawings do not, and only the first frame of a moving picture is used.

## End task

Right-click an app on the bar and pick End task to stop it at once. Unsaved work is lost. It is not offered for File Explorer, which also runs the desktop.

### Script launcher

Gives each `.bat`, `.cmd` or `.exe` you add a button that starts and stops it, with its state and running time. Only one script per widget runs at a time. It shows "Starting" until the script's local server answers, and it also recognizes scripts you started by hand. Stopping ends the script and everything it started. Scripts keep running when Plume closes. Themes cannot add scripts.

## Pinned apps after updates

Updates sometimes move or rename an app's program. Plume pins Store apps by their lasting id and other apps through their Start menu shortcut, which installers keep up to date. If a pin still points nowhere, Plume looks for the app in its next version folder, the Start menu and its old folder. It checks every 30 seconds while running. An app that was uninstalled keeps its pin until you unpin it.

## Starting at sign-in

The switch is in Settings > Behavior. It uses a sign-in task named Plume in Task Scheduler, because Windows holds ordinary startup apps back until the desktop has settled.

## Tray icons

Icons live on the bar, in the pop-up behind the arrow, or nowhere. Drag them between the bar and the pop-up, or use Settings > Layout > Tray icons.

## Design

- No code is injected into Explorer or other apps. Themes are plain text option values.
- A script launcher asks the script's own port on this computer (127.0.0.1) whether it is ready. Nothing leaves the computer.
- The only internet requests, all over HTTPS, are:
  - Weather: a city search in settings, and a forecast every 30 minutes while weather is in use. Both go to Open-Meteo.com.
  - Updates: a question to GitHub for the latest version, and the download if you say yes. It sends nothing about you or your settings, and can be turned off.
- Visualizers analyse the PC's sound output in memory. Nothing is recorded, and the microphone is never opened.
- Drawing is done on the CPU. The process sleeps while nothing moves.
- Memory that is no longer needed goes back to Windows after menus close and while a full-screen app covers everything.
- Settings run as a separate process, so they use no memory once closed.
- Pictures are opened and checked in the icon editor, a process of its own. A damaged file cannot take the bar down.
- Window minimize effects use live DWM thumbnails, which the compositor scales on the GPU.

## Build

    cargo test
    cargo build --release

To publish a version: raise `version` in `Cargo.toml`, run `Make setup.cmd`, and make a GitHub release tagged `v` plus that version with `Plume-Setup.exe` attached. Plume finds it by itself.

`--features test-input` lets a script simulate hovering without moving the pointer.

| File | Role |
|---|---|
| `settings.rs` | The option table that drives defaults, the ini file, themes and the settings window |
| `app.rs` | The bar: apps, layout, input, drawing |
| `anim.rs` | Icon effects |
| `ghost.rs` | Window minimize and close effects |
| `menus.rs` | Menus, tooltips, previews |
| `start.rs` | The Start menu: layout, search, pinned apps, widgets |
| `widgets.rs` | Desktop widgets: drawing and windows |
| `audio.rs` | Sound capture and spectrum |
| `online.rs` | Weather and now playing |
| `tray.rs` | Tray icons |
| `run.rs` | Starts, stops and watches the scripts of launcher widgets |
| `pkg.rs` | Repairs pins after an app update moves the app |
| `setup.rs` | Installing, uninstalling and starting at sign-in |
| `update.rs` | Finds, asks about, downloads, checks and installs new versions |
| `fonts.rs` | The list of fonts and loading the built-in ones |
| `skin.rs` | Materials and the built-in looks |
| `glass.rs` | Blurred glass behind the bar and widgets |
| `stage.rs` | Draws the genie on the graphics card through DirectComposition |
| `wins.rs` | Window list, window styling, hiding and restoring the Windows taskbar |
| `ui.rs` | Settings window |
| `iconed.rs` | The icon editor window |
| `looks.rs` | Chosen icons: built-in symbols, coloring, stored pictures |
| `files.rs` | Plume Files: the window, tabs, input and drawing |
| `fmodel.rs` | Its lists, sorting, filtering and paths |
| `fshell.rs` | Its work with Windows: reading folders, file actions, undo, icons, clipboard, dragging |
| `zipdir.rs` | Reading zip files and safely extracting them |
| `canvas.rs`, `win.rs`, `com.rs` | Renderer, Win32 plumbing, COM calls |

## Fonts and symbols

The built-in fonts come from [Google Fonts](https://github.com/google/fonts), unchanged, under the SIL Open Font License 1.1 or the Apache License 2.0. Each font's license is beside it in `assets/fonts`, and Settings > Behavior > Licenses shows them all.

The built-in icon symbols come from [Phosphor Icons](https://github.com/phosphor-icons/core) under the MIT License, in `assets/symbols/LICENSE.txt`.

Zip files are unpacked with `flate2`, `miniz_oxide` and `deflate64` and the small libraries they need, under the MIT License (`adler2`, `cfg-if`, `crc32fast`, `simd-adler32` too). The texts are in `assets/zip/LICENSES.txt`.
