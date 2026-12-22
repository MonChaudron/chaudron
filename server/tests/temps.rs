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

// Temps du menu (PR B) : chaque créneau a ses temps pour ses portions, le badge express en découle, la recette se lit
// pour quatre, l'estimation d'un lot les donne, et le foyer règle le temps qu'il s'accorde chaque soir.

const ADMIN: &str = "admin@example.org";
const WEEK: &str = "2026-12-21";

async fn admin_app(db: PgPool) -> TestApp {
    TestApp::with(db, |base| {
        let mut config = common::config(base, SignupPolicy::Open);
        config.admin_emails = vec![ADMIN.into()];
        config
    })
    .await
}

/// Le foyer d'Alice, `adults` adultes, avec le barème de découpe amorcé.
async fn family(app: &TestApp, db: &PgPool, adults: usize) -> (Browser, Uuid) {
    timing::seed_prep(db).await.unwrap();
    let (mut alice, home) = home_of(app, "alice@example.org").await;
    let members = format!("/api/v1/households/{home}/members");
    for i in 0..adults {
        let response = alice
            .post(
                &members,
                json!({"name": format!("Adulte {i}"), "kind": "adult"}),
            )
            .await;
        assert!(response.status.is_success(), "{}", response.text);
    }
    (alice, home)
}

fn express_wok() -> Value {
    let mut recipe = wok();
    recipe["tags"] = json!(["express"]);
    recipe
}

/// Une salade sans découpe : 6 min de gestes.
fn salade() -> Value {
    json!({
        "title": "Salade",
        "ingredients": [{"ingredient": "rice", "qty": 50, "unit": "g", "role": "starch"}],
        "variants": [{"label": "Bol", "active_min": 10, "total_min": 10, "phases": [
            {"title": "Assembler", "text": "Tout dans le bol.",
             "time": {"kind": "fixed", "active_s": 360}},
        ]}],
    })
}

/// Une marinade de la veille : 20 min la veille, 5 min le jour même.
fn marinade() -> Value {
    json!({
        "title": "Porc mariné",
        "ingredients": [{"ingredient": "pork", "qty": 150, "unit": "g", "role": "protein"}],
        "variants": [{"label": "Four", "active_min": 25, "total_min": 60, "phases": [
            {"title": "Mariner", "text": "La veille.", "day_offset": -1,
             "time": {"kind": "fixed", "active_s": 1200}},
            {"title": "Cuire", "text": "Au four.",
             "time": {"kind": "fixed", "active_s": 300, "wait_s": 1800}},
        ]}],
    })
}

async fn put_recipe(alice: &mut Browser, home: Uuid, slug: &str, recipe: Value) {
    let response = alice
        .put(&format!("/api/v1/households/{home}/recipes/{slug}"), recipe)
        .await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text);
}

/// Publie le menu de la semaine (dîners : (date, recette)) et le relit.
async fn menu(alice: &mut Browser, home: Uuid, dinners: &[(&str, &str)]) -> Value {
    let slots: Vec<Value> = dinners
        .iter()
        .map(|(date, recipe)| json!({"date": date, "meal": "dinner", "recipe": recipe}))
        .collect();
    let url = format!("/api/v1/households/{home}/menus/{WEEK}");
    let response = alice.put(&url, json!({"slots": slots})).await;
    assert!(response.status.is_success(), "{}", response.text);
    alice.get(&url).await.json
}

