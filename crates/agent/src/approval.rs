//! What the approval card says. It is made from the screen and from the action
//! itself, so that the user sees what will really happen.

use updraft_core::{ApprovalId, ApprovalRequest};
use updraft_platform::{Role, UiTree};
use updraft_policy::Intent;

use crate::{
    action::{Action, clip},
    exec::Resolved,
};

const LONG: usize = 4000;

pub fn intent<'a>(
    action: &'a Action,
    at: &'a Resolved,
    chord: Option<&'a updraft_platform::Chord>,
) -> Intent<'a> {
    let target = at.target.as_ref().and_then(|t| t.element.as_ref());
    match action {
        Action::Click { .. } => Intent::Click { target },
        Action::Type { text, .. } => Intent::Type { target, text },
        Action::Key { .. } => match chord {
            Some(chord) => Intent::Press { chord },
            None => Intent::Hover,
        },
        Action::Scroll { .. } => Intent::Scroll,
        Action::Drag { .. } => {
            Intent::Drag { from: target, to: at.to.as_ref().and_then(|t| t.element.as_ref()) }
        }
        Action::OpenApp { name } => Intent::OpenApp { name },
        Action::OpenUrl { url } => Intent::OpenUrl { url },
        Action::Hover { .. }
        | Action::Wait { .. }
        | Action::Annotate { .. }
        | Action::ClearAnnotations {} => Intent::Hover,
    }
}

pub fn request(action: &Action, at: &Resolved, label: &str, reason: String) -> ApprovalRequest {
    let screen = &at.screen;
    let mut details = vec![("Window".to_owned(), clip(&screen.window.title, 200))];
    if let Some(url) = &screen.url {
        details.push(("Page".to_owned(), clip(url, 300)));
    }
    match action {
        Action::OpenUrl { url } => details.push(("Address".into(), clip(url, LONG))),
        Action::Type { text, .. } => details.push(("Text".into(), clip_lines(text))),
        _ => details.extend(on_screen(screen)),
    }
    let editable_text = match action {
        Action::Type { text, .. } => Some(text.clone()),
        _ => None,
    };
    ApprovalRequest {
        id: ApprovalId::new(),
        title: label.to_owned(),
        reason,
        app: screen.window.app.clone(),
        details,
        editable_text,
    }
}

/// Filled-in fields, selected items and prices: the recipient, the message, the
/// files and the total, whatever the app calls them.
fn on_screen(screen: &UiTree) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in screen.elements.iter().filter(|e| !e.password) {
        let name =
            if e.name.trim().is_empty() { e.role.label().to_owned() } else { clip(&e.name, 60) };
        match &e.value {
            Some(v) if e.role.is_editable() && !v.trim().is_empty() => {
                out.push((name, clip_lines(v)));
            }
            _ if e.selected && matches!(e.role, Role::ListItem | Role::TreeItem | Role::Cell) => {
                out.push(("Selected".into(), clip(&e.name, 200)));
            }
            _ if is_price(&e.name) => out.push(("Price shown".into(), clip(&e.name, 100))),
            _ => {}
        }
    }
    out.truncate(20);
    out
}

fn is_price(s: &str) -> bool {
    s.chars().count() < 80
        && s.chars().any(|c| "$€£¥₹৳₩₽".contains(c))
        && s.chars().any(|c| c.is_ascii_digit())
}

/// Like [`clip`], but keeps line breaks, so a message reads as it was written.
fn clip_lines(s: &str) -> String {
    let mut out: String = s.chars().filter(|c| !c.is_control() || *c == '\n').take(LONG).collect();
    if s.chars().count() > LONG {
        out.push_str(&format!("\n… and {} more characters", s.chars().count() - LONG));
    }
    out
}

/// Two requests mean the same only if everything the user saw is the same.
pub fn same(a: &ApprovalRequest, b: &ApprovalRequest) -> bool {
    a.title == b.title
        && a.app == b.app
        && a.details == b.details
        && a.editable_text == b.editable_text
}
