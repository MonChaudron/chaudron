//! Cuisson en cours du foyer, partagée entre l'Echo Show et le téléphone : une par foyer, en position absolue
//! (recette, variante, créneau, mode, phase, geste), finie au bout de 6 h sans nouvelles. La réponse porte ce qu'il
//! faut pour la lire sans autre appel : l'étape, la position, les quantités du créneau.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    AppState,
    auth::Caller,
    error::{ApiError, ApiResult, ErrorBody},
    feedback::{self, Feedback, FeedbackKind, FeedbackStatus, NewFeedback, Visibility},
    measures,
    members::Portions,
    menus::{self, Day, MenuSlot},
    portions::{self, view},
    recipes::{self, Recipe},
    types::{IngredientState, Meal, Scope, Unit, text_enum},
};

/// Au-delà, la cuisson est finie : on ne propose plus de la reprendre.
const ACTIVE_HOURS: i32 = 6;

/// Le journal des avances (`cooking_marks`) garde 90 jours.
const MARKS_DAYS: i32 = 90;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/households/{id}/cooking",
            get(read_cooking).put(put_cooking).delete(end_cooking),
        )
        .route("/households/{id}/cooking/remark", post(remark))
}

text_enum! {
    /// `fast` : une étape par phase ; `guided` : un écran par geste.
    pub enum CookingMode {
        Fast = "fast",
        Guided = "guided",
    }
}

/// Où on en est. Les positions comptent à partir de 0 ; au-delà de la fin, la dernière.
#[derive(Deserialize, ToSchema)]
pub struct CookingInput {
    /// Slug de la recette.
    pub recipe: String,
    /// Variante ; par défaut celle du créneau, sinon la variante par défaut de la recette.
    pub variant: Option<String>,
    /// Jour du créneau du menu, avec `meal`.
    #[schema(value_type = Option<String>, format = Date)]
    pub date: Option<Day>,
    pub meal: Option<Meal>,
    pub mode: CookingMode,
    pub phase: i16,
    /// Geste de la phase, en mode pas à pas ; ignoré en mode rapide et sur une phase sans gestes.
    pub step: Option<i16>,
}

/// L'écran à lire : la phase en mode rapide, le geste en pas à pas.
#[derive(Serialize, ToSchema)]
pub struct CookingStep {
    /// Titre de la phase.
    pub title: String,
    pub text: String,
    /// Texte lu par Alexa, s'il diffère.
    pub spoken_text: Option<String>,
    pub timer_s: Option<i32>,
    pub video_url: Option<String>,
}

/// Ingrédient, en quantité pour les portions de la cuisson.
#[derive(Serialize, ToSchema)]
pub struct CookingLine {
    /// Code de l'ingrédient.
    pub ingredient: String,
    pub name: String,
    pub state: IngredientState,
    /// Nulle : « au goût ».
    pub qty: Option<f32>,
    pub unit: Unit,
    pub optional: bool,
    pub note: Option<String>,
    /// Remplacé sur la liste de courses de ce menu : l'ingrédient d'origine.
    pub replaces: Option<String>,
}

/// Cuisson en cours.
#[derive(Serialize, ToSchema)]
pub struct Cooking {
    pub recipe: Recipe,
    pub variant: String,
    #[schema(value_type = Option<String>, format = Date)]
    pub date: Option<Day>,
    pub meal: Option<Meal>,
    /// Portions : celles du créneau, sinon les présents au repas (au dîner du jour sans créneau).
    pub servings: i32,
    pub mode: CookingMode,
    pub phase: i16,
    pub step: Option<i16>,
    pub phase_count: i16,
    /// Gestes de la phase en cours (0 : la phase n'en a pas).
    pub step_count: i16,
    pub current: CookingStep,
    pub ingredients: Vec<CookingLine>,
    /// Notes du cahier du foyer sur l'écran en cours : la phase (et ses gestes) en mode rapide, le geste au pas à
    /// pas. Lues à la demande (« Alexa, les notes »), jamais d'office.
    pub step_notes: Vec<Feedback>,
    /// Notes sur la recette entière.
    pub recipe_notes: Vec<Feedback>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(FromRow)]
