//! Temps de préparation (design-temps.md) : données de temps des recettes (import, éditeur, copie), barème de
//! découpe des ingrédients (amorçage, lot), journal de la cuisson partagée.

mod common;

use axum::http::StatusCode;
use chaudron_server::{config::SignupPolicy, timing};
use common::{Browser, TestApp};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn app(db: PgPool) -> TestApp {
    TestApp::new(db, SignupPolicy::Open).await
}

async fn home_of(app: &TestApp, email: &str) -> (Browser, Uuid) {
    let mut browser = app.browser();
    browser.login(email).await;
    let home = browser.household("Maison").await;
    (browser, home)
}

/// Un wok pour une portion standard : une phase de découpe en deux gestes, une phase de cuisson sans gestes.
fn wok() -> Value {
    json!({
        "title": "Wok de porc",
        "ingredients": [
            {"ingredient": "pork", "qty": 150, "unit": "g", "role": "protein"},
            {"ingredient": "carrot", "qty": 60, "unit": "g", "role": "veg"},
            {"ingredient": "onion", "qty": 0.25, "unit": "piece", "role": "veg"},
            {"ingredient": "rice", "qty": 50, "unit": "g", "role": "starch"},
        ],
        "variants": [{
            "label": "Wok",
            "equipment": ["hob"],
            "active_min": 15,
            "total_min": 20,
            "phases": [
                {"title": "Découper", "text": "Porc en lamelles, carottes râpées, oignon émincé.",
                 "steps": [
                     {"text": "Porc en lamelles fines.",
                      "time": {"kind": "prep", "cuts": [{"ingredient": "pork", "cut": "fine"}]}},
                     {"text": "Carottes râpées, oignon émincé.",
                      "time": {"kind": "prep", "cuts": [{"ingredient": "carrot", "cut": "grate"},
                                                        {"ingredient": "onion", "cut": "fine"}]}},
                 ]},
                {"title": "Wok", "text": "Porc saisi, puis les légumes.",
                 "time": {"kind": "batch", "vessel": "wok", "use": "sear", "ingredients": ["pork"],
                          "active_s": 150}},
                {"title": "Riz", "text": "Riz 12 min.",
                 "time": {"kind": "fixed", "active_s": 30, "wait_s": 720, "background": true}},
            ],
        }],
    })
}

fn time_of(recipe: &Value, phase: usize, step: Option<usize>) -> &Value {
    let phase = &recipe["variants"][0]["phases"][phase];
    match step {
        Some(s) => &phase["steps"][s]["time"],
        None => &phase["time"],
    }
}

#[sqlx::test]
async fn import_garde_les_temps(db: PgPool) {
    let app = app(db).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let mut recipe = wok();
    recipe["slug"] = json!("wok");
    let response = alice
        .post(
            &format!("/api/v1/households/{home}/import"),
            json!({"recipes": [recipe]}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let recipe = alice
        .get(&format!("/api/v1/households/{home}/recipes/wok"))
        .await
        .json;
    assert_eq!(
        time_of(&recipe, 0, Some(0)),
        &json!({"kind": "prep", "cuts": [{"ingredient": "pork", "cut": "fine"}]})
    );
    assert_eq!(time_of(&recipe, 1, None)["vessel"], "wok");
    assert_eq!(time_of(&recipe, 2, None)["background"], true);
}

#[sqlx::test]
async fn variante_a_moitie_refusee(db: PgPool) {
    let app = app(db).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let url = format!("/api/v1/households/{home}/recipes/wok");
    let mut recipe = wok();
    recipe["variants"][0]["phases"][2]
        .as_object_mut()
        .unwrap()
        .remove("time");
    let response = alice.put(&url, recipe).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(response.text.contains("sur aucun"), "{}", response.text);

    // Sans aucune donnée de temps : acceptée, comme avant.
    let mut recipe = wok();
    for phase in recipe["variants"][0]["phases"].as_array_mut().unwrap() {
        phase.as_object_mut().unwrap().remove("time");
        let steps = phase.get_mut("steps").and_then(Value::as_array_mut);
        for step in steps.into_iter().flatten() {
            step.as_object_mut().unwrap().remove("time");
        }
    }
    let response = alice.put(&url, recipe).await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text);
}

#[sqlx::test]
async fn code_inconnu_refuse(db: PgPool) {
    let app = app(db).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let url = format!("/api/v1/households/{home}/recipes/wok");
    let mut recipe = wok();
    recipe["variants"][0]["phases"][1]["time"]["ingredients"] = json!(["chou_vert"]);
    let response = alice.put(&url, recipe).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(response.text.contains("chou_vert"), "{}", response.text);

    let mut recipe = wok();
    recipe["variants"][0]["phases"][1]["time"]["use"] = json!("tray");
    let response = alice.put(&url, recipe).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

/// L'éditeur de l'appli renvoie la recette lue : les données de temps n'en sortent pas.
#[sqlx::test]
async fn modifier_garde_les_temps(db: PgPool) {
    let app = app(db).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let url = format!("/api/v1/households/{home}/recipes/wok");
    assert_eq!(alice.put(&url, wok()).await.status, StatusCode::CREATED);
    let mut read = alice.get(&url).await.json;
    let before = read["variants"].clone();
    read["title"] = json!("Wok de porc aux carottes");
    let response = alice.put(&url, read).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let after = alice.get(&url).await.json;
    assert_eq!(after["title"], "Wok de porc aux carottes");
    for (phase, step) in [(0, Some(0)), (0, Some(1)), (1, None), (2, None)] {
        assert_eq!(
            time_of(&after, phase, step),
            time_of(&json!({"variants": before}), phase, step)
        );
    }
}

#[sqlx::test]
async fn copie_garde_les_temps(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let url = format!("/api/v1/households/{home}/recipes/wok");
    assert_eq!(alice.put(&url, wok()).await.status, StatusCode::CREATED);
    sqlx::query("UPDATE recipes SET household_id = NULL WHERE slug = 'wok'")
        .execute(&db)
        .await
        .unwrap();
    let (mut bob, bob_home) = home_of(&app, "bob@example.org").await;
    let copy = bob
        .post(
            &format!("/api/v1/households/{bob_home}/recipes/wok/copy"),
            json!({}),
        )
        .await;
    assert_eq!(copy.status, StatusCode::CREATED, "{}", copy.text);
    assert_eq!(time_of(&copy.json, 1, None)["vessel"], "wok");
    assert_eq!(time_of(&copy.json, 0, Some(1))["cuts"][1]["cut"], "fine");
}

async fn ingredient(browser: &mut Browser, code: &str) -> Value {
    browser
        .get("/api/v1/ingredients")
        .await
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == code)
        .unwrap_or_else(|| panic!("ingrédient {code}"))
        .clone()
}

#[sqlx::test]
async fn amorcage_complete_le_bareme(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, _) = home_of(&app, "alice@example.org").await;
    assert_eq!(
        ingredient(&mut alice, "carrot").await["prep"]["trim_s_per_kg"],
        Value::Null
    );

    sqlx::query("UPDATE ingredients SET trim_s_per_kg = 999 WHERE code = 'potato'")
        .execute(&db)
        .await
        .unwrap();
    assert!(timing::seed_prep(&db).await.unwrap() > 0);
    let carrot = ingredient(&mut alice, "carrot").await;
    assert_eq!(carrot["prep"]["trim_s_per_kg"], 300.0);
    assert_eq!(carrot["prep"]["swells"], false);
    assert_eq!(
        ingredient(&mut alice, "lentil").await["prep"]["swells"],
        true
    );
    assert_eq!(
        ingredient(&mut alice, "potato").await["prep"]["trim_s_per_kg"],
        999.0,
        "un barème connu n'est jamais remplacé"
    );
    assert_eq!(
        timing::seed_prep(&db).await.unwrap(),
        0,
        "rien à compléter deux fois"
    );
}