fn too_long(menu: &Value) -> Vec<Value> {
    menu["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == "too_long")
        .cloned()
        .collect()
}

async fn set_limits(alice: &mut Browser, home: Uuid, limits: Value) -> common::Response {
    alice
        .patch(
            &format!("/api/v1/households/{home}"),
            json!({"active_max_min": limits}),
        )
        .await
}

fn active(slot: &Value) -> i64 {
    slot["timing"]["active_min"].as_i64().unwrap()
}

#[sqlx::test]
async fn creneau_a_ses_temps(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    let read = menu(&mut alice, home, &[(WEEK, "wok")]).await;
    let slot = &read["slots"][0];
    assert_eq!(slot["timing"]["source"], "computed", "{slot}");
    assert_eq!(slot["timing"]["complete"], true);
    assert!(active(slot) > 15, "{slot}");
    assert_eq!(slot["express"], false, "saisi 15 min, mais pas pour huit");
    assert_eq!(slot["variant"]["active_min"], slot["timing"]["active_min"]);
    let pork = slot["timing"]["batches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["vessel"] == "wok")
        .unwrap_or_else(|| panic!("{slot}"))
        .clone();
    assert_eq!(pork["count"], 3, "{pork}");
}

#[sqlx::test]
async fn un_seul_convive_reste_express(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    let read = menu(&mut alice, home, &[(WEEK, "wok")]).await;
    let slot = &read["slots"][0];
    assert!(active(slot) <= 15, "{slot}");
    assert_eq!(slot["express"], true);
}

#[sqlx::test]
async fn sans_donnees_temps_saisis(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    let mut recipe = wok();
    for phase in recipe["variants"][0]["phases"].as_array_mut().unwrap() {
        phase.as_object_mut().unwrap().remove("time");
        let steps = phase.get_mut("steps").and_then(Value::as_array_mut);
        for step in steps.into_iter().flatten() {
            step.as_object_mut().unwrap().remove("time");
        }
    }
    put_recipe(&mut alice, home, "wok", recipe).await;
    let read = menu(&mut alice, home, &[(WEEK, "wok")]).await;
    let slot = &read["slots"][0];
    assert_eq!(slot["timing"]["source"], "entered", "{slot}");
    assert_eq!(slot["timing"]["active_min"], 15);
    assert_eq!(slot["express"], true);
}

#[sqlx::test]
async fn recette_pour_quatre(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    let recipe = alice
        .get(&format!("/api/v1/households/{home}/recipes/wok"))
        .await
        .json;
    let four = &recipe["variants"][0]["timing"];
    assert_eq!(four["source"], "computed", "{recipe}");
    let read = menu(&mut alice, home, &[(WEEK, "wok")]).await;
    assert!(
        four["active_min"].as_i64().unwrap() < active(&read["slots"][0]),
        "pour quatre, moins que pour huit"
    );
}

#[sqlx::test]
async fn estimation_donne_les_temps(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    let mut recipe = wok();
    recipe["slug"] = json!("wok");
    let lot = json!({
        "recipes": [recipe],
        "menu": {"week_start": WEEK, "slots": [{"date": WEEK, "meal": "dinner", "recipe": "wok"}]},
    });
    let response = alice
        .post(&format!("/api/v1/households/{home}/estimate"), lot)
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let timing = &response.json["timings"][0];
    assert_eq!(timing["recipe"], "wok");
    assert_eq!(timing["date"], WEEK);
    assert_eq!(timing["timing"]["source"], "computed", "{timing}");
    assert_eq!(timing["timing"]["express"], false);
}

#[sqlx::test]
async fn remplacement_change_le_temps(db: PgPool) {
    let app = admin_app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    let mut admin = app.browser();
    admin.login(ADMIN).await;
    let created = admin
        .post(
            "/api/v1/ingredients",
            json!({"name": "Émincé de porc", "aisle": "frozen", "default_unit": "g", "default_state": "frozen"}),
        )
        .await;
    assert!(created.status.is_success(), "{}", created.text);
    let substitute = created.json["code"].as_str().unwrap().to_owned();
    let created = admin
        .post(
            "/api/v1/community/substitutions",
            json!({"ingredient": "pork", "substitute": substitute, "substitute_state": "frozen", "factor": 1}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    let id = created.json["id"].clone();

    put_recipe(&mut alice, home, "wok", wok()).await;
    let before = menu(&mut alice, home, &[(WEEK, "wok")]).await["slots"][0].clone();
    let list = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}/shopping"))
        .await
        .json;
    let pork = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["ingredient"] == "pork")
        .unwrap_or_else(|| panic!("{list}"))
        .clone();
    let op = json!({"op_id": Uuid::now_v7(), "at": "2026-12-20T10:00:00Z", "week_start": WEEK,
                    "kind": "substitute", "key": pork["key"], "substitution_id": id});
    let applied = alice
        .post(
            &format!("/api/v1/households/{home}/shopping/ops"),
            json!({"ops": [op]}),
        )
        .await;
    assert_eq!(applied.json["applied"], 1, "{}", applied.text);

    let after = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}"))
        .await
        .json["slots"][0]
        .clone();
    assert!(
        after["timing"]["prep_min"].as_i64() < before["timing"]["prep_min"].as_i64(),
        "émincé surgelé : plus de porc à couper ({before} / {after})"
    );
}

#[sqlx::test]
async fn reglage_du_soir(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    let week = json!([30, 30, 30, 30, 30, null, null]);
    let response = set_limits(&mut alice, home, week.clone()).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    assert_eq!(response.json["active_max_min"], week);

    for wrong in [
        json!([30, 30, 30, 30, 30, null]),
        json!([4, 30, 30, 30, 30, null, null]),
        json!([241, 30, 30, 30, 30, null, null]),
    ] {
        let response = set_limits(&mut alice, home, wrong).await;
        assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    }

    let token = alice.invite(home).await;
    let mut bob = app.browser();
    bob.login_with("bob@example.org", Some(&token)).await;
    let response = set_limits(&mut bob, home, json!([60, 60, 60, 60, 60, 60, 60])).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN, "{}", response.text);

    let response = alice
        .patch(
            &format!("/api/v1/households/{home}"),
            json!({"name": "La maison"}),
        )
        .await;
    assert_eq!(
        response.json["active_max_min"], week,
        "autre champ, même réglage"
    );
    let response = set_limits(&mut alice, home, Value::Null).await;
    assert_eq!(
        response.json["active_max_min"],
        Value::Null,
        "réglage retiré"
    );
}

