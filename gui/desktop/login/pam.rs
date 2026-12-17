//! PAM password check for the lock screen; libpam is dlopened. Blocking: call off the UI thread.

use std::ffi::{CStr, CString, c_char, c_int, c_void};

const PAM_SUCCESS: c_int = 0;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;
const PAM_NEW_AUTHTOK_REQD: c_int = 12;

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

type Conversation = unsafe extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conv {
    conversation: Conversation,
    data: *mut c_void,
}

type Start = unsafe extern "C" fn(*const c_char, *const c_char, *const Conv, *mut *mut c_void) -> c_int;
type Authenticate = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type AccountOk = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type End = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

struct Talk {
    password: CString,
    said: Option<String>,
}

unsafe extern "C" fn converse(count: c_int, messages: *mut *const Message, responses: *mut *mut Response, data: *mut c_void) -> c_int {
    if count <= 0 || messages.is_null() || responses.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    let talk = unsafe { &mut *(data as *mut Talk) };
    let all = unsafe { libc::calloc(count as usize, std::mem::size_of::<Response>()) as *mut Response };
    if all.is_null() {
        return PAM_BUF_ERR;
    }
    for i in 0..count as usize {
        // Linux-PAM passes an array of pointers, not a pointer to an array.
        let message = unsafe { &**messages.add(i) };
        let text = if message.text.is_null() { String::new() } else { unsafe { CStr::from_ptr(message.text) }.to_string_lossy().into_owned() };
        match message.style {
            PAM_PROMPT_ECHO_OFF | PAM_PROMPT_ECHO_ON => unsafe { (*all.add(i)).text = libc::strdup(talk.password.as_ptr()) },
            PAM_ERROR_MSG | PAM_TEXT_INFO if !text.trim().is_empty() => talk.said = Some(text.trim().to_string()),
            _ => {}
        }
    }
    unsafe { *responses = all };
    PAM_SUCCESS
}

fn library() -> Option<(Start, Authenticate, AccountOk, End)> {
    static OPENED: std::sync::OnceLock<Option<(usize, usize, usize, usize)>> = std::sync::OnceLock::new();
    let (start, authenticate, account, end) = (*OPENED.get_or_init(|| {
        let handle = [c"libpam.so.0", c"/run/current-system/sw/lib/libpam.so.0"].iter().map(|name| unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) }).find(|h| !h.is_null())?;
        let find = |name: &CStr| {
            let f = unsafe { libc::dlsym(handle, name.as_ptr()) };
            (!f.is_null()).then_some(f as usize)
        };
        Some((find(c"pam_start")?, find(c"pam_authenticate")?, find(c"pam_acct_mgmt")?, find(c"pam_end")?))
    }))?;
    unsafe { Some((std::mem::transmute::<usize, Start>(start), std::mem::transmute::<usize, Authenticate>(authenticate), std::mem::transmute::<usize, AccountOk>(account), std::mem::transmute::<usize, End>(end))) }
}

#[derive(Debug, PartialEq)]
pub enum Checked {
    Yes,
    No(Option<String>),
    Broken,
}

/// Also runs `pam_acct_mgmt` (expiry, lockout, allowed hours).
pub fn check(service: &str, login: &str, password: &str) -> Checked {
    if login.is_empty() {
        return Checked::Broken;
    }
    let Some((start, authenticate, account, end)) = library() else { return Checked::Broken };
    let (Ok(service), Ok(login), Ok(password)) = (CString::new(service), CString::new(login), CString::new(password)) else { return Checked::No(None) };
    let mut talk = Box::new(Talk { password, said: None });
    let conv = Conv { conversation: converse, data: (&mut *talk as *mut Talk).cast() };
    let mut handle: *mut c_void = std::ptr::null_mut();
    if unsafe { start(service.as_ptr(), login.as_ptr(), &conv, &mut handle) } != PAM_SUCCESS || handle.is_null() {
        return Checked::Broken;
    }
    let mut result = unsafe { authenticate(handle, 0) };
    if result == PAM_SUCCESS {
        result = unsafe { account(handle, 0) };
        // A password due for a change still unlocks: the lock screen can't change it, and
        // the person is already logged in.
        if result == PAM_NEW_AUTHTOK_REQD && service.as_bytes().starts_with(b"namios-lock") {
            result = PAM_SUCCESS;
        }
        if result != PAM_SUCCESS && talk.said.is_none() {
            talk.said = Some("This account can't be used right now.".into());
        }
    }
    unsafe { end(handle, result) };
    let mut bytes = std::mem::take(&mut talk.password).into_bytes();
    bytes.iter_mut().for_each(|b| *b = 0);
    if result == PAM_SUCCESS { Checked::Yes } else { Checked::No(talk.said.take()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_is_never_let_in() {
        assert_eq!(check("namios-lock", "", ""), Checked::Broken);
    }
}
