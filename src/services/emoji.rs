//! TikTok text-emoji conversion, ported from `src/shared/tiktokEmoji.ts`.
//! TikTok sends built-in emoji as codes such as `[laughcry]`; replace known codes with the closest Unicode emoji.

pub const TIKTOK_EMOJI: &[(&str, &str)] = &[
    ("thumb", "👍"),
    ("smile", "🙂"),
    ("happy", "😄"),
    ("laugh", "😆"),
    ("laughwithtears", "😂"),
    ("laughcry", "😂"),
    ("funnyface", "🤪"),
    ("cute", "😊"),
    ("angel", "😇"),
    ("wicked", "😈"),
    ("proud", "😏"),
    ("pride", "😏"),
    ("cool", "😎"),
    ("complacent", "😎"),
    ("yummy", "😋"),
    ("drool", "🤤"),
    ("flushed", "😳"),
    ("embarrassed", "😅"),
    ("surprised", "😮"),
    ("shock", "😲"),
    ("scream", "😱"),
    ("speechless", "😶"),
    ("sulk", "😒"),
    ("wronged", "🥺"),
    ("cry", "😢"),
    ("weep", "😭"),
    ("angry", "😠"),
    // Aliases and newer official codes (e.g. the Rocky/Rosie/Jollie/Sage sets).
    ("joyful", "😄"),
    ("blink", "😉"),
    ("tears", "😭"),
    ("awkward", "😬"),
    ("lovely", "🥰"),
    ("nap", "😴"),
    ("skull", "💀"),
    ("loveface", "😍"),
    ("hearteyes", "😍"),
    ("wow", "😮"),
    ("rage", "😡"),
    ("shout", "😤"),
    ("thinking", "🤔"),
    ("slap", "🤚"),
    ("smileface", "😊"),
    ("stun", "😲"),
    ("astonish", "😲"),
    ("evil", "😈"),
    ("disdain", "😒"),
    ("excited", "🤩"),
    ("greedy", "🤑"),
    ("hehe", "😁"),
    ("facewithrollingeyes", "🙄"),
    ("doge", "🐶"),
    ("dog", "🐶"),
    ("clown", "🤡"),
    ("lmao", "😂"),
    ("cat", "🐱"),
    ("facepalm", "🤦"),
    ("smirk", "😏"),
    ("rose", "🌹"),
    ("sick", "🤒"),
    ("scared", "😨"),
    ("hug", "🤗"),
    ("rockyserious", "😐"),
    ("rockyloveit", "😍"),
    ("rockyproud", "😏"),
    ("rockycool", "😎"),
    ("rosiedislike", "😒"),
    ("rosiekisskiss", "😘"),
    ("rosieawkward", "😬"),
    ("rosiecute", "🥰"),
    ("jolliekissingface", "😗"),
    ("jolliewow", "😮"),
    ("jolliesatisfied", "😌"),
    ("jolliespeechless", "😶"),
    ("sagethink", "🤔"),
    ("sagefulfilled", "😌"),
    ("sageclever", "🧐"),
    ("sagemoney", "🤑"),
];

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EmojiResult {
    pub text: String,
    pub codes: u32,
    pub converted: u32,
    pub unknown: Vec<String>,
}

fn lookup(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    TIKTOK_EMOJI.iter().find(|(k, _)| *k == lower).map(|(_, v)| *v)
}

fn code_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Replace `[code]` tokens where the code is 2..=31 chars, starts with a letter and is alphanumeric/underscore.
pub fn convert_tiktok_emoji(text: &str) -> EmojiResult {
    let chars: Vec<char> = text.chars().collect();
    let mut out = EmojiResult::default();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '[' {
            // Find closing bracket with a valid code.
            let mut j = i + 1;
            if j < chars.len() && chars[j].is_ascii_alphabetic() {
                j += 1;
                while j < chars.len() && code_char(chars[j]) {
                    j += 1;
                }
                if j < chars.len() && chars[j] == ']' {
                    let len = j - (i + 1);
                    if (2..=31).contains(&len) {
                        let name: String = chars[i + 1..j].iter().collect();
                        out.codes += 1;
                        match lookup(&name) {
                            Some(emoji) => {
                                out.converted += 1;
                                out.text.push_str(emoji);
                            }
                            None => {
                                out.unknown.push(name.to_ascii_lowercase());
                                out.text.push('[');
                                out.text.push_str(&name);
                                out.text.push(']');
                            }
                        }
                        i = j + 1;
                        continue;
                    }
                }
            }
        }
        out.text.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_known_and_keeps_unknown() {
        let r = convert_tiktok_emoji("Halo [laughcry] [TidakAda] [x] [a] [thumb]!");
        assert_eq!(r.text, "Halo 😂 [TidakAda] [x] [a] 👍!");
        assert_eq!(r.codes, 3);
        assert_eq!(r.converted, 2);
        assert_eq!(r.unknown, vec!["tidakada"]);
    }

    #[test]
    fn code_rules_match_upstream() {
        // single-letter code and spaces inside brackets are not codes
        let r = convert_tiktok_emoji("[a] [smile face] [] [smile]");
        assert_eq!(r.text, "[a] [smile face] [] 🙂");
        assert_eq!(r.codes, 1);
    }

    #[test]
    fn newer_codes_convert() {
        let r = convert_tiktok_emoji("[rockyproud] [sagethink] [blink] [unknowncode]");
        assert_eq!(r.text, "😏 🤔 😉 [unknowncode]");
        assert_eq!(r.converted, 3);
        assert_eq!(r.unknown, vec!["unknowncode"]);
    }
}
