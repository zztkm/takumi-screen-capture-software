use super::{selection::Mode, SETTINGS_KEY};
use std::fmt;
use windows::{
    core::{w, Error, Result, PCWSTR},
    Win32::{Foundation::*, System::Registry::*, UI::Input::KeyboardAndMouse::*},
};

const CTRL: u8 = MOD_CONTROL.0 as u8;
const SHIFT: u8 = MOD_SHIFT.0 as u8;
const ALT: u8 = MOD_ALT.0 as u8;
pub(super) const MODIFIERS: &[(u8, &str)] = &[
    (0, "なし"),
    (CTRL, "Ctrl"),
    (ALT, "Alt"),
    (SHIFT, "Shift"),
    (CTRL | SHIFT, "Ctrl+Shift"),
    (CTRL | ALT, "Ctrl+Alt"),
    (ALT | SHIFT, "Alt+Shift"),
    (CTRL | ALT | SHIFT, "Ctrl+Alt+Shift"),
];
const F1: u8 = VK_F1.0 as u8;
const F11: u8 = VK_F11.0 as u8; // F12 is reserved for debuggers by Windows.
const PRINT: u8 = VK_SNAPSHOT.0 as u8;
pub(super) fn keys() -> impl Iterator<Item = u8> {
    (b'A'..=b'Z')
        .chain(b'0'..=b'9')
        .chain(F1..=F11)
        .chain([PRINT])
}
pub(super) fn key_name(key: u8) -> String {
    match key {
        F1..=F11 => format!("F{}", key - F1 + 1),
        PRINT => "PrintScreen".into(),
        _ => char::from(key).to_string(),
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Shortcut {
    pub modifiers: u8,
    pub key: u8,
}
impl Shortcut {
    // A stable, unique RegisterHotKey ID per chord (not per action). This lets
    // us keep unchanged bindings registered, even when chords move between actions.
    fn id(self) -> u16 {
        u16::from_be_bytes([self.modifiers, self.key])
    }
    fn validate(self) -> Result<()> {
        if !MODIFIERS.iter().any(|&(m, _)| m == self.modifiers) || !keys().any(|k| k == self.key) {
            return Err(Error::new(E_INVALIDARG, "対応していないキーです。"));
        }
        if matches!(self.key, b'A'..=b'Z' | b'0'..=b'9') && self.modifiers & (CTRL | ALT) == 0 {
            return Err(Error::new(
                E_INVALIDARG,
                "文字や数字には Ctrl または Alt を組み合わせてください。",
            ));
        }
        if self.modifiers == CTRL && matches!(self.key, b'C' | b'S' | b'Z') {
            return Err(Error::new(
                E_INVALIDARG,
                "Ctrl+C、Ctrl+S、Ctrl+Z は編集に使うため、撮影には割り当てられません。",
            ));
        }
        Ok(())
    }
}
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((_, name)) = MODIFIERS
            .iter()
            .find(|&&(m, _)| m != 0 && m == self.modifiers)
        {
            write!(f, "{name}+")?;
        }
        f.write_str(&key_name(self.key))
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Shortcuts {
    pub quick: Shortcut,
    pub annotate: Shortcut,
    pub record: Option<Shortcut>,
}
impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            quick: Shortcut {
                modifiers: CTRL | SHIFT,
                key: b'C',
            },
            annotate: Shortcut {
                modifiers: CTRL | SHIFT,
                key: VK_F8.0 as u8,
            },
            record: None,
        }
    }
}
impl Shortcuts {
    pub fn configured(self) -> impl Iterator<Item = Shortcut> {
        [Some(self.quick), Some(self.annotate), self.record]
            .into_iter()
            .flatten()
    }