struct CookingRow {
    recipe_id: Uuid,
    variant_label: String,
    date: Option<Date>,
    meal: Option<String>,
    #[sqlx(try_from = "String")]
    mode: CookingMode,
    phase: i16,
    step: Option<i16>,
    started_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

/// Position ramenée dans les bornes de la variante : (phase, geste, nombre de phases, nombre de gestes).
fn clamp(
    recipe: &Recipe,
    variant: &str,
    mode: CookingMode,
    phase: i16,
    step: Option<i16>,
) -> (i16, Option<i16>, i16, i16) {
    let phases = recipe
        .variants
        .iter()
        .find(|v| v.label == variant)
        .map_or(&[][..], |v| &v.phases[..]);
    let phase_count = phases.len() as i16;
    let phase = phase.clamp(0, (phase_count - 1).max(0));
    let step_count = phases
        .get(phase as usize)
        .map_or(0, |p| p.steps.len() as i16);
    let step = match mode {
        CookingMode::Guided if step_count > 0 => Some(step.unwrap_or(0).clamp(0, step_count - 1)),
        _ => None,
    };
    (phase, step, phase_count, step_count)
}

/// Le dernier écran de la variante : la dernière phase, et son dernier geste au pas à pas.
fn is_last(phase: i16, step: Option<i16>, phase_count: i16, step_count: i16) -> bool {
    phase_count > 0 && phase == phase_count - 1 && step.is_none_or(|s| s == step_count - 1)
}

/// Les clés de l'écran en cours : celle où va une remarque (le geste au pas à pas, sinon la phase), et toutes celles
/// dont on lit les notes (en mode rapide, la phase et ses gestes).
fn screen(
    recipe: &Recipe,
    variant: &str,
    phase: i16,
    step: Option<i16>,
) -> (Option<Uuid>, Vec<Uuid>) {
    let Some(phase) = recipe
        .variants
        .iter()
        .find(|v| v.label == variant)
        .and_then(|v| v.phases.get(phase as usize))
    else {
        return (None, Vec::new());
    };
    match step.and_then(|s| phase.steps.get(s as usize)) {
        Some(step) => (Some(step.key), vec![step.key]),
        None => (
            Some(phase.key),
            std::iter::once(phase.key)
                .chain(phase.steps.iter().map(|s| s.key))
                .collect(),
        ),
    }
}

/// La variante nommée si elle existe encore, sinon celle du créneau, sinon celle par défaut (la première).
fn variant_of(recipe: &Recipe, wanted: Option<&str>, slot: Option<&MenuSlot>) -> String {
    [wanted, slot.map(|s| s.variant.label.as_str())]
        .into_iter()
        .flatten()
        .find(|label| recipe.variants.iter().any(|v| v.label == *label))
        .or(recipe.variants.first().map(|v| v.label.as_str()))
        .unwrap_or_default()
        .to_owned()
}

/// Le créneau de la cuisson, s'il y en a un.
async fn slot(
    db: &PgPool,
    household_id: Uuid,
    date: Option<Day>,
    meal: Option<Meal>,
    recipe_id: Uuid,
) -> ApiResult<Option<MenuSlot>> {
    match (date, meal) {
        (Some(date), Some(meal)) => menus::slot_for(db, household_id, date, meal, recipe_id).await,
        _ => Ok(None),
    }
}

/// Les remplacements choisis sur la liste de courses d'un menu, par clé d'article : (remplacement, code et nom du
/// remplaçant, coefficient, note).
pub(crate) async fn substituted(
    db: &PgPool,
    household_id: Uuid,
    week_start: Day,
) -> ApiResult<HashMap<String, (Uuid, String, String, f32, String)>> {
    let rows: Vec<(String, Uuid, String, String, f32, String)> = sqlx::query_as(
        "SELECT s.key, sub.id, i.code, i.name, sub.factor, sub.note
         FROM shopping_items s JOIN menus m ON m.id = s.menu_id
         JOIN substitutions sub ON sub.id = s.substitution_id JOIN ingredients i ON i.id = sub.substitute_id
         WHERE m.household_id = $1 AND m.week_start = $2",
    )
    .bind(household_id)
    .bind(week_start.0)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(key, id, code, name, factor, note)| (key, (id, code, name, factor, note)))
        .collect())
}

