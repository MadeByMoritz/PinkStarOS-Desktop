// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Binding to the system Linux-PAM library (`libpam.so.0`).
//!
//! The FFI surface is kept to the handful of functions a login front end
//! needs. Every `unsafe` block states why it is sound.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::ptr;

use zeroize::Zeroize;

use super::types::{
    split_env_entry, Converse, CredAction, Item, Pam, PamError, PamErrorKind, PamFactory,
};

mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    #[repr(C)]
    pub struct PamHandle {
        _opaque: [u8; 0],
    }

    #[repr(C)]
    pub struct PamMessage {
        pub msg_style: c_int,
        pub msg: *const c_char,
    }

    #[repr(C)]
    pub struct PamResponse {
        pub resp: *mut c_char,
        pub resp_retcode: c_int,
    }

    pub type ConvFn = unsafe extern "C" fn(
        num_msg: c_int,
        msg: *mut *const PamMessage,
        resp: *mut *mut PamResponse,
        appdata: *mut c_void,
    ) -> c_int;

    #[repr(C)]
    pub struct PamConv {
        pub conv: Option<ConvFn>,
        pub appdata_ptr: *mut c_void,
    }

    pub const PAM_SUCCESS: c_int = 0;
    pub const PAM_BUF_ERR: c_int = 5;
    pub const PAM_CONV_ERR: c_int = 19;

    pub const PAM_USER: c_int = 2;
    pub const PAM_TTY: c_int = 3;
    pub const PAM_RHOST: c_int = 4;
    pub const PAM_RUSER: c_int = 8;

    pub const PAM_PROMPT_ECHO_OFF: c_int = 1;
    pub const PAM_PROMPT_ECHO_ON: c_int = 2;
    pub const PAM_ERROR_MSG: c_int = 3;
    pub const PAM_TEXT_INFO: c_int = 4;

    pub const PAM_DISALLOW_NULL_AUTHTOK: c_int = 0x0001;
    pub const PAM_ESTABLISH_CRED: c_int = 0x0002;
    pub const PAM_DELETE_CRED: c_int = 0x0004;
    pub const PAM_REINITIALIZE_CRED: c_int = 0x0008;
    pub const PAM_REFRESH_CRED: c_int = 0x0010;
    pub const PAM_CHANGE_EXPIRED_AUTHTOK: c_int = 0x0020;

    pub const PAM_MAX_NUM_MSG: c_int = 32;
    pub const PAM_MAX_RESP_SIZE: usize = 512;

    #[link(name = "pam")]
    extern "C" {
        pub fn pam_start(
            service: *const c_char,
            user: *const c_char,
            conv: *const PamConv,
            pamh: *mut *mut PamHandle,
        ) -> c_int;
        pub fn pam_start_confdir(
            service: *const c_char,
            user: *const c_char,
            conv: *const PamConv,
            confdir: *const c_char,
            pamh: *mut *mut PamHandle,
        ) -> c_int;
        pub fn pam_end(pamh: *mut PamHandle, status: c_int) -> c_int;
        pub fn pam_authenticate(pamh: *mut PamHandle, flags: c_int) -> c_int;
        pub fn pam_acct_mgmt(pamh: *mut PamHandle, flags: c_int) -> c_int;
        pub fn pam_chauthtok(pamh: *mut PamHandle, flags: c_int) -> c_int;
        pub fn pam_setcred(pamh: *mut PamHandle, flags: c_int) -> c_int;
        pub fn pam_open_session(pamh: *mut PamHandle, flags: c_int) -> c_int;
        pub fn pam_close_session(pamh: *mut PamHandle, flags: c_int) -> c_int;
        pub fn pam_set_item(pamh: *mut PamHandle, item_type: c_int, item: *const c_void) -> c_int;
        pub fn pam_get_item(
            pamh: *const PamHandle,
            item_type: c_int,
            item: *mut *const c_void,
        ) -> c_int;
        pub fn pam_putenv(pamh: *mut PamHandle, name_value: *const c_char) -> c_int;
        pub fn pam_getenvlist(pamh: *mut PamHandle) -> *mut *mut c_char;
        pub fn pam_strerror(pamh: *mut PamHandle, errnum: c_int) -> *const c_char;
    }
}

/// Starts transactions against the system PAM configuration.
#[derive(Debug, Clone, Default)]
pub struct SystemPam {
    confdir: Option<PathBuf>,
}

