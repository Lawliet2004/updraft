//! Plays the user of the real app: opens the bar with its shortcut, types
//! commands into it and checks what really happened on the desktop. A second
//! connection sends the input, so for the app it is the user's.
//! Run it with `tools/linux-app-test.sh`.
#![allow(clippy::print_stdout, clippy::unwrap_used, reason = "a tool for developers")]

#[cfg(target_os = "linux")]
mod user {
    use std::{
        path::PathBuf,
        thread::sleep,
        time::{Duration, Instant, SystemTime},
    };

    use updraft_core::Point;
    use updraft_platform::{
        Button, Capture, CaptureArea, Chord, Desktop, InputEvent, InputSink, WindowInfo,
    };
    use updraft_platform_linux::Linux;

    type Check = Result<(), String>;

    pub struct User {
        desk: Linux,
        lab: PathBuf,
        passed: u32,
        failed: u32,
        /// From Enter to the first action, in milliseconds.
        delays: Vec<f64>,
        /// From the shortcut until the bar has the keyboard.
        opens: Vec<f64>,
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn until(limit: u64, mut done: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < ms(limit) {
            if done() {
                return true;
            }
            sleep(ms(20));
        }
        done()
    }

    fn want(ok: bool, problem: impl Into<String>) -> Check {
        if ok { Ok(()) } else { Err(problem.into()) }
    }

    impl User {
        pub fn new() -> Self {
            let lab = std::env::var_os("UPDRAFT_LAB").expect("run it with tools/linux-app-test.sh");
            let lab = PathBuf::from(lab);
            let own = lab.join("user");
            std::fs::create_dir_all(&own).unwrap();
            let desk = Linux::new(&own).unwrap();
            desk.allow().unwrap();
            Self { desk, lab, passed: 0, failed: 0, delays: Vec::new(), opens: Vec::new() }
        }

        fn keys(&self, chord: &str) {
            let chord: Chord = chord.parse().unwrap();
            let keys: Vec<_> = chord.modifiers.iter().copied().chain([chord.key]).collect();
            let down = keys.iter().map(|k| InputEvent::KeyDown(*k));
            let up = keys.iter().rev().map(|k| InputEvent::KeyUp(*k));
            self.desk.send_all(&down.chain(up).collect::<Vec<_>>()).unwrap();
        }

        fn log(&self) -> String {
            std::fs::read_to_string(self.lab.join("app.log")).unwrap()
        }

        /// Every state so far, with its time of day in milliseconds.
        fn states(&self) -> Vec<(f64, String)> {
            let time = |line: &str| {
                let clock = line.split_once('T')?.1.split_once('Z')?.0;
                let mut parts = clock.split(':').map(|p| p.parse::<f64>().ok());
                let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
                Some(((h * 60.0 + m) * 60.0 + s) * 1000.0)
            };
            let state =
                |line: &str| Some((time(line)?, line.split_once("state: ")?.1.trim().to_owned()));
            self.log().lines().filter_map(state).collect()
        }

        fn wait_state(&self, from: usize, wanted: &[&str], limit: u64) -> Check {
            let found = until(limit, || {
                self.states()[from..].iter().any(|(_, s)| wanted.contains(&s.as_str()))
            });
            want(found, format!("no {wanted:?} in {:?}", &self.states()[from..]))
        }

        fn front(&self) -> Option<WindowInfo> {
            self.desk.active_window().ok()
        }

        fn is_front(&self, app: &str) -> bool {
            self.front().is_some_and(|w| w.app == app)
        }

        fn bar(&self) -> Option<WindowInfo> {
            let all = self.desk.visible_windows().ok()?;
            all.into_iter().find(|w| w.app == "updraft-desktop" && w.bounds.w <= 700)
        }

