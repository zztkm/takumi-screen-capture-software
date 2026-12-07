use std::{ffi::c_void, ptr::null_mut};
use windows::{
    core::{w, Error, Result, HSTRING},
    Win32::{Foundation::E_FAIL, Networking::WinHttp::*},
};

const TIMEOUT_MS: i32 = 5_000;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

pub(super) struct Client {
    // Close the connection before the session it belongs to.
    connection: Handle,
    _session: Handle,
}

impl Client {
    pub(super) fn new() -> Result<Self> {
        unsafe {
            let session = Handle::new(WinHttpOpen(
                w!("TSCS"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                None,
                None,
                0,
            ))?;
            WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS)?;
            let connection = Handle::new(WinHttpConnect(
                session.0,
                w!("api.github.com"),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            ))?;
            Ok(Self {
                connection,
                _session: session,
            })
        }
    }

    pub(super) fn get(&self, path: &str) -> Result<Vec<u8>> {
        unsafe {
            let request = Handle::new(WinHttpOpenRequest(
                self.connection.0,
                w!("GET"),
                &HSTRING::from(path),
                None,
                None,
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            WinHttpSetOption(
                Some(request.0.cast_const()),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
            )?;
            let headers = HSTRING::from("Accept: application/vnd.github+json\r\n");
            WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)?;
            WinHttpReceiveResponse(request.0, null_mut())?;

            let mut status = 0u32;
            let mut len = size_of_val(&status) as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                None,
                Some((&raw mut status).cast()),
                &mut len,
                null_mut(),
            )?;
            if status != 200 {
                return Err(Error::new(
                    E_FAIL,
                    format!("GitHub からリリース一覧を取得できませんでした (HTTP {status})。"),
                ));
            }

            let mut body = Vec::new();
            let mut buffer = [0u8; 8192];
            loop {
                let mut read = 0u32;
                WinHttpReadData(
                    request.0,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                    &mut read,
                )?;
                if read == 0 {
                    return Ok(body);
                }
                if body.len() + read as usize > MAX_BODY_BYTES {
                    return Err(Error::new(E_FAIL, "GitHub の応答が大きすぎます。"));
                }
                body.extend_from_slice(&buffer[..read as usize]);
            }
        }
    }
}
