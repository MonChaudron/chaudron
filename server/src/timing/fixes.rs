//! Solutions d'un plat trop long ou d'une cuve trop pleine (design-temps.md, « Les solutions proposées ») : chacune
//! est essayée en refaisant le calcul, et seules celles qui ramènent dans les clous sont proposées, dans l'ordre de
//! la conception : prêt-à-cuire, la veille, une autre variante ; puis, pour une cuve, une partie à côté, deux
//! fournées, moins de boîtes.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    Timing, TimingSource,
    book::{Book, Swap, Swaps, Tweak},
};
use crate::{
    members::Portions,
    types::{IngredientState, PortionRole},
};

crate::types::text_enum! {
    /// Sorte de solution.
    pub enum FixKind {
        /// Une forme achetée prête (surgelé, déjà émincé) au lieu d'un ingrédient à découper.
        ReadyMade = "ready_made",
        /// La découpe faite la veille au soir.
        DayBefore = "day_before",
        /// Une autre façon de cuisiner la recette.
        OtherVariant = "other_variant",
        /// Une partie cuite à côté, hors de la cuve.
        SideCooking = "side_cooking",
        /// La cuve en deux fournées.
        TwoBatches = "two_batches",
        /// Moins de boîtes pour le lendemain.
        FewerBoxes = "fewer_boxes",
    }
}

/// Une solution proposée pour un créneau ; elle se renvoie telle quelle pour l'appliquer.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Fix {
    pub kind: FixKind,
    /// Le créneau qu'elle change.
    pub slot: Uuid,
    /// En français, affichable tel quel ; c'est aussi ce qui s'écrit dans la note du créneau.
    #[serde(default)]
    pub text: String,
    /// Minutes actives gagnées ce soir.
    #[serde(default)]
    pub saved_min: Option<i16>,
    /// Prêt-à-cuire : l'article de la liste de courses et le remplacement à choisir.
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub substitution: Option<Uuid>,
    /// Prêt-à-cuire : écart de prix de l'article (positif : plus cher) ; nul sans prix connu.
    #[serde(default)]
    pub price_delta_cents: Option<i32>,
    /// Autre variante : son libellé et ses minutes actives pour ces portions.
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub active_min: Option<i16>,
    /// Une partie à côté : les ingrédients qui sortent de la cuve.
    #[serde(default)]
    pub ingredients: Vec<String>,
    /// Deux fournées : minutes de plus au total.
    #[serde(default)]
    pub added_min: Option<i16>,
    /// Moins de boîtes : celles qu'on garde.
    #[serde(default)]
    pub boxes: Option<i32>,
}

impl Fix {
    fn new(kind: FixKind, slot: Uuid, text: String) -> Self {
        Self {
            kind,
            slot,
            text,
            saved_min: None,
            key: None,
            substitution: None,
            price_delta_cents: None,
            variant: None,
            active_min: None,
            ingredients: Vec::new(),
            added_min: None,
            boxes: None,
        }
    }
}

/// Un remplacement prêt-à-cuire possible sur la liste de courses : l'article n'est ni coché ni déjà remplacé.
#[derive(Clone, Debug)]
pub(crate) struct ReadyOffer {
    pub substitution: Uuid,
    pub label: String,
    pub swap: Swap,
    pub price_delta_cents: Option<i32>,
}

/// Ce qu'il faut savoir d'un créneau pour y essayer des solutions.
pub(crate) struct SlotTry<'a> {
    pub slot: Uuid,
    pub slug: &'a str,
    pub label: &'a str,
    pub scale: &'a Portions,
    /// Boîtes du lendemain, et portions du créneau (convives et boîtes).
    pub boxes: i32,
    pub servings: i32,
    pub swaps: Option<&'a Swaps>,
    /// Ce qui est déjà appliqué au créneau.
    pub tweak: Tweak,
    pub now: &'a Timing,
}

/// Le livre et le créneau, pour refaire le calcul.
struct Try<'a> {
    book: &'a Book,
    slot: &'a SlotTry<'a>,
}

