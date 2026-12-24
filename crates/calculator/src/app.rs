use crate::{
    engine::{self, Format, Rates},
    programmer as bits, view,
};
use anyhow::Result;
use glaze_app::{
    Handle, Model, Window,
    glaze_ui::{
        Event,
        el::{self, Clipboard, El},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Standard,
    Scientific,
    Programmer,
    Units,
    Currency,
    Dates,
    Sheet,
    Graph,
}
use Mode::*;

pub struct Record {
    pub input: String,
    pub value: String,
    pub mode: Mode,
    pub base: u32,
    pub width: u32,
}
pub enum Message {
    Rates(Result<Rates>),
    Sheet(Result<crate::sheet::Book>),
    Saved(Result<()>),
}
pub struct App {
    pub graph: crate::graph::Graph,
    pub book: crate::sheet::Book,
    pub window: Window,
    pub handle: Handle<Message>,
    pub format: Format,
    pub mode: Mode,
    pub input: String,
    pub history: Vec<Record>,
    pub memory: Option<String>,
    pub panel: bool,
    pub menu: Option<&'static str>,
    pub width: u32,
    pub base: u32,
    pub rates: Option<Rates>,
    pub loading: bool,
    pub offline: bool,
    pub committed: bool,
    pub warning: bool,
}

impl App {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        let mut app = Self {
            window: Window::default(),
            handle,
            graph: Default::default(),
            book: Default::default(),
            format: Format::default(),
            mode: Standard,
            input: String::new(),
            history: vec![],
            memory: None,
            panel: false,
            menu: None,
            width: 16,
            base: 10,
            rates: None,
            loading: false,
            offline: false,
            committed: false,
            warning: false,
        };
        if args.first().is_some_and(|a| a == "sheet") {
            if args.iter().any(|a| a == "--fixture") {
                app.book.id = 1;
                app.book.last = 1;
                app.book.lines = [
                    "# Home",
                    "rent = 1200",
                    "rent * 12",
                    "20% off 80",
                    "5 ft 11 in in cm",
                    "3 h 20 min + 45 min",
                    "2 weeks from today",
                    "",
                    "",
                ]
                .map(str::to_owned)
                .to_vec();
                app.recalculate();
            }
            app.switch(Sheet);
        } else if args.first().is_some_and(|a| a == "graph") {
            app.switch(Graph);
        } else {
            app.set(args.join(" "));
        }
        Ok(app)
    }
    /// Keeps the window above others, or no longer.
    pub fn pin(&mut self) {
        self.window.set_topmost(!self.window.is_topmost())
    }
    pub fn switch(&mut self, mode: Mode) {
        self.menu = None;
        self.panel = false;
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == Graph {
            self.window.focus("curve/0");
            return;
        }
        if mode == Sheet {
            if self.book.lines.is_empty() {
                self.open_sheet(0)
            }
            self.window.focus("line/0");
            return;
        }
        let now = glaze_app::when::local(std::time::SystemTime::now());
        let input = match mode {
            Dates => format!("{:04}-{:02}-{:02} + 30", now.wYear, now.wMonth, now.wDay),
            Currency => "1 USD in SAR".into(),
            Units => "1 km in mi".into(),
            Programmer => "0".into(),
            _ => String::new(),
        };
        self.set(input);
        self.committed = true;
    }
    pub fn rates(&mut self, refresh: bool) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.offline = false;
        self.handle.spawn("exchange-rates", move |h| {
            h.send(Message::Rates(Rates::load(refresh)))
        });
    }
    fn input(&mut self, s: String) {
        self.input = s;
        self.committed = false;
        self.warning = false;
        if self.rates.is_none()
            && !self.offline
            && engine::money(&self.format.normalize(&self.input)).is_some()
        {
            self.rates(false)
        }
    }
    pub fn set(&mut self, s: String) {
        self.input(s);
        self.window.focus("expression")
    }
    pub fn typed(&mut self, s: &str) {
        let submit = s.ends_with('=');
        let mut next = s.trim_end_matches('=').to_owned();
        if self.committed
            && !submit
            && let Some(extra) = s.strip_prefix(&self.input)
            && !extra.is_empty()
            && matches!(self.mode, Standard | Scientific | Programmer)
        {
            next = if extra.starts_with(['+', '-', '*', '/', '^', '%']) {
                format!("{}{extra}", self.result().unwrap_or_default())
            } else {
                extra.into()
            };
        }
        self.input(next);
        if submit {
            self.enter()
        }
    }
    pub fn integer(&self) -> Result<u64> {
        bits::evaluate(
            if self.input.is_empty() {
                "0"
            } else {
                &self.input
            },
            self.base,
            self.width,
        )
    }
    pub fn result(&self) -> Result<String> {
        match self.mode {
            Dates => engine::date(&self.input),
            Programmer => Ok(bits::digits(self.integer()?, self.base)),
            _ => Ok(
                engine::evaluate(&self.format.normalize(&self.input), self.rates.as_ref())?
                    .show(&self.format),
            ),
        }
    }
    pub fn enter(&mut self) {
        let Ok(value) = self.result() else {
            self.warning = true;
            return;
        };
        if !self.input.is_empty() {
            self.history.push(Record {
                mode: self.mode,
                input: self.input.clone(),
                value,
                base: self.base,
                width: self.width,
            });
            if self.history.len() > 200 {
                self.history.remove(0);
            }
            self.committed = true;
            self.window.focus("expression");
        }
    }
    pub fn recall(&mut self, i: usize) {
        let record = &self.history[i];
        self.mode = record.mode;
        self.base = record.base;
        self.width = record.width;
        self.panel = false;
        self.set(record.input.clone());
    }
    pub fn copy(&self) {
        if !self.window.is_headless()
            && let Ok(value) = self.result()
        {
            el::SystemClipboard.set(&value)
        }
    }
    pub fn convert(&mut self, from: bool, unit: &str) {
        let (n, a, b) = self.pair();
        let s = if from {
            let b = if self.mode == Units && !glaze_calc::compatible(unit).any(|u| u == b) {
                glaze_calc::compatible(unit)
                    .find(|u| *u != unit)
                    .unwrap_or(unit)
            } else {
                b
            };
            format!("{n} {unit} in {b}")
        } else {
            format!("{n} {a} in {unit}")
        };
        self.menu = None;
        self.set(s);
    }
    pub fn pair(&self) -> (&str, &str, &str) {
        if let Some((a, b)) = self.input.split_once(" in ")
            && let Some((n, a)) = a.split_once(' ')
        {
            return (n, a, b);
        }
        if self.mode == Units {
            ("1", "km", "mi")
        } else {
            ("1", "USD", "SAR")
        }
    }
    pub fn press(&mut self, k: &str) {
        if self.mode == Dates && k != "=" {
            let mut s = self.input.clone();
            match k {
                "C" => s.clear(),
                "⌫" => {
                    s.pop();
                }
                "+" => {
                    s.push_str(" + ");
                }
                "-" => {
                    s.push('-');
                }
                _ => {
                    if self.committed
                        && let Some((p, _)) = s.rsplit_once(' ')
                    {
                        s = format!("{p} ")
                    }
                    s.push_str(k);
                }
            }
            self.set(s);
            return;
        }
        if matches!(self.mode, Units | Currency) && k != "=" {
            let (n, a, b) = self.pair();
            let mut amount = n.to_owned();
            match k {
                "C" => amount = "0".into(),
                "⌫" => {
                    amount.pop();
                    if amount.is_empty() {
                        amount.push('0')
                    }
                }
                "±" => {
                    amount = amount
                        .strip_prefix('-')
                        .map_or_else(|| format!("-{amount}"), str::to_owned)
                }
                _ => {
                    if self.committed || amount == "0" {
                        amount.clear()
                    }
                    if k == self.format.decimal && amount.is_empty() {
                        amount.push('0')
                    }
                    amount.push_str(k)
                }
            }
            self.set(format!("{amount} {a} in {b}"));
            return;
        }
        let mut s = self.input.clone();
        match k {
            "=" => return self.enter(),
            "C" if self.mode != Programmer => s.clear(),
            "AC" => s.clear(),
            "⌫" => {
                s.pop();
            }
            "MC" => {
                self.memory = None;
                return;
            }
            "MR" => s = self.memory.clone().unwrap_or_default(),
            "MS" | "M+" | "M−" => {
                if let Ok(a) = engine::evaluate(&self.format.normalize(&s), self.rates.as_ref()) {
                    let old = self.memory.as_deref().unwrap_or("0");
                    let op = if k == "M+" { "+" } else { "-" };
                    if k == "MS" {
                        self.memory = Some(self.format.show(&a.number))
                    } else if let Ok(v) = engine::evaluate(
                        &format!("{}{}({})", self.format.normalize(old), op, a.number),
                        None,
                    ) {
                        self.memory = Some(v.show(&self.format))
                    }
                }
                return;
            }
            "±" => {
                s = if let Some(t) = s.strip_prefix('-') {
                    t.into()
                } else {
                    format!("-{s}")
                }
            }
            "x²" => s = format!("({s})^2"),
            "1/x" => s = format!("1/({s})"),
            "√" | "sin" | "cos" | "tan" | "log" | "ln" | "abs" => {
                let f = if k == "√" { "sqrt" } else { k };
                s = if s.is_empty() || s.ends_with(['+', '−', '×', '÷', '(']) {
                    format!("{s}{f}(")
                } else {
                    format!("{f}({s})")
                }
            }
            "NOT" => {
                s = bits::digits(
                    !self.integer().unwrap_or(0) & bits::mask(self.width),
                    self.base,
                )
            }
            _ => {
                let op = matches!(
                    k,
                    "+" | "−" | "×" | "÷" | "^" | "%" | "AND" | "OR" | "XOR" | "<<" | ">>"
                );
                if self.committed {
                    s = if op {
                        self.result().unwrap_or_default()
                    } else {
                        String::new()
                    }
                }
                if self.mode == Programmer {
                    if s == "0" && k.len() == 1 && k.as_bytes()[0].is_ascii_hexdigit() {
                        s.clear();
                    }
                    s.push_str(match k {
                        "−" => "-",
                        "×" => "*",
                        "÷" => "/",
                        _ => k,
                    })
                } else {
                    s.push_str(k)
                }
            }
        }
        self.set(s)
    }
}

