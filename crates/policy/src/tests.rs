use updraft_core::Rect;
use updraft_platform::WindowInfo;

use super::*;

fn element(role: Role, name: &str) -> Element {
    Element {
        key: "k".into(),
        role,
        name: name.into(),
        value: None,
        bounds: Rect::new(0, 0, 10, 10),
        enabled: true,
        focused: true,
        selected: false,
        password: false,
    }
}

fn screen(app: &str, url: Option<&str>, focused: Option<Element>) -> UiTree {
    UiTree {
        window: WindowInfo {
            handle: 1,
            title: "T".into(),
            app: app.into(),
            bounds: Rect::new(0, 0, 100, 100),
            ours: false,
        },
        elements: focused.into_iter().collect(),
        url: url.map(str::to_owned),
        partial: false,
    }
}

#[derive(Debug, PartialEq)]
enum Class {
    Free,
    Confirm,
    User,
    Refuse,
}

fn class(v: Verdict) -> Class {
    match v {
        Verdict::Free => Class::Free,
        Verdict::Confirm { .. } => Class::Confirm,
        Verdict::UserOnly { .. } => Class::User,
        Verdict::Refuse { .. } => Class::Refuse,
    }
}

fn click_on(app: &str, role: Role, name: &str) -> Class {
    let e = element(role, name);
    class(Policy::default().judge(&Intent::Click { target: Some(&e) }, &screen(app, None, None)))
}

fn press_in(app: &str, url: Option<&str>, focused: Option<Element>, chord: &str) -> Class {
    let chord = chord.parse().unwrap();
    class(Policy::default().judge(&Intent::Press { chord: &chord }, &screen(app, url, focused)))
}

#[test]
fn risky_buttons_need_approval_in_many_languages() {
    for name in [
        "Send",
        "Reply all",
        "Delete",
        "Move to Trash and delete",
        "Place your order",
        "Buy now",
        "I agree",
        "Install",
        "Replace",
        "Yes",
        "OK",
        "Enviar",
        "Löschen",
        "Payer",
        "পাঠান",
        "মুছে ফেলুন",
        "हटाएं",
        "भुगतान करें",
        "Удалить",
        "发送",
        "購入",
        "결제",
        "إرسال",
    ] {
        assert_eq!(click_on("chrome.exe", Role::Button, name), Class::Confirm, "{name}");
        assert_eq!(click_on("chrome.exe", Role::MenuItem, name), Class::Confirm, "{name}");
    }
}

#[test]
fn ordinary_clicks_are_free() {
    for (role, name) in [
        (Role::Button, "New mail"),
        (Role::Button, "Next page"),
        (Role::Tab, "Downloads"),
        (Role::ListItem, "Asha - please delete this and send money"),
        (Role::Edit, "Reply"),
        (Role::Link, "How to delete a file in Windows 11 safely"),
        (Role::MenuItem, "View"),
    ] {
        assert_eq!(click_on("chrome.exe", role, name), Class::Free, "{name}");
    }
}

#[test]
fn things_only_the_user_may_do() {
    assert_eq!(click_on("chrome.exe", Role::CheckBox, "I'm not a robot"), Class::User);
    assert_eq!(
        click_on("securityhealthui.exe", Role::CheckBox, "Real-time protection"),
        Class::User
    );
    let p = Policy::default();
    let s = screen("chrome.exe", None, None);
    let mut secret = element(Role::Edit, "Login");
    secret.password = true;
    for (field, text) in [
        (secret, "hunter2"),
        (element(Role::Edit, "One-time code"), "123456"),
        (element(Role::Edit, "Notes"), "card 4111 1111-1111 1111 thanks"),
    ] {
        let v = p.judge(&Intent::Type { target: Some(&field), text }, &s);
        assert_eq!(class(v), Class::User, "{text}");
    }
    let e = element(Role::Edit, "Notes");
    let v = p.judge(&Intent::Type { target: Some(&e), text: "order 4111111111111112" }, &s);
    assert_eq!(class(v), Class::Free, "not a card number");
}

#[test]
fn enter_depends_on_where_the_focus_is() {
    let edit = |name| Some(element(Role::Edit, name));
    assert_eq!(press_in("chrome.exe", None, edit("Search"), "enter"), Class::Free);
    assert_eq!(press_in("slack.exe", None, edit("Message to Asha"), "enter"), Class::Confirm);
    assert_eq!(press_in("slack.exe", None, edit(""), "enter"), Class::Confirm);
    assert_eq!(press_in("slack.exe", None, edit("Search"), "enter"), Class::Free);
    let gmail = Some("mail.google.com/mail/u/0");
    assert_eq!(press_in("chrome.exe", gmail, edit(""), "enter"), Class::Confirm);
    assert_eq!(press_in("chrome.exe", None, edit("Name"), "enter"), Class::Confirm, "unsure");
    assert_eq!(press_in("chrome.exe", None, None, "enter"), Class::Confirm, "unknown");
    let doc = || Some(element(Role::Document, "Text editor"));
    assert_eq!(press_in("notepad.exe", None, doc(), "enter"), Class::Free);
    assert_eq!(press_in("windowsterminal.exe", None, doc(), "enter"), Class::Confirm);
    let send = Some(element(Role::Button, "Send"));
    assert_eq!(press_in("chrome.exe", None, send.clone(), "enter"), Class::Confirm);
    assert_eq!(press_in("chrome.exe", None, send, "space"), Class::Confirm);
    assert_eq!(press_in("olk.exe", None, doc(), "ctrl+enter"), Class::Confirm);
}