#[sqlx::test]
async fn soir_trop_long_signale(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    // Lundi 20 min, mardi sans limite.
    set_limits(&mut alice, home, json!([20, null, 60, 60, 60, 60, 60])).await;
    let read = menu(&mut alice, home, &[(WEEK, "wok"), ("2026-12-22", "wok")]).await;
    let warnings = too_long(&read);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0]["date"], WEEK);
    let message = warnings[0]["message"].as_str().unwrap();
    assert!(message.starts_with("lundi 21 décembre : "), "{message}");
    assert!(message.ends_with(", 20 prévues."), "{message}");
}

#[sqlx::test]
async fn deux_plats_meme_soir(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    put_recipe(&mut alice, home, "salade", salade()).await;
    let read = menu(&mut alice, home, &[(WEEK, "wok"), (WEEK, "salade")]).await;
    let times: Vec<i64> = read["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(active)
        .collect();
    // Chacun tient dans la limite, pas les deux ensemble.
    let limit = times.iter().copied().max().unwrap().max(5);
    assert!(times.iter().sum::<i64>() > limit, "{times:?}");
    set_limits(&mut alice, home, json!(vec![limit; 7])).await;
    let read = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}"))
        .await
        .json;
    let warnings = too_long(&read);
    assert_eq!(warnings.len(), 1, "à deux, ils dépassent : {warnings:?}");
    assert_eq!(warnings[0]["slots"].as_array().map(Vec::len), Some(2));
}

#[sqlx::test]
async fn veille_comptee_la_veille(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "marinade", marinade()).await;
    set_limits(&mut alice, home, json!([15, 15, 15, 15, 15, 15, 15])).await;
    let read = menu(&mut alice, home, &[("2026-12-22", "marinade")]).await;
    assert_eq!(read["slots"][0]["timing"]["eve_active_min"], 20);
    let warnings = too_long(&read);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0]["date"], WEEK, "le lundi soir, pas le mardi");
    assert_eq!(
        warnings[0]["message"],
        "lundi 21 décembre : 20 min actives (dont 20 min pour le lendemain), 15 prévues."
    );
}

#[sqlx::test]
async fn sans_reglage_seuls_les_express(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "wok", express_wok()).await;
    put_recipe(&mut alice, home, "marinade", marinade()).await;
    let read = menu(
        &mut alice,
        home,
        &[(WEEK, "wok"), ("2026-12-22", "marinade")],
    )
    .await;
    let warnings = too_long(&read);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let message = warnings[0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("Wok de porc : dit express, mais "),
        "{message}"
    );
    assert!(
        message.ends_with(" min actives pour 8 portions."),
        "{message}"
    );
}

// Solutions (PR C) : sous un repas trop long ou une cuve trop pleine, ce qui ramène dans les clous, la première en
// tête ; un geste l'applique à ce créneau, et l'annule.

/// Brocolis en dés et gnocchis sur la plaque : la découpe fait l'essentiel du temps actif.
fn plaque() -> Value {
    json!({
        "title": "Plaque de gnocchis",
        "ingredients": [
            {"ingredient": "broccoli", "qty": 200, "unit": "g", "role": "veg"},
            {"ingredient": "pasta", "qty": 100, "unit": "g", "role": "starch"},
        ],
        "variants": [{"label": "Plaque", "active_min": 15, "total_min": 35, "phases": [
            {"title": "Découper", "text": "Brocolis en petits dés.",
             "time": {"kind": "prep", "cuts": [{"ingredient": "broccoli", "cut": "dice"}]}},
            {"title": "Four", "text": "20 min à 220 °C.",
             "time": {"kind": "fixed", "active_s": 120, "wait_s": 1200}},
        ]}],
    })
}

/// La plaque, plus une façon vapeur en gros bouquets.
fn plaque_et_vapeur() -> Value {
    let mut recipe = plaque();
    let mut vapeur = recipe["variants"][0].clone();
    vapeur["label"] = json!("Vapeur");
    vapeur["phases"][0]["time"]["cuts"][0]["cut"] = json!("rough");
    recipe["variants"].as_array_mut().unwrap().push(vapeur);
    recipe
}

