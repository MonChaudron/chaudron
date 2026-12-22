//! Ce que le calcul des temps lit en base : les données de temps des variantes, les lignes des recettes et le
//! barème de leurs ingrédients, les remplacements choisis sur la liste de courses, le rythme du foyer et les règles
//! des cuves. Un lot (estimation à blanc) s'y ajoute sans rien écrire.

use std::collections::{HashMap, HashSet};

use sqlx::{FromRow, PgPool, types::Json};
use uuid::Uuid;

use super::{
    FillRule, IngredientPrep, LineMass, PhaseTime, StepTime, Timing, Use, Vessel, compute,
};
use crate::{
    error::ApiResult,
    ingredients::NewIngredient,
    members::Portions,
    menus::Day,
    portions::{self, Round},
    recipes::RecipeInput,
    text::code,
    types::{IngredientState, PortionRole, Unit},
};

/// Poids, densité et barème d'un ingrédient.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ingr {
    pub piece_g: Option<f32>,
    pub density: Option<f32>,
    pub prep: IngredientPrep,
}

/// Une ligne de recette, pour une portion standard.
#[derive(Clone, Debug)]
pub(crate) struct TLine {
    pub recipe_id: Option<Uuid>,
    pub ingredient_id: Option<Uuid>,
    pub code: String,
    pub state: IngredientState,
    pub qty: Option<f32>,
    pub unit: Unit,
    pub role: PortionRole,
    pub optional: bool,
    pub per_batch: bool,
    pub round: Option<Round>,
}

/// Une variante : ses phases chiffrées (aucune si elle n'a pas de données de temps) et ses temps saisis.
#[derive(Clone, Debug)]
pub(crate) struct TVariant {
    pub phases: Option<Vec<PhaseTime>>,
    pub active_min: i16,
    pub total_min: i16,
    /// Codes du matériel qu'elle demande.
    pub equipment: Vec<String>,
}

/// Une solution essayée sur un créneau, sans rien écrire.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tweak {
    /// La découpe faite la veille : les gestes de découpe du jour passent la veille.
    pub prep_ahead: bool,
    /// Ingrédients cuits à côté : ils sortent des cuves (Cookeo, Thermomix).
    pub aside: Vec<String>,
    /// Cuves en une seule fournée chacune, pour comparer à plusieurs.
    pub fill_once: bool,
}

/// Un remplacement choisi sur la liste de courses : il vaut pour les plats du menu qui ont la ligne remplacée.
#[derive(Clone, Debug)]
pub(crate) struct Swap {
    pub substitution_id: Uuid,
    pub state: Option<IngredientState>,
    pub factor: f32,
    pub ingr: Ingr,
}

/// Remplacements d'un menu, par clé d'article (`ingrédient:forme:unité`).
pub(crate) type Swaps = HashMap<String, Swap>;

#[derive(Default)]
pub(crate) struct Book {
    pub ingredients: HashMap<String, Ingr>,
    /// Nom affichable de chaque ingrédient connu.
    pub names: HashMap<String, String>,
    pub lines: HashMap<String, Vec<TLine>>,
    /// Par (slug, libellé de variante).
    pub variants: HashMap<(String, String), TVariant>,
    /// Variante par défaut de chaque recette.
    pub defaults: HashMap<String, String>,
    /// Libellés des variantes de chaque recette, dans l'ordre.
    pub labels: HashMap<String, Vec<String>>,
    pub tags: HashMap<String, Vec<String>>,
    /// Remplacements que la recette refuse : (recette, remplacement).
    pub refused: HashSet<(Uuid, Uuid)>,
    pub pace: f32,
    pub fill: HashMap<Vessel, FillRule>,
}

#[derive(FromRow)]
struct IngrRow {
    code: String,
    name: String,
    piece_g: Option<f32>,
    density: Option<f32>,
    trim_s_per_kg: Option<f32>,
    prep_s_per_piece: Option<f32>,
    hardness: Option<f32>,
    swells: bool,
}