        /// Types a command into the bar, without waiting for the end.
        fn enter(&mut self, text: &str) -> Result<usize, String> {
            let start = Instant::now();
            self.keys("ctrl+alt+space");
            want(until(2_000, || self.is_front("updraft-desktop")), "the bar has no focus")?;
            self.opens.push(start.elapsed().as_secs_f64() * 1000.0);
            sleep(ms(30));
            let text: Vec<_> = text.chars().map(InputEvent::Char).collect();
            self.desk.send_all(&text).map_err(|e| e.to_string())?;
            sleep(ms(100));
            let before = self.states().len();
            let day = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap();
            let sent = day.as_secs_f64() % 86_400.0 * 1000.0;
            self.keys("enter");
            self.wait_state(
                before,
                &["Acting", "NeedsApproval", "Finished", "Failed", "Idle"],
                3_000,
            )?;
            if let Some((at, _)) = self.states()[before..].iter().find(|(_, s)| s == "Acting") {
                self.delays.push(at - sent);
            }
            Ok(before)
        }

        fn say(&mut self, text: &str) -> Check {
            let before = self.enter(text)?;
            self.wait_state(before, &["Finished", "Failed", "UserControl", "Paused"], 12_000)?;
            let end = self.states().last().unwrap().1.clone();
            want(end == "Finished", format!("it ended as {end}"))?;
            // The bar gave the focus back.
            want(until(1_000, || !self.is_front("updraft-desktop")), "the bar kept the focus")
        }

        fn test(&mut self, name: &str, run: impl FnOnce(&mut Self) -> Check) {
            let start = Instant::now();
            let result = run(self);
            let took = start.elapsed().as_millis();
            match result {
                Ok(()) => {
                    self.passed += 1;
                    println!("ok      {took:>5} ms  {name}");
                }
                Err(e) => {
                    self.failed += 1;
                    println!("FAILED  {took:>5} ms  {name}: {e}");
                    self.picture(&format!("failed-{}", name.replace([' ', '/', ','], "-")));
                }
            }
        }

        /// For a person to look at later.
        fn picture(&self, name: &str) {
            let Some(dir) = std::env::var_os("UPDRAFT_PICTURES") else { return };
            let Ok(frame) = self.desk.capture(CaptureArea::FullDesktop) else { return };
            let head = format!("P6 {} {} 255\n", frame.width, frame.height);
            let path = PathBuf::from(dir).join(format!("{name}.ppm"));
            std::fs::write(path, [head.as_bytes(), &frame.rgb].concat()).unwrap();
        }

        /// Finds a button of the bar by its label and clicks on it.
        fn click_in_bar(&self, label: &str) -> Check {
            self.keys("ctrl+alt+space");
            want(until(2_000, || self.is_front("updraft-desktop")), "the bar has no focus")?;
            let mut names = Vec::new();
            let mut place = None;
            until(1_500, || {
                let elements = self.desk.read_tree(ms(900)).map(|t| t.elements).unwrap_or_default();
                place = elements.iter().find(|e| e.name == label).map(|e| e.bounds);
                names = elements.into_iter().map(|e| e.name).collect();
                place.is_some()
            });
            let b = place.ok_or_else(|| format!("no {label:?} in {names:?}"))?;
            let p = Point::new(b.x + b.w / 2, b.y + b.h / 2);
            let click = [
                InputEvent::Move(p),
                InputEvent::Press(Button::Left),
                InputEvent::Release(Button::Left),
            ];
            self.desk.send_all(&click).map_err(|e| e.to_string())
        }

        /// The command must change the saved text of the document. Saving over
        /// a file needs an approval.
        fn text_is(&mut self, wanted: &str) -> Check {
            let from = self.enter("save")?;
            self.wait_state(from, &["NeedsApproval"], 2_000)?;
            self.click_in_bar("Approve")?;
            self.wait_state(from, &["Finished"], 3_000)?;
            let path = self.lab.join("home/notes.txt");
            let read = || std::fs::read_to_string(&path).unwrap_or_default();
            let ok = until(1_500, || read().trim_end() == wanted);
            want(ok, format!("the file holds {:?}", read().trim_end()))
        }

