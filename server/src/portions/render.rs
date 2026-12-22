//! Gabarits des textes d'une recette, rendus pour une cuisson.
//!
//! | Forme | Rendu |
//! |---|---|
//! | `{carrot}` | la quantité de la ligne : « 800 g » (voix : « huit cents grammes ») |
//! | `{salmon:pièces}` | le nombre de pièces : « 8 » |
//! | `{carrot:nom}` | le nom de l'ingrédient retenu : « carottes » |
//! | `{fournée}` | « Fournée 2 sur 3 », rien s'il n'y en a qu'une |
//! | `{tour}` | « Tour 2 sur 2 », rien hors des deux tours |
//! | `[plusieurs: …]` | le texte s'il y a plusieurs fournées, rien sinon |
//!
//! Rien d'autre : une accolade inconnue, une accolade ou un crochet `[plusieurs:` mal fermés sont refusés par
//! [`check`]. Un texte sans gabarit se rend tel quel.

use std::collections::HashMap;

use super::{format, words};
use crate::types::Unit;

/// Une ligne de la recette, pour la cuisson : quantité rendue (barème, remplacement, arrondi), nom retenu, pièces.
#[derive(Clone, Debug, PartialEq)]
pub struct LineView {
    /// Nulle : « au goût ».
    pub qty: Option<f32>,
    pub unit: Unit,
    /// Nom de l'ingrédient retenu (« Lieu noir » quand le colin est remplacé).
    pub name: String,
    /// Nombre de pièces : la quantité d'une ligne en pièces, ou sa masse ÷ le poids d'une pièce ; nul sinon.
    pub pieces: Option<f32>,
}

/// La fournée en cours d'un geste en fournées.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    /// À partir de 0.
    pub index: u16,
    pub count: u16,
    /// Lignes chargées : leur quantité rendue est la part de la fournée.
    pub codes: Vec<String>,
}

/// Ce qu'il faut pour rendre un texte.
#[derive(Clone, Debug, Default)]
pub struct Ctx<'a> {
    pub lines: HashMap<&'a str, LineView>,
    pub batch: Option<Batch>,
    /// Tour en cours (à partir de 0) et nombre de tours, hors plan à un seul tour : nul.
    pub round: Option<(u16, u16)>,
}

/// Pour l'écran ou pour la voix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Screen,
    Voice,
}

/// Ce qu'une ligne permet : être citée, et compter ses pièces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Citable {
    pub countable: bool,
}

/// Un gabarit refusé : le message dit lequel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateError(pub String);

/// Vérifie les gabarits d'un texte : formes connues, codes des lignes de la recette, pièces comptables.
pub fn check(text: &str, lines: &HashMap<&str, Citable>) -> Result<(), TemplateError> {
    for tag in tags(&parse(text)?) {
        let (code, countable) = match tag {
            Tag::Qty(c) | Tag::Name(c) => (c, false),
            Tag::Pieces(c) => (c, true),
            Tag::Batch | Tag::Round => continue,
        };
        let Some(line) = lines.get(code.as_str()) else {
            return Err(TemplateError(format!(
                "{{{code}}} : pas une ligne de la recette"
            )));
        };
        if countable && !line.countable {
            return Err(TemplateError(format!(
                "{{{code}:pièces}} : la ligne ne se compte pas en pièces (ni pièces, ni poids d'une pièce)"
            )));
        }
    }
    Ok(())
}

/// Rend un texte (supposé vérifié : un texte invalide est rendu tel quel).
pub fn render(text: &str, ctx: &Ctx, how: How) -> String {
    match parse(text) {
        Ok(tokens) => {
            let mut out = String::new();
            emit(&tokens, ctx, how, &mut out, &mut false);
            out
        }
        Err(_) => text.to_owned(),
    }
}

