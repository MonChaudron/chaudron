//! Nombres et quantités en mots, pour la voix d'Alexa : « huit cents grammes », « une cuillère à soupe et demie ».
//! Le texte lu (`spoken_text`) n'écrit plus de nombres en lettres : le gabarit les rend ici.

use super::format::{quarter, round_measure};
use crate::types::Unit;

const UNITS: [&str; 17] = [
    "zéro", "un", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix", "onze",
    "douze", "treize", "quatorze", "quinze", "seize",
];
const TENS: [&str; 7] = [
    "",
    "dix",
    "vingt",
    "trente",
    "quarante",
    "cinquante",
    "soixante",
];

fn below_100(n: u32) -> String {
    let n = n as usize;
    if n < 17 {
        return UNITS[n].to_owned();
    }
    if n < 20 {
        return format!("dix-{}", UNITS[n - 10]);
    }
    let (t, u) = (n / 10, n % 10);
    match t {
        7 if u == 1 => "soixante et onze".to_owned(),
        7 => format!("soixante-{}", below_100((10 + u) as u32)),
        8 if u == 0 => "quatre-vingts".to_owned(),
        8 => format!("quatre-vingt-{}", UNITS[u]),
        9 => format!("quatre-vingt-{}", below_100((10 + u) as u32)),
        _ if u == 0 => TENS[t].to_owned(),
        _ if u == 1 => format!("{} et un", TENS[t]),
        _ => format!("{}-{}", TENS[t], UNITS[u]),
    }
}

fn below_1000(n: u32) -> String {
    let (h, r) = (n / 100, n % 100);
    if h == 0 {
        return below_100(r);
    }
    let hundreds = if h == 1 {
        "cent".to_owned()
    } else {
        format!("{} cent", UNITS[h as usize])
    };
    match r {
        0 if h > 1 => format!("{hundreds}s"),
        0 => hundreds,
        _ => format!("{hundreds} {}", below_100(r)),
    }
}

/// Au féminin : « une », « vingt et une ».
fn feminine(n: u32) -> String {
    let text = number(n);
    match text.strip_suffix("un") {
        Some(head) if head.is_empty() || head.ends_with(' ') || head.ends_with('-') => {
            format!("{head}une")
        }
        _ => text,
    }
}

/// Un entier en mots, de 0 à 999 999 (« quatre-vingts », « deux cent un », « mille deux cents »).
pub fn number(n: u32) -> String {
    // « un million », « deux millions » : million est un nom, il s'accorde (u32 s'arrête sous cinq milliards).
    let (m, rest) = (n / 1_000_000, n % 1_000_000);
    if m > 0 {
        let millions = match m {
            1 => "un million".to_owned(),
            _ => format!("{} millions", below_million(m)),
        };
        return match rest {
            0 => millions,
            _ => format!("{millions} {}", below_million(rest)),
        };
    }
    below_million(n)
}

/// De 0 à 999 999.
fn below_million(n: u32) -> String {
    let (k, r) = (n / 1000, n % 1000);
    if k == 0 {
        return below_1000(r);
    }
    // « deux cent mille », « quatre-vingt mille » : sans le s devant mille.
    let thousands = match k {
        1 => "mille".to_owned(),
        _ => {
            let head = below_1000(k);
            let head = head
                .strip_suffix("cents")
                .map_or(head.clone(), |h| format!("{h}cent"));
            let head = head
                .strip_suffix("vingts")
                .map_or(head.clone(), |h| format!("{h}vingt"));
            format!("{head} mille")
        }
    };
    if r == 0 {
        thousands
    } else {
        format!("{thousands} {}", below_1000(r))
    }
}

/// Un nombre au quart près : « deux », « un et demi », « un demi », « trois quarts », « deux et quart ».
pub fn quarters(q: f32) -> String {
    let n = quarter(q);
    let whole = n.floor() as u32;
    let fraction = ((n - n.floor()) * 4.0).round() as u32;
    match (whole, fraction) {
        (w, 0) => number(w),
        (0, 1) => "un quart".to_owned(),
        (0, 2) => "un demi".to_owned(),
        (0, _) => "trois quarts".to_owned(),
        (w, 1) => format!("{} et quart", number(w)),
        (w, 2) => format!("{} et demi", number(w)),
        (w, _) => format!("{} trois quarts", number(w)),
    }
}

/// « une cuillère à soupe », « deux cuillères à café et demie », « une demi-cuillère à café ».
fn spoons(q: f32, kind: &str) -> String {
    let n = quarter(q);
    let whole = n.floor() as u32;
    let fraction = ((n - n.floor()) * 4.0).round() as u32;
    let noun = |w: u32| {
        format!(
            "{} cuillère{} à {kind}",
            feminine(w),
            if w > 1 { "s" } else { "" }
        )
    };
    match (whole, fraction) {
        (w, 0) => noun(w),
        (0, 1) => format!("un quart de cuillère à {kind}"),
        (0, 2) => format!("une demi-cuillère à {kind}"),
        (0, _) => format!("trois quarts de cuillère à {kind}"),
        (w, 1) => format!("{} et quart", noun(w)),
        (w, 2) => format!("{} et demie", noun(w)),
        (w, _) => format!("{} trois quarts", noun(w)),
    }
}