        /// The command must change what the window with the long text shows.
        fn changes_picture(&mut self, command: &str) -> Check {
            let title = self.front().map(|w| w.title).unwrap_or_default();
            want(title.contains("long.txt"), format!("{title:?} is in front"))?;
            let before = self.desk.capture(CaptureArea::FullDesktop).map_err(|e| e.to_string())?;
            let area = self.front().ok_or("no window")?.bounds;
            self.say(command)?;
            let differs = || {
                let Ok(now) = self.desk.capture(CaptureArea::FullDesktop) else { return false };
                let scale = f64::from(now.width) / f64::from(now.area.w);
                let px = |v: i32| (f64::from(v) * scale) as usize;
                // The middle of the window: no title bar, no blinking cursor.
                let rows = px(area.y + area.h / 3)..px(area.y + area.h * 2 / 3);
                let row = |f: &[u8], y: usize| {
                    let start = (y * now.width as usize + px(area.x + area.w / 20)) * 3;
                    f[start..start + px(area.w * 3 / 4) * 3].to_vec()
                };
                let changed = rows.filter(|y| row(&before.rgb, *y) != row(&now.rgb, *y));
                changed.count() > 30
            };
            want(until(1_500, differs), "nothing changed in the window")
        }

        fn edit(&mut self) {
            self.test("select all, copy, go to the bottom, paste, save", |u| {
                for c in ["select all", "copy", "go to the bottom", "paste"] {
                    u.say(c)?;
                }
                u.text_is("one twoone two")
            });
            self.test("undo", |u| {
                u.say("undo")?;
                u.text_is("one two")
            });
            self.test("redo", |u| {
                u.say("redo")?;
                u.text_is("one twoone two")
            });
            self.test("cut", |u| {
                u.say("select all")?;
                u.say("cut")?;
                u.text_is("")
            });
            self.test("paste it, please", |u| {
                u.say("Paste it, please.")?;
                u.text_is("one twoone two")
            });
            self.test("go to the top, paste", |u| {
                u.say("go to the top")?;
                u.say("paste")?;
                u.text_is("one twoone twoone twoone two")
            });
            self.test("press ctrl+n", |u| {
                u.say("press ctrl+n")?;
                let title = || u.front().map(|w| w.title).unwrap_or_default();
                want(until(1_500, || title().contains("Untitled")), title())
            });
        }

        fn view(&mut self) {
            self.test("open kcalc", |u| {
                u.say("open kcalc")?;
                want(until(2_000, || u.is_front("kcalc")), format!("front: {:?}", u.front()))
            });
            self.test("open long text", |u| {
                u.say("open long text")?;
                let long = || u.front().is_some_and(|w| w.title.contains("long.txt"));
                want(until(4_000, long), format!("front: {:?}", u.front()))
            });
            for c in ["page down", "scroll down", "scroll up a bit", "scroll to the bottom"] {
                self.test(c, |u| u.changes_picture(c));
            }
            self.test("zoom in", |u| u.changes_picture("zoom in"));
            self.test("switch window", |u| {
                let before = u.front().map(|w| w.handle);
                u.say("switch window")?;
                let now = || u.front().map(|w| w.handle);
                want(until(1_500, || now().is_some() && now() != before), "same window in front")
            });
            self.test("open dolphin, new tab, close tab", |u| {
                u.say("open dolphin")?;
                want(until(3_000, || u.is_front("dolphin")), format!("front: {:?}", u.front()))?;
                let tabs = |u: &Self| {
                    let tree = u.desk.read_tree(ms(900)).ok();
                    tree.map_or(0, |t| {
                        t.elements.iter().filter(|e| e.role.label() == "tab").count()
                    })
                };
                let before = tabs(u);
                u.say("new tab")?;
                want(until(1_500, || tabs(u) > before), format!("{} tabs", tabs(u)))?;
                u.say("close tab")?;
                want(until(1_500, || tabs(u) == before), format!("{} tabs", tabs(u)))
            });
            self.test("go to example.com/Some/Page", |u| {
                u.say("go to example.com/Some/Page")?;
                let opened = u.lab.join("opened");
                let read = || std::fs::read_to_string(&opened).unwrap_or_default();
                want(until(2_000, || read().trim() == "https://example.com/Some/Page"), read())
            });
            self.test("show the desktop", |u| {
                u.say("open long text")?;
                until(2_000, || u.front().is_some_and(|w| w.title.contains("long.txt")));
                u.changes_picture("show the desktop")
            });
        }

