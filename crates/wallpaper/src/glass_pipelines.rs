//! The Liquid Glass pipelines, compiled once per device, away from the thread our windows live on.
//!
//! Windows' shader compiler takes 1-2.4 s for liquid-rust's glass shader (docs/performance.md,
//! 2026-12-23) and keeps nothing on disk, so every start pays it. On the engine's thread it held
//! back the first frame and every message the shell sent meanwhile. The wallpaper now shows at
//! once, and the glass that waited is drawn when the engine is woken.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use stillkit_glass::Renderer;

enum State {
    Idle,
    Compiling(Receiver<Renderer>),
    Ready(Box<Renderer>),
}

pub struct GlassPipelines {
    device: wgpu::Device,
    format: wgpu::TextureFormat,
    /// Tells whoever asked that they are compiled. Without it (tests, labs, Studio's `--preview`
    /// child) nobody can come back later: they are compiled where they are asked for.
    wake: Option<fn()>,
    state: RefCell<State>,
}

impl GlassPipelines {
    /// Nothing is compiled before someone asks: without glass on the desktop, nothing ever is.
    /// They draw into sRGB views of `format`.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, wake: Option<fn()>) -> Rc<Self> {
        Rc::new(Self {
            device: device.clone(),
            format: format.add_srgb_suffix(),
            wake,
            state: RefCell::new(State::Idle),
        })
    }

    /// Whether [`fork`](Self::fork) has one to give. The first call starts compiling.
    pub fn ready(&self) -> bool {
        let mut state = self.state.borrow_mut();
        if matches!(*state, State::Idle) {
            *state = match self.wake {
                Some(wake) => State::Compiling(self.compile(wake)),
                None => State::Ready(Box::new(Renderer::new(&self.device, self.format))),
            };
        }
        if let State::Compiling(done) = &*state
            && let Ok(renderer) = done.try_recv()
        {
            *state = State::Ready(Box::new(renderer));
        }
        matches!(*state, State::Ready(_))
    }

    /// A renderer of its own (buffers, blur pyramid) on the shared pipelines, which takes
    /// 0.02 ms, or `None` while they are being compiled.
    pub fn fork(&self) -> Option<Renderer> {
        self.ready();
        match &*self.state.borrow() {
            State::Ready(renderer) => Some(renderer.fork(&self.device)),
            _ => None,
        }
    }

    /// As [`fork`](Self::fork), waiting for the pipelines: for an answer that can't come later.
    pub fn fork_now(&self) -> Renderer {
        if !self.ready() {
            let mut state = self.state.borrow_mut();
            let State::Compiling(done) = &*state else {
                unreachable!("asked for above")
            };
            // The compiling thread is gone only if it panicked: try here, which then says why.
            let renderer = done
                .recv()
                .unwrap_or_else(|_| Renderer::new(&self.device, self.format));
            *state = State::Ready(Box::new(renderer));
        }
        self.fork().expect("compiled above")
    }

    fn compile(&self, wake: fn()) -> Receiver<Renderer> {
        let (sender, done) = channel();
        let (device, format) = (self.device.clone(), self.format);
        std::thread::spawn(move || {
            let started = Instant::now();
            let renderer = Renderer::new(&device, format);
            log::info!("glass pipelines compiled in {:.1?}", started.elapsed());
            // Refused when the device was replaced meanwhile: nobody wants these any more.
            if sender.send(renderer).is_ok() {
                wake();
            }
        });
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_first_ask_returns_at_once_and_the_pipelines_come_later() {
        let gpu = crate::gpu::Gpu::headless().expect("a DX12 GPU");
        let pipelines = GlassPipelines::new(&gpu.device, gpu.format, Some(|| ()));
        let asked = Instant::now();
        assert!(pipelines.fork().is_none(), "still compiling");
        assert!(asked.elapsed() < Duration::from_millis(100), "{:?}", asked.elapsed());
        assert_eq!(pipelines.fork_now().format(), gpu.format.add_srgb_suffix());
        assert!(pipelines.fork().is_some());
    }
}