/// Lentilles et carottes au Cookeo, 1,5 l d'eau.
fn lentilles() -> Value {
    json!({
        "title": "Lentilles carottes",
        "ingredients": [
            {"ingredient": "lentil", "qty": 80, "unit": "g", "role": "starch"},
            {"ingredient": "carrot", "qty": 100, "unit": "g", "role": "veg"},
        ],
        "variants": [{"label": "Cookeo", "equipment": ["cookeo_6l"], "active_min": 10, "total_min": 30, "phases": [
            {"title": "Cuire", "text": "Tout dans la cuve, 1,5 l d'eau, 15 min sous pression.",
             "time": {"kind": "batch", "vessel": "cookeo_6l", "use": "fill",
                      "ingredients": ["lentil", "carrot"], "liquid_ml": 1500, "active_s": 120, "wait_s": 900}},
        ]}],
    })
}

/// Brocoli surgelé au référentiel, et le remplacement « brocoli → brocoli surgelé » (saisi par l'admin).
async fn frozen_broccoli(app: &TestApp) -> String {
    let mut admin = app.browser();
    admin.login(ADMIN).await;
    let created = admin
        .post(
            "/api/v1/ingredients",
            json!({"name": "Brocoli surgelé", "aisle": "frozen", "default_unit": "g", "default_state": "frozen"}),
        )
        .await;
    assert!(created.status.is_success(), "{}", created.text);
    let code = created.json["code"].as_str().unwrap().to_owned();
    let created = admin
        .post(
            "/api/v1/community/substitutions",
            json!({"ingredient": "broccoli", "substitute": code, "substitute_state": "frozen", "factor": 1}),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text);
    created.json["id"].as_str().unwrap().to_owned()
}

fn warnings_of(menu: &Value, kind: &str) -> Vec<Value> {
    menu["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == kind)
        .cloned()
        .collect()
}

fn kinds(warning: &Value) -> Vec<String> {
    warning["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap().to_owned())
        .collect()
}

/// Lundi 15 min, le dimanche (la veille) sans limite.
const MONDAY_15: [Option<i16>; 7] = [
    Some(15),
    Some(15),
    Some(15),
    Some(15),
    Some(15),
    Some(15),
    None,
];

#[sqlx::test]
async fn pret_a_cuire_propose(db: PgPool) {
    let app = admin_app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    let substitution = frozen_broccoli(&app).await;
    put_recipe(&mut alice, home, "plaque", plaque()).await;
    set_limits(&mut alice, home, json!(MONDAY_15)).await;
    let read = menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let warnings = warnings_of(&read, "too_long");
    assert_eq!(warnings.len(), 1, "{read}");
    assert_eq!(kinds(&warnings[0]), ["ready_made", "day_before"]);
    let fix = &warnings[0]["fixes"][0];
    assert_eq!(fix["slot"], read["slots"][0]["id"]);
    assert_eq!(fix["substitution"], substitution.as_str());
    assert!(
        fix["saved_min"].as_i64().unwrap() >= active(&read["slots"][0]) - 15,
        "{fix}"
    );
    let text = fix["text"].as_str().unwrap();
    assert!(text.starts_with("Brocoli surgelé : − "), "{text}");
}

#[sqlx::test]
async fn deja_coche_pas_propose(db: PgPool) {
    let app = admin_app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    frozen_broccoli(&app).await;
    put_recipe(&mut alice, home, "plaque", plaque()).await;
    set_limits(&mut alice, home, json!(MONDAY_15)).await;
    menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let list = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}/shopping"))
        .await
        .json;
    let broccoli = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["ingredient"] == "broccoli")
        .unwrap()
        .clone();
    let op = json!({"op_id": Uuid::now_v7(), "at": "2026-12-20T10:00:00Z", "week_start": WEEK,
                    "kind": "check", "key": broccoli["key"]});
    alice
        .post(
            &format!("/api/v1/households/{home}/shopping/ops"),
            json!({"ops": [op]}),
        )
        .await;
    let read = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}"))
        .await
        .json;
    let warnings = warnings_of(&read, "too_long");
    assert_eq!(
        kinds(&warnings[0]),
        ["day_before"],
        "on ne jette pas ce qui est acheté"
    );
}

