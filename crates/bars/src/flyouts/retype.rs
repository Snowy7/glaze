//! What was typed in the wrong keyboard language is typed again in the right one (docs/bars.md,
//! "Volume and language"): Win+Backspace after Win+Space, or alone. The keyboard hook
//! ([`super::winkey`]) remembers the last keys while the person has more than one language, never
//! in a full-screen program. They stay in memory, and are forgotten with every click, Enter,
//! shortcut, arrow and change of window.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::S_OK;
use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, NormalizationC, NormalizeString, SpellCheckerFactory};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, GetKeyboardLayoutList, HKL, ToUnicodeEx, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_LEFT,
    VK_MENU, VK_PACKET, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::{HSTRING, PWSTR};

use super::language;
use super::winkey::{Front, Held, is_letter};

/// Keys that are remembered: a sentence.
const MOST: usize = 120;
/// Nobody means what they wrote this long ago.
const FRESH: Duration = Duration::from_secs(60);

/// A key that typed something, and what decided what it typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Press {
    vk: u16,
    scan: u32,
    shift: bool,
    alt_gr: bool,
    capitals: bool,
    layout: usize,
}

#[derive(Debug)]
struct Typed {
    presses: Vec<Press>,
    /// How many of them were just typed again: once more takes the same ones back.
    changed: usize,
    window: isize,
    at: Option<Instant>,
}

static TYPED: Mutex<Typed> = Mutex::new(Typed { presses: Vec::new(), changed: 0, window: 0, at: None });
/// Keys of our own that are on their way and belong to what is typed again.
static EXPECTED: AtomicUsize = AtomicUsize::new(0);

fn typed() -> MutexGuard<'static, Typed> {
    TYPED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A key goes down in the program in front. On the hook's thread, which must not wait.
pub(super) fn on_key(vk: u16, scan: u32, held: Held, front: Front) {
    let Ok(mut typed) = TYPED.try_lock() else { return };
    if front.clicked || typed.window != front.window.0 as isize {
        typed.presses.clear();
        typed.window = front.window.0 as isize;
    }
    if front.modifier {
        return;
    }
    typed.changed = 0;
    // Ctrl and Alt together are AltGr, which types.
    if held.win || held.ctrl != held.alt {
        typed.presses.clear();
        return;
    }
    if vk == VK_BACK.0 {
        // It takes one letter: of two that one key made it leaves one, and an accent goes with its letter.
        let gone = typed.presses.pop().map(|press| characters(&press, press.layout).0.chars().count());
        let accent = typed.presses.last().is_some_and(|press| characters(press, press.layout).1);
        if gone != Some(1) || accent {
            typed.presses.clear();
        }
        return;
    }
    if vk != VK_SPACE.0 && !is_letter(vk) && !matches!(vk, 0x60..=0x6F) {
        typed.presses.clear();
        return;
    }
    // SAFETY: read-only queries.
    let (layout, capitals) = unsafe {
        (GetKeyboardLayout(GetWindowThreadProcessId(front.window, None)), GetKeyState(i32::from(VK_CAPITAL.0)) & 1 != 0)
    };
    if typed.presses.len() >= MOST {
        typed.presses.remove(0);
    }
    typed.presses.push(Press { vk, scan, shift: held.shift, alt_gr: held.ctrl, capitals, layout: layout.0 as usize });
    typed.at = Some(Instant::now());
}

/// A key Glaze pressed itself: a snippet or something said changed the text, unless it was us.
pub(super) fn on_our_key(vk: u16) {
    if ![VK_PACKET.0, VK_BACK.0, VK_LEFT.0, u16::from(b'V')].contains(&vk) {
        return;
    }
    let expected = EXPECTED.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok();
    if !expected && let Ok(mut typed) = TYPED.try_lock() {
        typed.presses.clear();
    }
}

/// Whether something was just typed in the program in front, in one of several languages.
pub fn ready() -> bool {
    let Ok(typed) = TYPED.try_lock() else { return false };
    // SAFETY: read-only queries.
    let (front, layouts) = unsafe { (GetForegroundWindow(), GetKeyboardLayoutList(None)) };
    let fresh = typed.at.is_some_and(|at| at.elapsed() < FRESH) && typed.window == front.0 as isize;
    layouts > 1 && fresh && typed.presses.iter().any(|press| press.vk != VK_SPACE.0)
}

/// The id of the layout the last word was typed in.
pub fn typed_in() -> Option<String> {
    typed().presses.last().map(|press| language::id_of(press.layout))
}