impl SystemPam {
    /// Uses `/etc/pam.d` (or `/usr/lib/pam.d` as Linux-PAM falls back).
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads service files from `dir` instead (`pam_start_confdir`, Linux-PAM
    /// 1.4 and newer). Meant for tests with `pam_permit`/`pam_deny` services.
    pub fn with_confdir(dir: &Path) -> Self {
        Self {
            confdir: Some(dir.to_path_buf()),
        }
    }
}

/// Owned state behind the conversation pointer that PAM hands back to us.
struct ConvData {
    conv: Box<dyn Converse>,
}

struct SystemHandle {
    pamh: *mut ffi::PamHandle,
    last_status: c_int,
    // Must outlive `pamh`: PAM keeps pointers to both until `pam_end`.
    _pam_conv: Box<ffi::PamConv>,
    _data: Box<ConvData>,
}

// SAFETY: a Linux-PAM handle has no thread affinity; the trait takes
// `&mut self` for every call, so the handle is never used concurrently.
// The conversation object is `Send` by the `Converse` bound.
unsafe impl Send for SystemHandle {}

fn cstring(s: &str) -> Result<CString, PamError> {
    CString::new(s).map_err(|_| PamError::new(PamErrorKind::Other(4), "string contains NUL"))
}

impl PamFactory for SystemPam {
    fn start(
        &self,
        service: &str,
        user: Option<&str>,
        conv: Box<dyn Converse>,
    ) -> Result<Box<dyn Pam>, PamError> {
        let service_c = cstring(service)?;
        let user_c = user.map(cstring).transpose()?;
        let confdir_c = match &self.confdir {
            Some(d) => Some(
                CString::new(d.as_os_str().as_encoded_bytes())
                    .map_err(|_| PamError::new(PamErrorKind::Other(4), "confdir contains NUL"))?,
            ),
            None => None,
        };
        let mut data = Box::new(ConvData { conv });
        let pam_conv = Box::new(ffi::PamConv {
            conv: Some(conversation),
            appdata_ptr: (&mut *data as *mut ConvData).cast::<c_void>(),
        });
        let mut pamh: *mut ffi::PamHandle = ptr::null_mut();
        let user_ptr = user_c.as_ref().map_or(ptr::null(), |u| u.as_ptr());
        // SAFETY: all pointers are valid NUL-terminated strings or null where
        // PAM allows null (user); `pam_conv` and `data` are boxed and stored
        // in the returned handle, so they live until `pam_end`.
        let rc = unsafe {
            match &confdir_c {
                Some(dir) => ffi::pam_start_confdir(
                    service_c.as_ptr(),
                    user_ptr,
                    &*pam_conv,
                    dir.as_ptr(),
                    &mut pamh,
                ),
                None => ffi::pam_start(service_c.as_ptr(), user_ptr, &*pam_conv, &mut pamh),
            }
        };
        if rc != ffi::PAM_SUCCESS || pamh.is_null() {
            if !pamh.is_null() {
                // SAFETY: a non-null handle from a failed start must still be
                // released; it is not used afterwards.
                unsafe { ffi::pam_end(pamh, rc) };
            }
            return Err(PamError::new(
                PamErrorKind::from_code(rc),
                format!("pam_start({service}) failed"),
            ));
        }
        Ok(Box::new(SystemHandle {
            pamh,
            last_status: ffi::PAM_SUCCESS,
            _pam_conv: pam_conv,
            _data: data,
        }))
    }
}

impl SystemHandle {
    fn check(&mut self, rc: c_int, what: &str) -> Result<(), PamError> {
        self.last_status = rc;
        if rc == ffi::PAM_SUCCESS {
            return Ok(());
        }
        // SAFETY: the handle is valid; pam_strerror returns a static or
        // handle-owned string that is copied immediately.
        let text = unsafe {
            let p = ffi::pam_strerror(self.pamh, rc);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        Err(PamError::new(
            PamErrorKind::from_code(rc),
            if text.is_empty() {
                format!("{what} failed")
            } else {
                format!("{what}: {text}")
            },
        ))
    }
}

impl Pam for SystemHandle {
    fn set_item(&mut self, item: Item<'_>) -> Result<(), PamError> {
        let (kind, value) = match item {
            Item::Tty(v) => (ffi::PAM_TTY, v),
            Item::RemoteHost(v) => (ffi::PAM_RHOST, v),
            Item::RemoteUser(v) => (ffi::PAM_RUSER, v),
            Item::User(v) => (ffi::PAM_USER, v),
        };
        let c = cstring(value)?;
        // SAFETY: string items are copied by PAM; the handle is valid.
        let rc = unsafe { ffi::pam_set_item(self.pamh, kind, c.as_ptr().cast::<c_void>()) };
        self.check(rc, "pam_set_item")
    }

