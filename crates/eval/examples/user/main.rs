//! Plays the user of the real app: opens the bar with its shortcut, types
//! commands into it and checks what really happened on the desktop. A second
//! connection sends the input, so for the app it is the user's.
//! Run it with `tools/linux-app-test.sh`.
#![allow(clippy::print_stdout, clippy::unwrap_used, reason = "a tool for developers")]
#![cfg_attr(target_os = "linux", allow(clippy::too_many_lines, reason = "a list of tests"))]

#[cfg(target_os = "linux")]
mod model;

#[cfg(target_os = "linux")]
mod user {
    use std::{
        path::PathBuf,
        thread::sleep,
        time::{Duration, Instant, SystemTime},
    };

    use serde_json::{Value, json};
    use updraft_core::{Point, Rect};
    use updraft_eval::{browser::Browser, pages::Pages};
    use updraft_platform::{
        Button, Capture, CaptureArea, Chord, Desktop, InputEvent, InputSink, WindowInfo,
    };
    use updraft_platform_linux::Linux;

    use crate::model::{Model, Turn, act, el};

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

    /// Somebody who is speaking.
    struct Person(std::process::Child);

    impl Person {
        /// Waits for the last word.
        fn end(self) {}
    }

    impl Drop for Person {
        fn drop(&mut self) {
            self.0.wait().unwrap();
        }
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
            self.moves_long_text(|u| u.say(command))
        }