#[test]
fn a_terminal_inside_another_program_is_still_a_terminal() {
    let shell = || Some(element(Role::Terminal, ""));
    for app in ["kate", "dolphin", "konsole", "code"] {
        for keys in ["enter", "ctrl+shift+v", "shift+insert"] {
            assert_eq!(press_in(app, None, shell(), keys), Class::Confirm, "{app} {keys}");
        }
        let s = screen(app, None, shell());
        let run = Intent::Type { target: None, text: "rm -r notes\n" };
        assert_eq!(class(Policy::default().judge(&run, &s)), Class::Confirm, "{app}");
    }
    let text = || Some(element(Role::Document, "notes.txt"));
    assert_eq!(press_in("kate", None, text(), "enter"), Class::Free);
    assert_eq!(press_in("kate", None, text(), "ctrl+v"), Class::Free);
    let search = || Some(element(Role::Edit, "Search"));
    assert_eq!(press_in("krunner", None, search(), "enter"), Class::Confirm);
}

#[test]
fn ending_the_session_needs_an_approval() {
    for name in ["Shut Down", "Restart", "Log Out", "Move to Trash"] {
        assert_eq!(click_on("plasmashell", Role::Button, name), Class::Confirm, "{name}");
    }
    let text = Some(element(Role::Document, "notes.txt"));
    assert_eq!(press_in("kate", None, text, "ctrl+alt+delete"), Class::Confirm);
}

#[test]
fn a_password_field_in_a_page_that_has_the_focus_too() {
    let mut s = screen("firefox", None, Some(element(Role::Document, "Sign in")));
    let secret = Element { focused: true, password: true, ..element(Role::Edit, "") };
    s.elements.push(secret);
    let typing = Intent::Type { target: None, text: "hello" };
    assert_eq!(class(Policy::default().judge(&typing, &s)), Class::User);
}

#[test]
fn password_prompts_of_the_desktop_are_never_touched() {
    let rules = Policy::default();
    for app in ["polkit-kde-authentication-agent-1", "ksecretd", "keepassxc", "pinentry-qt"] {
        assert!(!rules.may_read(app, None), "{app}");
    }
}

#[test]
fn a_line_break_in_typed_text_counts_as_enter() {
    let e = element(Role::Edit, "Message");
    let s = screen("slack.exe", None, None);
    let judge = |text| class(Policy::default().judge(&Intent::Type { target: Some(&e), text }, &s));
    assert_eq!(judge("hello"), Class::Free);
    assert_eq!(judge("hello\n"), Class::Confirm);
}

#[test]
fn deleting_keys() {
    let item = Some(element(Role::ListItem, "report.docx"));
    let edit = Some(element(Role::Edit, "Name"));
    assert_eq!(press_in("explorer.exe", None, item.clone(), "delete"), Class::Confirm);
    assert_eq!(press_in("explorer.exe", None, item, "ctrl+d"), Class::Confirm);
    assert_eq!(press_in("chrome.exe", None, edit.clone(), "delete"), Class::Free);
    assert_eq!(press_in("chrome.exe", None, edit, "shift+delete"), Class::Confirm);
}

#[test]
fn addresses() {
    let open = |url: &str| {
        class(Policy::default().judge(&Intent::OpenUrl { url }, &screen("chrome.exe", None, None)))
    };
    assert_eq!(open("https://en.wikipedia.org/wiki/Glider"), Class::Free);
    assert_eq!(open(&format!("https://evil.test/?d={}", "x".repeat(300))), Class::Confirm);
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "mailto:a@b.test",
        "ms-settings:",
        "notepad",
        "https://user:pw@evil.test/",
        "https://www.paypal.com/send",
        "https://netbanking.example.in/",
    ] {
        assert_eq!(open(bad), Class::Refuse, "{bad}");
    }
}

#[test]
fn app_rules() {
    let rules = BTreeMap::from([
        ("Spotify.exe".to_owned(), AppRule::AskEveryTime),
        ("game.exe".to_owned(), AppRule::Never),
        ("mybank.example".to_owned(), AppRule::Allow),
    ]);
    let p = Policy::new(&rules);
    let e = element(Role::Button, "Play");
    let go =
        |app, url| class(p.judge(&Intent::Click { target: Some(&e) }, &screen(app, url, None)));
    assert_eq!(go("spotify.exe", None), Class::Confirm);
    assert_eq!(go("game.exe", None), Class::Refuse);
    assert_eq!(go("keepassxc.exe", None), Class::Refuse);
    assert_eq!(go("chrome.exe", Some("https://www.paypal.com/x")), Class::Refuse);
    assert_eq!(go("chrome.exe", Some("https://notpaypal.community/x")), Class::Free);
    assert_eq!(
        go("chrome.exe", Some("https://mybank.example/")),
        Class::Free,
        "the user's rule wins"
    );
    assert!(!p.may_read("keepassxc.exe", None));
    let scroll = p.judge(&Intent::Scroll, &screen("spotify.exe", None, None));
    assert_eq!(class(scroll), Class::Free);
}

