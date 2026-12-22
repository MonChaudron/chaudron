//! Quantité lisible à l'écran : les mêmes règles que `formatQuantity` de `packages/domain` (l'appli affiche la liste
//! des ingrédients avec elles, le texte d'une étape doit dire la même chose).

use crate::types::Unit;

/// Arrondi lisible d'une masse ou d'un volume : à l'unité sous 20, à 5 sous 250, à 10 au-delà.
pub fn round_measure(q: f32) -> f32 {
    if q < 20.0 {
        q.round().max(1.0)
    } else if q < 250.0 {
        (q / 5.0).round() * 5.0
    } else {
        (q / 10.0).round() * 10.0
    }
}

/// Quart le plus proche, jamais zéro : 2,4 → 2,5.
pub fn quarter(q: f32) -> f32 {
    ((q * 4.0).round() / 4.0).max(0.25)
}

/// « ½ », « 2 ¼ ».
pub fn quarters(q: f32) -> String {
    let n = quarter(q);
    let whole = n.floor();
    let fraction = ["", "¼", "½", "¾"][((n - whole) * 4.0).round() as usize];
    match (whole as u32, fraction) {
        (0, f) => f.to_owned(),
        (w, "") => w.to_string(),
        (w, f) => format!("{w} {f}"),
    }
}

/// « 1,25 », « 2 » : deux décimales au plus, virgule française.
fn decimal(n: f32) -> String {
    let n = (n * 100.0).round() / 100.0;
    let text = format!("{n}");
    text.replace('.', ",")
}

/// « 540 g », « 1,25 kg », « 2 ½ », « 1 c. à s. », « 2 pincées », « au goût ».
pub fn quantity(qty: Option<f32>, unit: Unit) -> String {
    let Some(q) = qty else {
        return "au goût".to_owned();
    };
    match unit {
        Unit::G | Unit::Ml => {
            let (small, big) = if unit == Unit::G {
                ("g", "kg")
            } else {
                ("ml", "l")
            };
            let q = round_measure(q);
            if q >= 1000.0 {
                format!("{} {big}", decimal(q / 1000.0))
            } else {
                format!("{q} {small}")
            }
        }
        Unit::Piece => quarters(q),
        Unit::Tbsp => format!("{} c. à s.", quarters(q)),
        Unit::Tsp => format!("{} c. à c.", quarters(q)),
        Unit::Pinch => {
            let n = q.round().max(1.0);
            format!("{n} pincée{}", if n > 1.0 { "s" } else { "" })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comme_l_appli() {
        // Les cas de `formatQuantity` (packages/domain/src/recipes.test.ts).
        assert_eq!(quantity(Some(540.0), Unit::G), "540 g");
        assert_eq!(quantity(Some(1250.0), Unit::G), "1,25 kg");
        assert_eq!(quantity(Some(1200.0), Unit::G), "1,2 kg");
        assert_eq!(quantity(Some(1000.0), Unit::G), "1 kg");
        assert_eq!(quantity(Some(12.4), Unit::G), "12 g");
        assert_eq!(quantity(Some(0.2), Unit::G), "1 g");
        assert_eq!(quantity(Some(132.0), Unit::G), "130 g");
        assert_eq!(quantity(Some(1500.0), Unit::Ml), "1,5 l");
        assert_eq!(quantity(Some(200.0), Unit::Ml), "200 ml");
        assert_eq!(quantity(Some(2.5), Unit::Piece), "2 ½");
        assert_eq!(quantity(Some(0.25), Unit::Piece), "¼");
        assert_eq!(quantity(Some(0.1), Unit::Piece), "¼");
        assert_eq!(quantity(Some(3.0), Unit::Piece), "3");
        assert_eq!(quantity(Some(1.0), Unit::Tbsp), "1 c. à s.");
        assert_eq!(quantity(Some(1.5), Unit::Tsp), "1 ½ c. à c.");
        assert_eq!(quantity(Some(1.0), Unit::Pinch), "1 pincée");
        assert_eq!(quantity(Some(2.6), Unit::Pinch), "3 pincées");
        assert_eq!(quantity(None, Unit::G), "au goût");
    }

    #[test]
    fn arrondis() {
        assert_eq!(round_measure(247.0), 245.0);
        assert_eq!(round_measure(1234.0), 1230.0);
        assert_eq!(quarter(2.4), 2.5);
        assert_eq!(quarter(0.05), 0.25);
    }
}
