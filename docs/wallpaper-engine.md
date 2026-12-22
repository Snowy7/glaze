# Your Wallpaper Engine library

If you have [Wallpaper Engine](https://www.wallpaperengine.io) on Steam, its wallpapers are in Glaze too:
those you subscribed to in the Workshop, your own projects and the ones it came with. Studio lists
them under **Wallpapers → Wallpaper Engine**. Click one to use it, on one display or on all.

Wallpaper Engine doesn't have to run, and should not run at the same time: both draw behind the
desktop icons. Glaze changes nothing in its folders and shares none of it.

You can also drop a project's folder, its `project.json` or its `scene.pkg` on Studio.

## What works

| Kind | How Glaze shows it |
|---|---|
| Video | Played from where Steam keeps it, with Glaze's own hardware decoder |
| Web | Opened in WebView2 with Wallpaper Engine's web interface: the page gets its settings, the mouse and, if it says it wants it, the sound that is playing |
| Scene | Made into one shader when you first use it: picture layers and their order, blending, parallax with the pointer, sprite animations, particles, and the effects water waves, water ripple, water flow, shake, foliage sway, pulse, scroll, opacity, tint, iris, spin, transform and depth parallax |
| Preset | The wallpaper it is for, with its settings |
| Program | Not run: a program from the Workshop could do anything on your PC |

A scene's text, sound, scripts, puppet animation, 3D models, blur, bloom and effects made for one
wallpaper are left out. When you use a scene, Glaze says what is missing from it, and its page in
Studio keeps saying so. 3D scenes can't be shown.

## Settings

Select a wallpaper you have used to see its own settings: switches, sliders, lists, colors and text,
as its maker set them up. A web page gets the new value after it loads again. A scene is made
again, which takes a moment; only the settings that change something in it are listed. **Reset to
its maker's settings** goes back.

An agent reads them with `wallpaper_show` and changes them with `wallpaper_use`; see
[agent-control.md](agent-control.md).

## Where things are

Using a wallpaper makes a theme folder, `%APPDATA%\glaze\themes\workshop-<number>`:

- `theme.json`: an ordinary [web](web-and-app-wallpapers.md), video or shader wallpaper. A web page has
  `"wallpaper_engine": { "audio": …, "properties": { … } }`, the settings as `project.json` writes them.
- `workshop.json`: where it is from, what isn't shown and, for a scene, its settings.
- `scene-<n>\`: a scene's shader and pictures.

Videos and pages stay in Steam's folder. If you unsubscribe, Steam deletes them and they can't be
shown any more; scenes go on working, but their settings can't be changed. Delete a wallpaper from its
menu in Studio to remove the folder; that doesn't touch Wallpaper Engine.

## For developers

`crates/workshop` reads the packages (`package.rs`, `texture.rs`), and writes the shader
(`scene.rs`, `effects.rs`, `shaders.wgsl`). At most 15 pictures fit in a shader: neighboring layers that
don't move are joined first, and small ones are left out last. `VERSION` in `lib.rs` goes up when
scenes come out better, and those made before are made again when they are next used.

The layout of `.pkg` and `.tex` files follows [RePKG](https://github.com/notscuffed/repkg) (MIT). The
scene format has no public description, and the effects are Glaze's own, written to look like
Wallpaper Engine's; expect differences.

To look at one without the desktop:

```powershell
$env:GLAZE_WORKSHOP = '<item folder>;<folder for themes>'
scripts/cargo1.ps1 test -p glaze-workshop -- --ignored --nocapture
```