    fn validate(self) -> Result<()> {
        self.quick.validate()?;
        self.annotate.validate()?;
        if let Some(record) = self.record {
            record.validate()?;
        }
        if self.quick == self.annotate
            || matches!(self.record, Some(r) if r == self.quick || r == self.annotate)
        {
            return Err(Error::new(
                E_INVALIDARG,
                "各操作には別々のショートカットを選んでください。",
            ));
        }
        Ok(())
    }
    fn packed(self) -> u64 {
        u64::from(self.quick.id())
            | (u64::from(self.annotate.id()) << 16)
            | (u64::from(self.record.map_or(0, Shortcut::id)) << 32)
    }
    fn unpack(value: u64) -> Result<Self> {
        let [q, qm, a, am, r, rm, 0, 0] = value.to_le_bytes() else {
            return Err(Error::new(
                E_INVALIDARG,
                "キー設定の形式が正しくありません。",
            ));
        };
        let pair = Self {
            quick: Shortcut {
                modifiers: qm,
                key: q,
            },
            annotate: Shortcut {
                modifiers: am,
                key: a,
            },
            record: ((r, rm) != (0, 0)).then_some(Shortcut {
                modifiers: rm,
                key: r,
            }),
        };
        pair.validate()?;
        Ok(pair)
    }
    pub fn load() -> Result<Self> {
        Self::load_from(SETTINGS_KEY)
    }
    fn load_from(subkey: PCWSTR) -> Result<Self> {
        if let Some(value) = read_value(subkey, STORE_VALUE, RRF_RT_REG_QWORD)? {
            return Self::unpack(u64::from_le_bytes(value));
        }
        // V1 held only the two still-image actions. Load them unchanged and leave recording unset.
        match read_value(subkey, STORE_VALUE_V1, RRF_RT_REG_DWORD)? {
            Some(value) => Self::unpack(u64::from(u32::from_le_bytes(value))),
            None => Ok(Self::default()),
        }
    }
    pub fn save(self) -> Result<()> {
        self.save_to(SETTINGS_KEY)
    }
    fn save_to(self, subkey: PCWSTR) -> Result<()> {
        let value = self.packed();
        // One value for all bindings: never persist half of an update.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                subkey,
                STORE_VALUE,
                REG_QWORD.0,
                Some((&raw const value).cast()),
                size_of_val(&value) as u32,
            )
            .ok()
            .map_err(|e| Error::new(e.code(), format!("設定を保存できませんでした。以前のショートカットは変更されていません。\n{}", e.message())))
        }
    }
}
const STORE_VALUE: PCWSTR = w!("CaptureShortcutsV2");
const STORE_VALUE_V1: PCWSTR = w!("CaptureShortcutsV1");

fn read_value<const N: usize>(
    subkey: PCWSTR,
    name: PCWSTR,
    kind: REG_ROUTINE_FLAGS,
) -> Result<Option<[u8; N]>> {
    let mut value = [0u8; N];
    let mut size = N as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            name,
            kind,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
        return Ok(None);
    }
    status.ok()?;
    if size != N as u32 {
        return Err(Error::new(
            E_INVALIDARG,
            "キー設定のデータ長が正しくありません。",
        ));
    }
    Ok(Some(value))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Still(Mode),
    Record,
}

pub(super) struct Registration {
    window: HWND,
    id: i32,
}
impl Registration {
    pub fn acquire(window: HWND, shortcut: Shortcut) -> Result<Self> {
        let id = i32::from(shortcut.id());
        unsafe {
            RegisterHotKey(
                Some(window),
                id,
                HOT_KEY_MODIFIERS(shortcut.modifiers.into()) | MOD_NOREPEAT,
                shortcut.key.into(),
            )
        }
        .map_err(|e| {
            Error::new(
                e.code(),
                format!("{shortcut} を登録できません。別の組み合わせを試してください。"),
            )
        })?;
        Ok(Self { window, id })
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.window), self.id);
        }
    }
}