        fn control(&mut self) {
            // This program never opens a window, so its task stays busy.
            self.test("the stop key ends a task", |u| {
                let from = u.enter("open slow program")?;
                sleep(ms(300));
                u.keys("ctrl+alt+backspace");
                u.wait_state(from, &["Idle"], 1_500)
            });
            self.test("Esc twice ends a task", |u| {
                let from = u.enter("open slow program")?;
                sleep(ms(300));
                u.keys("escape");
                sleep(ms(150));
                u.keys("escape");
                u.wait_state(from, &["Idle"], 1_500)
            });
            self.test("moving the mouse takes over, a key gives it back", |u| {
                let from = u.enter("open slow program")?;
                sleep(ms(300));
                let p = u.desk.cursor();
                for i in 1..=10 {
                    let to = Point::new(p.x + i * 6, p.y + i * 3);
                    u.desk.send(&InputEvent::Move(to)).unwrap();
                    sleep(ms(8));
                }
                u.wait_state(from, &["UserControl"], 1_000)?;
                sleep(ms(600));
                let last = u.states().last().unwrap().1.clone();
                want(last == "UserControl", format!("it went on by itself: {last}"))?;
                let from = u.states().len();
                u.keys("ctrl+alt+enter");
                u.wait_state(from, &["Thinking"], 1_500)?;
                u.keys("ctrl+alt+backspace");
                u.wait_state(from, &["Idle"], 1_500)
            });
            self.test("the bar can be dragged and stays there", |u| {
                let before = u.bar().ok_or("there is no bar")?.bounds;
                let start = Point::new(before.x + 250, before.y + 20);
                u.desk.send_all(&[InputEvent::Move(start)]).unwrap();
                sleep(ms(80));
                u.desk.send(&InputEvent::Press(Button::Left)).unwrap();
                for i in 1..=20 {
                    let to = Point::new(start.x - i * 10, start.y + i * 6);
                    u.desk.send(&InputEvent::Move(to)).unwrap();
                    sleep(ms(12));
                }
                sleep(ms(100));
                u.desk.send(&InputEvent::Release(Button::Left)).unwrap();
                sleep(ms(300));
                let now = u.bar().ok_or("the bar is gone")?.bounds;
                let moved = (now.x - before.x, now.y - before.y);
                want(moved == (-200, 120), format!("it moved by {moved:?}"))?;
                let saved = std::fs::read_to_string(u.lab.join("data/settings.json")).unwrap();
                let saved: String = saved.split_whitespace().collect();
                let place = format!("\"position\":[{},{}]", now.x, now.y);
                want(saved.contains(&place), format!("not saved: {saved}"))
            });
            self.test("the bar is in no picture that the agent takes", |u| {
                // Our colours, in the area of the bar.
                let bar = u.bar().ok_or("there is no bar")?.bounds;
                let shot = u.desk.capture(CaptureArea::Region(bar)).map_err(|e| e.to_string())?;
                let cream = shot.rgb.as_chunks::<3>().0;
                let ours = cream.iter().filter(|p| **p == [0xfb, 0xfa, 0xf7]).count();
                println!("        {ours} of {} pixels have the colour of the bar", cream.len());
                want(ours * 20 < cream.len(), "the bar can be seen")
            });
        }

        pub fn run(mut self, part: &str) -> bool {
            match part {
                "edit" => self.edit(),
                "view" => self.view(),
                "control" => self.control(),
                other => panic!("there is no part {other:?}"),
            }
            self.picture(&format!("end-{part}"));
            let log = self.log();
            self.test("no crash and no refused call", |_| {
                let bad = |l: &&str| l.contains("panicked") || l.contains("not allowed");
                want(!log.lines().any(|l| bad(&l)), log.lines().find(bad).unwrap_or_default())
            });
            let report = |what: &str, times: &mut Vec<f64>| {
                times.sort_by(f64::total_cmp);
                let at = |p: usize| {
                    times.get((times.len() * p / 100).min(times.len().saturating_sub(1)))
                };
                if let (Some(p50), Some(p95)) = (at(50), at(95)) {
                    println!("{what}: p50 {p50:.0} ms, p95 {p95:.0} ms, {} times", times.len());
                }
            };
            report("from the shortcut to a bar with the keyboard", &mut self.opens);
            report("from Enter to the first action", &mut self.delays);
            println!("{} passed, {} failed", self.passed, self.failed);
            self.failed == 0
        }
    }
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    if user::User::new().run(&std::env::args().nth(1).expect("which part?")) {
        std::process::ExitCode::SUCCESS
    } else {
        1.into()
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