/// Le texte écrit-il une quantité en dur (« Carottes (800 g) », « 1,2 kg », « 300 ml ») ? Les durées, températures
/// et tailles de coupe ne comptent pas. Sert au badge « textes pour N portions ».
pub fn has_fixed_quantity(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut depth = 0;
    while i < chars.len() {
        match chars[i] {
            '{' => depth += 1,
            '}' => depth -= 1,
            c if depth == 0 && c.is_ascii_digit() => {
                while i < chars.len()
                    && (chars[i].is_ascii_digit() || matches!(chars[i], ',' | '.'))
                {
                    i += 1;
                }
                let mut j = i;
                if j < chars.len() && matches!(chars[j], ' ' | '\u{a0}' | '\u{202f}') {
                    j += 1;
                }
                let start = j;
                while j < chars.len() && chars[j].is_alphabetic() {
                    j += 1;
                }
                let word: String = chars[start..j].iter().collect();
                if matches!(word.as_str(), "g" | "kg" | "ml" | "cl" | "l") {
                    return true;
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

#[derive(Clone, Debug, PartialEq)]
enum Tag {
    Qty(String),
    Pieces(String),
    Name(String),
    Batch,
    Round,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Text(String),
    Tag(Tag),
    /// `[plusieurs: …]`
    Many(Vec<Token>),
}

const MANY: &str = "[plusieurs:";

fn parse(text: &str) -> Result<Vec<Token>, TemplateError> {
    let (tokens, rest) = parse_until(text, false)?;
    debug_assert!(rest.is_empty());
    Ok(tokens)
}

/// Lit jusqu'à la fin, ou jusqu'au `]` qui ferme un `[plusieurs:` (`inner`) ; renvoie le reste après lui.
fn parse_until(mut text: &str, inner: bool) -> Result<(Vec<Token>, &str), TemplateError> {
    let mut tokens = Vec::new();
    let mut plain = String::new();
    loop {
        let Some(c) = text.chars().next() else {
            if inner {
                return Err(TemplateError("[plusieurs: … non fermé par ]".into()));
            }
            break;
        };
        if text.starts_with(MANY) {
            if inner {
                return Err(TemplateError(
                    "[plusieurs: … dans un autre [plusieurs: …]".into(),
                ));
            }
            flush(&mut plain, &mut tokens);
            let (body, rest) = parse_until(&text[MANY.len()..], true)?;
            tokens.push(Token::Many(body));
            text = rest;
            continue;
        }
        match c {
            ']' if inner => {
                flush(&mut plain, &mut tokens);
                return Ok((tokens, &text[1..]));
            }
            '{' => {
                let body = &text[1..];
                let end = body
                    .find('}')
                    .ok_or_else(|| TemplateError("{ non fermée".into()))?;
                let inside = &body[..end];
                if inside.contains('{') {
                    return Err(TemplateError("{ dans une autre {".into()));
                }
                flush(&mut plain, &mut tokens);
                tokens.push(Token::Tag(tag(inside)?));
                text = &body[end + 1..];
                continue;
            }
            '}' => return Err(TemplateError("} sans { ouvrante".into())),
            _ => plain.push(c),
        }
        text = &text[c.len_utf8()..];
    }
    flush(&mut plain, &mut tokens);
    Ok((tokens, text))
}

fn flush(plain: &mut String, tokens: &mut Vec<Token>) {
    if !plain.is_empty() {
        tokens.push(Token::Text(std::mem::take(plain)));
    }
}

fn tag(inside: &str) -> Result<Tag, TemplateError> {
    let code_ok = |c: &str| {
        !c.is_empty()
            && c.chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
    };
    match inside {
        "fournée" => return Ok(Tag::Batch),
        "tour" => return Ok(Tag::Round),
        _ => {}
    }
    let (code, form) = match inside.split_once(':') {
        Some((code, form)) => (code, Some(form)),
        None => (inside, None),
    };
    if !code_ok(code) {
        return Err(TemplateError(format!("{{{inside}}} : forme inconnue")));
    }
    let code = code.to_owned();
    match form {
        None => Ok(Tag::Qty(code)),
        Some("pièces") => Ok(Tag::Pieces(code)),
        Some("nom") => Ok(Tag::Name(code)),
        Some(_) => Err(TemplateError(format!("{{{inside}}} : forme inconnue"))),
    }
}

fn tags(tokens: &[Token]) -> Vec<Tag> {
    let mut out = Vec::new();
    for t in tokens {
        match t {
            Token::Tag(tag) => out.push(tag.clone()),
            Token::Many(body) => out.extend(tags(body)),
            Token::Text(_) => {}
        }
    }
    out
}

/// Écrit les jetons ; `skip` : le gabarit précédent n'a rien rendu, on mange la ponctuation qui le suivait.
fn emit(tokens: &[Token], ctx: &Ctx, how: How, out: &mut String, skip: &mut bool) {
    let many = ctx.batch.as_ref().is_some_and(|b| b.count > 1);
    for t in tokens {
        match t {
            Token::Text(text) => {
                let text = if *skip {
                    *skip = false;
                    let rest = text.trim_start_matches([' ', ':', ',', '—', '–']);
                    if out.trim_end().is_empty() || out.trim_end().ends_with(['.', '!', '?']) {
                        capitalize(rest)
                    } else {
                        rest.to_owned()
                    }
                } else {
                    text.clone()
                };
                out.push_str(&text);
            }
            Token::Many(body) => {
                if many {
                    emit(body, ctx, how, out, skip);
                }
            }
            Token::Tag(tag) => {
                let text = tag_text(tag, ctx, how);
                if text.is_empty() {
                    *skip = true;
                    let trimmed = out.trim_end().len();
                    out.truncate(trimmed);
                    if !out.is_empty() {
                        out.push(' ');
                    }
                } else {
                    out.push_str(&text);
                }
            }
        }
    }
    if out.ends_with(' ') && *skip {
        out.pop();
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn of(n: u16, count: u16, how: How) -> String {
    match how {
        How::Screen => format!("{n} sur {count}"),
        How::Voice => format!(
            "{} sur {}",
            words::number(n.into()),
            words::number(count.into())
        ),
    }
}

fn tag_text(tag: &Tag, ctx: &Ctx, how: How) -> String {
    match tag {
        Tag::Batch => match &ctx.batch {
            Some(b) if b.count > 1 => format!("Fournée {}", of(b.index + 1, b.count, how)),
            _ => String::new(),
        },
        Tag::Round => match ctx.round {
            Some((i, n)) if n > 1 => format!("Tour {}", of(i + 1, n, how)),
            _ => String::new(),
        },
        Tag::Qty(code) | Tag::Pieces(code) | Tag::Name(code) => {
            let Some(line) = ctx.lines.get(code.as_str()) else {
                return format!("{{{code}}}");
            };
            // Part de la fournée pour une ligne chargée dans le geste en cours.
            let share = match &ctx.batch {
                Some(b) if b.count > 1 && b.codes.iter().any(|c| c == code) => f32::from(b.count),
                _ => 1.0,
            };
            match tag {
                Tag::Qty(_) => {
                    let qty = line.qty.map(|q| {
                        let q = q / share;
                        if share > 1.0 && matches!(line.unit, Unit::G | Unit::Ml) {
                            (q / 10.0).round() * 10.0
                        } else {
                            q
                        }
                    });
                    match how {
                        How::Screen => format::quantity(qty, line.unit),
                        How::Voice => words::quantity(qty, line.unit),
                    }
                }
                Tag::Pieces(_) => match line.pieces {
                    Some(p) => match how {
                        How::Screen => format::quarters(p / share),
                        How::Voice => words::quarters(p / share),
                    },
                    None => "quelques".to_owned(),
                },
                _ => name(line),
            }
        }
    }
}

/// Le nom en minuscule, au pluriel quand on en compte plusieurs pièces (« gousses d'ail »).
fn name(line: &LineView) -> String {
    let mut chars = line.name.chars();
    let lower: String = match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    };
    let many = line.unit == Unit::Piece && line.qty.is_some_and(|q| q >= 2.0);
    if !many {
        return lower;
    }
    let (first, rest) = match lower.find(' ') {
        Some(i) => lower.split_at(i),
        None => (lower.as_str(), ""),
    };
    let plural = if first.ends_with(['s', 'x', 'z']) {
        first.to_owned()
    } else if first.ends_with("au") {
        format!("{first}x")
    } else {
        format!("{first}s")
    };
    format!("{plural}{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx<'a>() -> Ctx<'a> {
        let mut lines = HashMap::new();
        lines.insert(
            "carrot",
            LineView {
                qty: Some(800.0),
                unit: Unit::G,
                name: "Carotte".into(),
                pieces: None,
            },
        );
        lines.insert(
            "pork",
            LineView {
                qty: Some(1200.0),
                unit: Unit::G,
                name: "Porc".into(),
                pieces: None,
            },
        );
        lines.insert(
            "salmon",
            LineView {
                qty: Some(1200.0),
                unit: Unit::G,
                name: "Saumon".into(),
                pieces: Some(8.0),
            },
        );
        lines.insert(
            "garlic",
            LineView {
                qty: Some(3.0),
                unit: Unit::Piece,
                name: "Gousse d'ail".into(),
                pieces: Some(3.0),
            },
        );
        lines.insert(
            "lemon",
            LineView {
                qty: Some(1.0),
                unit: Unit::Piece,
                name: "Citron".into(),
                pieces: Some(1.0),
            },
        );
        lines.insert(
            "salt",
            LineView {
                qty: None,
                unit: Unit::Pinch,
                name: "Sel".into(),
                pieces: None,
            },
        );
        Ctx {
            lines,
            batch: None,
            round: None,
        }
    }

    fn citable() -> HashMap<&'static str, Citable> {
        let mut m = HashMap::new();
        m.insert("carrot", Citable { countable: false });
        m.insert("salmon", Citable { countable: true });
        m.insert("garlic", Citable { countable: true });
        m
    }

    #[test]
    fn texte_sans_gabarit_intact() {
        let t = "Four à 200 °C, 15 min [à mi-cuisson, retourner].";
        assert_eq!(render(t, &ctx(), How::Screen), t);
        assert!(check(t, &citable()).is_ok());
    }

    #[test]
    fn gabarit_quantite() {
        let c = ctx();
        assert_eq!(
            render("Carottes ({carrot}) en bâtonnets.", &c, How::Screen),
            "Carottes (800 g) en bâtonnets."
        );
        assert_eq!(
            render("Le porc ({pork}).", &c, How::Screen),
            "Le porc (1,2 kg)."
        );
        assert_eq!(
            render("Épluche {carrot} de carottes.", &c, How::Voice),
            "Épluche huit cents grammes de carottes."
        );
    }

    #[test]
    fn gabarit_pieces() {
        let c = ctx();
        assert_eq!(render("{salmon:pièces} pavés", &c, How::Screen), "8 pavés");
        assert_eq!(
            render("{salmon:pièces} pavés", &c, How::Voice),
            "huit pavés"
        );
        assert_eq!(
            render("{garlic:pièces} gousses", &c, How::Voice),
            "trois gousses"
        );
    }

    #[test]
    fn gabarit_nom_pluriel() {
        let c = ctx();
        assert_eq!(render("{garlic:nom}", &c, How::Screen), "gousses d'ail");
        assert_eq!(render("{lemon:nom}", &c, How::Screen), "citron");
        assert_eq!(render("{carrot:nom}", &c, How::Screen), "carotte");
    }

    #[test]
    fn au_gout() {
        let c = ctx();
        assert_eq!(render("Sel ({salt}).", &c, How::Screen), "Sel (au goût).");
        assert_eq!(render("Sel, {salt}.", &c, How::Voice), "Sel, au goût.");
    }

    #[test]
    fn fournee_vide_si_une() {
        let mut c = ctx();
        let t = "{fournée} Le porc ({pork}), 2 min.[plusieurs: Réserve, puis la suivante.]";
        assert_eq!(render(t, &c, How::Screen), "Le porc (1,2 kg), 2 min.");
        c.batch = Some(Batch {
            index: 0,
            count: 1,
            codes: vec!["pork".into()],
        });
        assert_eq!(render(t, &c, How::Screen), "Le porc (1,2 kg), 2 min.");
    }

    #[test]
    fn plusieurs_conditionnel() {
        let mut c = ctx();
        c.batch = Some(Batch {
            index: 1,
            count: 3,
            codes: vec!["pork".into()],
        });
        let t = "{fournée} : le porc ({pork}), 2 min.[plusieurs: Réserve, puis la suivante.]";
        assert_eq!(
            render(t, &c, How::Screen),
            "Fournée 2 sur 3 : le porc (400 g), 2 min. Réserve, puis la suivante."
        );
        assert_eq!(
            render(t, &c, How::Voice),
            "Fournée deux sur trois : le porc (quatre cents grammes), 2 min. Réserve, puis la suivante."
        );
        // Une ligne qui n'est pas chargée garde sa quantité entière.
        assert_eq!(render("{carrot}", &c, How::Screen), "800 g");
    }

    #[test]
    fn tour() {
        let mut c = ctx();
        assert_eq!(render("{tour} Le porc.", &c, How::Screen), "Le porc.");
        c.round = Some((1, 2));
        assert_eq!(
            render("{tour} : le porc.", &c, How::Screen),
            "Tour 2 sur 2 : le porc."
        );
    }

    #[test]
    fn accolade_inconnue_refusee() {
        let m = citable();
        assert!(check("{carrot}", &m).is_ok());
        assert!(check("{carrot:nom} et {fournée}{tour}", &m).is_ok());
        assert!(check("{potato}", &m).is_err(), "pas une ligne");
        assert!(check("{carrot:poids}", &m).is_err(), "forme inconnue");
        assert!(check("{carrot:pièces}", &m).is_err(), "pas comptable");
        assert!(check("{carrot", &m).is_err(), "non fermée");
        assert!(check("carrot}", &m).is_err(), "fermante seule");
        assert!(check("{{carrot}}", &m).is_err(), "imbriquée");
    }

    #[test]
    fn crochet_mal_ferme_refuse() {
        let m = citable();
        assert!(check("[plusieurs: réserve {carrot}.]", &m).is_ok());
        assert!(check("[plusieurs: réserve", &m).is_err());
        assert!(
            check("[plusieurs: a [plusieurs: b]]", &m).is_err(),
            "imbriqué"
        );
        // Un crochet ordinaire reste du texte.
        assert!(check("Les deux [gros] oignons]", &m).is_ok());
    }

    #[test]
    fn quantites_en_dur() {
        assert!(has_fixed_quantity("Carottes (800 g) en bâtonnets."));
        assert!(has_fixed_quantity("Le porc, 1,2 kg, en lamelles."));
        assert!(has_fixed_quantity("Verse 300 ml d'eau."));
        assert!(has_fixed_quantity("1 l de bouillon"));
        assert!(!has_fixed_quantity("Four à 200 °C, 15 min, dés de 2 cm."));
        assert!(!has_fixed_quantity("Thermomix 4 s / v.5."));
        assert!(!has_fixed_quantity("Carottes ({carrot}) en bâtonnets."));
        assert!(!has_fixed_quantity("Il glisse : 3 longs gestes."));
    }
}