    fn user(&self) -> Option<String> {
        let mut p: *const c_void = ptr::null();
        // SAFETY: PAM_USER is a C string owned by the handle; it is copied
        // before any further PAM call could change it.
        unsafe {
            if ffi::pam_get_item(self.pamh, ffi::PAM_USER, &mut p) != ffi::PAM_SUCCESS
                || p.is_null()
            {
                return None;
            }
            CStr::from_ptr(p.cast::<c_char>())
                .to_str()
                .ok()
                .map(str::to_owned)
        }
    }

    fn authenticate(&mut self, disallow_null: bool) -> Result<(), PamError> {
        let flags = if disallow_null {
            ffi::PAM_DISALLOW_NULL_AUTHTOK
        } else {
            0
        };
        // SAFETY: valid handle; the conversation data outlives the call.
        let rc = unsafe { ffi::pam_authenticate(self.pamh, flags) };
        self.check(rc, "pam_authenticate")
    }

    fn acct_mgmt(&mut self, disallow_null: bool) -> Result<(), PamError> {
        let flags = if disallow_null {
            ffi::PAM_DISALLOW_NULL_AUTHTOK
        } else {
            0
        };
        // SAFETY: valid handle.
        let rc = unsafe { ffi::pam_acct_mgmt(self.pamh, flags) };
        self.check(rc, "pam_acct_mgmt")
    }

    fn chauthtok(&mut self, expired_only: bool) -> Result<(), PamError> {
        let flags = if expired_only {
            ffi::PAM_CHANGE_EXPIRED_AUTHTOK
        } else {
            0
        };
        // SAFETY: valid handle.
        let rc = unsafe { ffi::pam_chauthtok(self.pamh, flags) };
        self.check(rc, "pam_chauthtok")
    }

    fn setcred(&mut self, action: CredAction) -> Result<(), PamError> {
        let flags = match action {
            CredAction::Establish => ffi::PAM_ESTABLISH_CRED,
            CredAction::Delete => ffi::PAM_DELETE_CRED,
            CredAction::Reinitialize => ffi::PAM_REINITIALIZE_CRED,
            CredAction::Refresh => ffi::PAM_REFRESH_CRED,
        };
        // SAFETY: valid handle.
        let rc = unsafe { ffi::pam_setcred(self.pamh, flags) };
        self.check(rc, "pam_setcred")
    }

    fn open_session(&mut self) -> Result<(), PamError> {
        // SAFETY: valid handle.
        let rc = unsafe { ffi::pam_open_session(self.pamh, 0) };
        self.check(rc, "pam_open_session")
    }

    fn close_session(&mut self) -> Result<(), PamError> {
        // SAFETY: valid handle.
        let rc = unsafe { ffi::pam_close_session(self.pamh, 0) };
        self.check(rc, "pam_close_session")
    }

    fn putenv(&mut self, name: &str, value: &str) -> Result<(), PamError> {
        if name.is_empty() || name.contains('=') {
            return Err(PamError::new(PamErrorKind::Other(29), "invalid name"));
        }
        let c = cstring(&format!("{name}={value}"))?;
        // SAFETY: PAM copies the string; valid handle.
        let rc = unsafe { ffi::pam_putenv(self.pamh, c.as_ptr()) };
        self.check(rc, "pam_putenv")
    }

    fn env(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        // SAFETY: pam_getenvlist returns a malloc'ed, NULL-terminated array
        // of malloc'ed strings that the caller owns; each entry is read once
        // and then freed together with the array.
        unsafe {
            let list = ffi::pam_getenvlist(self.pamh);
            if list.is_null() {
                return out;
            }
            let mut i = 0;
            loop {
                let entry = *list.add(i);
                if entry.is_null() {
                    break;
                }
                if let Ok(s) = CStr::from_ptr(entry).to_str() {
                    if let Some(pair) = split_env_entry(s) {
                        out.push(pair);
                    }
                }
                libc::free(entry.cast::<c_void>());
                i += 1;
            }
            libc::free(list.cast::<c_void>());
        }
        out
    }
}

impl Drop for SystemHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and released exactly once; the boxed
        // conversation data is dropped after this call returns.
        unsafe { ffi::pam_end(self.pamh, self.last_status) };
    }
}