fn carrot_lot(trim: f64) -> Value {
    json!({"ingredients": [
        {"name": "Carotte", "aisle": "produce", "default_unit": "g", "default_state": "fresh",
         "prep": {"trim_s_per_kg": trim, "hardness": 1.2}},
    ]})
}

#[sqlx::test]
async fn lot_complete_le_bareme(db: PgPool) {
    let app = app(db).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let import = format!("/api/v1/households/{home}/import");

    let response = alice.post(&import, carrot_lot(500.0)).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let carrot = ingredient(&mut alice, "carrot").await;
    assert_eq!(carrot["prep"]["trim_s_per_kg"], 500.0);
    assert!((carrot["prep"]["hardness"].as_f64().unwrap() - 1.2).abs() < 1e-6);

    alice.post(&import, carrot_lot(700.0)).await;
    assert_eq!(
        ingredient(&mut alice, "carrot").await["prep"]["trim_s_per_kg"],
        500.0
    );

    let response = alice.post(&import, carrot_lot(-1.0)).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

async fn marks(db: &PgPool) -> Vec<(i16, Option<i16>)> {
    sqlx::query_as("SELECT phase, step FROM cooking_marks ORDER BY at, phase, step")
        .fetch_all(db)
        .await
        .unwrap()
}

fn at(phase: i64, step: Option<i64>) -> Value {
    json!({"recipe": "wok", "mode": "guided", "phase": phase, "step": step})
}

#[sqlx::test]
async fn avance_notee(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let recipe = format!("/api/v1/households/{home}/recipes/wok");
    assert_eq!(alice.put(&recipe, wok()).await.status, StatusCode::CREATED);
    let url = format!("/api/v1/households/{home}/cooking");

    for position in [at(0, Some(0)), at(0, Some(1)), at(1, None)] {
        let response = alice.put(&url, position).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    }
    assert_eq!(
        marks(&db).await,
        vec![(0, Some(0)), (0, Some(1)), (1, None)]
    );
}

#[sqlx::test]
async fn meme_position_pas_notee(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let recipe = format!("/api/v1/households/{home}/recipes/wok");
    assert_eq!(alice.put(&recipe, wok()).await.status, StatusCode::CREATED);
    let url = format!("/api/v1/households/{home}/cooking");

    alice.put(&url, at(0, Some(0))).await;
    alice.put(&url, at(0, Some(0))).await;
    assert_eq!(marks(&db).await.len(), 1);
}

#[sqlx::test]
async fn marques_purgees_apres_90_jours(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = home_of(&app, "alice@example.org").await;
    let recipe = format!("/api/v1/households/{home}/recipes/wok");
    assert_eq!(alice.put(&recipe, wok()).await.status, StatusCode::CREATED);
    sqlx::query(
        "INSERT INTO cooking_marks (household_id, recipe_id, variant_label, phase, at)
         SELECT $1, id, 'Wok', 3, now() - interval '100 days' FROM recipes WHERE slug = 'wok'",
    )
    .bind(home)
    .execute(&db)
    .await
    .unwrap();

    alice
        .put(
            &format!("/api/v1/households/{home}/cooking"),
            at(0, Some(0)),
        )
        .await;
    assert_eq!(marks(&db).await, vec![(0, Some(0))]);
}
