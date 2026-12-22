//! Recettes pour une portion (design-portions.md) : quantité d'une ligne pour une cuisson, et rendu des gabarits des
//! textes (`{carrot}`, `{salmon:pièces}`, `{fournée}`…) pour l'écran et pour la voix. Pur : ni base ni réseau.

pub mod format;
pub mod render;
pub mod words;

use crate::types::text_enum;

text_enum! {
    /// Arrondi de cuisine d'une ligne comptée en pièces : l'ail, l'oignon, l'œuf, le citron suivent les portions
    /// sans tomber sur 0,4 gousse.
    pub enum Round {
        /// Pièce entière au-dessus, au moins une.
        Piece = "piece",
        /// Demi-pièce au-dessus, au moins une demie.
        Half = "half",
    }
}

/// Quantité d'une ligne pour une cuisson : `base` (pour une portion standard) × `factor` (barème du créneau pour le
/// rôle de la ligne), puis l'arrondi. Une ligne « pour le plat » (`per_batch`) garde sa quantité. Nulle : « au goût ».
///
/// La seule règle de quantité du serveur : courses, prix, apports, temps et cuisson l'appellent tous.
pub fn qty(base: Option<f32>, per_batch: bool, round: Option<Round>, factor: f32) -> Option<f32> {
    let base = base?;
    if per_batch {
        return Some(base);
    }
    let q = base * factor;
    Some(match round {
        None => q,
        Some(Round::Piece) => q.ceil().max(1.0),
        Some(Round::Half) => ((q * 2.0).ceil() / 2.0).max(0.5),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrondi_piece() {
        // 0,4 gousse d'ail par portion.
        assert_eq!(qty(Some(0.4), false, Some(Round::Piece), 2.0), Some(1.0));
        assert_eq!(qty(Some(0.4), false, Some(Round::Piece), 10.0), Some(4.0));
        assert_eq!(qty(Some(0.4), false, Some(Round::Piece), 11.0), Some(5.0));
        assert_eq!(qty(Some(0.4), false, Some(Round::Piece), 0.5), Some(1.0));
    }

    #[test]
    fn arrondi_demi() {
        // Un quart de citron par portion.
        assert_eq!(qty(Some(0.25), false, Some(Round::Half), 2.0), Some(0.5));
        assert_eq!(qty(Some(0.25), false, Some(Round::Half), 8.0), Some(2.0));
        assert_eq!(qty(Some(0.25), false, Some(Round::Half), 9.0), Some(2.5));
        assert_eq!(qty(Some(0.25), false, Some(Round::Half), 1.0), Some(0.5));
    }

    #[test]
    fn sans_arrondi() {
        assert_eq!(qty(Some(150.0), false, None, 8.0), Some(1200.0));
    }

    #[test]
    fn per_batch_fixe() {
        assert_eq!(qty(Some(1.0), true, None, 8.0), Some(1.0));
        assert_eq!(qty(Some(1.0), true, Some(Round::Piece), 8.0), Some(1.0));
    }

    #[test]
    fn au_gout() {
        assert_eq!(qty(None, false, Some(Round::Piece), 8.0), None);
    }
}