pub(super) struct Bindings<R> {
    pub current: Shortcuts,
    active: Vec<(Shortcut, R)>,
}
impl<R> Bindings<R> {
    pub fn startup(current: Shortcuts, mut acquire: impl FnMut(Shortcut) -> Result<R>) -> Self {
        let active = current
            .configured()
            .filter_map(|s| acquire(s).ok().map(|r| (s, r)))
            .collect();
        Self { current, active }
    }
    pub fn registered(&self, key: Shortcut) -> bool {
        self.active.iter().any(|(s, _)| *s == key)
    }
    pub fn label(&self, key: Shortcut) -> String {
        if self.registered(key) {
            key.to_string()
        } else {
            format!("{key} (未登録)")
        }
    }
    pub fn action(&self, id: usize) -> Option<Action> {
        let &(s, _) = self
            .active
            .iter()
            .find(|(s, _)| usize::from(s.id()) == id)?;
        if self.current.quick == s {
            Some(Action::Still(Mode::QuickCopy))
        } else if self.current.annotate == s {
            Some(Action::Still(Mode::Annotate))
        } else {
            (self.current.record == Some(s)).then_some(Action::Record)
        }
    }
    pub fn apply(
        &mut self,
        wanted: Shortcuts,
        mut acquire: impl FnMut(Shortcut) -> Result<R>,
        save: impl FnOnce(Shortcuts) -> Result<()>,
    ) -> Result<()> {
        wanted.validate()?;
        let mut staged = Vec::new();
        for s in wanted.configured() {
            if !self.registered(s) {
                staged.push((s, acquire(s)?));
            }
        }
        // On either failure, only the new registrations drop; old keys still work.
        save(wanted)?;
        self.active
            .retain(|(s, _)| wanted.configured().any(|new| new == *s));
        self.active.extend(staged);
        self.current = wanted;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashSet};
    #[test]
    fn settings_roundtrip_and_validation() {
        let defaults = Shortcuts::default();
        assert_eq!(defaults.quick.to_string(), "Ctrl+Shift+C");
        assert_eq!(defaults.annotate.to_string(), "Ctrl+Shift+F8");
        assert_eq!(defaults.record, None);
        assert_eq!(Shortcuts::unpack(defaults.packed()).unwrap(), defaults);
        let with_record = Shortcuts {
            record: Some(Shortcut {
                modifiers: 0,
                key: F11,
            }),
            ..defaults
        };
        assert_eq!(
            Shortcuts::unpack(with_record.packed()).unwrap(),
            with_record
        );
        assert!(Shortcuts::unpack(defaults.packed() | (1 << 48)).is_err());
        assert!(Shortcuts::unpack(defaults.packed() | (u64::from(CTRL) << 40)).is_err());
        for (m, k) in [(CTRL | ALT, b'3'), (ALT, b'Z'), (0, PRINT), (SHIFT, F11)] {
            let s = Shortcuts {
                quick: Shortcut {
                    modifiers: m,
                    key: k,
                },
                ..defaults
            };
            assert_eq!(Shortcuts::unpack(s.packed()).unwrap(), s);
        }
        for (m, k) in [
            (SHIFT, b'A'),
            (0, b'9'),
            (CTRL, b'C'),
            (CTRL, F11 + 1),
            (0xff, F1),
        ] {
            assert!(Shortcut {
                modifiers: m,
                key: k
            }
            .validate()
            .is_err());
        }
        assert!(Shortcuts {
            quick: defaults.annotate,
            ..defaults
        }
        .validate()
        .is_err());
        for key in defaults.configured() {
            assert!(Shortcuts {
                record: Some(key),
                ..defaults
            }
            .validate()
            .is_err());
        }
    }
    #[test]
    fn first_run_save_and_reload_in_a_private_registry_key() -> Result<()> {
        use windows::{core::HSTRING, Win32::System::Com::CoCreateGuid};
        let path = HSTRING::from(format!("Software\\CaptureStudioTest-{:?}", unsafe {
            CoCreateGuid()?
        }));
        let key = PCWSTR(path.as_ptr());
        struct Cleanup(PCWSTR);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                unsafe {
                    let _ = RegDeleteKeyW(HKEY_CURRENT_USER, self.0);
                }
            }
        }
        let _cleanup = Cleanup(key);
        let s = Shortcuts::default();
        assert_eq!(Shortcuts::load_from(key)?, s);
        let swapped = Shortcuts {
            quick: s.annotate,
            annotate: s.quick,
            ..s
        };
        let v1 = (swapped.packed() as u32).to_le_bytes();
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                STORE_VALUE_V1,
                REG_DWORD.0,
                Some(v1.as_ptr().cast()),
                v1.len() as u32,
            )
            .ok()?;
        }
        assert_eq!(Shortcuts::load_from(key)?, swapped);
        // A truncated DWORD would decode as the valid pair F1/F8 if zero-padded.
        let partial = [F1, 0, VK_F8.0 as u8];
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                STORE_VALUE_V1,
                REG_DWORD.0,
                Some(partial.as_ptr().cast()),
                partial.len() as u32,
            )
            .ok()?;
        }
        assert!(Shortcuts::load_from(key).is_err());
        let with_record = Shortcuts {
            record: Some(Shortcut {
                modifiers: 0,
                key: F11,
            }),
            ..swapped
        };
        with_record.save_to(key)?;
        assert_eq!(Shortcuts::load_from(key)?, with_record);
        swapped.save_to(key)?;
        assert_eq!(Shortcuts::load_from(key)?, swapped);
        Ok(())
    }
    struct Lease<'a>(u16, &'a RefCell<HashSet<u16>>);
    impl Drop for Lease<'_> {
        fn drop(&mut self) {
            assert!(self.1.borrow_mut().remove(&self.0));
        }
    }
    fn chord_bytes() -> impl proptest::strategy::Strategy<Value = (u8, u8)> {
        use proptest::prelude::*;
        // Uniform DWORDs alone almost never contain even one valid chord.
        (
            prop_oneof![b'A'..=b'Z', b'0'..=b'9', F1..=F11, Just(PRINT), any::<u8>()],
            prop_oneof![0..8u8, any::<u8>()],
        )
    }

    proptest::proptest! {
        #[test]
        fn v1_dword_matches_documented_chords(q in chord_bytes(), a in chord_bytes()) {
            let allowed = |(key, mods): (u8, u8)| {
                let text = key.is_ascii_uppercase() || key.is_ascii_digit();
                let reserved = mods == CTRL && b"CSZ".contains(&key);
                mods < 8 && !reserved && (
                    (text && mods & (CTRL | ALT) != 0) || key == PRINT || (F1..=F11).contains(&key)
                )
            };
            let raw = u32::from_le_bytes([q.0, q.1, a.0, a.1]);
            let decoded = Shortcuts::unpack(u64::from(raw));
            assert_eq!(decoded.is_ok(), q != a && allowed(q) && allowed(a));
            if let Ok(s) = decoded {
                assert_eq!((s.quick.key, s.quick.modifiers), q);
                assert_eq!((s.annotate.key, s.annotate.modifiers), a);
                assert_eq!(s.record, None);
                assert_eq!(s.packed(), u64::from(raw));
            }
        }

        #[test]
        fn updates_match_transaction_model(
            startup_blocked in 0..4u8,
            ops in proptest::collection::vec((0..4usize, 0..4usize, proptest::option::of(0..4usize), 0..16u8, proptest::bool::ANY), 1..65),
        ) {
            let keys = [F1, F1 + 1, F1 + 2, F11].map(|key| Shortcut { key, modifiers: 0 });
            let config = |q: usize, a: usize, r: Option<usize>| Shortcuts { quick: keys[q], annotate: keys[a], record: r.map(|i| keys[i]) };
            let held = RefCell::new(HashSet::new());
            let acquire = |s: Shortcut, blocked: u8| {
                let i = keys.iter().position(|k| *k == s).unwrap();
                if blocked & (1 << i) != 0 {
                    return Err(Error::from(E_FAIL));
                }
                assert!(held.borrow_mut().insert(s.id()), "must reuse an existing lease");
                Ok(Lease(s.id(), &held))
            };
            let mut saved = config(0, 1, None);
            let mut live = Bindings::startup(saved, |s| acquire(s, startup_blocked));
            let mut active = 3 & !startup_blocked;
            for (q, a, r, blocked, writable) in ops {
                let wanted = config(q, a, r);
                let mask = (1u8 << q) | (1 << a) | r.map_or(0, |i| 1 << i);
                let distinct = mask.count_ones() == 2 + u32::from(r.is_some());
                let can_stage = distinct && mask & !active & blocked == 0;
                let mut attempted = false;
                let res = live.apply(wanted, |s| acquire(s, blocked), |v| {
                    attempted = true;
                    assert_eq!(v, wanted);
                    writable.then_some(()).ok_or_else(|| Error::from(E_FAIL))
                });
                assert_eq!(attempted, can_stage);
                assert_eq!(res.is_ok(), can_stage && writable);
                if can_stage && writable {
                    saved = wanted;
                    active = mask;
                }
                assert_eq!(live.current, saved);
                for (i, &s) in keys.iter().enumerate() {
                    let leased = active & (1 << i) != 0;
                    assert_eq!(held.borrow().contains(&s.id()), leased);
                    let expected = if !leased { None } else if s == saved.quick {
                        Some(Action::Still(Mode::QuickCopy))
                    } else if s == saved.annotate {
                        Some(Action::Still(Mode::Annotate))
                    } else {
                        assert_eq!(saved.record, Some(s));
                        Some(Action::Record)
                    };
                    assert_eq!(live.action(s.id().into()), expected);
                }
            }
            drop(live);
            assert!(held.into_inner().is_empty());
        }
    }
    #[test]
    fn conflict_or_save_failure_releases_only_staged_keys() {
        let held = RefCell::new(HashSet::new());
        let acquire = |s: Shortcut| {
            if held.borrow_mut().insert(s.id()) {
                Ok(Lease(s.id(), &held))
            } else {
                Err(Error::new(E_FAIL, "busy"))
            }
        };
        let original = Shortcuts::default();
        let next = Shortcuts {
            quick: Shortcut {
                modifiers: ALT,
                key: b'A',
            },
            annotate: Shortcut {
                modifiers: ALT,
                key: b'B',
            },
            ..original
        };
        let mut live = Bindings::startup(original, acquire);
        let other_app = acquire(next.annotate).unwrap();
        assert!(live
            .apply(next, acquire, |_| panic!("must not save"))
            .is_err());
        drop(other_app);
        assert!(live
            .apply(next, acquire, |_| Err(Error::new(E_FAIL, "denied")))
            .is_err());
        assert_eq!(live.current, original);
        assert_eq!(
            held.borrow().clone(),
            HashSet::from([original.quick.id(), original.annotate.id()])
        );
        live.apply(next, acquire, |_| Ok(())).unwrap();
        assert_eq!(
            held.borrow().clone(),
            HashSet::from([next.quick.id(), next.annotate.id()])
        );
        assert_eq!(live.action(original.quick.id().into()), None);
        let swapped = Shortcuts {
            quick: next.annotate,
            annotate: next.quick,
            ..next
        };
        live.apply(swapped, |_| panic!("already held"), |_| Ok(()))
            .unwrap();
        assert_eq!(
            live.action(next.quick.id().into()),
            Some(Action::Still(Mode::Annotate))
        );
    }
    #[test]
    fn retry_unavailable_startup_key_without_releasing_working_one() {
        let s = Shortcuts::default();
        let mut live = Bindings::startup(s, |k| {
            if k == s.quick {
                Err(Error::new(E_FAIL, "busy"))
            } else {
                Ok(())
            }
        });
        assert!(!live.registered(s.quick));
        assert!(live.registered(s.annotate));
        live.apply(
            s,
            |k| {
                assert_eq!(k, s.quick);
                Ok(())
            },
            |_| Ok(()),
        )
        .unwrap();
        assert!(live.registered(s.quick));
    }
}