impl Model for App {
    type Message = Message;
    fn attached(&mut self, hwnd: windows::Win32::Foundation::HWND) {
        // SAFETY: a static procedure on the app window, with no borrowed callback state.
        unsafe {
            let _ =
                windows::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(copy_answer), 0x4341, 0);
        }
    }
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, message: Self::Message) {
        match message {
            Message::Rates(result) => {
                self.loading = false;
                self.offline = result.is_err();
                if let Ok(rates) = result {
                    self.rates = Some(rates)
                }
                self.recalculate()
            }
            Message::Sheet(result) => {
                self.book.loading = false;
                match result {
                    Ok(book) => {
                        self.book = book;
                        self.recalculate();
                        self.save_sheet();
                        if self.mode == Sheet {
                            self.window.focus("line/0")
                        }
                    }
                    Err(_) => self.book.error = "Couldn’t open this sheet. Try again.".into(),
                }
            }
            Message::Saved(result) => {
                self.book.saving = false;
                if result.is_err() {
                    self.book.error = "Couldn’t save. Check free space.".into();
                    self.book.closing = false;
                    self.book.dirty = true
                } else {
                    self.book.error.clear();
                    if self.book.dirty {
                        self.save_sheet()
                    } else if self.book.closing {
                        self.window.close()
                    }
                }
            }
        }
    }
    fn may_close(&mut self) -> bool {
        if self.book.dirty && !self.book.saving {
            self.mode = Sheet;
            self.book.closing = true;
            return false;
        }
        self.book.closing = self.book.saving;
        !self.book.saving
    }
    fn shortcut(&mut self, event: &Event, mods: el::Modifiers) -> bool {
        if !matches!(self.mode, Sheet | Graph)
            && let Event::Key(67) = event
            && mods.ctrl
        {
            self.copy();
            return true;
        }
        false
    }
    fn view(&self) -> El<Self> {
        if !self.window.is_headless() {
            ANSWER.with_borrow_mut(|s| {
                *s = if matches!(self.mode, Sheet | Graph) {
                    None
                } else {
                    self.result().ok()
                }
            })
        }
        view::page(self)
    }
}

// stillkit's native text field consumes Ctrl+C before it reaches Model::shortcut.
thread_local! {static ANSWER:std::cell::RefCell<Option<String>>=const{std::cell::RefCell::new(None)};}
unsafe extern "system" fn copy_answer(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    w: windows::Win32::Foundation::WPARAM,
    l: windows::Win32::Foundation::LPARAM,
    _: usize,
    _: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::{
        Foundation::LRESULT,
        UI::{
            Shell::DefSubclassProc,
            WindowsAndMessaging::{WM_CHAR, WM_KEYDOWN},
        },
    };
    if ((msg == WM_KEYDOWN && w.0 == 67) || (msg == WM_CHAR && w.0 == 3))
        && ANSWER.with_borrow(Option::is_some)
        && glaze_app::glaze_ui::platform::windows::host::modifiers().ctrl
    {
        if msg == WM_KEYDOWN
            && let Some(answer) = ANSWER.with_borrow(Clone::clone)
        {
            el::SystemClipboard.set(&answer)
        }
        return LRESULT(0);
    }
    // SAFETY: the rest goes unchanged to the host.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}
