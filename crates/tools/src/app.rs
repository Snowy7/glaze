use glaze_app::{Handle, Model, Window, glaze_ui::{el::El, icons::Icon}, parts};

pub struct App {
    window: Window,
}
pub enum Message { Plug }

impl App {
    pub fn new(_args: &[String], _handle: Handle<()>) -> anyhow::Result<Self> {
        Ok(Self { window: Window::default() })
    }
}

impl Model for App {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, (): ()) {}
    fn view(&self) -> El<Self> {
        parts::page(&self.window, parts::TitleBar::new("System Tools"), parts::empty(Icon::Info, "Not here yet", "", None))
    }
}