impl IngrRow {
    fn ingr(&self) -> Ingr {
        Ingr {
            piece_g: self.piece_g,
            density: self.density,
            prep: IngredientPrep {
                trim_s_per_kg: self.trim_s_per_kg,
                prep_s_per_piece: self.prep_s_per_piece,
                hardness: self.hardness,
                swells: self.swells,
            },
        }
    }
}

#[derive(FromRow)]
struct LineRow {
    slug: String,
    recipe_id: Uuid,
    ingredient_id: Uuid,
    code: String,
    #[sqlx(try_from = "String")]
    state: IngredientState,
    qty: Option<f32>,
    #[sqlx(try_from = "String")]
    unit: Unit,
    #[sqlx(try_from = "String")]
    role: PortionRole,
    optional: bool,
    per_batch: bool,
    round: Option<String>,
}

#[derive(FromRow)]
struct TimeRow {
    slug: String,
    label: String,
    is_default: bool,
    active_min: i16,
    total_min: i16,
    equipment_codes: Vec<String>,
    phase_id: Uuid,
    day_offset: i16,
    phase_time: Option<Json<StepTime>>,
    has_step: bool,
    step_time: Option<Json<StepTime>>,
}

/// Colonnes du barème d'un ingrédient (`i`).
macro_rules! ingr_columns {
    () => {
        "i.code, coalesce(i.name, i.code) AS name, i.piece_g, i.density, i.trim_s_per_kg, i.prep_s_per_piece, i.hardness, i.swells"
    };
}

/// Recettes (`r`) que voit le foyer ($1) parmi les slugs ($2).
macro_rules! visible {
    () => {
        "(r.household_id = $1 OR r.household_id IS NULL) AND r.slug = ANY($2)"
    };
}

/// Une phase lue : son identifiant, son décalage en jours, son temps puis ceux de ses gestes.
type PhaseRow = (Uuid, i16, Vec<Option<StepTime>>);

