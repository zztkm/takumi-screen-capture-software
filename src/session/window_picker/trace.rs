//! Opt-in diagnostics for switch detection. No window titles, capture data or key stream.
use std::{
    cell::RefCell,
    fmt,
    fs::{File, OpenOptions},
    io::Write,
    time::Instant,
};

struct Trace {
    file: File,
    start: Instant,
    last_gate: Option<&'static str>,
}

impl Trace {
    fn open() -> Option<Self> {
        let path = std::env::var_os("TSCS_SWITCH_TRACE")?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        let mut trace = Self {
            file,
            start: Instant::now(),
            last_gate: None,
        };
        trace.line(format_args!("trace started (pid {})", std::process::id()));
        Some(trace)
    }

    fn line(&mut self, args: fmt::Arguments<'_>) {
        let _ = writeln!(
            self.file,
            "[{:>6} ms] {args}",
            self.start.elapsed().as_millis()
        );
    }
}

thread_local! { static TRACE: RefCell<Option<Trace>> = RefCell::new(Trace::open()); }

pub(super) fn event(args: fmt::Arguments<'_>) {
    TRACE.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(trace) = slot.as_mut() {
                trace.line(args);
            }
        }
    });
}

// A poll runs every 32 ms; log the reason only when it changes, or on a fresh pause.
pub(super) fn gate(reason: Option<&'static str>) {
    TRACE.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(trace) = slot.as_mut() {
                if trace.last_gate != reason {
                    trace.last_gate = reason;
                    if let Some(reason) = reason {
                        trace.line(format_args!("auto-resume gate: {reason}"));
                    }
                }
            }
        }
    });
}
