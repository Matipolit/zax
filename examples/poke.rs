//! Input for a headless KWin, through `org_kde_kwin_fake_input`: for measuring and checking zax
//! on a real compositor where no person types. KWin lets a client use it only if a desktop file
//! names this binary and the interface (`tools/latency.sh` writes one).
//!
//!   poke move X Y | click | rclick | press | release | key CODE | down CODE | up CODE | pace MS | type TEXT | wheel DY | sleep MS ...
//!
//! `move` is absolute, in the compositor's logical pixels; `key` an evdev code, pressed and
//! released (`down` and `up` hold one, a modifier); `type` only lowercase letters and spaces (a US
//! layout), `pace` milliseconds apart (30 unless told).

use std::time::Duration;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput as FakeInput;

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore FakeInput);

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

/// The evdev code of a lowercase letter or a space on a US layout.
fn code(c: char) -> Option<u32> {
    const ROWS: [(&str, u32); 3] = [("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)];
    if c == ' ' {
        return Some(57);
    }
    ROWS.iter().find_map(|(row, first)| row.find(c).map(|i| first + i as u32))
}

fn main() {
    let conn = Connection::connect_to_env().expect("a Wayland display");
    let (globals, mut queue) = registry_queue_init::<State>(&conn).unwrap();
    let qh = queue.handle();
    let fake: FakeInput = globals.bind(&qh, 4..=5, ()).expect("org_kde_kwin_fake_input (is this binary allowed?)");
    fake.authenticate("zax poke".into(), "measuring".into());
    let mut args = std::env::args().skip(1);
    let mut pace = 30;
    let flush = |queue: &mut wayland_client::EventQueue<State>| {
        queue.roundtrip(&mut State).unwrap();
    };
    let key = |code: u32| {
        fake.keyboard_key(code, 1);
        fake.keyboard_key(code, 0);
    };
    while let Some(cmd) = args.next() {
        match cmd.as_str() {
            "move" => {
                let x: f64 = args.next().unwrap().parse().unwrap();
                let y: f64 = args.next().unwrap().parse().unwrap();
                fake.pointer_motion_absolute(x, y);
            }
            // The right button: a context menu.
            "rclick" => {
                fake.button(BTN_RIGHT, 1);
                fake.button(BTN_RIGHT, 0);
            }
            "click" => {
                fake.button(BTN_LEFT, 1);
                fake.button(BTN_LEFT, 0);
            }
            "press" => fake.button(BTN_LEFT, 1),
            "release" => fake.button(BTN_LEFT, 0),
            "key" => key(args.next().unwrap().parse().unwrap()),
            "down" => fake.keyboard_key(args.next().unwrap().parse().unwrap(), 1),
            "up" => fake.keyboard_key(args.next().unwrap().parse().unwrap(), 0),
            "pace" => pace = args.next().unwrap().parse().unwrap(),
            "type" => {
                for c in args.next().unwrap().chars() {
                    if let Some(k) = code(c) {
                        key(k);
                        flush(&mut queue);
                        std::thread::sleep(Duration::from_millis(pace));
                    }
                }
            }
            // The wheel, vertically: positive scrolls down, in the compositor's units (15 a notch).
            "wheel" => fake.axis(0, args.next().unwrap().parse().unwrap()),
            "sleep" => std::thread::sleep(Duration::from_millis(args.next().unwrap().parse().unwrap())),
            other => panic!("poke: what is {other:?}?"),
        }
        flush(&mut queue);
    }
}