/// Le jour du foyer, dans son fuseau.
pub(crate) async fn today(db: &PgPool, household_id: Uuid) -> ApiResult<Day> {
    let date: Date = sqlx::query_scalar(
        "SELECT (now() AT TIME ZONE timezone)::date FROM households WHERE id = $1",
    )
    .bind(household_id)
    .fetch_one(db)
    .await?;
    Ok(Day(date))
}

async fn view(db: &PgPool, household_id: Uuid, row: CookingRow) -> ApiResult<Cooking> {
    let recipe = recipes::load_by_id(db, household_id, row.recipe_id).await?;
    let date = row.date.map(Day);
    let meal = row.meal.and_then(|m| Meal::try_from(m).ok());
    let slot = slot(db, household_id, date, meal, row.recipe_id).await?;
    let (servings, scale) = match &slot {
        Some(slot) => (slot.servings, slot.scale),
        None => {
            let day = match date {
                Some(date) => date,
                None => today(db, household_id).await?,
            };
            menus::presence_scale(db, household_id, day, meal.unwrap_or(Meal::Dinner)).await?
        }
    };
    let variant = variant_of(&recipe, Some(&row.variant_label), slot.as_ref());
    let (phase, step, phase_count, step_count) =
        clamp(&recipe, &variant, row.mode, row.phase, row.step);
    let chosen = match &slot {
        Some(slot) => substituted(db, household_id, slot.week_start).await?,
        None => HashMap::new(),
    };
    let ingredients = served(&recipe, &scale, &chosen);
    // Les textes de l'écran, rendus pour la tablée : sous le code de chaque ligne de la recette.
    let codes: Vec<String> = recipe
        .ingredients
        .iter()
        .map(|l| l.ingredient.clone())
        .collect();
    let ctx = view::ctx(&codes, &recipe, &ingredients);
    let current = recipe
        .variants
        .iter()
        .find(|v| v.label == variant)
        .and_then(|v| v.phases.get(phase as usize))
        .map(|p| match step.and_then(|s| p.steps.get(s as usize)) {
            Some(s) => {
                let r = view::rendered(&s.text, s.spoken_text.as_deref(), &ctx);
                CookingStep {
                    title: p.title.clone(),
                    text: r.text,
                    spoken_text: r.spoken_text,
                    timer_s: s.timer_s,
                    video_url: s.video_url.clone(),
                }
            }
            None => {
                let r = view::rendered(&p.text, p.spoken_text.as_deref(), &ctx);
                CookingStep {
                    title: p.title.clone(),
                    text: r.text,
                    spoken_text: r.spoken_text,
                    timer_s: p.timer_s,
                    video_url: None,
                }
            }
        })
        .ok_or_else(ApiError::not_found)?;
    let (_, keys) = screen(&recipe, &variant, phase, step);
    let step_notes = recipe
        .notes
        .iter()
        .filter(|n| n.element_key.is_some_and(|k| keys.contains(&k)))
        .cloned()
        .collect();
    let recipe_notes = recipe
        .notes
        .iter()
        .filter(|n| n.element_key.is_none())
        .cloned()
        .collect();
    Ok(Cooking {
        variant,
        step_notes,
        recipe_notes,
        date,
        meal,
        servings,
        mode: row.mode,
        phase,
        step,
        phase_count,
        step_count,
        current,
        ingredients,
        started_at: row.started_at,
        updated_at: row.updated_at,
        recipe,
    })
}

