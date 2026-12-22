//! Temps de préparation calculés pour les portions d'un créneau (design-temps.md) : chaque geste dit comment son
//! temps grandit (fixe, découpe au barème, fournées selon la contenance), et le calcul en tire le temps actif, le
//! temps total et le badge express. Ce module est pur, à l'amorçage du barème près.

pub mod book;
pub mod compute;
pub mod fixes;
pub mod measure;
pub mod rates;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    error::{ApiError, ApiResult},
    types::text_enum,
};

pub use compute::{LineMass, PhaseTime, compute, entered};

/// Barème de départ des ingrédients, complété au démarrage (jamais remplacé).
const SEED: &str = include_str!("../../data/decoupe.tsv");

/// Un geste ne dure pas plus d'une journée.
const MAX_S: i32 = 24 * 3600;
/// Temps d'un geste fixe par pièce des lignes citées, au plus.
const MAX_PER_PIECE_S: i32 = 600;
/// Temps d'un geste fixe par kilo des lignes citées, au plus.
const MAX_PER_KG_S: i32 = 3600;

text_enum! {
    /// Coupe d'un ingrédient : son temps de base par kilo est dans le barème du code.
    pub enum Cut {
        /// Gros morceaux, quartiers, gros bouquets.
        Rough = "rough",
        /// Rondelles, bâtonnets.
        Slice = "slice",
        /// Dés.
        Dice = "dice",
        /// Émincé fin, julienne, lamelles fines de viande.
        Fine = "fine",
        /// Râpé à la main.
        Grate = "grate",
        /// Rouler des boulettes, former : compté à la pièce (`shape_g`).
        Shape = "shape",
    }
}

text_enum! {
    /// Récipient d'une cuisson en fournées.
    pub enum Vessel {
        Wok = "wok",
        SautePan = "saute_pan",
        FryingPan = "frying_pan",
        /// Plaque du four (deux à la fois).
        OvenTray = "oven_tray",
        Cookeo6l = "cookeo_6l",
        ThermomixTm6 = "thermomix_tm6",
    }
}

text_enum! {
    /// Usage du récipient, qui fixe sa contenance.
    pub enum Use {
        /// Saisir à feu vif : peu à la fois, sinon ça bout.
        Sear = "sear",
        /// Faire sauter des légumes.
        Toss = "toss",
        /// Mijoter.
        Simmer = "simmer",
        /// Une couche sur la plaque.
        Tray = "tray",
        /// Remplir une cuve (contenance en volume).
        Fill = "fill",
    }
}

text_enum! {
    /// D'où vient le temps d'une variante.
    pub enum TimingSource {
        /// Calculé geste par geste pour les portions demandées.
        Computed = "computed",
        /// Saisi avec la recette, sans données de temps : le même pour toutes les portions.
        Entered = "entered",
    }
}

/// Un ingrédient de la recette et sa coupe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct CutLine {
    /// Code de l'ingrédient, présent dans les lignes de la recette.
    pub ingredient: String,
    pub cut: Cut,
    /// Poids d'une pièce formée (une boulette), en grammes ; obligatoire pour `shape`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape_g: Option<f32>,
}

