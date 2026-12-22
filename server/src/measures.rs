//! Temps réel des cuissons (design-temps.md, « Le temps réel ») : une cuisson partagée menée jusqu'au dernier écran
//! est mesurée phase par phase et gardée ; le rythme de découpe du foyer en découle, la recette dit l'écart quand il
//! dépasse 25 %, et l'admin de l'instance voit les écarts du barème pour le corriger.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, put},
};
use serde::Serialize;
use sqlx::{FromRow, PgPool, types::Json as SqlJson};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    AppState,
    auth::Caller,
    error::{ApiError, ApiResult, ErrorBody},
    menus::{self, Day},
    recipes::{self, Recipe},
    timing::{
        Cut, IngredientPrep, TimingSource,
        book::{self, Book},
        measure::{self, Mark, PhaseMeasure, PrepPart},
    },
    types::{Meal, Scope},
};

/// Le rythme se calcule sur les 10 dernières cuissons qui ont mesuré une découpe, pas avant 3.
const PACE_COUNT: i64 = 10;
const PACE_MIN: usize = 3;
const PACE_RANGE: (f64, f64) = (0.6, 1.8);
/// Une découpe de moins de 30 s au barème ne dit rien du rythme.
const PREP_MIN_S: i32 = 30;
/// L'écart de la recette se lit sur ses 5 dernières cuissons, et se dit au-delà de 25 %.
const SUMMARY_COUNT: usize = 5;
const NOTABLE: f64 = 0.25;
/// Cuissons rendues par recette.
const COOKINGS_SHOWN: i64 = 10;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/households/{id}/recipes/{slug}/measured",
            get(read_measured),
        )
        .route("/community/timing", get(timing_review))
        .route("/community/ingredients/{id}/prep", put(correct_prep))
}

/// La cuisson à mesurer : la cuisson partagée du foyer, telle qu'en base.
pub(crate) struct Cooked<'a> {
    pub recipe: &'a Recipe,
    pub recipe_id: Uuid,
    pub variant: &'a str,
    pub date: Option<Day>,
    pub meal: Option<Meal>,
    pub started_at: OffsetDateTime,
}

/// Minutes entières, au-dessus.
fn minutes(seconds: i32) -> i32 {
    (seconds.max(0) + 59) / 60
}

/// La fin de la cuisson commencée à `started_at` a déjà été dite.
pub(crate) async fn ended(
    db: &PgPool,
    household_id: Uuid,
    started_at: OffsetDateTime,
) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT ended FROM cooking_measures WHERE household_id = $1 AND started_at = $2",
    )
    .bind(household_id)
    .bind(started_at)
    .fetch_optional(db)
    .await?
    .unwrap_or(false))
}