/// « huit cents grammes », « un kilo deux cents », « deux kilos et demi ».
fn measure(q: f32, small: (&str, &str), big: &str) -> String {
    let q = round_measure(q) as u32;
    if q < 1000 {
        let (one, many) = small;
        return format!("{} {}", number(q), if q > 1 { many } else { one });
    }
    let (k, r) = (q / 1000, q % 1000);
    let bigs = format!("{big}{}", if k > 1 { "s" } else { "" });
    match r {
        0 => format!("{} {bigs}", number(k)),
        500 => format!("{} {bigs} et demi", number(k)),
        _ => format!("{} {bigs} {}", number(k), number(r)),
    }
}

/// Une quantité à lire : « huit cents grammes », « un kilo deux cents », « deux cents millilitres », « un litre et
/// demi », « une cuillère à soupe et demie », « deux pincées », « deux et demi » (pièces), « au goût ».
pub fn quantity(qty: Option<f32>, unit: Unit) -> String {
    let Some(q) = qty else {
        return "au goût".to_owned();
    };
    match unit {
        Unit::G => measure(q, ("gramme", "grammes"), "kilo"),
        Unit::Ml => measure(q, ("millilitre", "millilitres"), "litre"),
        Unit::Piece => quarters(q),
        Unit::Tbsp => spoons(q, "soupe"),
        Unit::Tsp => spoons(q, "café"),
        Unit::Pinch => {
            let n = q.round().max(1.0) as u32;
            format!("{} pincée{}", feminine(n), if n > 1 { "s" } else { "" })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn millions_sans_panique() {
        assert_eq!(number(1_000_000), "un million");
        assert_eq!(number(1_700_000), "un million sept cent mille");
        assert_eq!(number(2_000_080), "deux millions quatre-vingts");
        assert_eq!(
            number(u32::MAX),
            "quatre mille deux cent quatre-vingt-quatorze millions neuf cent soixante-sept mille deux cent quatre-vingt-quinze"
        );
    }

    #[test]
    fn nombres_en_mots() {
        let cases = [
            (0, "zéro"),
            (1, "un"),
            (16, "seize"),
            (17, "dix-sept"),
            (21, "vingt et un"),
            (22, "vingt-deux"),
            (71, "soixante et onze"),
            (72, "soixante-douze"),
            (80, "quatre-vingts"),
            (81, "quatre-vingt-un"),
            (91, "quatre-vingt-onze"),
            (100, "cent"),
            (101, "cent un"),
            (200, "deux cents"),
            (201, "deux cent un"),
            (880, "huit cent quatre-vingts"),
            (1000, "mille"),
            (1200, "mille deux cents"),
            (2000, "deux mille"),
            (21000, "vingt et un mille"),
        ];
        for (n, text) in cases {
            assert_eq!(number(n), text, "{n}");
        }
    }

    #[test]
    fn quarts_en_mots() {
        assert_eq!(quarters(2.0), "deux");
        assert_eq!(quarters(1.5), "un et demi");
        assert_eq!(quarters(0.5), "un demi");
        assert_eq!(quarters(0.25), "un quart");
        assert_eq!(quarters(0.75), "trois quarts");
        assert_eq!(quarters(2.25), "deux et quart");
        assert_eq!(quarters(2.75), "deux trois quarts");
    }

    #[test]
    fn quantites_en_mots() {
        assert_eq!(quantity(Some(800.0), Unit::G), "huit cents grammes");
        assert_eq!(quantity(Some(1.0), Unit::G), "un gramme");
        assert_eq!(quantity(Some(1000.0), Unit::G), "un kilo");
        assert_eq!(quantity(Some(1200.0), Unit::G), "un kilo deux cents");
        assert_eq!(quantity(Some(2500.0), Unit::G), "deux kilos et demi");
        assert_eq!(quantity(Some(2300.0), Unit::G), "deux kilos trois cents");
        assert_eq!(quantity(Some(200.0), Unit::Ml), "deux cents millilitres");
        assert_eq!(quantity(Some(1500.0), Unit::Ml), "un litre et demi");
        assert_eq!(quantity(Some(2000.0), Unit::Ml), "deux litres");
        assert_eq!(quantity(Some(1.0), Unit::Tbsp), "une cuillère à soupe");
        assert_eq!(
            quantity(Some(1.5), Unit::Tbsp),
            "une cuillère à soupe et demie"
        );
        assert_eq!(quantity(Some(2.0), Unit::Tsp), "deux cuillères à café");
        assert_eq!(quantity(Some(0.5), Unit::Tsp), "une demi-cuillère à café");
        assert_eq!(quantity(Some(2.0), Unit::Pinch), "deux pincées");
        assert_eq!(quantity(Some(1.0), Unit::Pinch), "une pincée");
        assert_eq!(quantity(Some(2.5), Unit::Piece), "deux et demi");
        assert_eq!(quantity(None, Unit::G), "au goût");
    }
}
