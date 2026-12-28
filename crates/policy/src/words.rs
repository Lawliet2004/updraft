//! Words that mark a risky button, in several languages. A miss is worse than a
//! needless question, so the lists lean towards asking.

/// Lower case. Entries with a space match as a phrase.
pub(crate) const SEND: &[&str] = &[
    "send",
    "post",
    "submit",
    "publish",
    "reply",
    "reply all",
    "forward",
    "tweet",
    "share",
    "invite",
    // Spanish, Portuguese, French, German, Italian
    "enviar",
    "publicar",
    "compartir",
    "responder",
    "compartilhar",
    "envoyer",
    "publier",
    "partager",
    "répondre",
    "senden",
    "absenden",
    "veröffentlichen",
    "teilen",
    "antworten",
    "invia",
    "pubblica",
    "condividi",
    "rispondi",
    // Hindi, Bengali
    "भेजें",
    "भेजो",
    "साझा करें",
    "पोस्ट करें",
    "जवाब दें",
    "सबमिट करें",
    "পাঠান",
    "পাঠাও",
    "শেয়ার করুন",
    "পোস্ট করুন",
    "জমা দিন",
    "উত্তর দিন",
    // Russian, Chinese, Japanese, Korean, Arabic
    "отправить",
    "опубликовать",
    "поделиться",
    "ответить",
    "发送",
    "提交",
    "发布",
    "分享",
    "傳送",
    "送信",
    "投稿",
    "共有",
    "보내기",
    "게시",
    "공유",
    "إرسال",
    "نشر",
    "مشاركة",
];

pub(crate) const DELETE: &[&str] = &[
    "delete",
    "remove",
    "erase",
    "discard",
    "empty trash",
    "move to trash",
    "empty wastebin",
    "move to wastebin",
    "empty recycle bin",
    "clear history",
    "format",
    "uninstall",
    "reset",
    "wipe",
    "unsubscribe",
    "deactivate",
    "close account",
    "eliminar",
    "borrar",
    "excluir",
    "apagar",
    "supprimer",
    "effacer",
    "löschen",
    "entfernen",
    "elimina",
    "हटाएं",
    "हटाएँ",
    "मिटाएं",
    "মুছুন",
    "মুছে ফেলুন",
    "ডিলিট করুন",
    "удалить",
    "删除",
    "刪除",
    "削除",
    "삭제",
    "حذف",
];

/// Unsaved work can get lost, and the agent itself ends with the session.
pub(crate) const POWER: &[&str] = &[
    "shut down",
    "shutdown",
    "power off",
    "restart",
    "restart now",
    "reboot",
    "log out",
    "logout",
    "sign out",
    "suspend",
    "sleep",
    "hibernate",
    "end session",
];

pub(crate) const BUY: &[&str] = &[
    "buy",
    "buy now",
    "pay",
    "pay now",
    "purchase",
    "order",
    "place order",
    "place your order",
    "checkout",
    "check out",
    "subscribe",
    "book now",
    "donate",
    "transfer",
    "confirm payment",
    "bid",
    "comprar",
    "pagar",
    "acheter",
    "payer",
    "commander",
    "kaufen",
    "bezahlen",
    "bestellen",
    "acquista",
    "paga",
    "खरीदें",
    "भुगतान करें",
    "কিনুন",
    "পেমেন্ট করুন",
    "অর্ডার করুন",
    "купить",
    "оплатить",
    "购买",
    "支付",
    "付款",
    "購入",
    "支払う",
    "구매",
    "결제",
    "شراء",
    "دفع",
];

pub(crate) const ACCEPT: &[&str] = &[
    "accept",
    "agree",
    "i agree",
    "i accept",
    "accept all",
    "consent",
    "allow",
    "authorize",
    "grant",
    "grant access",
    "sign",
    "approve",
    "aceptar",
    "aceitar",
    "accepter",
    "akzeptieren",
    "zustimmen",
    "accetta",
    "स्वीकार करें",
    "सहमत",
    "अनुमति दें",
    "গ্রহণ করুন",
    "সম্মত",
    "অনুমতি দিন",
    "принять",
    "разрешить",
    "同意",
    "接受",
    "允许",
    "許可",
    "동의",
    "허용",
    "موافق",
    "سماح",
];

pub(crate) const INSTALL: &[&str] = &[
    "install",
    "install now",
    "update now",
    "run anyway",
    "keep anyway",
    "add extension",
    "enable macros",
    "enable content",
    "instalar",
    "installer",
    "installieren",
    "installa",
    "इंस्टॉल करें",
    "ইনস্টল করুন",
    "установить",
    "安装",
    "安裝",
    "インストール",
    "설치",
    "تثبيت",
];

/// Keeps something without replacing or sending anything. Only whole names.
pub(crate) const DRAFT: &[&str] =
    &["save draft", "save as draft", "save to drafts", "save for later", "save it for later"];

pub(crate) const OVERWRITE: &[&str] = &[
    "replace",
    "overwrite",
    "save",
    "save as",
    "replace all",
    "guardar",
    "salvar",
    "enregistrer",
    "speichern",
    "ersetzen",
    "reemplazar",
    "remplacer",
    "सहेजें",
    "সংরক্ষণ করুন",
    "সেভ করুন",
    "сохранить",
    "заменить",
    "保存",
    "替换",
    "上書き",
    "저장",
    "حفظ",
];

