// Runs before a page that was made for Wallpaper Engine: gives it that program's web interface
// (docs.wallpaperengine.io/en/web/overview.html) as far as Glaze has what is behind it. The
// engine puts the page's settings in for SETTINGS.
(() => {
  if (window !== window.top) return;
  const { properties, audio } = SETTINGS;

  // Settings: told once the page has loaded and has said who listens, in whichever order.
  let listener;
  let loaded = false;
  const tell = (name, values) => {
    try {
      listener?.[name]?.(values);
    } catch (error) {
      console.error(error);
    }
  };
  const greet = () => {
    if (!loaded || !listener) return;
    tell("applyGeneralProperties", { fps: 60, language: "en-us" });
    tell("applyUserProperties", properties);
  };
  Object.defineProperty(window, "wallpaperPropertyListener", {
    configurable: true,
    get: () => listener,
    set(value) {
      listener = value;
      setTimeout(greet);
    },
  });
  addEventListener("load", () => {
    loaded = true;
    greet();
  });

  // Sound: 64 levels for the left ear and 64 for the right, low notes first. Glaze listens to
  // both together, and only once a page has asked.
  const ears = [];
  window.wallpaperRegisterAudioListener = (callback) => {
    if (typeof callback !== "function") return;
    if (audio && ears.length === 0) window.chrome.webview.postMessage("audio");
    ears.push(callback);
  };
  window.chrome.webview.addEventListener("message", ({ data }) => {
    if (!Array.isArray(data)) return;
    const both = [...data, ...data];
    for (const callback of ears) callback(both);
  });

  // What is playing, by name: not told, but pages ask for it without looking first.
  for (const what of ["Status", "Properties", "Thumbnail", "Playback", "Timeline"]) {
    window[`wallpaperRegisterMedia${what}Listener`] = () => {};
  }
  window.wallpaperMediaIntegration = { PLAYBACK_STOPPED: 0, PLAYBACK_PLAYING: 1, PLAYBACK_PAUSED: 2 };
  window.wallpaperRequestRandomFileForProperty = () => {};
})();