/// Mesure la cuisson arrivée au dernier écran et la garde (une cuisson refaite remplace la précédente), puis
/// recalcule le rythme du foyer. `end` : la fin dite ; sans elle, le dernier écran compte pour son calculé.
pub(crate) async fn record(
    db: &PgPool,
    household_id: Uuid,
    cooked: Cooked<'_>,
    end: Option<OffsetDateTime>,
) -> ApiResult<()> {
    let slot = match (cooked.date, cooked.meal) {
        (Some(date), Some(meal)) => {
            menus::slot_for(db, household_id, date, meal, cooked.recipe_id).await?
        }
        _ => None,
    };
    let (servings, scale, boxes, prep_ahead) = match &slot {
        Some(s) => (s.servings, s.scale, s.next_lunch_covers, s.prep_ahead),
        None => {
            let day = match cooked.date {
                Some(date) => date,
                None => Day(today(db, household_id).await?),
            };
            let (servings, scale) =
                menus::presence_scale(db, household_id, day, cooked.meal.unwrap_or(Meal::Dinner))
                    .await?;
            (servings, scale, 0, false)
        }
    };
    let slug = cooked.recipe.slug.as_str();
    let book = Book::load(db, household_id, &[slug]).await?;
    let swaps = match &slot {
        Some(s) => book::swaps(db, household_id, &[s.week_start])
            .await?
            .remove(&s.week_start),
        None => None,
    };
    let label = Some(cooked.variant);
    let Some(timing) = book.timing(slug, label, &scale, boxes, swaps.as_ref()) else {
        return Ok(());
    };
    if timing.source == TimingSource::Entered {
        return Ok(());
    }
    let Some((phases, screens)) = book.screens(slug, label, &scale, swaps.as_ref()) else {
        return Ok(());
    };
    let titles: Vec<String> = cooked
        .recipe
        .variants
        .iter()
        .find(|v| v.label == cooked.variant)
        .map(|v| v.phases.iter().map(|p| p.title.clone()).collect())
        .unwrap_or_default();
    let marks: Vec<(i16, Option<i16>, OffsetDateTime)> = sqlx::query_as(
        "SELECT phase, step, at FROM cooking_marks
         WHERE household_id = $1 AND recipe_id = $2 AND variant_label = $3
           AND date IS NOT DISTINCT FROM $4 AND meal IS NOT DISTINCT FROM $5 AND at >= $6
         ORDER BY at",
    )
    .bind(household_id)
    .bind(cooked.recipe_id)
    .bind(cooked.variant)
    .bind(cooked.date.map(|d| d.0))
    .bind(cooked.meal.map(Meal::as_str))
    .bind(cooked.started_at)
    .fetch_all(db)
    .await?;
    let marks: Vec<Mark> = marks
        .into_iter()
        .map(|(phase, step, at)| Mark { phase, step, at })
        .collect();
    let Some(m) = measure::measure(
        &marks,
        end,
        phases,
        &titles,
        &screens,
        f64::from(book.pace),
        !prep_ahead,
    ) else {
        return Ok(());
    };
    let computed_s = i32::from(timing.total_min) * 60;
    let measured_s = (f64::from(computed_s) + m.deviation_s).round().max(0.0) as i32;
    let (prep_measured, prep_computed) = match m.prep {
        Some((measured, computed)) => {
            (Some(measured.round() as i32), Some(computed.round() as i32))
        }
        None => (None, None),
    };
    sqlx::query(
        "INSERT INTO cooking_measures (household_id, started_at, recipe_id, variant_label, date, meal, servings,
                                       computed_s, measured_s, prep_measured_s, prep_computed_s, phases, parts,
                                       ended)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
         ON CONFLICT (household_id, started_at) DO UPDATE SET
             recipe_id = EXCLUDED.recipe_id, variant_label = EXCLUDED.variant_label, date = EXCLUDED.date,
             meal = EXCLUDED.meal, servings = EXCLUDED.servings, ended_at = now(),
             computed_s = EXCLUDED.computed_s, measured_s = EXCLUDED.measured_s,
             prep_measured_s = EXCLUDED.prep_measured_s, prep_computed_s = EXCLUDED.prep_computed_s,
             phases = EXCLUDED.phases, parts = EXCLUDED.parts, ended = EXCLUDED.ended",
    )
    .bind(household_id)
    .bind(cooked.started_at)
    .bind(cooked.recipe_id)
    .bind(cooked.variant)
    .bind(cooked.date.map(|d| d.0))
    .bind(cooked.meal.map(Meal::as_str))
    .bind(servings)
    .bind(computed_s)
    .bind(measured_s)
    .bind(prep_measured)
    .bind(prep_computed)
    .bind(SqlJson(&m.phases))
    .bind(SqlJson(&m.parts))
    .bind(end.is_some())
    .execute(db)
    .await?;
    update_pace(db, household_id).await
}

/// Le jour du foyer, dans son fuseau.
async fn today(db: &PgPool, household_id: Uuid) -> ApiResult<Date> {
    Ok(sqlx::query_scalar(
        "SELECT (now() AT TIME ZONE timezone)::date FROM households WHERE id = $1",
    )
    .bind(household_id)
    .fetch_one(db)
    .await?)
}

