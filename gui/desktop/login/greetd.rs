//! greetd IPC client: JSON messages prefixed by a native-endian u32 length.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
pub enum Refused {
    Wrong,
    /// The right password, which has expired: greetd can't change it.
    Expired,
    Broken(String),
}

pub struct Greetd<S: Read + Write> {
    socket: S,
}

impl Greetd<UnixStream> {
    pub fn connect() -> Result<Self, Refused> {
        let path = std::env::var_os("GREETD_SOCK").ok_or_else(|| Refused::Broken("greetd isn't running this".into()))?;
        let socket = UnixStream::connect(path).map_err(|e| Refused::Broken(format!("greetd isn't answering ({e})")))?;
        let _ = socket.set_read_timeout(Some(Duration::from_secs(60)));
        Ok(Greetd { socket })
    }
}

impl<S: Read + Write> Greetd<S> {
    #[cfg(test)]
    pub fn over(socket: S) -> Self {
        Greetd { socket }
    }

    fn ask(&mut self, message: Value) -> Result<Value, Refused> {
        let broken = |e: std::io::Error| Refused::Broken(format!("greetd stopped answering ({e})"));
        let body = message.to_string().into_bytes();
        self.socket.write_all(&(body.len() as u32).to_ne_bytes()).map_err(broken)?;
        self.socket.write_all(&body).map_err(broken)?;
        self.socket.flush().map_err(broken)?;
        let mut length = [0u8; 4];
        self.socket.read_exact(&mut length).map_err(broken)?;
        let length = u32::from_ne_bytes(length) as usize;
        if length > 1 << 20 {
            return Err(Refused::Broken("greetd said too much".into()));
        }
        let mut body = vec![0u8; length];
        self.socket.read_exact(&mut body).map_err(broken)?;
        serde_json::from_slice(&body).map_err(|e| Refused::Broken(format!("greetd said something unclear ({e})")))
    }

    /// Doesn't start the session; on failure cancels it so a new attempt can begin.
    pub fn log_in(&mut self, login: &str, password: &str) -> Result<(), Refused> {
        let mut said = self.ask(json!({ "type": "create_session", "username": login }))?;
        for _ in 0..16 {
            match said["type"].as_str() {
                Some("success") => return Ok(()),
                Some("auth_message") => {
                    let answer = match said["auth_message_type"].as_str() {
                        Some("secret") => Some(password),
                        Some("visible") => Some(login),
                        _ => None,
                    };
                    said = self.ask(json!({ "type": "post_auth_message_response", "response": answer }))?;
                }
                _ => {
                    let wrong = said["error_type"] == "auth_error";
                    let why = said["description"].as_str().unwrap_or("greetd couldn't log them in").to_string();
                    let _ = self.ask(json!({ "type": "cancel_session" }));
                    return Err(if why.contains("NEW_AUTHTOK_REQD") { Refused::Expired } else if wrong { Refused::Wrong } else { Refused::Broken(why) });
                }
            }
        }
        let _ = self.ask(json!({ "type": "cancel_session" }));
        Err(Refused::Broken("PAM asked too many questions".into()))
    }