impl Try<'_> {
    fn run(
        &self,
        label: &str,
        swaps: Option<&Swaps>,
        tweak: &Tweak,
        scale: &Portions,
        boxes: i32,
    ) -> Option<Timing> {
        self.book
            .timing_with(self.slot.slug, Some(label), scale, boxes, swaps, tweak)
            .filter(|t| t.source == TimingSource::Computed)
    }

    fn same(&self, swaps: Option<&Swaps>, tweak: &Tweak) -> Option<Timing> {
        self.run(
            self.slot.label,
            swaps,
            tweak,
            self.slot.scale,
            self.slot.boxes,
        )
    }
}

/// « + 1,20 € », « − 0,50 € ».
fn euros(cents: i32) -> String {
    let sign = if cents < 0 { '−' } else { '+' };
    let abs = cents.unsigned_abs();
    format!("{sign} {},{:02} €", abs / 100, abs % 100)
}

/// Solutions pour gagner `excess` minutes actives ce soir. `eve_room` : minutes que la veille peut encore prendre
/// (aucune limite : `None`) ; `offers` : prêt-à-cuire par article de la liste ; `owned` : le matériel du foyer.
pub(crate) fn time_fixes(
    book: &Book,
    slot: &SlotTry,
    excess: i16,
    eve_room: Option<i16>,
    offers: &HashMap<String, Vec<ReadyOffer>>,
    owned: &HashSet<String>,
) -> Vec<Fix> {
    let now = slot.now;
    if excess <= 0 || now.source != TimingSource::Computed {
        return Vec::new();
    }
    let attempt = Try { book, slot };
    let mut out = Vec::new();

    // Prêt-à-cuire : une ligne fraîche de la recette, remplacée sur la liste par une forme prête.
    let mut ready: Vec<Fix> = Vec::new();
    for line in book.lines.get(slot.slug).into_iter().flatten() {
        let Some(id) = line.ingredient_id else {
            continue;
        };
        if line.state != IngredientState::Fresh {
            continue;
        }
        let key = format!("{id}:{}:{}", line.state.as_str(), line.unit.as_str());
        if slot.swaps.is_some_and(|s| s.contains_key(&key)) {
            continue;
        }
        for offer in offers.get(&key).into_iter().flatten() {
            if line
                .recipe_id
                .is_some_and(|r| book.refused.contains(&(r, offer.substitution)))
            {
                continue;
            }
            let mut swaps = slot.swaps.cloned().unwrap_or_default();
            swaps.insert(key.clone(), offer.swap.clone());
            let Some(after) = attempt.same(Some(&swaps), &slot.tweak) else {
                continue;
            };
            let saved = now.active_min - after.active_min;
            if saved < excess {
                continue;
            }
            let price = offer
                .price_delta_cents
                .filter(|c| *c != 0)
                .map(|c| format!(", {}", euros(c)))
                .unwrap_or_default();
            let mut fix = Fix::new(
                FixKind::ReadyMade,
                slot.slot,
                format!("{} : − {saved} min{price}", offer.label),
            );
            fix.saved_min = Some(saved);
            fix.key = Some(key.clone());
            fix.substitution = Some(offer.substitution);
            fix.price_delta_cents = offer.price_delta_cents;
            ready.push(fix);
        }
    }
    ready.sort_by_key(|f| std::cmp::Reverse(f.saved_min));
    out.extend(ready);

    // La veille : la découpe passe la veille au soir, si la veille a la place.
    if !slot.tweak.prep_ahead && now.prep_min > 0 {
        let tweak = Tweak {
            prep_ahead: true,
            ..slot.tweak.clone()
        };
        if let Some(after) = attempt.same(slot.swaps, &tweak) {
            let saved = now.active_min - after.active_min;
            let added = after.eve_active_min - now.eve_active_min;
            if saved >= excess && eve_room.is_none_or(|room| added <= room) {
                let mut fix = Fix::new(
                    FixKind::DayBefore,
                    slot.slot,
                    format!("Découpe la veille : − {saved} min ce soir, + {added} min la veille"),
                );
                fix.saved_min = Some(saved);
                out.push(fix);
            }
        }
    }

    // Une autre variante, avec le matériel du foyer.
    for label in book.labels.get(slot.slug).into_iter().flatten() {
        if label == slot.label {
            continue;
        }
        let Some(variant) = book.variant(slot.slug, Some(label)) else {
            continue;
        };
        if !variant.equipment.iter().all(|c| owned.contains(c)) {
            continue;
        }
        let Some(after) = book.timing_with(
            slot.slug,
            Some(label),
            slot.scale,
            slot.boxes,
            slot.swaps,
            &slot.tweak,
        ) else {
            continue;
        };
        if after.active_min > now.active_min - excess {
            continue;
        }
        let mut fix = Fix::new(
            FixKind::OtherVariant,
            slot.slot,
            format!("« {label} » : {} min actives", after.active_min),
        );
        fix.variant = Some(label.clone());
        fix.active_min = Some(after.active_min);
        out.push(fix);
    }
    out
}

