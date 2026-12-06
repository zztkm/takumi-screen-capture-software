use windows::{
    core::{Result, PCWSTR},
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
};

pub struct AppIcons {
    large: HICON,
    small: HICON,
}

impl AppIcons {
    /// Load the embedded application icon group (ID 1, assigned by winresource::set_icon).
    pub fn load(instance: HINSTANCE) -> Result<Self> {
        unsafe {
            let id = PCWSTR(std::ptr::without_provenance(1)); // MAKEINTRESOURCEW(1)
            let large = LoadIconW(Some(instance), id)?; // shared, owned by the module
            let small = HICON(
                LoadImageW(
                    Some(instance),
                    id,
                    IMAGE_ICON,
                    GetSystemMetrics(SM_CXSMICON),
                    GetSystemMetrics(SM_CYSMICON),
                    LR_DEFAULTCOLOR,
                )?
                .0,
            );
            Ok(Self { large, small })
        }
    }

    /// Keep these handles alive for the lifetime of the window and notification icon.
    pub fn set_window(&self, hwnd: HWND) {
        unsafe {
            for (kind, icon) in [(ICON_BIG, self.large), (ICON_SMALL, self.small)] {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(kind as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
            }
        }
    }

    pub fn small(&self) -> HICON {
        self.small
    }
}

impl Drop for AppIcons {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.small);
        }
    }
}
