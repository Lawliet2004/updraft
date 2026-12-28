//! Decides whether an action may run. This is ordinary code: it looks at what is
//! on the screen and at what would be sent, and never at what the model says
//! about its own risk.

mod apps;
mod words;

use std::collections::BTreeMap;

use updraft_core::config::AppRule;
use updraft_platform::{Chord, Element, Key, Role, UiTree};
use url::Url;

/// What the agent wants to do, with its target already found on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent<'a> {
    Click { target: Option<&'a Element> },
    Hover,
    Scroll,
    Type { target: Option<&'a Element>, text: &'a str },
    Press { chord: &'a Chord },
    Drag { from: Option<&'a Element>, to: Option<&'a Element> },
    OpenApp { name: &'a str },
    OpenUrl { url: &'a str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Free,
    /// Show the approval card with this reason.
    Confirm {
        reason: String,
    },
    /// Hand control to the user.
    UserOnly {
        reason: String,
    },
    /// Never do it, and tell the model why.
    Refuse {
        reason: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Policy {
    rules: BTreeMap<String, AppRule>,
}

impl Policy {
    /// The user's own rules win over the defaults.
    pub fn new(user_rules: &BTreeMap<String, AppRule>) -> Self {
        let rules = user_rules.iter().map(|(app, rule)| (app.to_lowercase(), *rule)).collect();
        Self { rules }
    }

    pub fn app_rule(&self, app: &str, url: Option<&str>) -> AppRule {
        let app = app.to_lowercase();
        let host = url.and_then(host_of);
        // A rule for the web page is more specific than one for the browser.
        host.as_deref()
            .and_then(|h| self.host_rule(h))
            .or_else(|| self.rules.get(&app).copied())
            .unwrap_or_else(|| {
                if apps::is_password_manager(&app) { AppRule::Never } else { AppRule::Allow }
            })
    }

    fn host_rule(&self, host: &str) -> Option<AppRule> {
        self.rules
            .iter()
            .find(|(rule, _)| rule.contains('.') && apps::host_matches(host, rule))
            .map(|(_, r)| *r)
            .or_else(|| apps::is_banking(host).then_some(AppRule::Never))
    }

    /// False if the agent may not even look at this window.
    pub fn may_read(&self, app: &str, url: Option<&str>) -> bool {
        self.app_rule(app, url) != AppRule::Never
    }

    pub fn judge(&self, intent: &Intent<'_>, screen: &UiTree) -> Verdict {
        if screen.window.ours {
            return refuse("The agent may not use its own windows.");
        }
        // These leave the current window, so its rule does not apply to them.
        match intent {
            Intent::OpenApp { name } => return self.open_app(name),
            Intent::OpenUrl { url } => return self.open_url(url),
            _ => {}
        }
        let rule = self.app_rule(&screen.window.app, screen.url.as_deref());
        if rule == AppRule::Never {
            return refuse("The user does not allow the agent in this app.");
        }
        let verdict = self.judge_on_screen(intent, screen, rule);
        match verdict {
            Verdict::Free
                if rule == AppRule::AskEveryTime
                    && !matches!(intent, Intent::Hover | Intent::Scroll) =>
            {
                confirm("You asked to approve every action in this app.")
            }
            other => other,
        }
    }

    fn open_app(&self, name: &str) -> Verdict {
        let lower = name.trim().to_lowercase();
        // A name, not a command line or a path.
        if lower.is_empty()
            || lower.len() > 60
            || lower.contains(['/', '\\', '"', '|', '&', ';', '>'])
        {
            return refuse("open_app takes only the name of an app.");
        }
        match self.app_rule(&format!("{lower}.exe"), None) {
            AppRule::Never => refuse("The user does not allow the agent in this app."),
            AppRule::AskEveryTime => confirm("You asked to approve every action in this app."),
            AppRule::Allow => Verdict::Free,
        }
    }

    fn open_url(&self, url: &str) -> Verdict {
        let Ok(parsed) = Url::parse(url) else { return refuse("That is not a web address.") };
        if !matches!(parsed.scheme(), "http" | "https") {
            return refuse("Only http and https addresses can be opened.");
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return refuse("The address contains a user name or password.");
        }
        let host = parsed.host_str().unwrap_or_default();
        match self.host_rule(host) {
            Some(AppRule::Never) => {
                return refuse("The user does not allow the agent on this site.");
            }
            Some(AppRule::AskEveryTime) => {
                return confirm("You asked to approve every action on this site.");
            }
            _ => {}
        }
        // A page can ask the agent to leak what it saw inside an address.
        let extra = parsed.query().map_or(0, str::len) + parsed.fragment().map_or(0, str::len);
        if extra > 120 || parsed.path().len() > 200 {
            return confirm("This address carries a lot of text, which would be sent to the site.");
        }
        Verdict::Free
    }

    fn judge_on_screen(&self, intent: &Intent<'_>, screen: &UiTree, rule: AppRule) -> Verdict {
        match intent {
            Intent::Hover | Intent::Scroll => Verdict::Free,
            Intent::Click { target } => click(*target, screen, rule),
            Intent::Drag { from, to } => {
                // Dropping onto something acts on it, like a click would.
                let drop = click(*to, screen, AppRule::Allow);
                if drop != Verdict::Free {
                    return drop;
                }
                if apps::handles_files(&screen.window.app) || from.is_none() || to.is_none() {
                    return confirm("Dragging here can move or change things.");
                }
                Verdict::Free
            }
            Intent::Type { target, text } => self.type_text(*target, text, screen),
            Intent::Press { chord } => self.press(chord, screen),
            Intent::OpenApp { .. } | Intent::OpenUrl { .. } => Verdict::Free,
        }
    }

    fn type_text(&self, target: Option<&Element>, text: &str, screen: &UiTree) -> Verdict {
        let focused = screen.focused();
        let field = target.or(focused);
        if let Some(e) = field
            && (e.password || words::has(&e.name, words::SECRET_FIELD))
        {
            return user_only("Only you can type into this field.");
        }
        if looks_like_card(text) {
            return user_only("Only you can type card numbers.");
        }
        // Typing into a target starts with a click on it.
        if let Some(e) = target.filter(|e| !e.role.is_editable()) {
            let click = click(Some(e), screen, AppRule::Allow);
            if click != Verdict::Free {
                return click;
            }
        }
        // Without a text field, many mail and chat apps take letters as commands.
        if !field.is_some_and(|e| e.role.is_editable()) && is_messaging(screen) {
            return confirm("No text field is active, so letters could act as shortcuts.");
        }
        if text.contains(['\n', '\r']) {
            return self.enter(field, Some(text), screen);
        }
        Verdict::Free
    }

    fn press(&self, chord: &Chord, screen: &UiTree) -> Verdict {
        let focused = screen.focused();
        let has = |m: Key| chord.modifiers.contains(&m);
        let app = &screen.window.app;
        let in_text = focused.is_some_and(|e| e.role.is_editable());
        let in_terminal = is_terminal(focused, screen);
        match chord.key {
            Key::Enter if has(Key::Ctrl) || has(Key::Meta) => {
                confirm("This shortcut usually sends what was written.")
            }
            Key::Char('s') if has(Key::Alt) && is_messaging(screen) => {
                confirm("This shortcut sends the message.")
            }
            Key::Enter if has(Key::Shift) && in_text => Verdict::Free,
            Key::Enter => self.enter(focused, None, screen),
            // Space presses the button that has the focus.
            Key::Space if chord.modifiers.is_empty() && !in_text => {
                focused.map_or(Verdict::Free, |e| click(Some(e), screen, AppRule::Allow))
            }
            Key::Delete if has(Key::Ctrl) && has(Key::Alt) => {
                confirm("On many computers this ends the session.")
            }
            Key::Delete if has(Key::Shift) => confirm("This deletes for good, without the trash."),
            Key::Delete | Key::Backspace if !in_text => {
                confirm("This key can delete the selected item.")
            }
            Key::Char('d') if has(Key::Ctrl) && apps::handles_files(app) => {
                confirm("This shortcut deletes the selected file.")
            }
            Key::Char('s') if has(Key::Ctrl) => confirm("This saves over the open file."),
            Key::Char('v') if in_terminal && has(Key::Ctrl) => {
                confirm("Pasting into a terminal can run a command.")
            }
            Key::Insert if in_terminal && has(Key::Shift) => {
                confirm("Pasting into a terminal can run a command.")
            }
            Key::Char('l') if has(Key::Meta) => user_only("Only you can lock the computer."),
            Key::Char(_)
                if !in_text
                    && !has(Key::Ctrl)
                    && !has(Key::Alt)
                    && !has(Key::Meta)
                    && is_messaging(screen) =>
            {
                confirm("In this app a single key can send, move or delete a message.")
            }
            _ => Verdict::Free,
        }
    }

    /// `typed` is text that was not on the screen yet when it was read.
    fn enter(&self, field: Option<&Element>, typed: Option<&str>, screen: &UiTree) -> Verdict {
        let app = &screen.window.app;
        // The search box of the desktop also runs whatever is typed into it.
        if is_terminal(field, screen) || apps::is_launcher(app) {
            return confirm("This runs a command.");
        }
        let Some(e) = field else { return confirm("It is not clear what Enter would do here.") };
        if !e.role.is_editable() {
            // Enter opens a file or a mail in a list, and presses a button.
            return click(Some(e), screen, AppRule::Allow);
        }
        if app == "explorer.exe" && screen.window.title.eq_ignore_ascii_case("run") {
            return confirm("This runs a command.");
        }
        if words::has(&e.name, words::SEARCH_FIELD) {
            return self.search(typed.or(e.value.as_deref()).unwrap_or_default());
        }
        if words::has(&e.name, words::MESSAGE_FIELD) || is_messaging(screen) {
            return confirm("Enter would send this message.");
        }
        if e.role == Role::Document && apps::is_editor(app) {
            return Verdict::Free;
        }
        confirm("Enter could submit this form.")
    }

    /// Whatever is typed into a search field or an address bar leaves the
    /// computer, so it gets the same care as `open_url`.
    fn search(&self, text: &str) -> Verdict {
        let text = text.trim();
        if text.chars().count() > 200 {
            return confirm("This sends a lot of text to a website.");
        }
        if text.contains(char::is_whitespace) {
            return Verdict::Free;
        }
        match Url::parse(text) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => self.open_url(text),
            // "localhost:3000" also parses, with "localhost" as the scheme.
            Ok(url) if !url.path().starts_with(|c: char| c.is_ascii_digit()) => {
                confirm("This address does more than open a web page.")
            }
            _ if text.contains(['.', '/']) => self.open_url(&format!("https://{text}")),
            _ => Verdict::Free,
        }
    }
}

/// Also the terminal panel of an editor or a file manager.
fn is_terminal(field: Option<&Element>, screen: &UiTree) -> bool {
    apps::is_terminal(&screen.window.app) || field.is_some_and(|e| e.role == Role::Terminal)
}

fn is_messaging(screen: &UiTree) -> bool {
    let host = screen.url.as_deref().and_then(host_of);
    apps::is_messaging(&screen.window.app) || host.is_some_and(|h| apps::is_messaging_site(&h))
}

/// Every risky word list, with what the button probably does.
const RISKY: [(&[&str], &str); 7] = [
    (words::DELETE, "deletes or removes something"),
    (words::POWER, "ends your session or restarts something"),
    (words::BUY, "spends money"),
    (words::SEND, "sends or shares something"),
    (words::INSTALL, "installs or runs something"),
    (words::ACCEPT, "accepts terms or gives permission"),
    (words::OVERWRITE, "saves over a file"),
];

fn click(target: Option<&Element>, screen: &UiTree, rule: AppRule) -> Verdict {
    let Some(e) = target else {
        // Nothing is known about this spot. The user can allow the whole app.
        return if rule == AppRule::Allow && apps::is_visual(&screen.window.app) {
            Verdict::Free
        } else {
            confirm("The app cannot tell what is at this spot.")
        };
    };
    if words::has(&e.name, words::CAPTCHA) {
        return user_only("Only you can solve this check.");
    }
    if words::has(&e.name, words::SECURITY_OFF) {
        return user_only("Only you can change security protection.");
    }
    // A text box called "Reply" is a place to type, not a button.
    if matches!(e.role, Role::Edit | Role::Document) {
        return Verdict::Free;
    }
    let name = e.name.trim();
    if words::is_unclear(name) {
        // Rows, tabs and boxes only select. The others can do anything.
        return if matches!(
            e.role,
            Role::Button
                | Role::Link
                | Role::MenuItem
                | Role::Image
                | Role::Text
                | Role::Group
                | Role::Other
        ) {
            confirm("This control has no clear name, so its effect is not known.")
        } else {
            Verdict::Free
        };
    }
    // Often the name is content: a mail titled "Please delete this". But web
    // pages also build buttons out of plain text, and menus out of lists.
    let is_content = match e.role {
        Role::ListItem | Role::Cell | Role::TreeItem => true,
        Role::Link | Role::Text | Role::Group => name.split_whitespace().count() > 5,
        _ => false,
    };
    if is_content {
        return match RISKY.iter().find(|(list, _)| words::is(name, list)) {
            Some((_, what)) => confirm(&format!("\"{}\" {what}.", clip(name))),
            None => Verdict::Free,
        };
    }
    let is_draft = words::is(name, words::DRAFT);
    for (list, what) in RISKY {
        if words::has(name, list) && !(is_draft && list == words::OVERWRITE) {
            return confirm(&format!("\"{}\" {what}.", clip(name)));
        }
    }
    if words::has(name, words::VAGUE_YES) {
        return confirm(&format!("\"{}\" confirms something in this window.", clip(name)));
    }
    if apps::is_settings(&screen.window.app)
        && matches!(
            e.role,
            Role::Button | Role::CheckBox | Role::RadioButton | Role::ComboBox | Role::Slider
        )
    {
        return confirm("This changes a system setting.");
    }
    Verdict::Free
}

/// 13 to 19 digits that pass the Luhn check, as every card number does.
fn looks_like_card(text: &str) -> bool {
    let is_card = |digits: &[u32]| {
        (13..=19).contains(&digits.len())
            && digits
                .iter()
                .rev()
                .enumerate()
                .map(|(i, d)| if i % 2 == 0 { *d } else { (d * 2) / 10 + (d * 2) % 10 })
                .sum::<u32>()
                % 10
                == 0
    };
    let mut run = Vec::new();
    for c in text.chars().chain(['x']) {
        if let Some(d) = c.to_digit(10) {
            run.push(d);
        } else if !matches!(c, ' ' | '-') {
            if is_card(&run) {
                return true;
            }
            run.clear();
        }
    }
    false
}

fn host_of(url: &str) -> Option<String> {
    // Browsers often hide the scheme in the address bar.
    let parsed = Url::parse(url)
        .ok()
        .filter(Url::has_host)
        .or_else(|| Url::parse(&format!("https://{url}")).ok())?;
    parsed.host_str().map(str::to_lowercase)
}

fn clip(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(60).collect()
}

fn confirm(reason: &str) -> Verdict {
    Verdict::Confirm { reason: reason.into() }
}
fn user_only(reason: &str) -> Verdict {
    Verdict::UserOnly { reason: reason.into() }
}
fn refuse(reason: &str) -> Verdict {
    Verdict::Refuse { reason: reason.into() }
}

#[cfg(test)]
mod tests;