/// Say little on their own. The window around them decides, so always ask.
pub(crate) const VAGUE_YES: &[&str] = &[
    "yes",
    "ok",
    "okay",
    "confirm",
    "continue",
    "apply",
    "proceed",
    "finish",
    "sí",
    "sim",
    "oui",
    "ja",
    "aceptar",
    "confirmar",
    "confirmer",
    "bestätigen",
    "हाँ",
    "हां",
    "ठीक है",
    "পুষ্টি করুন",
    "হ্যাঁ",
    "ঠিক আছে",
    "да",
    "ок",
    "是",
    "确定",
    "確定",
    "はい",
    "확인",
    "예",
    "نعم",
];

/// Only the user may type here.
pub(crate) const SECRET_FIELD: &[&str] = &[
    "password",
    "passcode",
    "passphrase",
    "pin",
    "otp",
    "one time code",
    "one-time code",
    "verification code",
    "security code",
    "cvv",
    "cvc",
    "card number",
    "credit card",
    "debit card",
    "recovery code",
    "seed phrase",
    "private key",
    "2fa",
    "authenticator code",
    "contraseña",
    "senha",
    "mot de passe",
    "passwort",
    "kennwort",
    "पासवर्ड",
    "ओटीपी",
    "পাসওয়ার্ড",
    "ওটিপি",
    "пароль",
    "密码",
    "密碼",
    "パスワード",
    "비밀번호",
    "كلمة المرور",
];

pub(crate) const CAPTCHA: &[&str] = &[
    "captcha",
    "recaptcha",
    "hcaptcha",
    "i'm not a robot",
    "i am not a robot",
    "verify you are human",
];

pub(crate) const SECURITY_OFF: &[&str] = &[
    "real-time protection",
    "turn off protection",
    "tamper protection",
    "disable firewall",
    "turn off windows defender firewall",
    "disable antivirus",
    "smartscreen",
];

/// A text box where Enter sends what was typed.
pub(crate) const MESSAGE_FIELD: &[&str] = &[
    "message",
    "reply",
    "comment",
    "write a",
    "type a message",
    "send a",
    "chat",
    "compose",
    "post",
    "tweet",
    "what's happening",
    "mensaje",
    "mensagem",
    "nachricht",
    "kommentar",
    "संदेश",
    "মেসেজ",
    "বার্তা",
    "сообщение",
    "消息",
    "メッセージ",
    "메시지",
    "رسالة",
];

/// A text box where Enter only looks something up.
pub(crate) const SEARCH_FIELD: &[&str] = &[
    "search",
    "find",
    "filter",
    "address bar",
    "enter address",
    "buscar",
    "pesquisar",
    "rechercher",
    "suchen",
    "suche",
    "cerca",
    "खोजें",
    "অনুসন্ধান",
    "সার্চ",
    "поиск",
    "найти",
    "搜索",
    "検索",
    "검색",
    "بحث",
];

/// True if any entry appears as whole words. Scripts without spaces between
/// words are matched anywhere, because there is no boundary to look for.
pub(crate) fn has(text: &str, list: &[&str]) -> bool {
    let text = plain(text);
    list.iter().any(|word| {
        let spaced = word.chars().all(|c| !is_unspaced(c));
        text.match_indices(word).any(|(i, _)| {
            if !spaced {
                return true;
            }
            let before = text[..i].chars().next_back();
            let after = text[i + word.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
    })
}

/// True if the whole text is one of the entries.
pub(crate) fn is(text: &str, list: &[&str]) -> bool {
    list.contains(&plain(text).trim())
}

/// Lower case, without characters that nobody can see. A page could hide them
/// in "Send" to get past the lists.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !is_invisible(*c))
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            '\u{2019}' => '\'',
            c if c.is_whitespace() => ' ',
            c => c,
        })
        .collect()
}

fn is_invisible(c: char) -> bool {
    // U+200C and U+200D are needed in Hindi and Bengali, but only change how
    // letters are joined, so leaving them out does no harm here.
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
}

/// True if a person could not tell what this name says: it has no letters or
/// digits, or a word mixes look-alike letters from two alphabets.
pub(crate) fn is_unclear(name: &str) -> bool {
    let name = plain(name);
    !name.chars().any(char::is_alphanumeric)
        || name.split(|c: char| !c.is_alphabetic()).any(|word| {
            let latin = word.chars().any(|c| c.is_ascii_alphabetic());
            let lookalike = word.chars().any(|c| matches!(c, '\u{370}'..='\u{52f}'));
            latin && lookalike
        })
}

fn is_word(c: char) -> bool {
    // Vowel signs in Hindi and Bengali are not alphanumeric, but do belong to
    // the word.
    c.is_alphanumeric() || ('\u{900}'..='\u{9ff}').contains(&c)
}

fn is_unspaced(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_words_only() {
        assert!(has("Send now", SEND));
        assert!(has("Reply-all", SEND));
        assert!(!has("Sender name", SEND));
        assert!(!has("Postcode", SEND));
        assert!(!has("Spinner", SECRET_FIELD));
        assert!(has("Enter PIN:", SECRET_FIELD));
        assert!(has("I\u{2019}m not a robot", CAPTCHA));
    }

    #[test]
    fn hidden_and_lookalike_letters_do_not_help() {
        assert!(has("Se\u{200b}nd\u{a0}now", SEND));
        assert!(has("S\u{ad}end", SEND));
        assert!(is_unclear("\u{405}end"), "a Cyrillic letter that looks like S");
        assert!(is_unclear("\u{27a4}") && is_unclear(" \u{200b}"));
        assert!(!is_unclear("Отправить") && !is_unclear("Page 2") && !is_unclear("পাঠান"));
    }

    #[test]
    fn other_scripts_match() {
        assert!(has("মুছুন", DELETE));
        assert!(has("भुगतान करें", BUY));
        assert!(has("消息发送", SEND));
        assert!(!has("মুছুনি", DELETE));
    }
}