/// Comment le temps d'un geste (ou d'une phase sans gestes) grandit avec les portions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StepTime {
    /// Ne dépend pas des portions : battre les œufs, four 20 min.
    Fixed {
        /// Secondes les mains occupées.
        #[serde(default)]
        active_s: i32,
        /// Secondes d'attente (le minuteur).
        #[serde(default)]
        wait_s: i32,
        /// Le minuteur tourne pendant les gestes suivants.
        #[serde(default, skip_serializing_if = "is_false")]
        background: bool,
        /// Attendre la fin des minuteurs en cours avant de commencer.
        #[serde(default, skip_serializing_if = "is_false")]
        join: bool,
        /// Secondes actives en plus par pièce des `lines` (casser les œufs), de 0 à 600.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        per_piece_s: Option<i32>,
        /// Secondes actives en plus par kilo des `lines` (égoutter, mélanger), de 0 à 3 600.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        per_kg_s: Option<i32>,
        /// Lignes de la recette comptées par `per_piece_s` ou `per_kg_s` (leurs codes).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<String>,
        /// Ne se répète pas d'un tour à l'autre quand on fait la recette deux fois (préchauffer le four).
        #[serde(default, skip_serializing_if = "is_false")]
        once: bool,
    },
    /// Découpe : suit la masse des ingrédients, par le barème.
    Prep { cuts: Vec<CutLine> },
    /// Cuisson en fournées : leur nombre suit la charge et la contenance du récipient.
    Batch {
        vessel: Vessel,
        #[serde(rename = "use")]
        use_: Use,
        /// Codes des ingrédients chargés, présents dans les lignes de la recette.
        ingredients: Vec<String>,
        /// Liquide ajouté dans la cuve (`fill`), en ml.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        liquid_ml: Option<i32>,
        /// Secondes actives d'une fournée.
        #[serde(default)]
        active_s: i32,
        /// Secondes d'attente d'une fournée.
        #[serde(default)]
        wait_s: i32,
        #[serde(default, skip_serializing_if = "is_false")]
        background: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        join: bool,
    },
}

impl StepTime {
    /// Un temps fixe simple, sans temps par pièce ni par kilo.
    pub fn fixed(active_s: i32, wait_s: i32, background: bool, join: bool) -> Self {
        Self::Fixed {
            active_s,
            wait_s,
            background,
            join,
            per_piece_s: None,
            per_kg_s: None,
            lines: Vec::new(),
            once: false,
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Barème d'un ingrédient pour la découpe ; tout est facultatif.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct IngredientPrep {
    /// Parage (laver, éplucher, parer), en secondes par kilo.
    pub trim_s_per_kg: Option<f32>,
    /// Découpe complète d'une pièce (un oignon, un poireau), en secondes, quand l'ingrédient se compte en pièces.
    pub prep_s_per_piece: Option<f32>,
    /// Facteur de dureté appliqué à la coupe (courge 1,25 ; oignon 0,8) ; 1 sans.
    pub hardness: Option<f32>,
    /// Gonfle à la cuisson (riz, pâtes, semoule, lentilles, légumes secs) : la cuve se remplit moins.
    #[serde(default)]
    pub swells: bool,
}

impl IngredientPrep {
    /// Valeurs plausibles.
    pub fn check(&self) -> ApiResult<()> {
        let bad = |v: f32, max: f32| v.is_nan() || v < 0.0 || v > max;
        if self.trim_s_per_kg.is_some_and(|v| bad(v, 7200.0))
            || self.prep_s_per_piece.is_some_and(|v| bad(v, 1800.0))
            || self.hardness.is_some_and(|v| bad(v, 5.0) || v < 0.2)
        {
            return Err(ApiError::invalid(
                "Barème de découpe : parage de 0 à 7 200 s/kg, pièce de 0 à 1 800 s, dureté de 0,2 à 5.",
            ));
        }
        Ok(())
    }
}

/// Règles de remplissage d'une cuve (Cookeo, Thermomix), en litres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillRule {
    pub max_fill_l: f64,
    /// Plafond quand un ingrédient gonfle.
    pub max_fill_swelling_l: f64,
    /// Liquide minimal d'une cuisson sous pression.
    pub min_liquid_ml: Option<f64>,
}

/// Fournées d'un récipient.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct BatchCount {
    pub vessel: Vessel,
    #[serde(rename = "use")]
    #[schema(rename = "use")]
    pub use_: Use,
    pub count: i32,
    /// Cuve (Cookeo, Thermomix) : litres à y mettre, ingrédients (masse × 1,15) et liquide.
    pub fill_l: Option<f32>,
    /// Cuve : son plafond pour ce contenu (plus bas quand un ingrédient gonfle).
    pub max_fill_l: Option<f32>,
    /// Cuve : liquide qui manque pour atteindre le minimum de l'appareil.
    pub liquid_missing_ml: Option<i32>,
}