/// Les lignes de la recette servies pour ce barème : quantité (arrondi compris) et remplacement choisi sur la liste
/// de courses du menu, s'il y en a un et que la recette ne le refuse pas ; dans l'ordre des lignes.
pub(crate) fn served(
    recipe: &Recipe,
    scale: &Portions,
    chosen: &HashMap<String, (Uuid, String, String, f32, String)>,
) -> Vec<CookingLine> {
    recipe
        .ingredients
        .iter()
        .map(|l| {
            let qty = portions::qty(l.qty, l.per_batch, l.round, scale.for_role(l.role));
            let key = format!(
                "{}:{}:{}",
                l.ingredient_id,
                l.state.as_str(),
                l.unit.as_str()
            );
            // Remplacé sur la liste de ce menu, si la recette ne le refuse pas : sa précision d'abord.
            let swap = chosen.get(&key).and_then(|(id, code, name, factor, note)| {
                let rule = recipe
                    .substitutions
                    .iter()
                    .find(|r| r.substitution_id == *id);
                match rule {
                    Some(r) if !r.allowed => None,
                    Some(r) if !r.note.is_empty() => Some((code, name, *factor, r.note.clone())),
                    _ => Some((code, name, *factor, note.clone())),
                }
            });
            match swap {
                Some((code, name, factor, note)) => CookingLine {
                    ingredient: code.clone(),
                    name: name.clone(),
                    state: l.state,
                    qty: qty.map(|q| (q * factor * 10.0).round() / 10.0),
                    unit: l.unit,
                    optional: l.optional,
                    note: Some(note)
                        .filter(|n| !n.is_empty())
                        .or_else(|| l.note.clone()),
                    replaces: Some(l.name.clone()),
                },
                None => CookingLine {
                    ingredient: l.ingredient.clone(),
                    name: l.name.clone(),
                    state: l.state,
                    qty,
                    unit: l.unit,
                    optional: l.optional,
                    note: l.note.clone(),
                    replaces: None,
                },
            }
        })
        .collect()
}

async fn active(db: &PgPool, household_id: Uuid) -> ApiResult<Option<CookingRow>> {
    Ok(sqlx::query_as(
        "SELECT c.recipe_id, c.variant_label, c.date, c.meal, c.mode, c.phase, c.step, c.started_at, c.updated_at
         FROM cooking_sessions c
         WHERE c.household_id = $1 AND c.updated_at > now() - make_interval(hours => $2)",
    )
    .bind(household_id)
    .bind(ACTIVE_HOURS)
    .fetch_optional(db)
    .await?)
}

