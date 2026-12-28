//! Tries the backend by hand. Only for the separate test session:
//! `tools/linux-session.sh cargo run -p updraft-platform-linux --example desk -- look`
#![allow(clippy::print_stdout, clippy::unwrap_used, reason = "a tool for developers")]

#[cfg(target_os = "linux")]
fn main() {
    use std::time::{Duration, Instant};

    use updraft_core::Point;
    use updraft_platform::{Button, Capture, CaptureArea, Desktop, InputEvent, InputSink};

    tracing_subscriber::fmt().with_env_filter("updraft_platform_linux=debug").init();
    assert!(std::env::var_os("UPDRAFT_LAB").is_some(), "run it with tools/linux-session.sh");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let lab = std::path::PathBuf::from(std::env::var_os("UPDRAFT_LAB").unwrap());
    let timed = |what: &str, start: Instant| {
        println!("-- {what}: {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    };
    let start = Instant::now();
    let desk = updraft_platform_linux::Linux::new(&lab).unwrap();
    timed("connected", start);
    let mut rest = args.iter().map(String::as_str);
    while let Some(command) = rest.next() {
        let start = Instant::now();
        let mut number = || rest.next().unwrap().parse::<i32>().unwrap();
        match command {
            "wait" => std::thread::sleep(Duration::from_millis(number() as u64)),
            "allow" => println!("{:?}", desk.allow()),
            "windows" => {
                for w in desk.visible_windows().unwrap() {
                    println!("{w:?}");
                }
            }
            "open" => println!("{:?}", desk.open_app(rest.next().unwrap())),
            "look" => match desk.read_tree(Duration::from_millis(900)) {
                Ok(tree) => {
                    println!("{:?} url={:?} partial={}", tree.window, tree.url, tree.partial);
                    for e in &tree.elements {
                        let b = e.bounds;
                        println!(
                            "{:>10} {:5},{:5} {:4}x{:<4} {}{}{}{} {:?} {:?}",
                            e.role.label(),
                            b.x,
                            b.y,
                            b.w,
                            b.h,
                            if e.enabled { "" } else { "off " },
                            if e.focused { "focus " } else { "" },
                            if e.selected { "sel " } else { "" },
                            if e.password { "secret " } else { "" },
                            e.name,
                            e.value,
                        );
                    }
                    println!("{} elements", tree.elements.len());
                }
                Err(e) => println!("{e}"),
            },
            "speed" => {
                let mut times: Vec<f64> = (0..30)
                    .map(|_| {
                        let start = Instant::now();
                        let _ = desk.read_tree(Duration::from_millis(900));
                        start.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect();
                times.sort_by(f64::total_cmp);
                println!("read_tree p50 {:.1} p95 {:.1} ms", times[15], times[28]);
            }
            "click" => {
                let p = Point::new(number(), number());
                let events = [
                    InputEvent::Move(p),
                    InputEvent::Press(Button::Left),
                    InputEvent::Release(Button::Left),
                ];
                println!("{:?} at {:?}", desk.send_all(&events), desk.cursor());
            }
            "scroll" => {
                let to = Point::new(number(), number());
                println!("{:?}", desk.send_all(&[InputEvent::Move(to)]));
                let notches = number();
                for _ in 0..notches.abs() {
                    let step = InputEvent::Scroll { dx: 0, dy: notches.signum() };
                    println!("{:?}", desk.send_all(&[step]));
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            "down" => println!("{:?}", desk.send(&InputEvent::Press(Button::Left))),
            "up" => println!("{:?}", desk.send(&InputEvent::Release(Button::Left))),
            "keydown" => {
                println!("{:?}", desk.send(&InputEvent::KeyDown(updraft_platform::Key::Char('u'))))
            }
            "keyup" => {
                println!("{:?}", desk.send(&InputEvent::KeyUp(updraft_platform::Key::Char('u'))))
            }
            "chord" => {
                let chord: updraft_platform::Chord = rest.next().unwrap().parse().unwrap();
                let keys: Vec<_> = chord.modifiers.iter().copied().chain([chord.key]).collect();
                let down = keys.iter().map(|k| InputEvent::KeyDown(*k));
                let up = keys.iter().rev().map(|k| InputEvent::KeyUp(*k));
                println!("{:?}", desk.send_all(&down.chain(up).collect::<Vec<_>>()));
            }
            // With the clipboard, if the program in front needs that.
            "paste" => {
                let clip = desk.lend_clipboard(rest.next().unwrap()).unwrap();
                println!("needed: {}", clip.is_some());
                let v = [
                    InputEvent::KeyDown(updraft_platform::Key::Ctrl),
                    InputEvent::KeyDown(updraft_platform::Key::Char('v')),
                    InputEvent::KeyUp(updraft_platform::Key::Char('v')),
                    InputEvent::KeyUp(updraft_platform::Key::Ctrl),
                ];
                desk.send_all(&v).unwrap();
                println!("taken: {:?}", clip.map(|c| c.taken()));
            }
            "type" => {
                let keys: Vec<_> = rest.next().unwrap().chars().map(InputEvent::Char).collect();
                println!("{:?}", desk.send_all(&keys));
            }
            "shot" => {
                let frame = desk.capture(CaptureArea::FullDesktop).unwrap();
                println!("{frame:?}");
                let name = lab.join(rest.next().unwrap());
                let head = format!("P6 {} {} 255\n", frame.width, frame.height);
                std::fs::write(name, [head.as_bytes(), &frame.rgb].concat()).unwrap();
            }
            "watch" => {
                let began = Instant::now();
                let watcher = desk
                    .watch("ctrl+alt+backspace".parse().unwrap(), move |signal| {
                        println!("   {signal:?} at {} ms", began.elapsed().as_millis());
                    })
                    .unwrap();
                timed("watching", start);
                std::thread::sleep(Duration::from_millis(number() as u64));
                drop(watcher);
            }
            other => panic!("unknown: {other}"),
        }
        timed(command, start);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