/// Temps d'une variante pour des portions données.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct Timing {
    /// Minutes les mains occupées, le jour même.
    pub active_min: i16,
    /// Minutes du début au service, boîtes comprises.
    pub total_min: i16,
    /// Dont la découpe.
    pub prep_min: i16,
    /// Minutes actives des phases faites à l'avance (la veille).
    pub eve_active_min: i16,
    /// 15 minutes actives au plus.
    pub express: bool,
    /// Fournées de chaque cuisson qui en demande plusieurs, ou une seule.
    pub batches: Vec<BatchCount>,
    pub source: TimingSource,
    /// Faux quand une masse manquait (ligne « au goût », pièce sans poids) : le temps est sous-estimé.
    pub complete: bool,
}

/// Les données de temps d'une variante : tout ou rien, codes connus, valeurs plausibles. `phases` : pour chaque
/// phase, son temps et ceux de ses gestes. Renvoie vrai si la variante a des données de temps.
pub fn check_variant(
    label: &str,
    phases: &[(Option<&StepTime>, Vec<Option<&StepTime>>)],
    codes: &HashSet<&str>,
) -> ApiResult<bool> {
    let mut with = 0;
    let mut without = 0;
    let mut times: Vec<&StepTime> = Vec::new();
    for (phase, steps) in phases {
        if steps.is_empty() {
            match phase {
                Some(t) => {
                    with += 1;
                    times.push(t);
                }
                None => without += 1,
            }
        } else {
            if phase.is_some() {
                return Err(ApiError::invalid(format!(
                    "{label} : le temps d'une phase qui a des gestes se met sur ses gestes."
                )));
            }
            for step in steps {
                match step {
                    Some(t) => {
                        with += 1;
                        times.push(t);
                    }
                    None => without += 1,
                }
            }
        }
    }
    if with > 0 && without > 0 {
        return Err(ApiError::invalid(format!(
            "{label} : données de temps sur chaque geste (ou phase sans gestes), ou sur aucun."
        )));
    }
    for time in &times {
        check_time(label, time, codes)?;
    }
    Ok(with > 0)
}

fn check_time(label: &str, time: &StepTime, codes: &HashSet<&str>) -> ApiResult<()> {
    let seconds = |values: &[i32]| values.iter().all(|s| (0..=MAX_S).contains(s));
    let known = |code: &str| -> ApiResult<()> {
        if codes.contains(code) {
            Ok(())
        } else {
            Err(ApiError::invalid(format!(
                "{label} : « {code} » n'est pas un ingrédient de la recette."
            )))
        }
    };
    match time {
        StepTime::Fixed {
            active_s,
            wait_s,
            per_piece_s,
            per_kg_s,
            lines,
            ..
        } => {
            if !seconds(&[*active_s, *wait_s]) {
                return Err(ApiError::invalid(format!(
                    "{label} : temps d'un geste de 0 à 24 h."
                )));
            }
            if per_piece_s.is_some_and(|s| !(0..=MAX_PER_PIECE_S).contains(&s))
                || per_kg_s.is_some_and(|s| !(0..=MAX_PER_KG_S).contains(&s))
            {
                return Err(ApiError::invalid(format!(
                    "{label} : de 0 à {MAX_PER_PIECE_S} s par pièce, de 0 à {MAX_PER_KG_S} s par kilo."
                )));
            }
            let scaled = per_piece_s.is_some() || per_kg_s.is_some();
            if scaled == lines.is_empty() {
                return Err(ApiError::invalid(format!(
                    "{label} : un temps par pièce ou par kilo cite les lignes comptées (`lines`), et seulement lui."
                )));
            }
            for code in lines {
                known(code)?;
            }
        }
        StepTime::Prep { cuts } => {
            if cuts.is_empty() {
                return Err(ApiError::invalid(format!(
                    "{label} : une découpe cite au moins un ingrédient."
                )));
            }
            for c in cuts {
                known(&c.ingredient)?;
                match (c.cut, c.shape_g) {
                    (Cut::Shape, Some(g)) if g > 0.0 && g.is_finite() => {}
                    (Cut::Shape, _) => {
                        return Err(ApiError::invalid(format!(
                            "{label} : une pièce formée a un poids (`shape_g`, en grammes)."
                        )));
                    }
                    (_, Some(_)) => {
                        return Err(ApiError::invalid(format!(
                            "{label} : `shape_g` ne va qu'avec la coupe `shape`."
                        )));
                    }
                    _ => {}
                }
            }
        }
        StepTime::Batch {
            vessel,
            use_,
            ingredients,
            liquid_ml,
            active_s,
            wait_s,
            ..
        } => {
            if !rates::allowed(*vessel, *use_) {
                return Err(ApiError::invalid(format!(
                    "{label} : {} ne s'emploie pas pour « {} ».",
                    vessel.as_str(),
                    use_.as_str()
                )));
            }
            if ingredients.is_empty() {
                return Err(ApiError::invalid(format!(
                    "{label} : une fournée cite les ingrédients qu'elle charge."
                )));
            }
            for code in ingredients {
                known(code)?;
            }
            if liquid_ml.is_some() && *use_ != Use::Fill {
                return Err(ApiError::invalid(format!(
                    "{label} : le liquide ajouté ne compte que pour remplir une cuve."
                )));
            }
            if liquid_ml.is_some_and(|ml| !(0..=20_000).contains(&ml))
                || !seconds(&[*active_s, *wait_s])
            {
                return Err(ApiError::invalid(format!(
                    "{label} : temps d'un geste de 0 à 24 h, liquide de 0 à 20 l."
                )));
            }
        }
    }
    Ok(())
}

