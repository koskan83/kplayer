//! What each key does. The same table as in the README.

use crate::MenuKind;
use slint::platform::Key;

/// Something the player can be asked to do, by a key, a button or a line of a list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Pause,
    /// Seconds, to the nearest picture that can be shown at once.
    Seek(f64),
    /// Seconds, to the exact picture.
    SeekExact(f64),
    /// Ten minutes, or a television channel.
    Page(bool),
    Start,
    Frame(bool),
    Volume(f64),
    Mute,
    Speed(bool),
    NormalSpeed,
    SubDelay(f64),
    AudioDelay(f64),
    Chapter(bool),
    Aspect,
    Screenshot,
    Loop,
    GoTo,
    NextSubtitle,
    NextAudio,
    Fullscreen,
    OnTop,
    Info,
    Next,
    Escape,
    FindSubs,
    OpenFile,
    Menu(MenuKind),
}

impl Action {
    /// Whether it goes on for as long as the key is down. The others would switch back and forth.
    pub fn repeats(self) -> bool {
        use Action::*;
        matches!(self, Seek(_) | SeekExact(_) | Page(_) | Frame(_) | Volume(_) | SubDelay(_) | AudioDelay(_))
    }

    /// Has no meaning for television, which has no beginning and no end.
    pub fn needs_time(self) -> bool {
        use Action::*;
        matches!(
            self,
            Seek(_) | SeekExact(_) | Start | Frame(_) | Speed(_) | NormalSpeed | Chapter(_) | Loop | GoTo | Next
        )
    }
}

/// The Latin letter on the key that writes this Greek one; the same with Caps Lock on.
fn latin(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'α' => 'a',
        'φ' => 'f',
        'γ' => 'g',
        'ι' => 'i',
        'ξ' => 'j',
        'κ' => 'k',
        'λ' => 'l',
        'μ' => 'm',
        'ν' => 'n',
        'σ' => 's',
        'τ' => 't',
        'χ' => 'x',
        'ζ' => 'z',
        c => c,
    }
}

pub fn action(text: &str, ctrl: bool, shift: bool) -> Option<Action> {
    use Action::*;
    let c = text.chars().next().map(latin)?;
    let is = |key: Key| c == char::from(key);
    if ctrl {
        return match c {
            'j' => Some(GoTo),
            _ if is(Key::UpArrow) => Some(Volume(5.0)),
            _ if is(Key::DownArrow) => Some(Volume(-5.0)),
            _ if is(Key::PageUp) => Some(Chapter(true)),
            _ if is(Key::PageDown) => Some(Chapter(false)),
            _ => None,
        };
    }
    Some(match c {
        ' ' => Pause,
        'm' => Mute,
        'f' => Fullscreen,
        'n' => Next,
        'a' => Aspect,
        's' => Screenshot,
        'l' => Loop,
        'g' => GoTo,
        'j' => NextSubtitle,
        'k' => NextAudio,
        't' => OnTop,
        'i' => Info,
        'z' => SubDelay(-0.1),
        'x' => SubDelay(0.1),
        '-' => AudioDelay(-0.1),
        // The plus next to Backspace needs Shift; it works without it too.
        '+' | '=' => AudioDelay(0.1),
        '9' => Volume(-5.0),
        '0' => Volume(5.0),
        '[' => Speed(false),
        ']' => Speed(true),
        '.' => Frame(true),
        ',' => Frame(false),
        _ if is(Key::Backspace) => NormalSpeed,
        _ if is(Key::Escape) => Escape,
        _ if is(Key::Home) => Start,
        _ if is(Key::LeftArrow) => if shift { SeekExact(-5.0) } else { Seek(-10.0) },
        _ if is(Key::RightArrow) => if shift { SeekExact(5.0) } else { Seek(10.0) },
        _ if is(Key::UpArrow) => Seek(60.0),
        _ if is(Key::DownArrow) => Seek(-60.0),
        _ if is(Key::PageUp) => Page(true),
        _ if is(Key::PageDown) => Page(false),
        _ => return None,
    })
}

/// A line of the list of the right click, or a button.
pub struct Entry {
    pub id: &'static str,
    pub action: Action,
    pub text: &'static str,
    pub keys: &'static str,
    /// Begins a group.
    pub group: bool,
}

