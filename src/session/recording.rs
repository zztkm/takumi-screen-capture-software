//! Recorder state belongs to the tray session, not the still-image editor.
use super::{error, icon, put, restore, start, tip, track_menu, with, Intent};
use crate::platform::{
    recording::{Clip, Job, Outcome, Phase},
    save_dialog,
};
use std::{path::PathBuf, thread::JoinHandle};
use tscs::drag::CaptureRegion;
use windows::{
    core::{w, Error, Result, HSTRING},
    Win32::{
        Foundation::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub(super) const POLL_RECORDING: usize = 9;
const SAVE: usize = 1;
const DISCARD: usize = 2;

#[derive(Copy, Clone, PartialEq, Eq)]
enum Status {
    Capture(Phase),
    Pending,
    Saving,
}

enum Work {
    Capture(Job),
    Pending(Clip),
    Saving {
        clip: Clip,
        task: JoinHandle<Result<()>>,
    },
}
impl Work {
    fn status(&self) -> Status {
        match self {
            Self::Capture(job) => Status::Capture(job.phase()),
            Self::Pending(_) => Status::Pending,
            Self::Saving { .. } => Status::Saving,
        }
    }
    fn is_finished(&self) -> bool {
        match self {
            Self::Capture(job) => job.is_finished(),
            Self::Pending(_) => false,
            Self::Saving { task, .. } => task.is_finished(),
        }
    }
}

#[derive(Default)]
pub(super) struct Recording {
    work: Option<Work>,
    shown_status: Option<Status>,
}
impl Recording {
    pub fn active(&self) -> bool {
        self.work.is_some()
    }
    fn status(&self) -> Option<Status> {
        self.work.as_ref().map(Work::status)
    }
    fn take_pending(&mut self) -> Option<Clip> {
        if matches!(self.work, Some(Work::Pending(_))) {
            if let Some(Work::Pending(clip)) = self.work.take() {
                return Some(clip);
            }
        }
        None
    }
    pub fn tooltip(&self) -> &'static str {
        match self.status() {
            None => "TSCS  ·  範囲撮影 / 注釈",
            Some(Status::Capture(Phase::Starting)) => "TSCS  ·  録画を開始中",
            Some(Status::Capture(Phase::Recording)) => "TSCS  ·  録画中",
            Some(Status::Capture(Phase::Finalizing)) => "TSCS  ·  録画の停止処理中",
            Some(Status::Capture(Phase::Discarding)) => "TSCS  ·  録画を破棄中",
            Some(Status::Pending) => "TSCS  ·  未保存の録画",
            Some(Status::Saving) => "TSCS  ·  MP4 を保存中",
        }
    }
}

unsafe fn refresh_tooltip(h: HWND) {
    let text = with(|s| {
        let status = s.recording.status();
        if status == s.recording.shown_status {
            return None;
        }
        s.recording.shown_status = status;
        Some(s.recording.tooltip())
    })
    .flatten();
    if let Some(text) = text {
        let mut i = icon(h);
        i.uFlags = NIF_TIP;
        put(text, &mut i.szTip);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &i);
    }
}

unsafe fn report_error(h: HWND, e: Error) {
    with(|s| s.configuring = true);
    error(h, e);
    with(|s| s.configuring = false);
}

pub(super) unsafe fn shortcut(h: HWND, previous: HWND) -> Result<()> {
    if with(|s| s.configuring || s.menu_open) != Some(false) {
        return Ok(());
    }
    match with(|s| s.recording.status()).flatten() {
        None => start(Intent::Record, previous),
        Some(Status::Capture(Phase::Starting | Phase::Recording)) => {
            stop(h);
            Ok(())
        }
        Some(Status::Pending) => {
            choose_save(h);
            Ok(())
        }
        _ => Ok(()),
    }
}

fn start_timer(h: HWND) -> Result<()> {
    if unsafe { SetTimer(Some(h), POLL_RECORDING, 150, None) } == 0 {
        return Err(Error::from_thread());
    }
    Ok(())
}

pub(super) unsafe fn begin(h: HWND, monitor: RECT, region: CaptureRegion) -> Result<()> {
    start_timer(h)?;
    match Job::start(monitor, region) {
        Ok(job) => {
            with(|s| s.recording.work = Some(Work::Capture(job)));
            refresh_tooltip(h);
            Ok(())
        }
        Err(e) => {
            let _ = KillTimer(Some(h), POLL_RECORDING);
            Err(e)
        }
    }
}

pub(super) unsafe fn stop(h: HWND) {
    with(|s| {
        if let Some(Work::Capture(job)) = s.recording.work.as_mut() {
            if s.configuring {
                // A display change interrupted the discard confirmation.
                job.discard();
            } else {
                job.stop();
            }
        }
    });
    refresh_tooltip(h);
}

unsafe fn choose_save(h: HWND) {
    let Some(folder) = with(|s| {
        if s.configuring || s.recording.status() != Some(Status::Pending) {
            return None;
        }
        s.configuring = true;
        Some(s.mp4_folder.clone())
    })
    .flatten() else {
        return;
    };
    let previous = GetForegroundWindow();
    let chosen = save_dialog::choose_recording(h, folder.as_deref());
    // Keep the modal guard through focus restoration as well.
    restore(previous);
    with(|s| s.configuring = false);
    match chosen {
        Ok(Some(path)) => {
            if let Err(e) = save_pending(h, path) {
                report_error(h, e);
            }
        }
        Ok(None) => tip(h, "録画は未保存です。トレイから保存または破棄できます。"),
        Err(e) => report_error(h, e),
    }
}