#[sqlx::test]
async fn veille_propose(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "plaque", plaque()).await;
    set_limits(&mut alice, home, json!(MONDAY_15)).await;
    let read = menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let warnings = warnings_of(&read, "too_long");
    assert_eq!(kinds(&warnings[0]), ["day_before"]);
    let saved = warnings[0]["fixes"][0]["saved_min"].as_i64().unwrap();
    assert_eq!(
        saved,
        read["slots"][0]["timing"]["prep_min"].as_i64().unwrap()
    );

    // La veille n'a pas la place : rien à proposer.
    set_limits(&mut alice, home, json!([15, 15, 15, 15, 15, 15, 15])).await;
    let read = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}"))
        .await
        .json;
    let warnings = warnings_of(&read, "too_long");
    assert!(kinds(&warnings[0]).is_empty(), "{warnings:?}");
}

#[sqlx::test]
async fn autre_variante_proposee(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "plaque", plaque_et_vapeur()).await;
    set_limits(&mut alice, home, json!([15, 15, 15, 15, 15, 15, 15])).await;
    let read = menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let warnings = warnings_of(&read, "too_long");
    assert_eq!(kinds(&warnings[0]), ["other_variant"], "{warnings:?}");
    let fix = &warnings[0]["fixes"][0];
    assert_eq!(fix["variant"], "Vapeur");
    assert!(fix["active_min"].as_i64().unwrap() <= 15, "{fix}");
}

#[sqlx::test]
async fn cookeo_trop_plein_solutions_lot_f(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "lentilles", lentilles()).await;
    let read = menu(&mut alice, home, &[(WEEK, "lentilles")]).await;
    let warnings = warnings_of(&read, "capacity");
    assert_eq!(warnings.len(), 1, "{read}");
    let message = warnings[0]["message"].as_str().unwrap();
    assert!(message.contains("Cookeo trop plein"), "{message}");
    let kinds = kinds(&warnings[0]);
    assert_eq!(kinds[0], "side_cooking", "{kinds:?}");
    assert!(kinds.contains(&"two_batches".to_owned()), "{kinds:?}");
    let two = warnings[0]["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "two_batches")
        .unwrap()
        .clone();
    assert!(two["added_min"].as_i64().unwrap() > 0, "{two}");
}

#[sqlx::test]
async fn rien_ne_suffit_pas_de_solution(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "plaque", plaque()).await;
    set_limits(&mut alice, home, json!([5, 5, 5, 5, 5, 5, 5])).await;
    let read = menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let warnings = warnings_of(&read, "too_long");
    assert_eq!(warnings.len(), 1);
    assert!(kinds(&warnings[0]).is_empty(), "{warnings:?}");
}

async fn apply_fix(alice: &mut Browser, home: Uuid, fix: &Value, undo: bool) -> common::Response {
    let slot = fix["slot"].as_str().unwrap();
    alice
        .post(
            &format!("/api/v1/households/{home}/menus/{WEEK}/slots/{slot}/fix"),
            json!({"fix": fix, "undo": undo}),
        )
        .await
}

#[sqlx::test]
async fn appliquer_pret_a_cuire_change_la_liste(db: PgPool) {
    let app = admin_app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    let substitution = frozen_broccoli(&app).await;
    put_recipe(&mut alice, home, "plaque", plaque()).await;
    set_limits(&mut alice, home, json!(MONDAY_15)).await;
    let read = menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let fix = warnings_of(&read, "too_long")[0]["fixes"][0].clone();
    let response = apply_fix(&mut alice, home, &fix, false).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    assert!(
        warnings_of(&response.json, "too_long").is_empty(),
        "{}",
        response.text
    );
    assert_eq!(response.json["slots"][0]["note"], fix["text"]);

    let list = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}/shopping"))
        .await
        .json;
    let item = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["replaces"]["ingredient"] == "broccoli")
        .unwrap_or_else(|| panic!("{list}"))
        .clone();
    assert_eq!(item["substitution"], substitution.as_str());
}

#[sqlx::test]
async fn appliquer_veille_deplace_la_decoupe(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "plaque", plaque()).await;
    set_limits(&mut alice, home, json!(MONDAY_15)).await;
    let read = menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let prep = read["slots"][0]["timing"]["prep_min"].clone();
    let fix = warnings_of(&read, "too_long")[0]["fixes"][0].clone();
    let response = apply_fix(&mut alice, home, &fix, false).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let slot = &response.json["slots"][0];
    assert_eq!(slot["prep_ahead"], true);
    assert_eq!(slot["timing"]["eve_active_min"], prep);
    assert!(warnings_of(&response.json, "too_long").is_empty());
}