/// Types the last words again as the layout `id` would have had them. Waits for held keys: not on
/// a thread that draws.
pub fn again(id: &str) {
    let Ok(layout) = u32::from_str_radix(id, 16).map(|id| id as i32 as isize as usize) else { return };
    let (presses, back) = {
        let typed = typed();
        let Some(last) = typed.presses.last().map(|press| press.layout).filter(|old| *old != layout) else { return };
        let from = match typed.changed {
            0 => typed.presses.iter().rposition(|press| press.layout != last).map_or(0, |at| at + 1),
            changed => typed.presses.len().saturating_sub(changed),
        };
        (typed.presses[from..].to_vec(), typed.changed > 0)
    };
    let (Some(old), Some(last)) = (presses.first().map(|press| press.layout), presses.last()) else { return };
    // What an input method makes of the keys isn't known, nor can it be given any.
    if [old, layout].iter().any(|layout| is_input_method(*layout)) {
        return;
    }
    let words = words(&presses, &typed_as(&presses, old), &typed_as(&presses, layout));
    let words = &words[if back { 0 } else { first_wrong(&words, old, layout) }..];
    let (erase, text) = words.iter().fold((0, String::new()), |(erase, text), word| (erase + word.old.chars().count(), text + &word.new));
    if text.is_empty() {
        return;
    }
    EXPECTED.store(erase + text.encode_utf16().count(), Ordering::Relaxed);
    if glaze_desktop::typing::insert(&text, erase, 0) {
        // The same keys can go on to the next language, or back.
        let keys = words.iter().map(|word| word.keys).sum::<usize>();
        let mut typed = typed();
        if typed.presses.last() == Some(last) {
            let from = typed.presses.len().saturating_sub(keys);
            typed.presses[from..].iter_mut().for_each(|press| press.layout = layout);
            typed.changed = keys;
            typed.at = Some(Instant::now());
        }
    } else {
        EXPECTED.store(0, Ordering::Relaxed);
    }
}

/// A word with the spaces after it, as it was typed and as it would have been.
#[derive(Debug, Default, PartialEq)]
struct Word {
    old: String,
    new: String,
    keys: usize,
}

/// `old` and `new` are what each key added.
fn words(presses: &[Press], old: &[String], new: &[String]) -> Vec<Word> {
    let mut words = vec![Word::default()];
    let mut ended = false;
    for ((press, old), new) in presses.iter().zip(old).zip(new) {
        let space = press.vk == VK_SPACE.0;
        if ended && !space {
            words.push(Word::default());
        }
        ended = space;
        if let Some(word) = words.last_mut() {
            word.old += old;
            word.new += new;
            word.keys += 1;
        }
    }
    words
}

/// [`wrong`] with Windows' own dictionaries of both layouts' languages.
fn first_wrong(words: &[Word], old: usize, new: usize) -> usize {
    // SAFETY: balanced below when it succeeded; the checkers are gone by then.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let first = {
        let [was, will] = [old, new].map(checker);
        wrong(words, |word| was.as_ref().map(|c| is_right(c, word)), |word| will.as_ref().map(|c| is_right(c, word)))
    };
    if com {
        // SAFETY: see above.
        unsafe { CoUninitialize() };
    }
    first
}

/// The first of the `words` that is in the wrong language, as are all after it: the last one in
/// any case, and those before it up to one that is right as it is. `was` and `will` say whether a
/// word is right in the old and the new language, if that can be known.
fn wrong(words: &[Word], was: impl Fn(&str) -> Option<bool>, will: impl Fn(&str) -> Option<bool>) -> usize {
    let mut first = words.len().saturating_sub(1);
    for (at, word) in words.iter().enumerate().rev() {
        match (was(word.old.trim()), will(word.new.trim())) {
            (Some(false), Some(true) | None) | (None, Some(true) | None) => first = at,
            (Some(true), Some(false) | None) | (None, Some(false)) if at + 1 < words.len() => break,
            // A name, or a word both have: as those before it are.
            _ => {}
        }
    }
    first
}

/// Whether the keys spell what an input method then turns into words: Chinese, Japanese, Korean.
/// (`ImmIsIME` says yes to every layout.)
fn is_input_method(layout: usize) -> bool {
    layout as u32 >> 28 == 0xE || matches!(layout & 0x3FF, 0x04 | 0x11 | 0x12)
}

/// What each key adds to the text with `layout`. An accent's own key adds nothing: it waits for the
/// letter after it.
fn typed_as(presses: &[Press], layout: usize) -> Vec<String> {
    let mut accent = None;
    let mut add = |press| {
        let (text, waits) = characters(press, layout);
        match accent.take() {
            Some(accent) => accented(accent, &text),
            None if waits => {
                accent = text.chars().next();
                String::new()
            }
            None => text,
        }
    };
    presses.iter().map(&mut add).collect()
}

/// A letter with its accent, or both beside each other where there is no such letter.
fn accented(accent: char, text: &str) -> String {
    if text == " " {
        return accent.to_string();
    }
    let mark = match accent {
        '`' => '\u{300}',
        '´' | '\'' | '΄' => '\u{301}',
        '^' => '\u{302}',
        '~' => '\u{303}',
        '˘' => '\u{306}',
        '˙' => '\u{307}',
        '¨' | '"' => '\u{308}',
        '°' | '˚' => '\u{30A}',
        '˝' => '\u{30B}',
        'ˇ' => '\u{30C}',
        '¸' | ',' => '\u{327}',
        '˛' => '\u{328}',
        _ => return format!("{accent}{text}"),
    };
    let apart: Vec<u16> = format!("{text}{mark}").encode_utf16().collect();
    let mut one = [0_u16; 16];
    // SAFETY: a plain conversion into a buffer of the length passed.
    let length = unsafe { NormalizeString(NormalizationC, &apart, Some(&mut one)) }.clamp(0, 16) as usize;
    let one = String::from_utf16_lossy(&one[..length]);
    if one.chars().count() == 1 { one } else { format!("{accent}{text}") }
}

