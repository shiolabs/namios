//! Whether a text field is in use, as niri says it to an input method: when to show the on-screen
//! keyboard. It types nothing itself (`keyboard`), and there's one input method at a time: with
//! fcitx or IBus running it hears nothing.

use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use wayland_client::protocol::{wl_callback, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, globals};
use wayland_protocols_misc::zwp_input_method_v2::client::{zwp_input_method_manager_v2::ZwpInputMethodManagerV2, zwp_input_method_v2};

struct Heard {
    say: UnboundedSender<bool>,
    /// Said since the last `done`.
    next: Option<bool>,
    over: bool,
}

/// Stops listening, so another input method can start.
pub struct Listening {
    connection: Connection,
    queue: QueueHandle<Heard>,
    method: zwp_input_method_v2::ZwpInputMethodV2,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.method.destroy();
        // Its answer ends the thread.
        self.connection.display().sync(&self.queue, ());
        let _ = self.connection.flush();
    }
}

pub fn listen() -> anyhow::Result<(Listening, UnboundedReceiver<bool>)> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = globals::registry_queue_init::<Heard>(&connection)?;
    let handle = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ())?;
    let manager: ZwpInputMethodManagerV2 = globals.bind(&handle, 1..=1, ())?;
    let method = manager.get_input_method(&seat, &handle, ());
    connection.flush()?;
    let (say, hear) = mpsc::unbounded();
    std::thread::Builder::new().name("text focus".into()).spawn(move || {
        let mut heard = Heard { say, next: None, over: false };
        while !heard.over && queue.blocking_dispatch(&mut heard).is_ok() {}
    })?;
    Ok((Listening { connection, queue: handle, method }, hear))
}

impl Dispatch<zwp_input_method_v2::ZwpInputMethodV2, ()> for Heard {
    fn event(state: &mut Self, _: &zwp_input_method_v2::ZwpInputMethodV2, event: zwp_input_method_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use zwp_input_method_v2::Event;
        match event {
            Event::Activate => state.next = Some(true),
            Event::Deactivate => state.next = Some(false),
            Event::Done => {
                if let Some(on) = state.next.take() {
                    let _ = state.say.unbounded_send(on);
                }
            }
            // Another input method runs.
            Event::Unavailable => state.over = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Heard {
    fn event(state: &mut Self, _: &wl_callback::WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        state.over = true;
    }
}

impl Dispatch<wl_registry::WlRegistry, globals::GlobalListContents> for Heard {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &globals::GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Heard: ignore wl_seat::WlSeat);
delegate_noop!(Heard: ZwpInputMethodManagerV2);