/// Une cuve en plusieurs fournées : la plus pleine, ses litres et son plafond.
pub(crate) fn overflow(timing: &Timing) -> Option<(&super::BatchCount, f32, f32)> {
    timing
        .batches
        .iter()
        .filter(|b| b.count > 1)
        .filter_map(|b| Some((b, b.fill_l?, b.max_fill_l?)))
        .max_by(|a, b| (a.1 / a.2).total_cmp(&(b.1 / b.2)))
}

/// Une cuve tient en une fournée.
fn fits(t: &Timing) -> bool {
    t.batches.iter().all(|b| b.fill_l.is_none() || b.count <= 1)
}

/// Solutions d'une cuve trop pleine (lot F) : une partie à côté (le féculent d'abord), deux fournées, moins de
/// boîtes.
pub(crate) fn capacity_fixes(book: &Book, slot: &SlotTry) -> Vec<Fix> {
    let now = slot.now;
    if overflow(now).is_none() {
        return Vec::new();
    }
    let attempt = Try { book, slot };
    let mut out = Vec::new();

    let mut codes = book.fill_codes(slot.slug, Some(slot.label));
    codes.sort_by_key(|(_, role)| *role != PortionRole::Starch);
    for (code, _) in codes {
        let tweak = Tweak {
            aside: vec![code.clone()],
            ..slot.tweak.clone()
        };
        if attempt.same(slot.swaps, &tweak).is_some_and(|t| fits(&t)) {
            let name = book
                .names
                .get(&code)
                .cloned()
                .unwrap_or_else(|| code.clone());
            let mut fix = Fix::new(
                FixKind::SideCooking,
                slot.slot,
                format!("{name} cuit à côté, le reste dans la cuve"),
            );
            fix.ingredients = vec![code];
            out.push(fix);
            break;
        }
    }

    let once = Tweak {
        fill_once: true,
        ..slot.tweak.clone()
    };
    if let Some(single) = attempt.same(slot.swaps, &once) {
        let added = now.total_min - single.total_min;
        if added > 0 {
            let mut fix = Fix::new(
                FixKind::TwoBatches,
                slot.slot,
                format!("En plusieurs fournées : + {added} min"),
            );
            fix.added_min = Some(added);
            out.push(fix);
        }
    }

    if slot.boxes > 0 && slot.servings > 0 {
        for keep in (0..slot.boxes).rev() {
            let k = (slot.servings - (slot.boxes - keep)) as f32 / slot.servings as f32;
            let scale = crate::menus::times(*slot.scale, k);
            let fitting = attempt
                .run(slot.label, slot.swaps, &slot.tweak, &scale, keep)
                .is_some_and(|t| fits(&t));
            if fitting {
                let text = if keep == 0 {
                    "Pas de boîtes pour demain : la cuve tient".to_owned()
                } else {
                    format!("{keep} boîtes au lieu de {} : la cuve tient", slot.boxes)
                };
                let mut fix = Fix::new(FixKind::FewerBoxes, slot.slot, text);
                fix.boxes = Some(keep);
                out.push(fix);
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::euros;

    #[test]
    fn ecart_de_prix() {
        assert_eq!(euros(120), "+ 1,20 €");
        assert_eq!(euros(-5), "− 0,05 €");
    }
}