/// Rythme du foyer : médiane du rapport découpe mesurée ÷ calculée sur ses 10 dernières cuissons, pas avant 3,
/// bornée entre 0,6 et 1,8.
async fn update_pace(db: &PgPool, household_id: Uuid) -> ApiResult<()> {
    let ratios: Vec<f64> = sqlx::query_scalar(
        "SELECT prep_measured_s::float8 / prep_computed_s FROM cooking_measures
         WHERE household_id = $1 AND prep_computed_s >= $2
         ORDER BY ended_at DESC LIMIT $3",
    )
    .bind(household_id)
    .bind(PREP_MIN_S)
    .bind(PACE_COUNT)
    .fetch_all(db)
    .await?;
    if ratios.len() < PACE_MIN {
        return Ok(());
    }
    let Some(median) = measure::median(ratios) else {
        return Ok(());
    };
    let pace = median.clamp(PACE_RANGE.0, PACE_RANGE.1) as f32;
    sqlx::query("UPDATE households SET prep_pace = $2 WHERE id = $1")
        .bind(household_id)
        .bind(pace)
        .execute(db)
        .await?;
    Ok(())
}

/// Nombre de cuissons mesurées du foyer.
pub(crate) async fn count(db: &PgPool, household_id: Uuid) -> ApiResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM cooking_measures WHERE household_id = $1")
            .bind(household_id)
            .fetch_one(db)
            .await?,
    )
}

/// Une cuisson mesurée de la recette.
#[derive(Serialize, ToSchema)]
pub struct CookingMeasure {
    #[serde(with = "time::serde::rfc3339")]
    pub ended_at: OffsetDateTime,
    #[schema(value_type = Option<String>, format = Date)]
    pub date: Option<Day>,
    pub meal: Option<Meal>,
    pub variant: String,
    pub servings: i32,
    /// Calculé pour ces portions, service compris, en minutes.
    pub computed_min: i32,
    /// Réel, en minutes ; ce qui n'a pas été mesuré y compte pour le calculé.
    pub measured_min: i32,
    pub phases: Vec<PhaseMeasure>,
}

/// L'écart des dernières cuissons (5 au plus) : médianes du réel et du calculé.
#[derive(Serialize, ToSchema)]
pub struct MeasureSummary {
    pub count: i32,
    pub computed_min: i32,
    pub measured_min: i32,
    /// Plus de 25 % d'écart : la recette le dit (« chez vous : 62 min, calculé : 45 »).
    pub notable: bool,
}

/// Temps réel d'une recette chez le foyer.
#[derive(Serialize, ToSchema)]
pub struct RecipeMeasures {
    /// Nul sans cuisson mesurée.
    pub summary: Option<MeasureSummary>,
    /// Les dernières cuissons, la plus récente d'abord.
    pub cookings: Vec<CookingMeasure>,
}

#[derive(FromRow)]
struct MeasureRow {
    ended_at: OffsetDateTime,
    date: Option<Date>,
    meal: Option<String>,
    variant_label: String,
    servings: i32,
    computed_s: i32,
    measured_s: i32,
    phases: SqlJson<Vec<PhaseMeasure>>,
}

