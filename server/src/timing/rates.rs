//! Barème de départ : temps des coupes et contenance des récipients (design-temps.md, « Le modèle »). Valeurs
//! grossières, calées ensuite par la mesure ; seul le barème des ingrédients est en base.

use super::{Cut, FillRule, Use, Vessel};

/// Une boulette, une galette formée à la main, en secondes.
pub const SHAPE_S_PER_PIECE: f64 = 20.0;

/// Servir le plat, en secondes, et remplir une boîte du lendemain.
pub const SERVE_S: f64 = 180.0;
pub const BOX_S: f64 = 30.0;

/// Volume d'une charge de Cookeo ou de Thermomix : masse × 1,15 (calé sur « ~3,5 kg ≈ 4 L »).
pub const LITRES_PER_KG: f64 = 1.15;

/// Temps de base d'une coupe, en secondes par kilo, avant le facteur de dureté de l'ingrédient.
pub fn cut_s_per_kg(cut: Cut) -> f64 {
    match cut {
        Cut::Rough => 120.0,
        Cut::Slice => 300.0,
        Cut::Dice => 480.0,
        Cut::Fine => 600.0,
        Cut::Grate => 240.0,
        // Compté à la pièce (`SHAPE_S_PER_PIECE`).
        Cut::Shape => 0.0,
    }
}

/// Ce qu'un récipient prend en une fournée, en kilos ; `None` : contenance en volume (`fill`) ou usage impossible.
pub fn capacity_kg(vessel: Vessel, use_: Use) -> Option<f64> {
    match (vessel, use_) {
        (Vessel::Wok | Vessel::SautePan, Use::Sear) => Some(0.45),
        (Vessel::Wok | Vessel::SautePan, Use::Toss) => Some(2.0),
        (Vessel::SautePan, Use::Simmer) => Some(3.0),
        (Vessel::FryingPan, Use::Sear) => Some(0.35),
        (Vessel::FryingPan, Use::Toss) => Some(1.2),
        // Une plaque en une seule couche, deux plaques à la fois.
        (Vessel::OvenTray, Use::Tray) => Some(1.5 * 2.0),
        _ => None,
    }
}

/// L'usage va-t-il avec le récipient ?
pub fn allowed(vessel: Vessel, use_: Use) -> bool {
    match vessel {
        Vessel::Cookeo6l | Vessel::ThermomixTm6 => use_ == Use::Fill,
        _ => capacity_kg(vessel, use_).is_some(),
    }
}

/// Règles de remplissage par défaut, celles de `equipment.rules` à la création du catalogue.
pub fn default_fill(vessel: Vessel) -> Option<FillRule> {
    match vessel {
        Vessel::Cookeo6l => Some(FillRule {
            max_fill_l: 4.0,
            max_fill_swelling_l: 3.0,
            min_liquid_ml: Some(250.0),
        }),
        Vessel::ThermomixTm6 => Some(FillRule {
            max_fill_l: 2.2,
            max_fill_swelling_l: 2.2,
            min_liquid_ml: None,
        }),
        _ => None,
    }
}