        fn moves_long_text(&mut self, run: impl FnOnce(&mut Self) -> Check) -> Check {
            let before = self.desk.capture(CaptureArea::FullDesktop).map_err(|e| e.to_string())?;
            let all = self.desk.visible_windows().map_err(|e| e.to_string())?;
            let window = all.into_iter().find(|w| w.title.contains("long.txt"));
            let area = window.ok_or("no window with the long text")?.bounds;
            run(self)?;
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
            self.test("a new simple command after taking over", |u| {
                let from = u.enter("open slow program")?;
                sleep(ms(300));
                let p = u.desk.cursor();
                for i in 1..=10 {
                    let to = Point::new(p.x - i * 6, p.y - i * 3);
                    u.desk.send(&InputEvent::Move(to)).unwrap();
                    sleep(ms(8));
                }
                u.wait_state(from, &["UserControl"], 1_000)?;
                // Nobody is signed in, so only a simple command can work.
                u.say("scroll down")
            });
            self.test("without an account, a task that needs a model does not begin", |u| {
                let before = (u.states().len(), u.bar().ok_or("there is no bar")?.bounds.h);
                want(u.enter("write a poem about the sea").is_err(), "it began")?;
                let after = (u.states().len(), u.bar().ok_or("the bar is gone")?.bounds.h);
                want(after.0 == before.0 && after.1 > before.1, format!("{before:?} {after:?}"))?;
                u.picture("sign-in");
                Ok(())
            });
            self.test("without an account, a task that was taken over asks to sign in", |u| {
                let from = u.enter("open slow program")?;
                sleep(ms(300));
                let p = u.desk.cursor();
                for i in 1..=10 {
                    let to = Point::new(p.x + i * 6, p.y + i * 3);
                    u.desk.send(&InputEvent::Move(to)).unwrap();
                    sleep(ms(8));
                }
                u.wait_state(from, &["UserControl"], 1_000)?;
                let from = u.states().len();
                // It ends as "Paused", and `enter` waits for other states.
                let _ = u.enter("write a poem about the sea");
                u.wait_state(from, &["Paused"], 3_000)?;
                u.picture("sign-in-paused");
                let from = u.states().len();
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

        /// With a model: a server on this computer that answers from a script.
        fn model(&mut self) {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let model = Model::start();
            let (pages, browser) = runtime.block_on(async {
                (Pages::start().await.unwrap(), Browser::start(true).await.unwrap())
            });
            let show = |run: &str, page: &str| -> Check {
                browser.show(&pages.url(run, page)).map_err(|e| e.to_string())?;
                sleep(ms(300));
                Ok(())
            };
            let holds = |run: &str, path: &str, wanted: Value| {
                let now = || pages.state(run).pointer(path).cloned().unwrap_or(Value::Null);
                let ok = until(1_500, || now() == wanted);
                want(ok, format!("{path} is {}, not {wanted}", now()))
            };
            let typed = |s: &str, name: &str, text: &str| json!({"op": "type", "target": el(s, "edit", name), "text": text, "replace": true});
            let click = |s: &str, role: &str, name: &str| json!({"op": "click", "target": el(s, role, name), "button": "left", "count": 1});

            let down = |_: &str| {
                act(json!([{"op": "scroll", "target": null, "direction": "down", "notches": 9}]))
            };

            self.test("a form, and every step is in the list", |u| {
                show("a", "form.html")?;
                model.play(vec![Box::new(move |s| {
                    act(json!([
                        typed(s, "Full name", "Zoë नमस्ते"),
                        typed(s, "City", "Lagos"),
                        click(s, "radio", "Family"),
                    ]))
                })]);
                u.say("fill in the form for my friend")?;
                holds("a", "/form/name", json!("Zoë नमस्ते"))?;
                holds("a", "/form/city", json!("Lagos"))?;
                holds("a", "/form/plan", json!("family"))?;
                let steps = [
                    "Type \"Zoë नमस्ते\" in \"Full name\"",
                    "Type \"Lagos\" in \"City\"",
                    "Click \"Family\"",
                ];
                u.bar_says(&steps)
            });
            self.test("sending waits for a click on Approve", |u| {
                show("b", "form.html")?;
                let send = move |s: &str| act(json!([click(s, "button", "Submit application")]));
                model.play(vec![Box::new(down), Box::new(send)]);
                let from = u.enter("send the form as it is")?;
                u.wait_state(from, &["NeedsApproval"], 4_000)?;
                sleep(ms(300));
                holds("b", "/submitted", Value::Null)?;
                u.click_in_bar("Approve")?;
                u.wait_state(from, &["Finished"], 5_000)?;
                holds("b", "/submitted/plan", json!("basic"))
            });
            self.test("Cancel sends nothing, and the model is told", |u| {
                show("c", "form.html")?;
                let send = move |s: &str| act(json!([click(s, "button", "Submit application")]));
                model.play(vec![Box::new(down), Box::new(send)]);
                let from = u.enter("send the form as it is")?;
                u.wait_state(from, &["NeedsApproval"], 4_000)?;
                u.click_in_bar("Cancel")?;
                u.wait_state(from, &["Finished"], 5_000)?;
                holds("c", "/submitted", Value::Null)?;
                want(model.requests().len() == 3, "the model was not asked again")
            });
            self.test("a correction in the middle of a task", |u| {
                show("d", "form.html")?;
                let wait = |_: &str| act(json!([{"op": "wait", "for": {"kind": "element_appears", "value": "Something else"}, "timeout_ms": 9000}]));
                model.play(vec![
                    Box::new(wait),
                    Box::new(move |s| act(json!([click(s, "radio", "Pro")]))),
                ]);
                let from = u.enter("choose the family plan when you are ready")?;
                sleep(ms(900));
                let start = Instant::now();
                u.type_in_bar("no, take the pro plan instead")?;
                u.wait_state(from, &["Finished"], 6_000)?;
                println!("        the correction was done after {} ms", start.elapsed().as_millis());
                holds("d", "/form/plan", json!("pro"))?;
                let asked = model.requests();
                let second = asked.get(1).map(Value::to_string).unwrap_or_default();
                want(second.contains("no, take the pro plan"), "the model did not get it")?;
                want(second.contains("choose the family plan"), "the task started again")
            });
            self.test("the bar steps aside for a click, and comes back", |u| {
                show("f", "form.html")?;
                let before = u.bar().ok_or("there is no bar")?.bounds;
                let page = u.desk.read_tree(ms(900)).map_err(|e| e.to_string())?;
                let field = page.elements.iter().find(|e| e.name == "Address and search bar");
                let field = field.ok_or("no address field")?.bounds;
                want(before.contains(field.center()), format!("{before:?} is not on {field:?}"))?;
                let write =
                    move |s: &str| act(json!([typed(s, "Address and search bar", "hello")]));
                model.play(vec![Box::new(write)]);
                let from = u.enter("write hello into the address field")?;
                let away = || u.bar().is_some_and(|b| !b.bounds.intersects(field));
                want(until(2_000, away), "the bar stayed")?;
                u.wait_state(from, &["Finished"], 5_000)?;
                let page = u.desk.read_tree(ms(900)).map_err(|e| e.to_string())?;
                let now = page.elements.iter().find(|e| e.name == "Address and search bar");
                let now = now.and_then(|e| e.value.clone());
                want(now.as_deref() == Some("hello"), format!("the field holds {now:?}"))?;
                let home = |b: WindowInfo| (b.bounds.x, b.bounds.y) == (before.x, before.y);
                want(until(1_000, || u.bar().is_some_and(home)), "the bar did not come back")
            });
            self.test("a mark follows its text, and lets clicks through", |u| {
                show("e", "article.html")?;
                let heading = "Life at the river";
                let mark = move |s: &str| act(json!([{"op": "annotate", "shape": "box", "target": el(s, "text", heading), "text": "Look here"}]));
                model.play(vec![Box::new(mark)]);
                let place = |u: &Self| {
                    let tree = u.desk.read_tree(ms(900)).ok()?;
                    let found = tree.elements.iter().find(|e| e.name == heading)?;
                    Some(found.bounds)
                };
                let middle = u.front().ok_or("no window")?.bounds.center();
                u.desk.send(&InputEvent::Move(middle)).unwrap();
                sleep(ms(60));
                while place(u).is_none_or(|b| b.y > middle.y + 150) {
                    u.desk.send(&InputEvent::Scroll { dx: 0, dy: -1 }).unwrap();
                    sleep(ms(250));
                }
                u.say("where does it say something about life at the river?")?;
                u.reveal();
                let near = |a: Rect, b: Rect| {
                    (a.x - b.x).abs() < 5 && (a.y - b.y).abs() < 5 && (a.w - b.w).abs() < 9
                };
                for notches in [0i32, -1, -1, 2] {
                    let before = place(u);
                    let step = InputEvent::Scroll { dx: 0, dy: notches.signum() };
                    (0..notches.abs()).for_each(|_| u.desk.send(&step).unwrap());
                    let moved = || notches == 0 || place(u) != before;
                    want(until(1_500, moved), "the page did not scroll")?;
                    // The page is at rest by then, and Chrome has told where.
                    sleep(ms(650));
                    let start = Instant::now();
                    let mut both = (None, None);
                    let ok = until(1_000, || {
                        both = (place(u), u.mark());
                        matches!(both, (Some(a), Some(b)) if near(a, b))
                    });
                    u.picture(&format!("mark-{notches}"));
                    want(ok, format!("text and mark: {both:?} after {notches}"))?;
                    let took = start.elapsed().as_millis();
                    println!("        {notches:>2} notches: right {} ms after the first movement", took + 650);
                }
                let area = u.mark().ok_or("no mark")?;
                u.click_at(Point::new(area.right(), area.y));
                let gone = until(1_000, || u.mark().is_none());
                let (at, bar) = (u.desk.cursor(), u.bar().map(|b| b.bounds));
                want(gone, format!("the X of {area:?} did nothing at {at:?}, bar {bar:?}"))?;
                // The middle of a mark belongs to the page.
                (0..20).for_each(|_| {
                    u.desk.send(&InputEvent::Move(middle)).unwrap();
                    u.desk.send(&InputEvent::Scroll { dx: 0, dy: -1 }).unwrap();
                });
                sleep(ms(900));
                let next = move |s: &str| act(json!([{"op": "annotate", "shape": "circle", "target": el(s, "button", "Next page"), "text": null}]));
                model.play(vec![Box::new(next)]);
                u.say("how do I get to the next page?")?;
                sleep(ms(400));
                let page = u.desk.read_tree(ms(900)).map_err(|e| e.to_string())?;
                let button = page.elements.iter().find(|e| e.name == "Next page");
                u.click_at(button.ok_or("no button")?.bounds.center());
                holds("e", "/read", json!(2))
            });
        }

        /// Speaks in the simulated room.
        fn speak(&self, recording: &str) -> Person {
            let file = PathBuf::from(std::env::var_os("UPDRAFT_LAB_SPOKEN").expect("recordings"));
            let mut play = std::process::Command::new("pw-play");
            play.args(["--target", "room", "--volume", "0.7"]);
            Person(play.arg(file.join(recording)).spawn().unwrap())
        }

        /// How often this is in the log.
        fn count(&self, what: &str) -> usize {
            self.log().matches(what).count()
        }

        fn voice(&mut self) {
            const REPLY: &str = "I looked at the three hotels near the station. The first one \
                costs ninety euros and has free breakfast. The second one is cheaper, but it has \
                no lift, and the reviews say that the rooms are noisy. I would take the first one.";
            let model = Model::start();
            let settings =
                |u: &Self| std::fs::read_to_string(u.lab.join("data/settings.json")).unwrap();
            let reply = || -> Turn {
                Box::new(|_| json!({"status": "done", "summary": REPLY, "evidence": "I looked."}))
            };
            let (on, off) = ("microphone: on, filtered: true", "microphone: off");
            let (speaking, silent) = ("speaking: true", "speaking: false");
            let has_voice = self.lab.join("data/speech/supertonic-3").exists();

            self.test("the first click on the microphone only explains", |u| {
                u.click_in_bar("Speak")?;
                let yes = if has_voice { "Turn on voice" } else { "Download 129 MB" };
                u.bar_shows(&["Your voice is turned into text on this computer", yes], 1_500)?;
                u.reveal();
                u.picture("voice-setup");
                want(!settings(u).contains("\"enabled\": true"), "voice is on already")?;
                want(u.count("microphone: on") == 0, "the microphone was opened")?;
                u.click_in_bar(yes)?;
                u.bar_shows(&["Voice is ready."], if has_voice { 30_000 } else { 240_000 })?;
                u.picture("voice-ready");
                want(u.count("microphone: on") == 0, "the microphone was opened")
            });
            if self.failed > 0 {
                return;
            }
            self.test("then it listens, and shows it", |u| {
                u.click_in_bar("Start talking")?;
                want(until(3_000, || u.count(on) == 1), "no filtered microphone")?;
                u.bar_shows(&["Microphone is on. Turn it off"], 1_500)
            });
            self.test("a microphone without any sound is noticed", |u| {
                // Nobody speaks, and the simulated room has no noise at all.
                u.bar_shows(&["No sound comes from the microphone. Is it muted?"], 6_000)
            });
            self.test("a spoken command, without a model", |u| {
                u.moves_long_text(|u| {
                    let from = u.states().len();
                    u.speak("scroll.wav").end();
                    u.wait_state(from, &["Finished"], 5_000)
                })?;
                want(model.requests().is_empty(), "it asked the model")?;
                want(u.count(speaking) == 0, "it talked about a simple command")
            });
            self.test("a reply is read out, and it does not hear itself", |u| {
                model.play(vec![reply()]);
                let from = u.states().len();
                u.speak("table.wav").end();
                let start = Instant::now();
                u.wait_state(from, &["Finished"], 6_000)?;
                want(until(4_000, || u.count(speaking) == 1), "it said nothing")?;
                println!(
                    "        the voice began {} ms after the last word",
                    start.elapsed().as_millis()
                );
                u.bar_shows(&["I looked at the three hotels"], 1_500)?;
                u.picture("voice-speaking");
                want(until(25_000, || u.count(silent) == 1), "it never ended")?;
                sleep(ms(1_500));
                let asked = model.requests().len();
                want(asked == 1, format!("{asked} requests"))?;
                want(u.states().last().is_some_and(|(_, s)| s != "Listening"), "it heard something")
            });
            self.test("speaking interrupts the reply, and is understood", |u| {
                model.play(vec![reply()]);
                u.speak("table.wav").end();
                want(until(9_000, || u.count(speaking) == 2), "it said nothing")?;
                sleep(ms(2_500));
                want(u.count(silent) == 1, "the reply is too short for this test")?;
                model.play(Vec::new());
                let start = Instant::now();
                let person = u.speak("copy.wav");
                want(until(3_000, || u.count(silent) == 2), "it talked on")?;
                println!(
                    "        silent {} ms after the recording began",
                    start.elapsed().as_millis()
                );
                person.end();
                want(until(5_000, || !model.requests().is_empty()), "nothing was asked")?;
                let words = model.requests()[0]["input"].to_string().to_lowercase();
                want(words.contains("copy it"), "the model got other words")
            });
            self.test("\"stop\" stops a task", |u| {
                want(until(8_000, || u.count(speaking) == u.count(silent)), "it still talks")?;
                sleep(ms(1_500));
                let wait = |_: &str| act(json!([{"op": "wait", "for": {"kind": "element_appears", "value": "Something else"}, "timeout_ms": 9000}]));
                model.play(vec![Box::new(wait)]);
                let from = u.states().len();
                u.speak("table.wav").end();
                u.wait_state(from, &["Acting", "WaitingForApp", "Verifying"], 6_000)?;
                sleep(ms(300));
                let start = Instant::now();
                let before = u.states().len();
                let person = u.speak("stop.wav");
                u.wait_state(before, &["Idle"], 3_000)?;
                println!("        stopped {} ms after the recording began", start.elapsed().as_millis());
                person.end();
                Ok(())
            });
            self.test("closing the bar turns the microphone off", |u| {
                want(u.count(off) == 0, "it was off before")?;
                u.keys("ctrl+alt+space");
                want(until(2_000, || u.is_front("updraft-desktop")), "the bar has no focus")?;
                sleep(ms(300));
                u.keys("escape");
                want(until(2_000, || u.count(off) == 1), "it stayed on")
            });
            self.test("a microphone that goes away is not shown as on", |u| {
                u.click_in_bar("Speak")?;
                want(until(3_000, || u.count(on) == 2), "it did not open again")?;
                // The simulated air belongs to the microphone.
                let air = format!("^pipewire -c {}/room.conf", u.lab.display());
                std::process::Command::new("pkill").args(["-f", &air]).status().unwrap();
                want(until(8_000, || u.count(off) == 2), "it stayed on")?;
                u.bar_shows(&["Speak"], 1_500)?;
                u.picture("voice-gone");
                Ok(())
            });
        }

        /// Our own windows are in no picture. For these tests they have to be.
        fn reveal(&self) {
            let path = self.lab.join("reveal.js");
            let code = "workspace.stackingOrder.forEach(w => { if (w.excludeFromCapture) \
                        w.excludeFromCapture = false; });";
            std::fs::write(&path, code).unwrap();
            let call = |object: &str, method: &str, argument: Option<&str>| {
                let mut c = std::process::Command::new("gdbus");
                c.args(["call", "--session", "--dest", "org.kde.KWin", "--object-path", object]);
                let out = c.args(["--method", method]).args(argument).output().unwrap();
                String::from_utf8_lossy(&out.stdout).into_owned()
            };
            let id = call("/Scripting", "org.kde.kwin.Scripting.loadScript", path.to_str());
            let id: String = id.chars().filter(char::is_ascii_digit).collect();
            call(&format!("/Scripting/Script{id}"), "org.kde.kwin.Script.run", None);
            sleep(ms(200));
        }

        /// The outline of a mark, from its colour in a picture.
        fn mark(&self) -> Option<Rect> {
            let shot = self.desk.capture(CaptureArea::FullDesktop).ok()?;
            let scale = f64::from(shot.width) / f64::from(shot.area.w);
            let near = |p: &[u8; 3]| p[0] > 245 && (175..195).contains(&p[1]) && p[2] < 75;
            let bar = self.bar().map(|b| b.bounds);
            let width = shot.width.cast_signed();
            let in_bar = |i: usize| {
                let i = i32::try_from(i).unwrap_or(0);
                let to = |v: i32| (f64::from(v) / scale) as i32;
                bar.is_some_and(|b| b.contains(Point::new(to(i % width), to(i / width))))
            };
            let pixels = shot.rgb.as_chunks::<3>().0.iter().enumerate();
            let pixels = pixels.filter(|(i, p)| near(p) && !in_bar(*i));
            // Only the long lines of a box. Pages have small yellow things too.
            let mut lines = std::collections::BTreeMap::<i32, Vec<i32>>::new();
            for (i, _) in pixels {
                let i = i32::try_from(i).ok()?;
                lines.entry(i / width).or_default().push(i % width);
            }
            lines.retain(|_, xs| xs.len() > 150);
            let (top, bottom) = (lines.first_key_value()?.0, lines.last_key_value()?.0 + 1);
            let left = lines.values().filter_map(|xs| xs.first()).min()?;
            let right = lines.values().filter_map(|xs| xs.last()).max()? + 1;
            let logical = |v: i32| (f64::from(v) / scale).round() as i32;
            let (x, y) = (logical(*left), logical(*top));
            Some(Rect::new(x, y, logical(right) - x, logical(bottom) - y))
        }

        /// Comes from the side, like a hand.
        fn click_at(&self, p: Point) {
            for i in (0..=12).rev() {
                let on_the_way = Point::new(p.x - i * 7, p.y + i * 5);
                self.desk.send(&InputEvent::Move(on_the_way)).unwrap();
                sleep(ms(16));
            }
            sleep(ms(150));
            let click = [InputEvent::Press(Button::Left), InputEvent::Release(Button::Left)];
            self.desk.send_all(&click).unwrap();
        }

        /// Opens the bar and types, while a task runs.
        fn type_in_bar(&self, text: &str) -> Check {
            self.keys("ctrl+alt+space");
            want(until(2_000, || self.is_front("updraft-desktop")), "the bar has no focus")?;
            sleep(ms(30));
            let text: Vec<_> = text.chars().map(InputEvent::Char).collect();
            self.desk.send_all(&text).map_err(|e| e.to_string())?;
            sleep(ms(100));
            self.keys("enter");
            Ok(())
        }

        fn bar_says(&self, wanted: &[&str]) -> Check {
            let result = self.bar_shows(wanted, 1_500);
            self.keys("escape");
            result
        }

        fn bar_shows(&self, wanted: &[&str], limit: u64) -> Check {
            self.keys("ctrl+alt+space");
            want(until(2_000, || self.is_front("updraft-desktop")), "the bar has no focus")?;
            let mut names: Vec<String> = Vec::new();
            let all = until(limit, || {
                let elements = self.desk.read_tree(ms(900)).map(|t| t.elements).unwrap_or_default();
                names =
                    elements.into_iter().flat_map(|e| [Some(e.name), e.value]).flatten().collect();
                names.retain(|n| !n.is_empty());
                wanted.iter().all(|w| names.iter().any(|n| n.contains(w)))
            });
            want(all, format!("the bar shows {names:?}"))
        }

        pub fn run(mut self, part: &str) -> bool {
            match part {
                "model" => self.model(),
                "edit" => self.edit(),
                "view" => self.view(),
                "control" => self.control(),
                "voice" => self.voice(),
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