/// Temps réel des dernières cuissons de la recette, à côté du calculé.
#[utoipa::path(
    get,
    path = "/api/v1/households/{id}/recipes/{slug}/measured",
    tag = "cuisson",
    params(("id" = Uuid, Path), ("slug" = String, Path)),
    responses(
        (status = 200, body = RecipeMeasures),
        (status = 404, body = ErrorBody),
    )
)]
pub async fn read_measured(
    State(state): State<AppState>,
    caller: Caller,
    Path((id, slug)): Path<(Uuid, String)>,
) -> ApiResult<Json<RecipeMeasures>> {
    caller.require(&state.db, id, Scope::Read).await?;
    let (recipe_id, _) = recipes::find(&mut *state.db.acquire().await?, id, &slug)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let rows: Vec<MeasureRow> = sqlx::query_as(
        "SELECT ended_at, date, meal, variant_label, servings, computed_s, measured_s, phases
         FROM cooking_measures WHERE household_id = $1 AND recipe_id = $2
         ORDER BY ended_at DESC LIMIT $3",
    )
    .bind(id)
    .bind(recipe_id)
    .bind(COOKINGS_SHOWN)
    .fetch_all(&state.db)
    .await?;
    let recent = &rows[..rows.len().min(SUMMARY_COUNT)];
    let summary = match (
        measure::median(recent.iter().map(|r| f64::from(r.measured_s)).collect()),
        measure::median(recent.iter().map(|r| f64::from(r.computed_s)).collect()),
    ) {
        (Some(measured), Some(computed)) => Some(MeasureSummary {
            count: recent.len() as i32,
            computed_min: minutes(computed.round() as i32),
            measured_min: minutes(measured.round() as i32),
            notable: computed > 0.0 && (measured / computed - 1.0).abs() > NOTABLE,
        }),
        _ => None,
    };
    let cookings = rows
        .into_iter()
        .map(|r| CookingMeasure {
            ended_at: r.ended_at,
            date: r.date.map(Day),
            meal: r.meal.and_then(|m| Meal::try_from(m).ok()),
            variant: r.variant_label,
            servings: r.servings,
            computed_min: minutes(r.computed_s),
            measured_min: minutes(r.measured_s),
            phases: r.phases.0,
        })
        .collect();
    Ok(Json(RecipeMeasures { summary, cookings }))
}

/// Écart d'une coupe, sur les écrans de découpe qui n'en ont qu'une.
#[derive(Serialize, ToSchema)]
pub struct CutGap {
    pub cut: Cut,
    pub count: i32,
    pub measured_s: i32,
    /// Au barème seul.
    pub computed_s: i32,
}

/// Écart d'un ingrédient, sur les écrans de découpe qui n'ont que lui, et son barème.
#[derive(Serialize, ToSchema)]
pub struct IngredientGap {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub count: i32,
    pub measured_s: i32,
    pub computed_s: i32,
    pub prep: IngredientPrep,
}

/// Un ingrédient découpé dans une recette, sans barème.
#[derive(Serialize, ToSchema)]
pub struct IngredientRef {
    pub id: Uuid,
    pub code: String,
    pub name: String,
}

/// « À revoir › Temps » : les écarts mesurés sur toutes les cuissons de l'instance, et ce qui manque au barème.
#[derive(Serialize, ToSchema)]
pub struct TimingReview {
    pub cuts: Vec<CutGap>,
    pub ingredients: Vec<IngredientGap>,
    pub missing: Vec<IngredientRef>,
}

#[derive(FromRow)]
struct IngredientRow {
    id: Uuid,
    code: String,
    name: String,
    trim_s_per_kg: Option<f32>,
    prep_s_per_piece: Option<f32>,
    hardness: Option<f32>,
    swells: bool,
}