unsafe fn save_pending(h: HWND, path: PathBuf) -> Result<()> {
    let Some(clip) = with(|s| s.recording.take_pending()).flatten() else {
        return Ok(());
    };
    let result = start_timer(h).and_then(|()| clip.save_on_worker(path));
    match result {
        Ok(task) => {
            with(|s| s.recording.work = Some(Work::Saving { clip, task }));
            refresh_tooltip(h);
            Ok(())
        }
        Err(e) => {
            let _ = KillTimer(Some(h), POLL_RECORDING);
            with(|s| s.recording.work = Some(Work::Pending(clip)));
            Err(e)
        }
    }
}

unsafe fn confirm_discard(h: HWND) {
    let Some(status) = with(|s| {
        let status = s.recording.status()?;
        if s.configuring
            || !matches!(
                status,
                Status::Capture(Phase::Starting | Phase::Recording) | Status::Pending
            )
        {
            return None;
        }
        s.configuring = true;
        Some(status)
    })
    .flatten() else {
        return;
    };
    let prompt = if status == Status::Pending {
        w!("未保存の録画を破棄しますか？")
    } else {
        w!("録画を停止し、MP4 を保存せずに破棄しますか？\n「いいえ」を選ぶと録画を続けます。")
    };
    let answer = MessageBoxW(
        Some(h),
        prompt,
        w!("録画を破棄"),
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
    );
    let clip = with(|s| {
        s.configuring = false;
        if answer != IDYES {
            return None;
        }
        if let Some(Work::Capture(job)) = s.recording.work.as_mut() {
            job.discard();
        }
        s.recording.take_pending()
    })
    .flatten();
    refresh_tooltip(h);
    if let Some(clip) = clip {
        match clip.discard() {
            Ok(()) => tip(h, "録画を保存せずに破棄しました。"),
            Err(e) => report_error(h, e),
        }
    }
}

pub(super) unsafe fn poll(h: HWND) {
    refresh_tooltip(h);
    let Some(work) = with(|s| {
        if s.menu_open || s.configuring || !s.recording.work.as_ref().is_some_and(Work::is_finished)
        {
            return None;
        }
        s.recording.work.take()
    })
    .flatten() else {
        return;
    };
    let _ = KillTimer(Some(h), POLL_RECORDING);
    match work {
        Work::Capture(job) => match job.result() {
            Ok(Outcome::Ready(clip)) => {
                with(|s| s.recording.work = Some(Work::Pending(clip)));
                refresh_tooltip(h);
                choose_save(h);
            }
            Ok(Outcome::Discarded) => tip(h, "録画を保存せずに破棄しました。"),
            Ok(Outcome::NoFrames) => tip(h, "録画フレームがないため、MP4 は作成されませんでした。"),
            Err(e) => report_error(h, e),
        },
        Work::Saving { clip, task } => match task.join().unwrap_or_else(|_| {
            Err(Error::new(
                E_FAIL,
                "保存が中断されました。録画は残っています。",
            ))
        }) {
            Ok(()) => {
                tip(h, "録画を MP4 で保存しました。");
                if let Err(e) = clip.discard() {
                    report_error(h, e);
                }
            }
            Err(e) => {
                with(|s| s.recording.work = Some(Work::Pending(clip)));
                refresh_tooltip(h);
                report_error(h, e);
            }
        },
        Work::Pending(_) => unreachable!("a pending clip has no worker to poll"),
    }
    refresh_tooltip(h);
}

pub(super) unsafe fn menu(h: HWND) -> Result<()> {
    let Some((status, key)) = with(|s| {
        if s.menu_open || s.configuring {
            return None;
        }
        Some((
            s.recording.status()?,
            s.bindings.current.record.map(|key| s.bindings.label(key)),
        ))
    })
    .flatten() else {
        return Ok(());
    };
    let previous = GetForegroundWindow();
    let m = CreatePopupMenu()?;
    let result = (|| -> Result<()> {
        match status {
            Status::Capture(Phase::Starting | Phase::Recording) | Status::Pending => {
                let (save, discard) = if status == Status::Pending {
                    ("録画を保存…", w!("録画を破棄…"))
                } else {
                    ("録画を停止して保存…", w!("録画を停止して破棄…"))
                };
                let label = key.map_or_else(|| save.to_owned(), |key| format!("{save}\t{key}"));
                AppendMenuW(m, MF_STRING, SAVE, &HSTRING::from(label))?;
                AppendMenuW(m, MF_SEPARATOR, 0, None)?;
                AppendMenuW(m, MF_STRING, DISCARD, discard)?;
            }
            Status::Capture(Phase::Finalizing) => {
                AppendMenuW(m, MF_GRAYED, SAVE, w!("録画の停止処理中…"))?
            }
            Status::Capture(Phase::Discarding) => {
                AppendMenuW(m, MF_GRAYED, DISCARD, w!("録画を破棄中…"))?
            }
            Status::Saving => AppendMenuW(m, MF_GRAYED, SAVE, w!("MP4 を保存中…"))?,
        }
        match track_menu(h, m)? {
            SAVE => match status {
                Status::Capture(Phase::Starting | Phase::Recording) => stop(h),
                Status::Pending => choose_save(h),
                _ => {}
            },
            DISCARD => confirm_discard(h),
            _ => {}
        }
        Ok(())
    })();
    restore(previous);
    let _ = DestroyMenu(m);
    result
}
