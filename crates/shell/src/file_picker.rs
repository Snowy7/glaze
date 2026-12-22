use crate::inbox;
use glaze_desktop::{ConfigWatcher, file_dialogs, win_events::Subscription};

#[derive(Default)]
pub struct Picker {
    active: Option<Subscription>,
    _watch: Option<ConfigWatcher>,
}

impl Picker {
    pub fn new() -> Self {
        file_dialogs::recover();
        let watch = glaze_config::dir().ok().and_then(|dir| {
            glaze_desktop::watch_file(&dir.join("studio.json"), || {
                inbox::post(inbox::WM_CONFIG, 0)
            })
            .ok()
        });
        Self {
            active: None,
            _watch: watch,
        }
    }

    pub fn follow(&mut self, mut replace: glaze_config::Replace, game: bool) {
        let studio = glaze_config::dir()
            .ok()
            .and_then(|dir| std::fs::read(dir.join("studio.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        replace.read_studio(&studio);
        self.set(replace.file_dialogs && !game);
    }

    fn set(&mut self, on: bool) {
        if on != self.active.is_some() {
            self.active = on.then(file_dialogs::watch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "only under ondesk.exe with a private copy of Files"]
    fn on_hidden_desktop() {
        assert_eq!(
            std::env::var("GLAZE_PICKER_FIXTURE").as_deref(),
            Ok("ondesk")
        );
        let _events = glaze_desktop::win_events::WinEvents::install();
        let mut picker = Picker::new();
        let game = std::env::var_os("GLAZE_PICKER_GAME").is_some();
        picker.follow(glaze_config::Replace::default(), game);
        assert_eq!(picker.active.is_some(), !game);
        println!("watching");
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