/// Frees a partially filled response array after wiping the answers.
///
/// # Safety
/// `resp` must come from `calloc(n, size_of::<PamResponse>())` and every
/// non-null `resp` string from `malloc`.
unsafe fn free_responses(resp: *mut ffi::PamResponse, n: usize) {
    for i in 0..n {
        // SAFETY: i < n, inside the allocation (caller contract).
        let r = unsafe { &mut *resp.add(i) };
        if !r.resp.is_null() {
            // SAFETY: the string is NUL-terminated and owned by us.
            let len = unsafe { libc::strlen(r.resp) };
            // SAFETY: wiping `len` bytes of our own allocation.
            unsafe { std::slice::from_raw_parts_mut(r.resp.cast::<u8>(), len) }.zeroize();
            // SAFETY: allocated with malloc in `answer_to_c`.
            unsafe { libc::free(r.resp.cast::<c_void>()) };
            r.resp = ptr::null_mut();
        }
    }
    // SAFETY: allocated with calloc by the caller contract.
    unsafe { libc::free(resp.cast::<c_void>()) };
}

/// Copies an answer into a malloc'ed C string as PAM expects (PAM frees it).
fn answer_to_c(answer: &[u8]) -> Option<*mut c_char> {
    if answer.len() > ffi::PAM_MAX_RESP_SIZE || answer.contains(&0) {
        return None;
    }
    // SAFETY: malloc of len + 1 bytes; null is checked; the copy stays
    // inside the allocation and the terminator is written at index len.
    unsafe {
        let p = libc::malloc(answer.len() + 1).cast::<u8>();
        if p.is_null() {
            return None;
        }
        ptr::copy_nonoverlapping(answer.as_ptr(), p, answer.len());
        *p.add(answer.len()) = 0;
        Some(p.cast::<c_char>())
    }
}

/// The C conversation callback. PAM passes the `ConvData` pointer from
/// `pam_start` back as `appdata`.
unsafe extern "C" fn conversation(
    num_msg: c_int,
    msg: *mut *const ffi::PamMessage,
    resp: *mut *mut ffi::PamResponse,
    appdata: *mut c_void,
) -> c_int {
    if num_msg <= 0 || num_msg > ffi::PAM_MAX_NUM_MSG || msg.is_null() || resp.is_null() {
        return ffi::PAM_CONV_ERR;
    }
    if appdata.is_null() {
        return ffi::PAM_CONV_ERR;
    }
    let n = num_msg as usize;
    // SAFETY: appdata is the `ConvData` box registered in `start`, alive for
    // the whole transaction; PAM never runs two conversations at once.
    let data = unsafe { &mut *appdata.cast::<ConvData>() };
    // SAFETY: calloc for n responses; checked for null below.
    let replies = unsafe { libc::calloc(n, std::mem::size_of::<ffi::PamResponse>()) }
        .cast::<ffi::PamResponse>();
    if replies.is_null() {
        return ffi::PAM_BUF_ERR;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> bool {
        for i in 0..n {
            // SAFETY: Linux-PAM passes an array of `n` message pointers.
            let m = unsafe { *msg.add(i) };
            if m.is_null() {
                return false;
            }
            // SAFETY: m points to a valid pam_message for the call duration.
            let (style, text_ptr) = unsafe { ((*m).msg_style, (*m).msg) };
            let text = if text_ptr.is_null() {
                String::new()
            } else {
                // SAFETY: PAM message texts are NUL-terminated.
                unsafe { CStr::from_ptr(text_ptr) }
                    .to_string_lossy()
                    .into_owned()
            };
            let answer = match style {
                ffi::PAM_PROMPT_ECHO_OFF | ffi::PAM_PROMPT_ECHO_ON => {
                    let echo = style == ffi::PAM_PROMPT_ECHO_ON;
                    match data.conv.prompt(echo, &text) {
                        Ok(secret) => match answer_to_c(secret.expose()) {
                            Some(p) => p,
                            None => return false,
                        },
                        Err(_) => return false,
                    }
                }
                ffi::PAM_TEXT_INFO => {
                    if data.conv.info(&text).is_err() {
                        return false;
                    }
                    ptr::null_mut()
                }
                ffi::PAM_ERROR_MSG => {
                    if data.conv.error(&text).is_err() {
                        return false;
                    }
                    ptr::null_mut()
                }
                // Radio and binary prompts are Linux-PAM extensions that no
                // module in a desktop stack uses; refusing them is safer than
                // guessing an answer.
                _ => return false,
            };
            // SAFETY: i < n, inside the calloc'ed array.
            unsafe { (*replies.add(i)).resp = answer };
        }
        true
    }));
    if matches!(result, Ok(true)) {
        // SAFETY: resp is a valid out pointer; PAM takes ownership.
        unsafe { *resp = replies };
        ffi::PAM_SUCCESS
    } else {
        // SAFETY: `replies` and its strings were allocated above.
        unsafe { free_responses(replies, n) };
        ffi::PAM_CONV_ERR
    }
}