/// Complète le barème d'un ingrédient quand il est inconnu ; `swells` ne fait que passer à vrai.
pub async fn complete_prep(
    conn: &mut PgConnection,
    ingredient_id: Uuid,
    prep: &IngredientPrep,
) -> sqlx::Result<()> {
    if prep == &IngredientPrep::default() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE ingredients SET trim_s_per_kg = coalesce(trim_s_per_kg, $2),
                                prep_s_per_piece = coalesce(prep_s_per_piece, $3),
                                hardness = coalesce(hardness, $4), swells = swells OR $5
         WHERE id = $1",
    )
    .bind(ingredient_id)
    .bind(prep.trim_s_per_kg)
    .bind(prep.prep_s_per_piece)
    .bind(prep.hardness)
    .bind(prep.swells)
    .execute(conn)
    .await?;
    Ok(())
}

fn number(value: &str) -> Option<f32> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.parse().expect("nombre de decoupe.tsv"))
}

fn parse_seed() -> Vec<(String, IngredientPrep)> {
    SEED.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            assert_eq!(f.len(), 5, "ligne de decoupe.tsv : {line}");
            let prep = IngredientPrep {
                trim_s_per_kg: number(f[1]),
                prep_s_per_piece: number(f[2]),
                hardness: number(f[3]),
                swells: f[4].trim() == "1",
            };
            prep.check().expect("barème de decoupe.tsv");
            (f[0].to_owned(), prep)
        })
        .collect()
}

