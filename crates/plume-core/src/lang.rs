//! The languages: of what the user reads, and of what the user says.

/// The languages of the interface, and of the prompts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

impl Lang {
    /// Language of the AI prompts for a dictated text: the French ones when it is in French, else the English ones.
    pub fn of_text(text: &str) -> Lang {
        // Frequent in French and rare elsewhere: neither "la", which Spanish has, nor "du", which German has.
        const FRENCH: &str = " je j tu il elle on nous vous c ça est et un une au aux dans avec pour pas qui mais ou où faut fait les ce cette sur mon mes moi toi oui ouais là y ne n qu été être comme plus très ";
        let lower = text.to_lowercase();
        let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let french = words.iter().filter(|w| FRENCH.contains(&format!(" {w} "))).count();
        if french * 8 >= words.len().max(1) {
            Lang::Fr
        } else {
            Lang::En
        }
    }

    /// Picks the French or the English string.
    pub fn pick<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Fr => fr,
            Lang::En => en,
        }
    }
}

/// Languages the default speech model recognises by itself.
const EUROPEAN: [&str; 25] = [
    "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hr", "hu", "it", "lt", "lv", "mt", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "uk",
];

pub fn is_european(code: &str) -> bool {
    EUROPEAN.contains(&code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_is_told_from_the_others() {
        for text in ["Salut Marc, est-ce que tu peux m'envoyer le devis lundi ?", "Ok, c'est parti."] {
            assert_eq!(Lang::of_text(text), Lang::Fr, "{text}");
        }
        for text in [
            "Hi Marc, can you send me the quote on Monday?",
            "Kannst du mir das Angebot am Montag schicken?",
            "Hola, ¿me puedes mandar el presupuesto que pedí la semana pasada?",
            "Ciao, mi mandi il preventivo che ti ho chiesto?",
        ] {
            assert_eq!(Lang::of_text(text), Lang::En, "{text}");
        }
    }
}