/// La cuisson en cours ; 204 s'il n'y en a pas (ou plus : 6 h sans nouvelles).
#[utoipa::path(
    get,
    path = "/api/v1/households/{id}/cooking",
    tag = "cuisson",
    params(("id" = Uuid, Path)),
    responses(
        (status = 200, body = Cooking),
        (status = 204, description = "Pas de cuisson en cours"),
        (status = 404, body = ErrorBody),
    )
)]
pub async fn read_cooking(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    caller.require(&state.db, id, Scope::Read).await?;
    let row = active(&state.db, id).await?;
    Ok(match row {
        Some(row) => Json(view(&state.db, id, row).await?).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

/// Commence la cuisson ou change de place (la dernière écriture gagne). Même recette et même créneau : la même
/// cuisson continue.
#[utoipa::path(
    put,
    path = "/api/v1/households/{id}/cooking",
    tag = "cuisson",
    params(("id" = Uuid, Path)),
    request_body = CookingInput,
    responses(
        (status = 200, body = Cooking),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody),
    )
)]
pub async fn put_cooking(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(body): Json<CookingInput>,
) -> ApiResult<Json<Cooking>> {
    caller.require(&state.db, id, Scope::CookingWrite).await?;
    if body.date.is_some() != body.meal.is_some() {
        return Err(ApiError::invalid("Le jour et le repas vont ensemble."));
    }
    if body.phase < 0 || body.step.is_some_and(|s| s < 0) {
        return Err(ApiError::invalid("Les positions commencent à 0."));
    }
    let (recipe_id, _) = recipes::find(&mut *state.db.acquire().await?, id, &body.recipe)
        .await?
        .ok_or_else(|| ApiError::invalid(format!("Recette inconnue : {}.", body.recipe)))?;
    let recipe = recipes::load_by_id(&state.db, id, recipe_id).await?;
    if let Some(label) = &body.variant
        && !recipe.variants.iter().any(|v| &v.label == label)
    {
        return Err(ApiError::invalid(format!("Variante inconnue : {label}.")));
    }
    let slot = slot(&state.db, id, body.date, body.meal, recipe_id).await?;
    let variant = variant_of(&recipe, body.variant.as_deref(), slot.as_ref());
    let (phase, step, phase_count, step_count) =
        clamp(&recipe, &variant, body.mode, body.phase, body.step);
    let mut tx = state.db.begin().await?;
    // Position précédente de la même cuisson : une avance se note dans le journal, pas un simple rappel.
    let before: Option<(i16, Option<i16>)> = sqlx::query_as(
        "SELECT phase, step FROM cooking_sessions
         WHERE household_id = $1 AND recipe_id = $2 AND variant_label = $3
           AND date IS NOT DISTINCT FROM $4 AND meal IS NOT DISTINCT FROM $5
           AND updated_at > now() - make_interval(hours => $6)
         FOR UPDATE",
    )
    .bind(id)
    .bind(recipe_id)
    .bind(&variant)
    .bind(body.date.map(|d| d.0))
    .bind(body.meal.map(Meal::as_str))
    .bind(ACTIVE_HOURS)
    .fetch_optional(&mut *tx)
    .await?;
    let row: CookingRow = sqlx::query_as(
        "WITH saved AS (
             INSERT INTO cooking_sessions (household_id, recipe_id, variant_label, date, meal, mode, phase, step)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (household_id) DO UPDATE SET
                 recipe_id = EXCLUDED.recipe_id, variant_label = EXCLUDED.variant_label, date = EXCLUDED.date,
                 meal = EXCLUDED.meal, mode = EXCLUDED.mode, phase = EXCLUDED.phase, step = EXCLUDED.step,
                 started_at = CASE
                     WHEN cooking_sessions.recipe_id = EXCLUDED.recipe_id
                      AND cooking_sessions.date IS NOT DISTINCT FROM EXCLUDED.date
                      AND cooking_sessions.meal IS NOT DISTINCT FROM EXCLUDED.meal
                      AND cooking_sessions.updated_at > now() - make_interval(hours => $9)
                     THEN cooking_sessions.started_at ELSE now() END,
                 updated_at = now()
             RETURNING *
         )
         SELECT s.recipe_id, s.variant_label, s.date, s.meal, s.mode, s.phase, s.step,
                s.started_at, s.updated_at
         FROM saved s",
    )
    .bind(id)
    .bind(recipe_id)
    .bind(&variant)
    .bind(body.date.map(|d| d.0))
    .bind(body.meal.map(Meal::as_str))
    .bind(body.mode.as_str())
    .bind(phase)
    .bind(step)
    .bind(ACTIVE_HOURS)
    .fetch_one(&mut *tx)
    .await?;
    if before != Some((phase, step)) {
        sqlx::query(
            "INSERT INTO cooking_marks (household_id, recipe_id, variant_label, date, meal, phase, step)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(recipe_id)
        .bind(&variant)
        .bind(body.date.map(|d| d.0))
        .bind(body.meal.map(Meal::as_str))
        .bind(phase)
        .bind(step)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM cooking_marks WHERE household_id = $1 AND at < now() - make_interval(days => $2)",
        )
        .bind(id)
        .bind(MARKS_DAYS)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    // Au dernier écran, la cuisson est mesurée (et le rythme du foyer recalculé) ; la même place demandée encore dit
    // la fin (« Alexa, suivant » après la dernière étape), une fois.
    let again = before == Some((phase, step));
    if is_last(phase, step, phase_count, step_count)
        && !(again && measures::ended(&state.db, id, row.started_at).await?)
    {
        let cooked = measures::Cooked {
            recipe: &recipe,
            recipe_id,
            variant: &variant,
            date: body.date,
            meal: body.meal,
            started_at: row.started_at,
        };
        let end = again.then(OffsetDateTime::now_utc);
        measures::record(&state.db, id, cooked, end).await?;
    }
    let cooking = view(&state.db, id, row).await?;
    state.notify(id, "cooking", None, None);
    Ok(Json(cooking))
}