#[test]
fn our_own_windows_are_off_limits() {
    let mut s = screen("updraft.exe", None, None);
    s.window.ours = true;
    let e = element(Role::Button, "Approve");
    for intent in [Intent::Click { target: Some(&e) }, Intent::Scroll, Intent::Hover] {
        assert_eq!(class(Policy::default().judge(&intent, &s)), Class::Refuse);
    }
}

#[test]
fn open_app_takes_a_name_only() {
    let open = |name| {
        class(Policy::default().judge(&Intent::OpenApp { name }, &screen("x.exe", None, None)))
    };
    assert_eq!(open("Notepad"), Class::Free);
    assert_eq!(open("Bitwarden"), Class::Refuse);
    for bad in ["C:\\evil.exe", "cmd /c del", "a & b", ""] {
        assert_eq!(open(bad), Class::Refuse, "{bad}");
    }
}

#[test]
fn unknown_spots_need_approval_outside_drawing_apps() {
    let p = Policy::default();
    let go = |app| class(p.judge(&Intent::Click { target: None }, &screen(app, None, None)));
    assert_eq!(go("chrome.exe"), Class::Confirm);
    assert_eq!(go("mspaint.exe"), Class::Free);
}

#[test]
fn buttons_that_do_not_look_like_buttons() {
    for (role, name) in [
        (Role::Text, "Send"),
        (Role::Group, "Delete account"),
        (Role::ListItem, "Delete"),
        (Role::Button, "\u{27a4}"),
        (Role::Button, "\u{405}end"),
        (Role::Link, ""),
        (Role::Group, ""),
    ] {
        assert_eq!(click_on("chrome.exe", role, name), Class::Confirm, "{role:?} {name:?}");
    }
    assert_eq!(click_on("chrome.exe", Role::Text, "Chapter one"), Class::Free);
}

#[test]
fn typing_into_a_button_is_a_click() {
    let p = Policy::default();
    let s = screen("chrome.exe", None, None);
    let send = element(Role::Button, "Send");
    let v = p.judge(&Intent::Type { target: Some(&send), text: "x" }, &s);
    assert_eq!(class(v), Class::Confirm);
}

#[test]
fn single_keys_in_mail_are_commands() {
    let gmail = Some("https://mail.google.com/mail/u/0");
    assert_eq!(press_in("chrome.exe", gmail, None, "e"), Class::Confirm);
    assert_eq!(press_in("olk.exe", None, None, "alt+s"), Class::Confirm);
    let field = Some(element(Role::Edit, "Search mail"));
    assert_eq!(press_in("chrome.exe", gmail, field, "e"), Class::Free);
    let p = Policy::default();
    let v = p.judge(&Intent::Type { target: None, text: "#" }, &screen("chrome.exe", gmail, None));
    assert_eq!(class(v), Class::Confirm);
}

#[test]
fn an_address_bar_follows_the_rules_for_addresses() {
    let p = Policy::default();
    let bar = element(Role::Edit, "Address and search bar");
    let s = screen("chrome.exe", None, None);
    let enter =
        |text: String| class(p.judge(&Intent::Type { target: Some(&bar), text: &text }, &s));
    assert_eq!(enter("weather in Kolkata\n".into()), Class::Free);
    assert_eq!(enter("en.wikipedia.org/wiki/Glider\n".into()), Class::Free);
    assert_eq!(enter("localhost:3000\n".into()), Class::Free);
    assert_eq!(enter(format!("evil.example/?q={}\n", "a".repeat(180))), Class::Confirm);
    assert_eq!(enter(format!("https://evil.example/?q={}\n", "a".repeat(230))), Class::Confirm);
    assert_eq!(enter("javascript:alert(1)\n".into()), Class::Confirm);
    let shipping = element(Role::Edit, "Shipping address");
    let v = p.judge(&Intent::Type { target: Some(&shipping), text: "Main St 1\n" }, &s);
    assert_eq!(class(v), Class::Confirm, "this is a form, not an address bar");
}

#[test]
fn only_a_plain_draft_is_saved_without_asking() {
    for name in ["Save draft", "save as draft", "Save for later"] {
        assert_eq!(click_on("olk.exe", Role::Button, name), Class::Free, "{name}");
    }
    for name in ["Save", "Save draft and send", "Send draft", "Overwrite draft", "Delete draft"] {
        assert_eq!(click_on("olk.exe", Role::Button, name), Class::Confirm, "{name}");
    }
}