const fn entry(id: &'static str, action: Action, text: &'static str, keys: &'static str) -> Entry {
    Entry { id, action, text, keys, group: false }
}

const fn first(id: &'static str, action: Action, text: &'static str, keys: &'static str) -> Entry {
    Entry { id, action, text, keys, group: true }
}

pub const ENTRIES: [Entry; 20] = [
    entry("pause", Action::Pause, "Παύση", "Space"),
    entry("start", Action::Start, "Από την αρχή", "Home"),
    entry("next", Action::Next, "Επόμενο", "N"),
    entry("go-to", Action::GoTo, "Μετάβαση σε χρόνο…", "G"),
    entry("loop", Action::Loop, "Επανάληψη A-B", "L"),
    first("chapters", Action::Menu(MenuKind::Chapters), "Κεφάλαια…", "Ctrl+PgUp/PgDn"),
    entry("speed", Action::Menu(MenuKind::Speed), "Ταχύτητα", "[ ]"),
    entry("audio", Action::Menu(MenuKind::Audio), "Ήχος…", "K"),
    entry("subtitles", Action::Menu(MenuKind::Subtitles), "Υπότιτλοι…", "J"),
    entry("find-subs", Action::FindSubs, "Αναζήτηση υποτίτλων…", ""),
    first("aspect", Action::Aspect, "Αναλογία εικόνας", "A"),
    entry("screenshot", Action::Screenshot, "Φωτογραφία της εικόνας", "S"),
    entry("on-top", Action::OnTop, "Πάντα μπροστά", "T"),
    entry("fullscreen", Action::Fullscreen, "Πλήρης οθόνη", "F"),
    first("mute", Action::Mute, "Σίγαση", "M"),
    entry("info", Action::Info, "Πληροφορίες", "I"),
    entry("open-file", Action::OpenFile, "Άνοιγμα αρχείου…", ""),
    // Only for the buttons.
    entry("back", Action::Seek(-10.0), "", ""),
    entry("forward", Action::Seek(10.0), "", ""),
    entry("escape", Action::Escape, "", ""),
];

pub fn named(id: &str) -> Option<Action> {
    ENTRIES.iter().find(|e| e.id == id).map(|e| e.action)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: Key, ctrl: bool, shift: bool) -> Option<Action> {
        action(&char::from(key).to_string(), ctrl, shift)
    }

    #[test]
    fn letters_work_in_greek_and_with_caps_lock() {
        for (greek, latin) in "αφγιξκλμνστχζ".chars().zip("afgijklmnstxz".chars()) {
            let expected = action(&latin.to_string(), false, false);
            assert!(expected.is_some(), "{latin}");
            for text in [latin.to_uppercase().to_string(), greek.to_string(), greek.to_uppercase().to_string()] {
                assert_eq!(action(&text, false, false), expected, "{text}");
            }
        }
        assert_eq!(action("ξ", true, false), Some(Action::GoTo));
    }

    #[test]
    fn arrows_and_pages_depend_on_what_is_held() {
        assert_eq!(key(Key::RightArrow, false, false), Some(Action::Seek(10.0)));
        assert_eq!(key(Key::LeftArrow, false, true), Some(Action::SeekExact(-5.0)));
        assert_eq!(key(Key::UpArrow, false, false), Some(Action::Seek(60.0)));
        assert_eq!(key(Key::UpArrow, true, false), Some(Action::Volume(5.0)));
        assert_eq!(key(Key::PageDown, false, false), Some(Action::Page(false)));
        assert_eq!(key(Key::PageDown, true, false), Some(Action::Chapter(false)));
    }

    #[test]
    fn other_keys_are_left_alone() {
        assert_eq!(action("q", false, false), None);
        assert_eq!(action("s", true, false), None);
        assert_eq!(action("", false, false), None);
        assert!(!Action::Mute.repeats() && Action::Seek(10.0).repeats());
    }

    #[test]
    fn buttons_have_names() {
        assert_eq!(named("back"), Some(Action::Seek(-10.0)));
        assert_eq!(named("nothing"), None);
    }
}