/// What the key types with `layout`, and whether that is an accent for the next letter.
fn characters(press: &Press, layout: usize) -> (String, bool) {
    let mut keys = [0_u8; 256];
    for (key, down) in [(VK_SHIFT, press.shift), (VK_CONTROL, press.alt_gr), (VK_MENU, press.alt_gr)] {
        keys[usize::from(key.0)] = if down { 0x80 } else { 0 };
    }
    keys[usize::from(VK_CAPITAL.0)] = u8::from(press.capitals);
    let mut typed = [0_u16; 8];
    // SAFETY: a buffer of the length passed. 4: leave alone what a dead key before it does.
    let length = unsafe { ToUnicodeEx(press.vk.into(), press.scan, &keys, &mut typed, 4, Some(HKL(layout as *mut _))) };
    // A dead key by itself is less than none, and is in the buffer.
    let typed = &typed[..(length.unsigned_abs() as usize).min(8)];
    (String::from_utf16_lossy(typed).chars().filter(|c| !c.is_control()).collect(), length < 0)
}

/// Windows' own spelling checker for the layout's language, or another country's of it.
fn checker(layout: usize) -> Option<ISpellChecker> {
    let name = language::locale_name(layout as u32 & 0xFFFF)?;
    // SAFETY: COM is initialized by the caller; the texts are freed once they are read.
    unsafe {
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        if let Ok(checker) = factory.CreateSpellChecker(&HSTRING::from(&name)) {
            return Some(checker);
        }
        let list = factory.SupportedLanguages().ok()?;
        let short = name.split('-').next()?;
        loop {
            let (mut next, mut count) = ([PWSTR::null()], 0);
            if list.Next(&mut next, Some(&mut count)) != S_OK || count == 0 {
                return None;
            }
            let other = next[0].to_string();
            CoTaskMemFree(Some(next[0].0.cast()));
            if let Some(other) = other.ok().filter(|other| other.split('-').next() == Some(short)) {
                return factory.CreateSpellChecker(&HSTRING::from(other)).ok();
            }
        }
    }
}

fn is_right(checker: &ISpellChecker, word: &str) -> bool {
    // SAFETY: plain calls on an object of this thread's apartment; no error found is not an error.
    let mistake = unsafe { checker.Check(&HSTRING::from(word)).ok().and_then(|errors| {
        let mut error = None;
        (errors.Next(&mut error) == S_OK).then_some(())
    }) };
    word.chars().any(char::is_alphabetic) && mistake.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(old: &str, new: &str) -> Word {
        Word { old: old.into(), new: new.into(), keys: old.chars().count() }
    }

    #[test]
    fn it_goes_back_to_the_last_word_that_is_right_as_it_is() {
        let text = [word("hello ", "اثممخ "), word("lvpfh ", "مرحبا "), word("dh ", "يا "), word("wphf", "صحاب")];
        let english = |w: &str| Some(["hello", "a"].contains(&w));
        let arabic = |w: &str| Some(["مرحبا", "يا"].contains(&w));
        assert_eq!(wrong(&text, english, arabic), 1, "a word neither knows is as those around it");
        assert_eq!(wrong(&text, english, |_| None), 1);
        assert_eq!(wrong(&text, |_| None, arabic), 1);
        assert_eq!(wrong(&text, |_| None, |_| None), 0, "without dictionaries all of it");
        assert_eq!(wrong(&text[..1], english, arabic), 0, "the last word is meant in any case");
    }

    #[test]
    fn a_word_has_its_keys_and_the_spaces_after_it() {
        let press = |vk: u8| Press { vk: vk.into(), scan: 0, shift: false, alt_gr: false, capitals: false, layout: 1 };
        let presses = b"AB  C ".map(press);
        let old = presses.map(|press| char::from(press.vk as u8).to_string());
        let found = words(&presses, &old, &["لا"; 6].map(String::from));
        assert_eq!(found.iter().map(|w| (w.old.as_str(), w.keys)).collect::<Vec<_>>(), [("AB  ", 4), ("C ", 2)]);
        assert_eq!(found[1].new.chars().count(), 4, "one key can type two letters");
    }

    #[test]
    fn an_accent_and_its_letter_are_one() {
        assert_eq!(accented('^', "e"), "ê");
        assert_eq!(accented('´', "A"), "Á");
        assert_eq!(accented('^', " "), "^");
        assert_eq!(accented('^', "t"), "^t", "both, as Windows types them");
    }

    #[test]
    fn only_some_languages_are_written_through_an_input_method() {
        assert_eq!([0x0409_0409, 0x0401_0401, 0x0419_0419].map(is_input_method), [false; 3]);
        assert_eq!([0x0411_0411, 0x0804_0804, 0x0412_0412, 0xE001_0411].map(is_input_method), [true; 4]);
    }
}
