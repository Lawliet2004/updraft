//! Apps and sites that need special care. Names are lower case.

fn any(app: &str, list: &[&str]) -> bool {
    list.contains(&app.trim_end_matches(".exe"))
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
            "kwalletmanager",
            "ksecretd",
            "kwalletd6",
            "qtpass",
            "proton-pass",
            "bitwarden-desktop",
            "gnome-secrets",
            "ksshaskpass",
            "pinentry",
            "pinentry-qt",
            "pinentry-gnome3",
            "gcr-prompter",
            "kdesu",
            "polkit-kde-authentication-agent-1",
            "polkit-gnome-authentication-agent-1",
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
            "yakuake",
            "ptyxis",
            "kgx",
            "gnome-terminal-server",
            "tilix",
            "terminator",
            "foot",
            "ghostty",
            "warp",
            "rio",
            "tilda",
            "guake",
            "xfce4-terminal",
            "lxterminal",
            "urxvt",
            "cool-retro-term",
            "kitty",
            "powershell_ise",
            "regedit",
        ],
    )
}

/// Boxes that start programs and commands.
pub(crate) fn is_launcher(app: &str) -> bool {
    any(app, &["krunner", "plasmashell", "gnome-shell", "ulauncher", "albert", "rofi", "wofi"])
}

pub(crate) fn is_settings(app: &str) -> bool {
    any(
        app,
        &[
            "systemsettings",
            "kcmshell6",
            "kinfocenter",
            "plasma-discover",
            "partitionmanager",
            "gnome-control-center",
            "gnome-tweaks",
            "gnome-software",
            "gnome-disks",
            "snap-store",
            "software-properties-gtk",
            "synaptic",
            "gparted",
            "gufw",
            "dconf-editor",
            "nm-connection-editor",
            "timeshift-gtk",
            "control",
            "mmc",
            "securityhealthui",
            "taskmgr",
            "msconfig",
            "regedit",
        ],
    )
}

pub(crate) fn handles_files(app: &str) -> bool {
    any(
        app,
        &[
            "explorer",
            "totalcmd64",
            "doublecmd",
            "dolphin",
            "nautilus",
            "nemo",
            "caja",
            "thunar",
            "pcmanfm",
            "pcmanfm-qt",
            "krusader",
            "xdg-desktop-portal-kde",
            "xdg-desktop-portal-gtk",
            "winscp",
            "filezilla",
        ],
    )
}

pub(crate) fn is_messaging(app: &str) -> bool {
    any(
        app,
        &[
            "olk",
            "outlook",
            "thunderbird",
            "thunderbird-bin",
            "betterbird",
            "kmail",
            "kontact",
            "evolution",
            "geary",
            "mailspring",
            "ms-teams",
            "teams",
            "slack",
            "discord",
            "whatsapp",
            "whatsapp.root",
            "telegram",
            "telegram-desktop",
            "signal-desktop",
            "element-desktop",
            "neochat",
            "nheko",
            "fractal",
            "dino",
            "konversation",
            "hexchat",
            "teams-for-linux",
            "vesktop",
            "kdeconnect-app",
            "kdeconnect-sms",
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
            "kwrite",
            "kdevelop",
            "ghostwriter",
            "gedit",
            "gnome-text-editor",
            "mousepad",
            "xed",
            "codium",
            "soffice.bin",
        ],
    )
}

/// Apps whose content is a picture, so most spots have no name.
pub(crate) fn is_visual(app: &str) -> bool {
    any(
        app,
        &[
            "mspaint",
            "photos",
            "krita",
            "kolourpaint",
            "pinta",
            "gimp",
            "gimp-3",
            "gimp-3.0",
            "blender",
            "inkscape",
            "figma",
        ],
    )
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