/// Écarts du barème mesurés sur toutes les cuissons, et ingrédients découpés sans barème. Admin de l'instance.
#[utoipa::path(
    get,
    path = "/api/v1/community/timing",
    tag = "communauté",
    responses(
        (status = 200, body = TimingReview),
        (status = 403, body = ErrorBody),
    )
)]
pub async fn timing_review(
    State(state): State<AppState>,
    caller: Caller,
) -> ApiResult<Json<TimingReview>> {
    caller.require_admin(&state).await?;
    let parts: Vec<SqlJson<Vec<PrepPart>>> =
        sqlx::query_scalar("SELECT parts FROM cooking_measures")
            .fetch_all(&state.db)
            .await?;
    // (nombre, réel, calculé)
    let mut cuts: BTreeMap<&'static str, (Cut, i32, i32, i32)> = BTreeMap::new();
    let mut ingredients: BTreeMap<String, (i32, i32, i32)> = BTreeMap::new();
    for part in parts.iter().flat_map(|p| &p.0) {
        let kinds: HashSet<Cut> = part.cuts.iter().map(|c| c.cut).collect();
        let codes: HashSet<&str> = part.cuts.iter().map(|c| c.ingredient.as_str()).collect();
        if let (1, Some(cut)) = (kinds.len(), kinds.iter().next()) {
            let e = cuts.entry(cut.as_str()).or_insert((*cut, 0, 0, 0));
            e.1 += 1;
            e.2 += part.measured_s;
            e.3 += part.computed_s;
        }
        if let (1, Some(code)) = (codes.len(), codes.iter().next()) {
            let e = ingredients.entry((*code).to_owned()).or_default();
            e.0 += 1;
            e.1 += part.measured_s;
            e.2 += part.computed_s;
        }
    }
    let codes: Vec<&str> = ingredients.keys().map(String::as_str).collect();
    let rows: Vec<IngredientRow> = sqlx::query_as(
        "SELECT id, code, coalesce(name, code) AS name, trim_s_per_kg, prep_s_per_piece, hardness, swells
         FROM ingredients WHERE code = ANY($1)",
    )
    .bind(&codes)
    .fetch_all(&state.db)
    .await?;
    let known: HashMap<&str, &IngredientRow> = rows.iter().map(|r| (r.code.as_str(), r)).collect();
    let ingredients = ingredients
        .iter()
        .filter_map(|(code, (count, measured, computed))| {
            let row = known.get(code.as_str())?;
            Some(IngredientGap {
                id: row.id,
                code: row.code.clone(),
                name: row.name.clone(),
                count: *count,
                measured_s: *measured,
                computed_s: *computed,
                prep: IngredientPrep {
                    trim_s_per_kg: row.trim_s_per_kg,
                    prep_s_per_piece: row.prep_s_per_piece,
                    hardness: row.hardness,
                    swells: row.swells,
                },
            })
        })
        .collect();
    let missing: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT i.id, i.code, coalesce(i.name, i.code) FROM ingredients i
         WHERE i.trim_s_per_kg IS NULL AND i.prep_s_per_piece IS NULL AND i.hardness IS NULL
           AND i.code IN (
               SELECT c->>'ingredient' FROM variant_steps s, jsonb_array_elements(s.time->'cuts') c
               WHERE s.time->>'kind' = 'prep'
               UNION
               SELECT c->>'ingredient' FROM variant_phases p, jsonb_array_elements(p.time->'cuts') c
               WHERE p.time->>'kind' = 'prep')
         ORDER BY i.code",
    )
    .fetch_all(&state.db)
    .await?;
    Ok(Json(TimingReview {
        cuts: cuts
            .into_values()
            .map(|(cut, count, measured_s, computed_s)| CutGap {
                cut,
                count,
                measured_s,
                computed_s,
            })
            .collect(),
        ingredients,
        missing: missing
            .into_iter()
            .map(|(id, code, name)| IngredientRef { id, code, name })
            .collect(),
    }))
}

/// Corrige le barème de découpe d'un ingrédient (remplace les quatre valeurs). Admin de l'instance.
#[utoipa::path(
    put,
    path = "/api/v1/community/ingredients/{id}/prep",
    tag = "communauté",
    params(("id" = Uuid, Path)),
    request_body = IngredientPrep,
    responses(
        (status = 200, body = IngredientPrep),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    )
)]
pub async fn correct_prep(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(prep): Json<IngredientPrep>,
) -> ApiResult<Json<IngredientPrep>> {
    caller.require_admin(&state).await?;
    prep.check()?;
    let updated = sqlx::query(
        "UPDATE ingredients SET trim_s_per_kg = $2, prep_s_per_piece = $3, hardness = $4, swells = $5,
                                updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(prep.trim_s_per_kg)
    .bind(prep.prep_s_per_piece)
    .bind(prep.hardness)
    .bind(prep.swells)
    .execute(&state.db)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    Ok(Json(prep))
}
