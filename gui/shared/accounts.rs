//! The user's picture and password hint via AccountsService, for the login and lock screens.
//! No password needed (polkit's change-own-user-data).

use std::path::PathBuf;

const ACCOUNTS: &str = "org.freedesktop.Accounts";
const USER: &str = "org.freedesktop.Accounts.User";

pub fn picture_of(login: &str) -> Option<PathBuf> {
    let path = std::path::Path::new("/var/lib/AccountsService/icons").join(login);
    std::fs::metadata(&path).is_ok_and(|m| m.len() > 0).then_some(path)
}

fn me() -> Result<(zbus::blocking::Connection, zbus::zvariant::OwnedObjectPath), String> {
    let login = std::env::var("USER").map_err(|_| "Couldn't find your account.".to_string())?;
    let conn = zbus::blocking::Connection::system().map_err(|e| e.to_string())?;
    let reply = conn.call_method(Some(ACCOUNTS), "/org/freedesktop/Accounts", Some(ACCOUNTS), "FindUserByName", &(login.as_str(),)).map_err(|_| "AccountsService isn't responding. Try again.".to_string())?;
    let path: zbus::zvariant::OwnedObjectPath = reply.body().deserialize().map_err(|e| e.to_string())?;
    Ok((conn, path))
}

fn call(method: &str, value: &str) -> Result<(), String> {
    let (conn, path) = me()?;
    conn.call_method(Some(ACCOUNTS), &path, Some(USER), method, &(value,)).map(|_| ()).map_err(|e| match e {
        zbus::Error::MethodError(_, Some(why), _) => why,
        e => e.to_string(),
    })
}

/// "" removes it.
pub fn set_picture(file: &str) -> Result<(), String> {
    call("SetIconFile", file)
}

/// Shown after three wrong passwords; "" clears it.
pub fn set_hint(hint: &str) -> Result<(), String> {
    call("SetPasswordHint", hint.trim())
}

pub fn hint() -> Option<String> {
    let (conn, path) = me().ok()?;
    let reply = conn.call_method(Some(ACCOUNTS), &path, Some("org.freedesktop.DBus.Properties"), "Get", &(USER, "PasswordHint")).ok()?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    String::try_from(value).ok()
}