    /// greetd runs it once the greeter exits.
    pub fn start(&mut self, command: &[String], env: &[String]) -> Result<(), Refused> {
        // systemd-cat keeps niri-session's output off the screen between greeter and desktop.
        let name = command.first().map(|c| c.rsplit('/').next().unwrap_or(c).to_string()).unwrap_or_default();
        let command: Vec<String> = ["/run/current-system/sw/bin/systemd-cat".into(), "-t".into(), name].into_iter().chain(command.iter().cloned()).collect();
        let said = self.ask(json!({ "type": "start_session", "cmd": command, "env": env }))?;
        if said["type"] == "success" {
            return Ok(());
        }
        let why = said["description"].as_str().unwrap_or("greetd couldn't start the desktop").to_string();
        let _ = self.ask(json!({ "type": "cancel_session" }));
        Err(Refused::Broken(why))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    fn greetd(password: &'static str, ask_name_too: bool) -> (UnixStream, std::thread::JoinHandle<Vec<Value>>) {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let heard = std::thread::spawn(move || {
            let mut heard = Vec::new();
            let mut asked = 0;
            loop {
                let mut length = [0u8; 4];
                if theirs.read_exact(&mut length).is_err() {
                    return heard;
                }
                let mut body = vec![0u8; u32::from_ne_bytes(length) as usize];
                theirs.read_exact(&mut body).unwrap();
                let message: Value = serde_json::from_slice(&body).unwrap();
                let answer = match message["type"].as_str().unwrap() {
                    "create_session" if ask_name_too => json!({ "type": "auth_message", "auth_message_type": "visible", "auth_message": "login:" }),
                    "create_session" => json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password:" }),
                    "post_auth_message_response" if asked == 0 && ask_name_too => {
                        asked += 1;
                        json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password:" })
                    }
                    "post_auth_message_response" if message["response"] == password => json!({ "type": "success" }),
                    "post_auth_message_response" => json!({ "type": "error", "error_type": "auth_error", "description": "pam_authenticate: AUTH_ERR" }),
                    "start_session" | "cancel_session" => json!({ "type": "success" }),
                    _ => json!({ "type": "error", "error_type": "error", "description": "?" }),
                };
                heard.push(message);
                let body = answer.to_string().into_bytes();
                theirs.write_all(&(body.len() as u32).to_ne_bytes()).unwrap();
                theirs.write_all(&body).unwrap();
            }
        });
        (ours, heard)
    }

    #[test]
    fn the_right_password_logs_in_and_starts_the_desktop() {
        let (socket, heard) = greetd("test", false);
        let mut g = Greetd::over(socket);
        assert_eq!(g.log_in("ada", "test"), Ok(()));
        assert_eq!(g.start(&["niri-session".into()], &["XDG_SESSION_TYPE=wayland".into()]), Ok(()));
        drop(g);
        let heard = heard.join().unwrap();
        assert_eq!(heard[0], json!({ "type": "create_session", "username": "ada" }));
        assert_eq!(heard[1], json!({ "type": "post_auth_message_response", "response": "test" }));
        assert_eq!(heard[2], json!({ "type": "start_session", "cmd": ["/run/current-system/sw/bin/systemd-cat", "-t", "niri-session", "niri-session"], "env": ["XDG_SESSION_TYPE=wayland"] }));
    }

    #[test]
    fn a_wrong_one_is_refused_and_the_session_cancelled() {
        let (socket, heard) = greetd("test", false);
        let mut g = Greetd::over(socket);
        assert_eq!(g.log_in("ada", "nope"), Err(Refused::Wrong));
        assert_eq!(g.log_in("ada", "test"), Ok(()));
        drop(g);
        let heard = heard.join().unwrap();
        assert_eq!(heard[2], json!({ "type": "cancel_session" }));
    }

    #[test]
    fn an_expired_one_is_told_apart() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let greetd = std::thread::spawn(move || {
            let mut s = theirs;
            for answer in [json!({ "type": "error", "error_type": "auth_error", "description": "pam_acct_mgmt: NEW_AUTHTOK_REQD" }), json!({ "type": "success" })] {
                let mut length = [0u8; 4];
                s.read_exact(&mut length).unwrap();
                s.read_exact(&mut vec![0u8; u32::from_ne_bytes(length) as usize]).unwrap();
                let body = answer.to_string().into_bytes();
                s.write_all(&(body.len() as u32).to_ne_bytes()).unwrap();
                s.write_all(&body).unwrap();
            }
        });
        assert_eq!(Greetd::over(ours).log_in("ada", "old"), Err(Refused::Expired));
        greetd.join().unwrap();
    }

    #[test]
    fn their_name_is_said_where_pam_asks_for_it_shown() {
        let (socket, heard) = greetd("test", true);
        let mut g = Greetd::over(socket);
        assert_eq!(g.log_in("anna", "test"), Ok(()));
        drop(g);
        let heard = heard.join().unwrap();
        assert_eq!(heard[1]["response"], "anna");
        assert_eq!(heard[2]["response"], "test");
    }
}