#[sqlx::test]
async fn solution_annulee(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "plaque", plaque()).await;
    set_limits(&mut alice, home, json!(MONDAY_15)).await;
    let read = menu(&mut alice, home, &[(WEEK, "plaque")]).await;
    let fix = warnings_of(&read, "too_long")[0]["fixes"][0].clone();
    apply_fix(&mut alice, home, &fix, false).await;
    let response = apply_fix(&mut alice, home, &fix, true).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let slot = &response.json["slots"][0];
    assert_eq!(slot["prep_ahead"], false);
    assert_eq!(slot["note"], Value::Null);
    assert_eq!(warnings_of(&response.json, "too_long").len(), 1);
}

#[sqlx::test]
async fn note_ecrite(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 8).await;
    put_recipe(&mut alice, home, "lentilles", lentilles()).await;
    let read = menu(&mut alice, home, &[(WEEK, "lentilles")]).await;
    let fixes = warnings_of(&read, "capacity")[0]["fixes"].clone();
    let two = fixes
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "two_batches")
        .unwrap()
        .clone();
    let response = apply_fix(&mut alice, home, &two, false).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    assert_eq!(response.json["slots"][0]["note"], two["text"]);
    // Un autre membre du foyer en lecture seule ne l'applique pas : il faut le droit d'écrire le menu.
    let fake = json!({"kind": "two_batches", "slot": Uuid::now_v7(), "text": "x"});
    let response = apply_fix(&mut alice, home, &fake, false).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

// Temps réel (PR D) : la cuisson partagée mesure chaque phase, le foyer prend son rythme de découpe, la recette dit
// l'écart quand il dépasse 25 %, et l'admin voit les écarts du barème pour le corriger.

/// Trois phases fixes : 10 min, 10 min, puis servir (0) ; 23 min avec le service.
fn trois_temps() -> Value {
    json!({
        "title": "Trois temps",
        "ingredients": [{"ingredient": "rice", "qty": 50, "unit": "g", "role": "starch"}],
        "variants": [{"label": "Casserole", "active_min": 20, "total_min": 20, "phases": [
            {"title": "Préparer", "text": "Tout prêt.", "time": {"kind": "fixed", "active_s": 600}},
            {"title": "Cuire", "text": "À feu doux.", "time": {"kind": "fixed", "active_s": 600}},
            {"title": "Servir", "text": "À table.", "time": {"kind": "fixed", "active_s": 0}},
        ]}],
    })
}

/// Comment la cuisson finit : sans le dire, terminée, ou la dernière place demandée encore (« suivant »).
#[derive(Clone, Copy, PartialEq)]
enum End {
    No,
    Delete,
    Again,
}

/// Une cuisson passée de `recipe` : chaque position, et il y a combien de minutes on y est arrivé ; la dernière
/// position est prise maintenant, sauf si la fin est dite (maintenant).
async fn cook(
    alice: &mut Browser,
    db: &PgPool,
    home: Uuid,
    recipe: &str,
    positions: &[(i64, Option<i64>, i64)],
    end: End,
) {
    let url = format!("/api/v1/households/{home}/cooking");
    let (last, before) = positions.split_last().unwrap();
    let start = before.first().map_or(0, |p| p.2);
    for (phase, step, minutes) in before {
        let body = json!({"recipe": recipe, "mode": "guided", "phase": phase, "step": step});
        let response = alice.put(&url, body).await;
        assert_eq!(response.status, StatusCode::OK, "{}", response.text);
        sqlx::query(
            "UPDATE cooking_marks SET at = now() - make_interval(mins => $1)
             WHERE at = (SELECT max(at) FROM cooking_marks)",
        )
        .bind(*minutes as i32)
        .execute(db)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE cooking_sessions SET started_at = now() - make_interval(mins => $1)")
        .bind(start as i32 + 1)
        .execute(db)
        .await
        .unwrap();
    let body = json!({"recipe": recipe, "mode": "guided", "phase": last.0, "step": last.1});
    let response = alice.put(&url, body.clone()).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    if end != End::No {
        sqlx::query(
            "UPDATE cooking_marks SET at = at - make_interval(mins => $1)
             WHERE at = (SELECT max(at) FROM cooking_marks)",
        )
        .bind(last.2 as i32)
        .execute(db)
        .await
        .unwrap();
        if end == End::Delete {
            assert_eq!(alice.delete(&url).await.status, StatusCode::NO_CONTENT);
        } else {
            let response = alice.put(&url, body).await;
            assert_eq!(response.status, StatusCode::OK, "{}", response.text);
        }
    }
    // La cuisson suivante en est une autre.
    sqlx::query("DELETE FROM cooking_sessions")
        .execute(db)
        .await
        .unwrap();
}

async fn measured(alice: &mut Browser, home: Uuid, slug: &str) -> Value {
    let response = alice
        .get(&format!(
            "/api/v1/households/{home}/recipes/{slug}/measured"
        ))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    response.json
}

fn phase_seconds(cooking: &Value) -> Vec<Value> {
    cooking["phases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["measured_s"].clone())
        .collect()
}

#[sqlx::test]
async fn duree_par_phase(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "trois", trois_temps()).await;
    // Préparer 12 min, cuire 10, servir 5 : la fin est dite.
    cook(
        &mut alice,
        &db,
        home,
        "trois",
        &[(0, None, 27), (1, None, 15), (2, None, 5)],
        End::Delete,
    )
    .await;
    let read = measured(&mut alice, home, "trois").await;
    let cooking = &read["cookings"][0];
    assert_eq!(
        phase_seconds(cooking),
        vec![json!(720), json!(600), json!(300)],
        "{read}"
    );
    assert_eq!(cooking["phases"][0]["computed_s"], 600);
    assert_eq!(cooking["phases"][0]["title"], "Préparer");
    assert_eq!(cooking["computed_min"], 23);
    assert_eq!(cooking["measured_min"], 30, "23 min + 2 + 5");
}

#[sqlx::test]
async fn fin_dite_par_suivant(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "trois", trois_temps()).await;
    // Servir dure 5 min : « suivant » sur la dernière étape le dit, sans fermer la cuisson.
    let positions = [(0, None, 27), (1, None, 15), (2, None, 5)];
    cook(&mut alice, &db, home, "trois", &positions, End::Again).await;
    let read = measured(&mut alice, home, "trois").await;
    assert_eq!(
        phase_seconds(&read["cookings"][0]),
        vec![json!(720), json!(600), json!(300)],
        "{read}"
    );
}