/// Complète, pour les ingrédients qui existent, le barème absent. Ne remplace rien. Renvoie le nombre
/// d'ingrédients complétés.
pub async fn seed_prep(db: &PgPool) -> sqlx::Result<u64> {
    let mut tx = db.begin().await?;
    let mut completed = 0;
    for (code, prep) in parse_seed() {
        completed += sqlx::query(
            "UPDATE ingredients SET trim_s_per_kg = coalesce(trim_s_per_kg, $2),
                                    prep_s_per_piece = coalesce(prep_s_per_piece, $3),
                                    hardness = coalesce(hardness, $4), swells = swells OR $5
             WHERE code = $1
               AND (trim_s_per_kg IS NULL AND $2::real IS NOT NULL
                    OR prep_s_per_piece IS NULL AND $3::real IS NOT NULL
                    OR hardness IS NULL AND $4::real IS NOT NULL
                    OR NOT swells AND $5)",
        )
        .bind(&code)
        .bind(prep.trim_s_per_kg)
        .bind(prep.prep_s_per_piece)
        .bind(prep.hardness)
        .bind(prep.swells)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    tx.commit().await?;
    Ok(completed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn step_time_serde() {
        let examples = [
            json!({"kind": "fixed", "active_s": 60, "wait_s": 600, "background": true}),
            json!({"kind": "fixed", "active_s": 30, "wait_s": 0, "per_piece_s": 8, "lines": ["egg"]}),
            json!({"kind": "fixed", "active_s": 15, "wait_s": 600, "background": true, "once": true}),
            json!({"kind": "prep", "cuts": [{"ingredient": "chou_vert", "cut": "fine"},
                                            {"ingredient": "minced_beef", "cut": "shape", "shape_g": 75.0}]}),
            json!({"kind": "batch", "vessel": "wok", "use": "sear", "ingredients": ["pork"],
                   "active_s": 150, "wait_s": 0}),
            json!({"kind": "batch", "vessel": "cookeo_6l", "use": "fill",
                   "ingredients": ["lentil", "carrot", "onion"], "liquid_ml": 1300,
                   "active_s": 60, "wait_s": 900}),
        ];
        for example in examples {
            let time: StepTime = serde_json::from_value(example.clone()).unwrap();
            assert_eq!(serde_json::to_value(&time).unwrap(), example);
        }
        assert!(serde_json::from_value::<StepTime>(json!({"kind": "magic"})).is_err());
    }

    #[test]
    fn amorcage_lisible() {
        let seed = parse_seed();
        assert!(seed.iter().any(|(code, _)| code == "carrot"));
        assert!(seed.iter().any(|(code, p)| code == "lentil" && p.swells));
    }

    fn codes() -> HashSet<&'static str> {
        ["pork", "onion"].into_iter().collect()
    }

    #[test]
    fn variante_tout_ou_rien() {
        let fixed = StepTime::fixed(60, 0, false, false);
        assert!(!check_variant("Wok", &[(None, vec![None, None])], &codes()).unwrap());
        assert!(
            check_variant("Wok", &[(None, vec![Some(&fixed), Some(&fixed)])], &codes()).unwrap()
        );
        assert!(check_variant("Wok", &[(Some(&fixed), vec![])], &codes()).unwrap());
        assert!(check_variant("Wok", &[(None, vec![Some(&fixed), None])], &codes()).is_err());
        assert!(check_variant("Wok", &[(Some(&fixed), vec![Some(&fixed)])], &codes()).is_err());
    }

    #[test]
    fn fixe_par_piece_verifie() {
        let ok = |per_piece_s: Option<i32>, per_kg_s: Option<i32>, lines: &[&str]| {
            let time = StepTime::Fixed {
                active_s: 30,
                wait_s: 0,
                background: false,
                join: false,
                per_piece_s,
                per_kg_s,
                lines: lines.iter().map(|c| (*c).to_owned()).collect(),
                once: false,
            };
            check_variant("Wok", &[(Some(&time), vec![])], &codes()).is_ok()
        };
        assert!(ok(Some(8), None, &["pork"]));
        assert!(ok(None, Some(3600), &["pork", "onion"]));
        // Sans ligne, avec une ligne inconnue, ou des lignes sans temps à multiplier : refusé.
        assert!(!ok(Some(8), None, &[]));
        assert!(!ok(Some(8), None, &["carrot"]));
        assert!(!ok(None, None, &["pork"]));
        // Bornes : 600 s par pièce, 3 600 s par kilo.
        assert!(!ok(Some(601), None, &["pork"]));
        assert!(!ok(None, Some(3601), &["pork"]));
        assert!(!ok(Some(-1), None, &["pork"]));
    }

    #[test]
    fn codes_et_recipients_verifies() {
        let unknown = StepTime::Prep {
            cuts: vec![CutLine {
                ingredient: "carrot".into(),
                cut: Cut::Slice,
                shape_g: None,
            }],
        };
        assert!(check_variant("Wok", &[(Some(&unknown), vec![])], &codes()).is_err());
        let shape = StepTime::Prep {
            cuts: vec![CutLine {
                ingredient: "pork".into(),
                cut: Cut::Shape,
                shape_g: None,
            }],
        };
        assert!(check_variant("Wok", &[(Some(&shape), vec![])], &codes()).is_err());
        let tray_wok = StepTime::Batch {
            vessel: Vessel::Wok,
            use_: Use::Tray,
            ingredients: vec!["pork".into()],
            liquid_ml: None,
            active_s: 60,
            wait_s: 0,
            background: false,
            join: false,
        };
        assert!(check_variant("Wok", &[(Some(&tray_wok), vec![])], &codes()).is_err());
    }
}
