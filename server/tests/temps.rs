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