#[sqlx::test]
async fn pause_ignoree(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "trois", trois_temps()).await;
    // Deux heures sur « Cuire » : une pause, qui compte pour ses 10 min ; servir sans fin dite compte pour 0.
    cook(
        &mut alice,
        &db,
        home,
        "trois",
        &[(0, None, 132), (1, None, 120), (2, None, 0)],
        End::No,
    )
    .await;
    let read = measured(&mut alice, home, "trois").await;
    let cooking = &read["cookings"][0];
    assert_eq!(
        phase_seconds(cooking),
        vec![json!(720), json!(600), json!(0)],
        "{read}"
    );
    assert_eq!(cooking["measured_min"], 25);
}

#[sqlx::test]
async fn cuisson_partielle_pas_mesuree(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "trois", trois_temps()).await;
    cook(
        &mut alice,
        &db,
        home,
        "trois",
        &[(0, None, 10), (1, None, 0)],
        End::Delete,
    )
    .await;
    let read = measured(&mut alice, home, "trois").await;
    assert_eq!(read["cookings"], json!([]), "{read}");
}

#[sqlx::test]
async fn ecart_affiche_au_dela_de_25(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "trois", trois_temps()).await;
    // Pile le calcul : pas d'écart à dire.
    cook(
        &mut alice,
        &db,
        home,
        "trois",
        &[(0, None, 20), (1, None, 10), (2, None, 0)],
        End::No,
    )
    .await;
    let read = measured(&mut alice, home, "trois").await;
    assert_eq!(read["summary"]["notable"], false, "{read}");
    assert_eq!(read["summary"]["count"], 1);
    // Deux cuissons de 20 min par phase : la médiane passe à 33 min pour 23.
    for _ in 0..2 {
        cook(
            &mut alice,
            &db,
            home,
            "trois",
            &[(0, None, 40), (1, None, 20), (2, None, 0)],
            End::No,
        )
        .await;
    }
    let read = measured(&mut alice, home, "trois").await;
    let summary = &read["summary"];
    assert_eq!(summary["notable"], true, "{read}");
    assert_eq!(summary["measured_min"], 43);
    assert_eq!(summary["computed_min"], 23);
    assert_eq!(read["cookings"].as_array().unwrap().len(), 3);
}

async fn pace(db: &PgPool, home: Uuid) -> f32 {
    sqlx::query_scalar("SELECT prep_pace FROM households WHERE id = $1")
        .bind(home)
        .fetch_one(db)
        .await
        .unwrap()
}

/// Une cuisson du wok au pas à pas : `cut` minutes sur chaque geste de découpe, 5 min au wok, puis le riz.
async fn cook_wok(alice: &mut Browser, db: &PgPool, home: Uuid, cut: i64) {
    let positions = [
        (0, Some(0), 2 * cut + 5),
        (0, Some(1), cut + 5),
        (1, None, 5),
        (2, None, 0),
    ];
    cook(alice, db, home, "wok", &positions, End::No).await;
}

