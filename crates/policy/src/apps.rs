//! Apps and sites that need special care. Names are lower case.

fn any(app: &str, list: &[&str]) -> bool {
    let name = app.trim_end_matches(".exe");
    list.iter().any(|known| name == *known)
}

pub(crate) fn is_password_manager(app: &str) -> bool {
    any(
        app,
        &[
            "1password",
            "bitwarden",
            "keepass",
            "keepassxc",
            "lastpass",
            "dashlane",
            "enpass",
            "nordpass",
            "protonpass",
            "proton pass",
            "roboform",
            "keeperpasswordmanager",
            "kwalletmanager5",
            "seahorse",
            "credential manager",
            "authy desktop",
        ],
    )
}

pub(crate) fn is_terminal(app: &str) -> bool {
    any(
        app,
        &[
            "cmd",
            "powershell",
            "pwsh",
            "windowsterminal",
            "wt",
            "conhost",
            "openconsole",
            "bash",
            "wsl",
            "mintty",
            "alacritty",
            "wezterm-gui",
            "hyper",
            "putty",
            "konsole",
            "gnome-terminal",
            "xterm",
            "kitty",
            "powershell_ise",
            "regedit",
        ],
    )
}

pub(crate) fn is_settings(app: &str) -> bool {
    any(
        app,
        &["systemsettings", "control", "mmc", "securityhealthui", "taskmgr", "msconfig", "regedit"],
    )
}

pub(crate) fn handles_files(app: &str) -> bool {
    any(app, &["explorer", "totalcmd64", "doublecmd", "dolphin", "nautilus", "winscp", "filezilla"])
}

pub(crate) fn is_messaging(app: &str) -> bool {
    any(
        app,
        &[
            "olk",
            "outlook",
            "thunderbird",
            "ms-teams",
            "teams",
            "slack",
            "discord",
            "whatsapp",
            "whatsapp.root",
            "telegram",
            "signal",
            "zoom",
            "messenger",
            "skype",
            "wechat",
            "line",
            "element",
        ],
    )
}

pub(crate) fn is_editor(app: &str) -> bool {
    any(
        app,
        &[
            "notepad",
            "notepad++",
            "winword",
            "wordpad",
            "code",
            "sublime_text",
            "onenote",
            "obsidian",
            "kate",
        ],
    )
}

/// Apps whose content is a picture, so most spots have no name.
pub(crate) fn is_visual(app: &str) -> bool {
    any(app, &["mspaint", "photos", "krita", "gimp", "gimp-3", "blender", "inkscape", "figma"])
}

pub(crate) fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'))
}

pub(crate) fn is_messaging_site(host: &str) -> bool {
    [
        "mail.google.com",
        "outlook.live.com",
        "outlook.office.com",
        "outlook.cloud.microsoft",
        "web.whatsapp.com",
        "web.telegram.org",
        "messenger.com",
        "facebook.com",
        "instagram.com",
        "x.com",
        "twitter.com",
        "linkedin.com",
        "slack.com",
        "discord.com",
        "teams.microsoft.com",
        "reddit.com",
        "chat.google.com",
        "mail.yahoo.com",
        "mail.proton.me",
    ]
    .iter()
    .any(|d| host_matches(host, d))
}

/// A short list can never be complete, so names that contain a bank word count
/// too. The user can allow a site that was caught by mistake.
pub(crate) fn is_banking(host: &str) -> bool {
    const SITES: &[&str] = &[
        "paypal.com",
        "wise.com",
        "revolut.com",
        "stripe.com",
        "chase.com",
        "wellsfargo.com",
        "citi.com",
        "hsbc.com",
        "barclays.co.uk",
        "onlinesbi.sbi",
        "sbi.co.in",
        "hdfc.com",
        "icicibank.com",
        "paytm.com",
        "phonepe.com",
        "bkash.com",
        "coinbase.com",
        "binance.com",
        "kraken.com",
        "fidelity.com",
        "schwab.com",
        "zerodha.com",
    ];
    SITES.iter().any(|d| host_matches(host, d))
        || host.split('.').any(|label| {
            label.starts_with("bank") || label.ends_with("bank") || label.contains("netbanking")
        })
}