/// Termine la cuisson en cours (rien à faire s'il n'y en a pas).
#[utoipa::path(
    delete,
    path = "/api/v1/households/{id}/cooking",
    tag = "cuisson",
    params(("id" = Uuid, Path)),
    responses(
        (status = 204),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    )
)]
pub async fn end_cooking(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    caller.require(&state.db, id, Scope::CookingWrite).await?;
    // Finie au dernier écran : la fin est dite, si elle ne l'a pas déjà été.
    if let Some(row) = active(&state.db, id).await? {
        let recipe = recipes::load_by_id(&state.db, id, row.recipe_id).await?;
        let (phase, step, phase_count, step_count) =
            clamp(&recipe, &row.variant_label, row.mode, row.phase, row.step);
        if is_last(phase, step, phase_count, step_count)
            && !measures::ended(&state.db, id, row.started_at).await?
        {
            let cooked = measures::Cooked {
                recipe: &recipe,
                recipe_id: row.recipe_id,
                variant: &row.variant_label,
                date: row.date.map(Day),
                meal: row
                    .meal
                    .as_deref()
                    .and_then(|m| Meal::try_from(m.to_owned()).ok()),
                started_at: row.started_at,
            };
            measures::record(&state.db, id, cooked, Some(OffsetDateTime::now_utc())).await?;
        }
    }
    let deleted = sqlx::query("DELETE FROM cooking_sessions WHERE household_id = $1")
        .bind(id)
        .execute(&state.db)
        .await?;
    if deleted.rows_affected() > 0 {
        state.notify(id, "cooking", None, None);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Une remarque à la voix (« Alexa, remarque : ça rentre pas dans le Cookeo »).
#[derive(Deserialize, ToSchema)]
pub struct RemarkInput {
    pub text: String,
}

/// Note du cahier du foyer à l'étape en cours de la cuisson : le geste au pas à pas, sinon la phase. Signée du compte
/// qui a lié Alexa. 409 `no_cooking` sans cuisson en cours.
#[utoipa::path(
    post,
    path = "/api/v1/households/{id}/cooking/remark",
    tag = "cuisson",
    params(("id" = Uuid, Path)),
    request_body = RemarkInput,
    responses(
        (status = 201, body = Feedback),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, description = "Pas de cuisson en cours", body = ErrorBody),
        (status = 422, body = ErrorBody),
    )
)]
pub async fn remark(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(input): Json<RemarkInput>,
) -> ApiResult<(StatusCode, Json<Feedback>)> {
    caller.require(&state.db, id, Scope::CookingWrite).await?;
    let text = input.text.trim();
    if text.is_empty() || text.chars().count() > 2000 {
        return Err(ApiError::invalid(
            "La remarque fait entre 1 et 2 000 caractères.",
        ));
    }
    let row = active(&state.db, id).await?.ok_or_else(|| {
        ApiError::conflict(
            "no_cooking",
            "Pas de cuisson en cours : ouvre une recette, la remarque ira à l'étape.",
        )
    })?;
    let recipe_id = row.recipe_id;
    let cooking = view(&state.db, id, row).await?;
    let (key, _) = screen(
        &cooking.recipe,
        &cooking.variant,
        cooking.phase,
        cooking.step,
    );
    let author = caller.author(&state.db).await?;
    let mut conn = state.db.acquire().await?;
    let note = feedback::insert(
        &mut conn,
        NewFeedback {
            recipe_id,
            household_id: id,
            author: &author,
            element_key: key,
            kind: FeedbackKind::Comment,
            visibility: Visibility::Household,
            status: FeedbackStatus::Open,
            body: text.to_owned(),
            changes: None,
            base_version: cooking.recipe.version,
        },
    )
    .await?;
    state.notify(id, "cooking", None, None);
    Ok((StatusCode::CREATED, Json(note)))
}