impl Book {
    /// Les recettes `slugs` que voit le foyer, et le rythme du foyer.
    pub(crate) async fn load(db: &PgPool, household_id: Uuid, slugs: &[&str]) -> ApiResult<Self> {
        let mut book = Self {
            pace: sqlx::query_scalar("SELECT prep_pace FROM households WHERE id = $1")
                .bind(household_id)
                .fetch_optional(db)
                .await?
                .unwrap_or(1.0),
            fill: fill_rules(db).await?,
            ..Self::default()
        };
        let lines: Vec<LineRow> = sqlx::query_as(concat!("SELECT r.slug, r.id AS recipe_id, l.ingredient_id, i.code, l.state, l.qty, l.unit, l.role,
                    l.optional, l.per_batch, l.round
             FROM recipe_ingredients l JOIN recipes r ON r.id = l.recipe_id
             JOIN ingredients i ON i.id = l.ingredient_id
             WHERE ", visible!(), " ORDER BY r.slug, l.position"))
        .bind(household_id)
        .bind(slugs)
        .fetch_all(db)
        .await?;
        let ingredients: Vec<IngrRow> = sqlx::query_as(concat!(
            "SELECT DISTINCT ",
            ingr_columns!(),
            "
             FROM recipe_ingredients l JOIN recipes r ON r.id = l.recipe_id
             JOIN ingredients i ON i.id = l.ingredient_id
             WHERE ",
            visible!()
        ))
        .bind(household_id)
        .bind(slugs)
        .fetch_all(db)
        .await?;
        for row in ingredients {
            book.ingredients.insert(row.code.clone(), row.ingr());
            book.names.insert(row.code.clone(), row.name);
        }
        for l in lines {
            book.lines.entry(l.slug).or_default().push(TLine {
                recipe_id: Some(l.recipe_id),
                ingredient_id: Some(l.ingredient_id),
                code: l.code,
                state: l.state,
                qty: l.qty,
                unit: l.unit,
                role: l.role,
                optional: l.optional,
                per_batch: l.per_batch,
                round: Round::of(l.round.as_deref()),
            });
        }
        let tags: Vec<(String, Vec<String>)> = sqlx::query_as(concat!(
            "SELECT r.slug, r.tags FROM recipes r WHERE ",
            visible!()
        ))
        .bind(household_id)
        .bind(slugs)
        .fetch_all(db)
        .await?;
        book.tags.extend(tags);
        let refused: Vec<(Uuid, Uuid)> = sqlx::query_as(concat!("SELECT x.recipe_id, x.substitution_id FROM recipe_substitutions x JOIN recipes r ON r.id = x.recipe_id
             WHERE NOT x.allowed AND ", visible!()))
        .bind(household_id)
        .bind(slugs)
        .fetch_all(db)
        .await?;
        book.refused.extend(refused);
        let rows: Vec<TimeRow> = sqlx::query_as(concat!("SELECT r.slug, v.label, v.is_default, v.active_min, v.total_min, v.equipment_codes, p.id AS phase_id, p.day_offset,
                    p.time AS phase_time, s.phase_id IS NOT NULL AS has_step, s.time AS step_time
             FROM recipes r JOIN recipe_variants v ON v.recipe_id = r.id
             JOIN variant_phases p ON p.variant_id = v.id
             LEFT JOIN variant_steps s ON s.phase_id = p.id
             WHERE ", visible!(), "
             ORDER BY r.slug, v.position, p.position, s.position"))
        .bind(household_id)
        .bind(slugs)
        .fetch_all(db)
        .await?;
        // Une phase : son temps, ou ceux de ses gestes ; un seul manquant, et la variante n'a pas de données.
        let mut phases: HashMap<(String, String), Vec<PhaseRow>> = HashMap::new();
        for row in rows {
            let key = (row.slug.clone(), row.label.clone());
            if row.is_default {
                book.defaults.insert(row.slug.clone(), row.label.clone());
            }
            if !book.variants.contains_key(&key) {
                book.labels
                    .entry(row.slug.clone())
                    .or_default()
                    .push(row.label.clone());
            }
            book.variants.entry(key.clone()).or_insert(TVariant {
                phases: None,
                active_min: row.active_min,
                total_min: row.total_min,
                equipment: row.equipment_codes.clone(),
            });
            let list = phases.entry(key).or_default();
            if list.last().is_none_or(|(id, ..)| *id != row.phase_id) {
                list.push((row.phase_id, row.day_offset, Vec::new()));
            }
            let (_, _, times) = list.last_mut().expect("phase ajoutée");
            if row.has_step {
                times.push(row.step_time.map(|t| t.0));
            } else {
                times.push(row.phase_time.map(|t| t.0));
            }
        }
        for (key, list) in phases {
            let complete = list
                .iter()
                .all(|(_, _, times)| times.iter().all(Option::is_some));
            if let (true, Some(variant)) = (complete, book.variants.get_mut(&key)) {
                variant.phases = Some(
                    list.into_iter()
                        .map(|(_, day_offset, times)| PhaseTime {
                            day_offset,
                            times: times.into_iter().flatten().collect(),
                        })
                        .collect(),
                );
            }
        }
        Ok(book)
    }

    /// Le barème des ingrédients `codes`, quand il manque au livre (recettes d'un lot).
    pub(crate) async fn load_ingredients(
        &mut self,
        db: &PgPool,
        codes: &[String],
    ) -> ApiResult<()> {
        let missing: Vec<&String> = codes
            .iter()
            .filter(|c| !self.ingredients.contains_key(*c))
            .collect();
        let rows: Vec<IngrRow> = sqlx::query_as(concat!(
            "SELECT ",
            ingr_columns!(),
            " FROM ingredients i WHERE i.code = ANY($1)"
        ))
        .bind(&missing)
        .fetch_all(db)
        .await?;
        for row in rows {
            self.ingredients.insert(row.code.clone(), row.ingr());
            self.names.insert(row.code.clone(), row.name);
        }
        Ok(())
    }

    /// Un ingrédient nouveau d'un lot.
    pub(crate) fn add_ingredient(&mut self, ingredient: &NewIngredient) {
        self.names
            .entry(code(ingredient.name.trim()))
            .or_insert_with(|| ingredient.name.trim().to_owned());
        self.ingredients
            .entry(code(ingredient.name.trim()))
            .or_insert(Ingr {
                piece_g: ingredient.piece_g,
                density: ingredient.density,
                prep: ingredient.prep,
            });
    }

    /// Une recette d'un lot, qui remplace celle de même slug.
    pub(crate) fn add_recipe(
        &mut self,
        slug: &str,
        recipe: &RecipeInput,
        default_state: &HashMap<String, IngredientState>,
    ) {
        let lines = recipe
            .ingredients
            .iter()
            .map(|l| {
                let (unit, factor) = l.unit.normalize();
                TLine {
                    recipe_id: None,
                    ingredient_id: None,
                    code: l.ingredient.clone(),
                    state: l
                        .state
                        .or_else(|| default_state.get(&l.ingredient).copied())
                        .unwrap_or(IngredientState::Fresh),
                    qty: l.qty.map(|q| q * factor),
                    unit,
                    role: l.role,
                    optional: l.optional,
                    per_batch: l.per_batch,
                    round: l.round,
                }
            })
            .collect();
        self.lines.insert(slug.to_owned(), lines);
        self.tags.insert(slug.to_owned(), recipe.tags.clone());
        self.variants.retain(|(s, _), _| s != slug);
        self.labels.insert(
            slug.to_owned(),
            recipe
                .variants
                .iter()
                .map(|v| v.label.trim().to_owned())
                .collect(),
        );
        let default = recipe
            .variants
            .iter()
            .find(|v| v.is_default)
            .or(recipe.variants.first());
        if let Some(v) = default {
            self.defaults
                .insert(slug.to_owned(), v.label.trim().to_owned());
        }
        for v in &recipe.variants {
            let complete = v.phases.iter().all(|p| {
                if p.steps.is_empty() {
                    p.time.is_some()
                } else {
                    p.steps.iter().all(|s| s.time.is_some())
                }
            });
            let phases = complete.then(|| {
                v.phases
                    .iter()
                    .map(|p| PhaseTime {
                        day_offset: p.day_offset,
                        times: if p.steps.is_empty() {
                            p.time.iter().cloned().collect()
                        } else {
                            p.steps.iter().filter_map(|s| s.time.clone()).collect()
                        },
                    })
                    .collect()
            });
            self.variants.insert(
                (slug.to_owned(), v.label.trim().to_owned()),
                TVariant {
                    phases,
                    active_min: v.active_min,
                    total_min: v.total_min,
                    equipment: v.equipment.clone(),
                },
            );
        }
    }

    /// La recette se dit express (étiquette), ce qui la soumet à la limite de 15 min sans réglage du foyer.
    pub(crate) fn tagged_express(&self, slug: &str) -> bool {
        self.tags
            .get(slug)
            .is_some_and(|t| t.iter().any(|t| t.eq_ignore_ascii_case("express")))
    }

    /// Temps d'une variante (la variante par défaut sans libellé) pour ces portions et ces boîtes.
    pub(crate) fn timing(
        &self,
        slug: &str,
        label: Option<&str>,
        scale: &Portions,
        boxes: i32,
        swaps: Option<&Swaps>,
    ) -> Option<Timing> {
        self.timing_with(slug, label, scale, boxes, swaps, &Tweak::default())
    }

    /// Temps d'une variante avec une solution essayée (`tweak`). Sans données de temps, les temps saisis : aucune
    /// solution n'y change rien.
    pub(crate) fn timing_with(
        &self,
        slug: &str,
        label: Option<&str>,
        scale: &Portions,
        boxes: i32,
        swaps: Option<&Swaps>,
        tweak: &Tweak,
    ) -> Option<Timing> {
        let variant = self.variant(slug, label)?;
        let Some(phases) = &variant.phases else {
            return Some(compute::entered(variant.active_min, variant.total_min));
        };
        let tweaked;
        let phases = if tweak.prep_ahead || !tweak.aside.is_empty() || tweak.fill_once {
            tweaked = tweak_phases(phases, tweak);
            &tweaked
        } else {
            phases
        };
        let lines: Vec<LineMass> = self
            .lines
            .get(slug)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|l| self.mass(l, scale, swaps))
            .collect();
        Some(compute::compute(
            phases, &lines, self.pace, boxes, &self.fill,
        ))
    }

    /// Les phases d'une variante et le temps de chaque écran au barème seul, pour ces portions ; nul sans données
    /// de temps.
    pub(crate) fn screens(
        &self,
        slug: &str,
        label: Option<&str>,
        scale: &Portions,
        swaps: Option<&Swaps>,
    ) -> Option<(&[PhaseTime], Vec<Vec<compute::Screen>>)> {
        let phases = self.variant(slug, label)?.phases.as_deref()?;
        let lines: Vec<LineMass> = self
            .lines
            .get(slug)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|l| self.mass(l, scale, swaps))
            .collect();
        Some((phases, compute::screens(phases, &lines, &self.fill)))
    }

    /// Une variante (la variante par défaut sans libellé).
    pub(crate) fn variant(&self, slug: &str, label: Option<&str>) -> Option<&TVariant> {
        let label = label.or_else(|| self.defaults.get(slug).map(String::as_str))?;
        self.variants.get(&(slug.to_owned(), label.to_owned()))
    }

    /// Les ingrédients que la variante met dans une cuve, et leur rôle, dans l'ordre de la recette.
    pub(crate) fn fill_codes(&self, slug: &str, label: Option<&str>) -> Vec<(String, PortionRole)> {
        let Some(phases) = self.variant(slug, label).and_then(|v| v.phases.as_ref()) else {
            return Vec::new();
        };
        let mut codes: Vec<&String> = phases
            .iter()
            .flat_map(|p| &p.times)
            .filter_map(|t| match t {
                StepTime::Batch {
                    use_: Use::Fill,
                    ingredients,
                    ..
                } => Some(ingredients),
                _ => None,
            })
            .flatten()
            .collect();
        codes.dedup();
        self.lines
            .get(slug)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter(|l| codes.contains(&&l.code))
            .map(|l| (l.code.clone(), l.role))
            .collect()
    }

    fn mass(&self, line: &TLine, scale: &Portions, swaps: Option<&Swaps>) -> LineMass {
        let qty = portions::qty(
            line.qty,
            line.per_batch,
            line.round,
            scale.for_role(line.role),
        )
        .map(f64::from);
        let swap = line.ingredient_id.and_then(|id| {
            let key = format!("{id}:{}:{}", line.state.as_str(), line.unit.as_str());
            swaps?.get(&key).filter(|s| {
                line.recipe_id
                    .is_none_or(|r| !self.refused.contains(&(r, s.substitution_id)))
            })
        });
        let (state, qty, ingr) = match swap {
            // Le remplaçant garde le code de la ligne : les gestes le citent sous ce code.
            Some(s) => (
                s.state.unwrap_or(line.state),
                qty.map(|q| q * f64::from(s.factor)),
                s.ingr,
            ),
            None => (
                line.state,
                qty,
                self.ingredients
                    .get(&line.code)
                    .copied()
                    .unwrap_or_default(),
            ),
        };
        LineMass::new(
            &line.code,
            state,
            line.optional,
            qty,
            line.unit,
            ingr.piece_g,
            ingr.density,
            ingr.prep,
        )
    }
}

/// Les phases avec une solution essayée : découpe la veille, ingrédients hors des cuves, cuves en une fournée.
fn tweak_phases(phases: &[PhaseTime], tweak: &Tweak) -> Vec<PhaseTime> {
    let mut ahead = Vec::new();
    let mut out: Vec<PhaseTime> = phases
        .iter()
        .map(|p| {
            let mut times = Vec::new();
            for t in &p.times {
                match t {
                    StepTime::Prep { .. } if tweak.prep_ahead && p.day_offset >= 0 => {
                        ahead.push(t.clone())
                    }
                    StepTime::Batch {
                        use_: Use::Fill,
                        active_s,
                        wait_s,
                        background,
                        join,
                        ..
                    } if tweak.fill_once => {
                        times.push(StepTime::fixed(*active_s, *wait_s, *background, *join))
                    }
                    StepTime::Batch {
                        vessel,
                        use_: Use::Fill,
                        ingredients,
                        liquid_ml,
                        active_s,
                        wait_s,
                        background,
                        join,
                    } if !tweak.aside.is_empty() => times.push(StepTime::Batch {
                        vessel: *vessel,
                        use_: Use::Fill,
                        ingredients: ingredients
                            .iter()
                            .filter(|c| !tweak.aside.contains(c))
                            .cloned()
                            .collect(),
                        liquid_ml: *liquid_ml,
                        active_s: *active_s,
                        wait_s: *wait_s,
                        background: *background,
                        join: *join,
                    }),
                    _ => times.push(t.clone()),
                }
            }
            PhaseTime {
                day_offset: p.day_offset,
                times,
            }
        })
        .collect();
    if !ahead.is_empty() {
        out.insert(
            0,
            PhaseTime {
                day_offset: -1,
                times: ahead,
            },
        );
    }
    out
}

/// Règles de remplissage du Cookeo et du Thermomix, celles du catalogue.
async fn fill_rules(db: &PgPool) -> ApiResult<HashMap<Vessel, FillRule>> {
    #[derive(FromRow)]
    struct Row {
        code: String,
        max: Option<f64>,
        swelling: Option<f64>,
        min_liquid: Option<f64>,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT code, (rules->>'max_fill_l')::float8 AS max, (rules->>'max_fill_swelling_l')::float8 AS swelling,
                (rules->>'min_liquid_ml')::float8 AS min_liquid
         FROM equipment WHERE code IN ('cookeo_6l', 'thermomix_tm6')",
    )
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let vessel = Vessel::try_from(row.code).ok()?;
            let max = row.max?;
            Some((
                vessel,
                FillRule {
                    max_fill_l: max,
                    max_fill_swelling_l: row.swelling.unwrap_or(max),
                    min_liquid_ml: row.min_liquid,
                },
            ))
        })
        .collect())
}

/// Les remplacements choisis sur la liste de courses de chaque menu (`week_start`) du foyer.
pub(crate) async fn swaps(
    db: &PgPool,
    household_id: Uuid,
    weeks: &[Day],
) -> ApiResult<HashMap<Day, Swaps>> {
    #[derive(FromRow)]
    struct Row {
        week_start: time::Date,
        key: String,
        substitution_id: Uuid,
        substitute_state: Option<String>,
        factor: f32,
        #[sqlx(flatten)]
        ingr: IngrRow,
    }
    let dates: Vec<time::Date> = weeks.iter().map(|d| d.0).collect();
    let rows: Vec<Row> = sqlx::query_as(concat!("SELECT m.week_start, s.key, sub.id AS substitution_id, sub.substitute_state, sub.factor, ", ingr_columns!(), "
         FROM shopping_items s JOIN menus m ON m.id = s.menu_id
         JOIN substitutions sub ON sub.id = s.substitution_id JOIN ingredients i ON i.id = sub.substitute_id
         WHERE m.household_id = $1 AND m.week_start = ANY($2)"))
    .bind(household_id)
    .bind(&dates)
    .fetch_all(db)
    .await?;
    let mut out: HashMap<Day, Swaps> = HashMap::new();
    for row in rows {
        out.entry(Day(row.week_start)).or_default().insert(
            row.key,
            Swap {
                substitution_id: row.substitution_id,
                state: row
                    .substitute_state
                    .and_then(|s| IngredientState::try_from(s).ok()),
                factor: row.factor,
                ingr: row.ingr.ingr(),
            },
        );
    }
    Ok(out)
}
