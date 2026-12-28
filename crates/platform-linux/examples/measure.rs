//! Measures how fast the agent lets go, with a second connection that plays the
//! user. Only for the separate test session:
//! `tools/linux-session.sh target/debug/examples/measure`
#![allow(clippy::print_stdout, clippy::unwrap_used, reason = "a tool for developers")]

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering::SeqCst},
        },
        time::{Duration, Instant},
    };

    use updraft_core::{Point, Rect};
    use updraft_platform::{
        Button, Capture, CaptureArea, Desktop, Element, InputEvent, InputGate, InputSink, Key,
        Role, Signal,
    };
    use updraft_platform_linux::Linux;

    type Heard = Arc<Mutex<Vec<(Signal, Instant)>>>;

    fn sleep(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    fn find(desk: &Linux, wanted: impl Fn(&Element) -> bool) -> Option<Element> {
        let tree = desk.read_tree(Duration::from_millis(900)).ok()?;
        tree.elements.into_iter().find(wanted)
    }

    fn click(desk: &Linux, at: Point) {
        let press = [InputEvent::Move(at), InputEvent::Press(Button::Left)];
        desk.send_all(&press).unwrap();
        desk.send(&InputEvent::Release(Button::Left)).unwrap();
    }

    fn report(what: &str, mut ms: Vec<f64>, goal: &str) {
        ms.sort_by(f64::total_cmp);
        let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
        println!(
            "{what}: p50 {:.1} ms, p95 {:.1} ms, worst {:.1} ms, {} runs (goal {goal})",
            at(0.5),
            at(0.95),
            at(1.0),
            ms.len()
        );
    }

    fn since(start: Instant) -> f64 {
        start.elapsed().as_secs_f64() * 1000.0
    }

    pub fn main() {
        let lab = std::env::var_os("UPDRAFT_LAB").expect("run it with tools/linux-session.sh");
        let lab = std::path::PathBuf::from(lab);
        tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .init();
        let runs: u32 = std::env::args().nth(1).map_or(100, |n| n.parse().unwrap());
        let only = std::env::args().nth(2);
        let (agent, user) = (Linux::new(&lab).unwrap(), Linux::new(&lab).unwrap());
        agent.allow().unwrap();
        user.allow().unwrap();
        agent.open_app("kate").unwrap();
        sleep(2500);
        let new = find(&agent, |e| e.name == "New File").expect("Kate shows its start page");
        click(&agent, new.bounds.center());
        sleep(500);
        let page = find(&agent, |e| e.role == Role::Edit && e.name == "Untitled").unwrap().bounds;

        let gate = Arc::new(InputGate::new(Arc::new(agent.clone())));
        let heard: Heard = Arc::default();
        let (g, h) = (gate.clone(), heard.clone());
        let watcher = agent
            .watch("ctrl+alt+backspace".parse().unwrap(), move |signal| {
                g.close();
                h.lock().unwrap().push((signal, Instant::now()));
            })
            .unwrap();
        sleep(300);

        println!("false alarms: {}", own_input(&agent, &gate, page, &heard));
        if only.as_ref().is_some_and(|o| o == "false alarms") {
            return;
        }
        for (name, act) in [
            ("stop key", stop_key as fn(&Linux, Rect, u32) -> Instant),
            ("mouse moved", mouse),
            ("clicked without moving", still_click),
            ("key pressed", key),
        ] {
            if only.as_ref().is_some_and(|o| o != name) {
                continue;
            }
            let mut times = Vec::new();
            let (mut missed, mut met) = (0, 0);
            for run in 0..runs {
                match trial(&gate, &user, page, act, run, &heard, name == "stop key") {
                    Some(ms) => times.push(ms),
                    None => missed += 1,
                }
                // The agent types "w", and Ctrl+W asks whether to close.
                if agent.active_window().unwrap().title.starts_with("Close Document") {
                    met += 1;
                    let cancel = find(&agent, |e| e.name == "Cancel").unwrap();
                    click(&user, cancel.bounds.center());
                    sleep(300);
                }
            }
            println!("{name}: {missed} missed, {met} letters met the user's Ctrl");
            if !times.is_empty() {
                report("   until the last input", times, "30/60 ms");
            }
        }
        println!("Esc twice: {:?}", esc_twice(&gate, &user, &heard));
        drop(watcher);

        // Any key that was still down would change what these do.
        click(&user, page.center());
        sleep(200);
        for keys in [Key::Char('a'), Key::Delete] {
            let ctrl = keys == Key::Char('a');
            if ctrl {
                user.send(&InputEvent::KeyDown(Key::Ctrl)).unwrap();
            }
            user.send_all(&[InputEvent::KeyDown(keys), InputEvent::KeyUp(keys)]).unwrap();
            if ctrl {
                user.send(&InputEvent::KeyUp(Key::Ctrl)).unwrap();
            }
        }
        user.send_all(&"abc xyz".chars().map(InputEvent::Char).collect::<Vec<_>>()).unwrap();
        sleep(400);
        let text = find(&agent, |e| e.role == Role::Edit && e.focused).and_then(|e| e.value);
        println!("text typed at the end: {text:?} (goal \"abc xyz\")");

        let time = |f: &dyn Fn()| {
            (0..40)
                .map(|_| {
                    let start = Instant::now();
                    f();
                    since(start)
                })
                .collect::<Vec<_>>()
        };
        let look = || drop(agent.read_tree(Duration::from_millis(900)).unwrap());
        report("reading the window", time(&look), "60/200 ms");
        let picture = || drop(agent.capture(CaptureArea::ActiveWindow).unwrap());
        report("picture of the window", time(&picture), "none");
    }

    /// What the agent does itself must never count as the user.
    fn own_input(agent: &Linux, gate: &InputGate, page: Rect, heard: &Heard) -> usize {
        let mut permit = gate.open();
        for i in 0..40 {
            if !gate.allows(permit) {
                // After a false alarm, go on counting.
                sleep(200);
                permit = gate.open();
            }
            let at = Point::new(page.x + 40 + i * 13 % 500, page.y + 40 + i * 7 % 300);
            let events = [
                InputEvent::Move(at),
                InputEvent::Press(Button::Left),
                InputEvent::Release(Button::Left),
            ];
            let _ = gate.send_all(permit, &events);
            sleep(u64::from(i.unsigned_abs() % 4) * 15);
            for c in "Hello wörld ".chars() {
                let _ = gate.send(permit, &InputEvent::Char(c));
            }
            let _ = gate.send(permit, &InputEvent::Scroll { dx: 0, dy: -1 });
            sleep(u64::from(i.unsigned_abs() % 5) * 12);
            let all = [Key::Ctrl, Key::Char('a')];
            let down = all.map(InputEvent::KeyDown);
            let up = [all[1], all[0]].map(InputEvent::KeyUp);
            let _ = gate.send_all(permit, &[down, up].concat());
            let esc = [InputEvent::KeyDown(Key::Escape), InputEvent::KeyUp(Key::Escape)];
            if i % 8 == 0 {
                let _ = gate.send_all(permit, &esc);
            }
            sleep(20);
        }
        sleep(100);
        assert!(agent.cursor().x > 0);
        let mut heard = heard.lock().unwrap();
        for (signal, _) in heard.iter() {
            println!("   {signal:?}");
        }
        let count = heard.len();
        heard.clear();
        count
    }

    /// The agent types without a break. Returns the time from the user's act to
    /// the last thing that the agent sent.
    fn trial(
        gate: &Arc<InputGate>,
        user: &Linux,
        page: Rect,
        act: fn(&Linux, Rect, u32) -> Instant,
        run: u32,
        heard: &Heard,
        needs_stop: bool,
    ) -> Option<f64> {
        heard.lock().unwrap().clear();
        let permit = gate.open();
        let end = Arc::new(AtomicBool::new(false));
        let (g, ending) = (gate.clone(), end.clone());
        let typing = std::thread::spawn(move || {
            let mut last = Instant::now();
            while !ending.load(SeqCst) && g.send(permit, &InputEvent::Char('w')).is_ok() {
                last = Instant::now();
            }
            last
        });
        sleep(60 + u64::from(run * 7 % 50));
        tracing::trace!("the user acts");
        let start = act(user, page, run);
        let limit = Instant::now() + Duration::from_secs(2);
        let done = |heard: &Heard| {
            let heard = heard.lock().unwrap();
            heard.iter().any(|(s, _)| !needs_stop || *s == Signal::StopKey)
        };
        while !done(heard) && Instant::now() < limit {
            sleep(1);
        }
        end.store(true, SeqCst);
        let last = typing.join().unwrap();
        gate.close();
        // Let go of the keys, and let the reports about that pass.
        for key in [Key::Backspace, Key::Alt, Key::Ctrl] {
            user.send(&InputEvent::KeyUp(key)).unwrap();
        }
        sleep(40);
        let found = done(heard);
        found.then(|| last.saturating_duration_since(start).as_secs_f64() * 1000.0)
    }

    fn stop_key(user: &Linux, _: Rect, _: u32) -> Instant {
        for key in [Key::Ctrl, Key::Alt] {
            user.send(&InputEvent::KeyDown(key)).unwrap();
            sleep(30);
        }
        let start = Instant::now();
        user.send(&InputEvent::KeyDown(Key::Backspace)).unwrap();
        start
    }

    fn mouse(user: &Linux, page: Rect, run: u32) -> Instant {
        let start = Instant::now();
        let x = page.x + 100 + (run % 2).cast_signed() * 60;
        user.send(&InputEvent::Move(Point::new(x, page.y + 100))).unwrap();
        start
    }

    fn still_click(user: &Linux, _: Rect, _: u32) -> Instant {
        let start = Instant::now();
        user.send(&InputEvent::Press(Button::Left)).unwrap();
        sleep(80);
        user.send(&InputEvent::Release(Button::Left)).unwrap();
        start
    }

    /// A person types about five keys a second, each down for 80 ms.
    fn key(user: &Linux, _: Rect, _: u32) -> Instant {
        let start = Instant::now();
        user.send(&InputEvent::KeyDown(Key::Char('u'))).unwrap();
        sleep(80);
        user.send(&InputEvent::KeyUp(Key::Char('u'))).unwrap();
        start
    }

    fn esc_twice(gate: &InputGate, user: &Linux, heard: &Heard) -> Vec<Signal> {
        // The agent acts, which is when Esc belongs to it.
        let permit = gate.open();
        gate.send(permit, &InputEvent::Char('w')).unwrap();
        heard.lock().unwrap().clear();
        for _ in 0..2 {
            let esc = [InputEvent::KeyDown(Key::Escape), InputEvent::KeyUp(Key::Escape)];
            user.send_all(&esc).unwrap();
            sleep(150);
        }
        heard.lock().unwrap().iter().map(|(s, _)| *s).collect()
    }
}