#[sqlx::test]
async fn rythme_apres_trois_cuissons(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    for cut in [2, 3] {
        cook_wok(&mut alice, &db, home, cut).await;
        assert_eq!(pace(&db, home).await, 1.0, "pas avant trois cuissons");
    }
    cook_wok(&mut alice, &db, home, 4).await;
    let ratios: Vec<f64> = sqlx::query_scalar(
        "SELECT prep_measured_s::float8 / prep_computed_s FROM cooking_measures ORDER BY prep_measured_s",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(ratios.len(), 3);
    let expected = ratios[1].clamp(0.6, 1.8) as f32;
    assert!(
        (pace(&db, home).await - expected).abs() < 1e-3,
        "{ratios:?}"
    );
    assert_ne!(pace(&db, home).await, 1.0, "{ratios:?}");
    let household = alice.get(&format!("/api/v1/households/{home}")).await.json;
    assert_eq!(household["measured_cookings"], 3, "{household}");
}

#[sqlx::test]
async fn rythme_borne(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    // Un quart d'heure par geste de découpe : bien plus lent que le barème, mais pas une pause.
    for _ in 0..3 {
        cook_wok(&mut alice, &db, home, 15).await;
    }
    assert_eq!(pace(&db, home).await, 1.8);
}

async fn admin(app: &TestApp) -> Browser {
    let mut admin = app.browser();
    admin.login(ADMIN).await;
    admin
}

#[sqlx::test]
async fn ecarts_par_coupe(db: PgPool) {
    let app = admin_app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 1).await;
    put_recipe(&mut alice, home, "wok", wok()).await;
    cook_wok(&mut alice, &db, home, 3).await;
    sqlx::query("UPDATE ingredients SET trim_s_per_kg = NULL, prep_s_per_piece = NULL, hardness = NULL WHERE code = 'carrot'")
        .execute(&db)
        .await
        .unwrap();
    let mut admin = admin(&app).await;
    let response = admin.get("/api/v1/community/timing").await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let review = response.json;
    // Le porc seul en lamelles : une coupe, un ingrédient, 3 min mesurées.
    let fine = review["cuts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["cut"] == "fine")
        .unwrap_or_else(|| panic!("{review}"));
    assert_eq!(fine["count"], 1);
    assert_eq!(fine["measured_s"], 180);
    let pork = review["ingredients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "pork")
        .unwrap_or_else(|| panic!("{review}"));
    assert_eq!(pork["measured_s"], 180);
    assert!(pork["computed_s"].as_i64().unwrap() > 0);
    // Carottes et oignon ensemble : ni une coupe ni un ingrédient seuls.
    assert!(
        review["cuts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["cut"] != "grate"),
        "{review}"
    );
    let missing: Vec<&Value> = review["missing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["code"])
        .collect();
    assert_eq!(missing, vec!["carrot"], "{review}");
}

#[sqlx::test]
async fn correction_admin(db: PgPool) {
    let app = admin_app(db.clone()).await;
    timing::seed_prep(&db).await.unwrap();
    let id: Uuid = sqlx::query_scalar("SELECT id FROM ingredients WHERE code = 'pork'")
        .fetch_one(&db)
        .await
        .unwrap();
    let mut admin = admin(&app).await;
    let url = format!("/api/v1/community/ingredients/{id}/prep");
    let body =
        json!({"trim_s_per_kg": 90, "prep_s_per_piece": null, "hardness": 1.4, "swells": false});
    let response = admin.put(&url, body).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let row: (Option<f32>, Option<f32>) =
        sqlx::query_as("SELECT trim_s_per_kg, hardness FROM ingredients WHERE id = $1")
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(row, (Some(90.0), Some(1.4)));
    let bad = json!({"trim_s_per_kg": -1, "swells": false});
    assert_eq!(
        admin.put(&url, bad).await.status,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let unknown = format!("/api/v1/community/ingredients/{}/prep", Uuid::now_v7());
    assert_eq!(
        admin.put(&unknown, json!({"swells": false})).await.status,
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test]
async fn non_admin_refuse(db: PgPool) {
    let app = admin_app(db.clone()).await;
    let (mut alice, _) = family(&app, &db, 1).await;
    assert_eq!(
        alice.get("/api/v1/community/timing").await.status,
        StatusCode::FORBIDDEN
    );
    let id: Uuid = sqlx::query_scalar("SELECT id FROM ingredients WHERE code = 'pork'")
        .fetch_one(&db)
        .await
        .unwrap();
    let url = format!("/api/v1/community/ingredients/{id}/prep");
    assert_eq!(
        alice.put(&url, json!({"swells": false})).await.status,
        StatusCode::FORBIDDEN
    );
}
