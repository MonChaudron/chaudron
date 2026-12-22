//! Recettes pour une portion (design-portions.md) : arrondi des ingrédients au nombre, textes rendus pour la cuisson.

mod common;

use axum::http::StatusCode;
use chaudron_server::{config::SignupPolicy, timing};
use common::{Browser, TestApp, config};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const WEEK: &str = "2026-12-21";
const ADMIN: &str = "admin@example.org";

async fn app(db: PgPool) -> TestApp {
    TestApp::with(db, |base| {
        let mut config = config(base, SignupPolicy::Open);
        config.admin_emails = vec![ADMIN.into()];
        config
    })
    .await
}

/// Le foyer d'Alice, `adults` adultes, avec le barème de découpe amorcé.
async fn family(app: &TestApp, db: &PgPool, adults: usize) -> (Browser, Uuid) {
    timing::seed_prep(db).await.unwrap();
    let mut alice = app.browser();
    alice.login("alice@example.org").await;
    let home = alice.household("Maison").await;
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

/// Un sauté pour une portion : 150 g de porc, 0,4 gousse d'ail arrondie à la pièce, un quart de poivron à la demie.
fn saute() -> Value {
    json!({
        "title": "Sauté de porc",
        "ingredients": [
            {"ingredient": "pork", "qty": 150, "unit": "g", "role": "protein"},
            {"ingredient": "garlic", "qty": 0.4, "unit": "piece", "role": "other", "round": "piece"},
            {"ingredient": "bell_pepper", "qty": 0.25, "unit": "piece", "role": "other", "round": "half"},
        ],
        "variants": [{
            "label": "Poêle",
            "equipment": ["hob"],
            "active_min": 15,
            "total_min": 20,
            "phases": [
                {"title": "Saisir", "text": "Le porc ({pork}) saisi ; gousses d'ail : {garlic:pièces}.",
                 "spoken_text": "Saisis {pork} de porc ; gousses d'ail : {garlic:pièces}."},
            ],
        }],
    })
}

async fn put_recipe(
    alice: &mut Browser,
    home: Uuid,
    slug: &str,
    recipe: Value,
) -> common::Response {
    alice
        .put(&format!("/api/v1/households/{home}/recipes/{slug}"), recipe)
        .await
}

async fn menu(alice: &mut Browser, home: Uuid, recipe: &str) {
    menu_with(
        alice,
        home,
        json!({"date": WEEK, "meal": "dinner", "recipe": recipe}),
    )
    .await;
}

async fn menu_with(alice: &mut Browser, home: Uuid, slot: Value) {
    let url = format!("/api/v1/households/{home}/menus/{WEEK}");
    let response = alice.put(&url, json!({"slots": [slot]})).await;
    assert!(response.status.is_success(), "{}", response.text);
}

/// La recette lue, avec ses textes rendus pour `query` (`?servings=10`, `?date=…&meal=dinner`, ou rien).
async fn read(alice: &mut Browser, home: Uuid, slug: &str, query: &str) -> Value {
    let response = alice
        .get(&format!("/api/v1/households/{home}/recipes/{slug}{query}"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    response.json
}

fn first_phase(recipe: &Value) -> &Value {
    &recipe["variants"][0]["phases"][0]
}

fn item<'a>(list: &'a Value, code: &str) -> &'a Value {
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["ingredient"] == code)
        .unwrap_or_else(|| panic!("{code} absent : {list}"))
}

async fn shopping(alice: &mut Browser, home: Uuid) -> Value {
    let response = alice
        .get(&format!("/api/v1/households/{home}/menus/{WEEK}/shopping"))
        .await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    response.json
}

async fn cook(alice: &mut Browser, home: Uuid, slug: &str) -> Value {
    let response = alice
        .put(
            &format!("/api/v1/households/{home}/cooking"),
            json!({"recipe": slug, "date": WEEK, "meal": "dinner", "mode": "fast", "phase": 0}),
        )
        .await;
    assert!(response.status.is_success(), "{}", response.text);
    response.json
}

fn line<'a>(cooking: &'a Value, code: &str) -> &'a Value {
    cooking["ingredients"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["ingredient"] == code)
        .unwrap_or_else(|| panic!("{code} absent : {cooking}"))
}

#[sqlx::test]
async fn ail_arrondi_dans_les_courses(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    let response = put_recipe(&mut alice, home, "saute", saute()).await;
    assert_eq!(response.status, StatusCode::CREATED, "{}", response.text);
    let read = alice
        .get(&format!("/api/v1/households/{home}/recipes/saute"))
        .await
        .json;
    assert_eq!(read["ingredients"][1]["round"], "piece", "{read}");
    menu(&mut alice, home, "saute").await;
    let list = shopping(&mut alice, home).await;
    // 0,4 × 2 = 0,8 gousse : une gousse. Le poivron s'achète entier (la liste arrondit les pièces au-dessus).
    assert_eq!(item(&list, "garlic")["qty"], json!(1.0));
    assert_eq!(item(&list, "bell_pepper")["qty"], json!(1.0));
    assert_eq!(item(&list, "pork")["qty"], json!(300.0));
    // En cuisine, un quart de poivron × 2 : un demi, pas 0,5 arrondi ailleurs.
    let cooking = cook(&mut alice, home, "saute").await;
    assert_eq!(
        line(&cooking, "bell_pepper")["qty"],
        json!(0.5),
        "{cooking}"
    );
    assert_eq!(line(&cooking, "garlic")["qty"], json!(1.0));
}

#[sqlx::test]
async fn meme_quantite_partout(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 10).await;
    put_recipe(&mut alice, home, "saute", saute()).await;
    menu(&mut alice, home, "saute").await;
    let list = shopping(&mut alice, home).await;
    // 0,4 × 10 = 4 gousses ; 0,25 × 10 = 2,5 poivrons, trois à acheter.
    assert_eq!(item(&list, "garlic")["qty"], json!(4.0));
    assert_eq!(item(&list, "bell_pepper")["qty"], json!(3.0));
    let cooking = cook(&mut alice, home, "saute").await;
    assert_eq!(line(&cooking, "garlic")["qty"], json!(4.0), "{cooking}");
    assert_eq!(line(&cooking, "bell_pepper")["qty"], json!(2.5));
}

#[sqlx::test]
async fn round_refuse_hors_pieces(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    let mut recipe = saute();
    recipe["ingredients"][0]["round"] = json!("piece");
    let response = put_recipe(&mut alice, home, "saute", recipe).await;
    assert_eq!(
        response.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        response.text
    );
    let mut recipe = saute();
    recipe["ingredients"][1]["per_batch"] = json!(true);
    let response = put_recipe(&mut alice, home, "saute", recipe).await;
    assert_eq!(
        response.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        response.text
    );
}

#[sqlx::test]
async fn recette_rendue_pour_n_portions(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    put_recipe(&mut alice, home, "saute", saute()).await;
    // Sans rien : les présents au dîner, deux adultes.
    let recipe = read(&mut alice, home, "saute", "").await;
    assert_eq!(recipe["rendered_servings"], 2, "{recipe}");
    let phase = first_phase(&recipe);
    assert_eq!(
        phase["rendered"]["text"],
        "Le porc (300 g) saisi ; gousses d'ail : 1."
    );
    assert_eq!(
        phase["rendered"]["spoken_text"],
        "Saisis trois cents grammes de porc ; gousses d'ail : un."
    );
    // Le texte reste le gabarit : c'est lui que l'éditeur renvoie.
    assert_eq!(
        phase["text"],
        "Le porc ({pork}) saisi ; gousses d'ail : {garlic:pièces}."
    );
    // Pour dix : 1,5 kg de porc, quatre gousses.
    let recipe = read(&mut alice, home, "saute", "?servings=10").await;
    assert_eq!(recipe["rendered_servings"], 10);
    assert_eq!(
        first_phase(&recipe)["rendered"]["text"],
        "Le porc (1,5 kg) saisi ; gousses d'ail : 4."
    );
}

#[sqlx::test]
async fn recette_rendue_pour_le_creneau(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    put_recipe(&mut alice, home, "saute", saute()).await;
    menu_with(
        &mut alice,
        home,
        json!({"date": WEEK, "meal": "dinner", "recipe": "saute", "servings": 6}),
    )
    .await;
    let recipe = read(
        &mut alice,
        home,
        "saute",
        &format!("?date={WEEK}&meal=dinner"),
    )
    .await;
    assert_eq!(recipe["rendered_servings"], 6, "{recipe}");
    // 0,4 × 6 = 2,4 gousses : trois.
    assert_eq!(
        first_phase(&recipe)["rendered"]["text"],
        "Le porc (900 g) saisi ; gousses d'ail : 3."
    );
}

#[sqlx::test]
async fn cuisson_lit_le_rendu(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    put_recipe(&mut alice, home, "saute", saute()).await;
    menu_with(
        &mut alice,
        home,
        json!({"date": WEEK, "meal": "dinner", "recipe": "saute", "servings": 6}),
    )
    .await;
    let cooking = cook(&mut alice, home, "saute").await;
    assert_eq!(
        cooking["current"]["text"], "Le porc (900 g) saisi ; gousses d'ail : 3.",
        "{cooking}"
    );
    // Alexa lit les nombres en mots.
    assert_eq!(
        cooking["current"]["spoken_text"],
        "Saisis neuf cents grammes de porc ; gousses d'ail : trois."
    );
}

#[sqlx::test]
async fn modifier_garde_les_gabarits(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    put_recipe(&mut alice, home, "saute", saute()).await;
    // L'éditeur renvoie la recette lue, rendu compris : le texte enregistré reste le gabarit.
    let mut recipe = read(&mut alice, home, "saute", "").await;
    recipe["title"] = json!("Sauté de porc minute");
    let response = put_recipe(&mut alice, home, "saute", recipe).await;
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    let recipe = read(&mut alice, home, "saute", "?servings=10").await;
    assert_eq!(
        first_phase(&recipe)["text"],
        "Le porc ({pork}) saisi ; gousses d'ail : {garlic:pièces}."
    );
    assert_eq!(
        first_phase(&recipe)["rendered"]["text"],
        "Le porc (1,5 kg) saisi ; gousses d'ail : 4."
    );
}

#[sqlx::test]
async fn copie_garde_les_gabarits(db: PgPool) {
    let app = app(db.clone()).await;
    // Bob propose son sauté à la communauté, l'admin l'accepte, Alice le copie.
    let mut bob = app.browser();
    bob.login("bob@example.org").await;
    let bob_home = bob.household("Chez Bob").await;
    put_recipe(&mut bob, bob_home, "saute", saute()).await;
    let submitted = bob
        .post(
            &format!("/api/v1/households/{bob_home}/recipes/saute/submit"),
            json!({"message": "Pour une portion."}),
        )
        .await;
    assert_eq!(submitted.status, StatusCode::CREATED, "{}", submitted.text);
    let mut admin = app.browser();
    admin.login(ADMIN).await;
    let accepted = admin
        .post(
            &format!(
                "/api/v1/community/submissions/{}/accept",
                submitted.json["id"].as_str().unwrap()
            ),
            json!({}),
        )
        .await;
    assert!(accepted.status.is_success(), "{}", accepted.text);
    let (mut alice, home) = family(&app, &db, 2).await;
    let copy = alice
        .post(
            &format!("/api/v1/households/{home}/recipes/saute/copy"),
            json!({}),
        )
        .await;
    assert_eq!(copy.status, StatusCode::CREATED, "{}", copy.text);
    let slug = copy.json["slug"].as_str().unwrap().to_owned();
    let recipe = read(&mut alice, home, &slug, "").await;
    assert_eq!(
        first_phase(&recipe)["text"],
        "Le porc ({pork}) saisi ; gousses d'ail : {garlic:pièces}."
    );
    assert_eq!(
        first_phase(&recipe)["rendered"]["text"],
        "Le porc (300 g) saisi ; gousses d'ail : 1."
    );
}

#[sqlx::test]
async fn gabarit_suit_le_remplacement(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    let mut admin = app.browser();
    admin.login(ADMIN).await;
    let created = admin
        .post(
            "/api/v1/ingredients",
            json!({"name": "Lieu noir", "aisle": "fish", "default_unit": "g", "default_state": "fresh"}),
        )
        .await;
    assert!(created.status.is_success(), "{}", created.text);
    let substitution = admin
        .post(
            "/api/v1/community/substitutions",
            json!({"ingredient": "cod", "substitute": "lieu_noir", "factor": 1.1}),
        )
        .await;
    assert_eq!(
        substitution.status,
        StatusCode::CREATED,
        "{}",
        substitution.text
    );
    let recipe = json!({
        "title": "Cabillaud vapeur",
        "ingredients": [{"ingredient": "cod", "qty": 150, "unit": "g", "role": "protein"}],
        "variants": [{"label": "Vapeur", "active_min": 10, "total_min": 25,
                      "phases": [{"title": "Cuire", "text": "Le {cod:nom} ({cod}) à la vapeur, 12 min."}]}],
    });
    put_recipe(&mut alice, home, "cabillaud", recipe).await;
    menu(&mut alice, home, "cabillaud").await;
    let list = shopping(&mut alice, home).await;
    let ops = format!("/api/v1/households/{home}/shopping/ops");
    let choose = json!({"op_id": Uuid::now_v7(), "at": "2026-12-20T10:00:00Z", "week_start": WEEK,
                        "kind": "substitute", "key": item(&list, "cod")["key"],
                        "substitution_id": substitution.json["id"]});
    let applied = alice.post(&ops, json!({"ops": [choose]})).await;
    assert_eq!(applied.json["applied"], 1, "{}", applied.text);
    // 150 g × 2 × 1,1 : 330 g de lieu noir, au créneau comme en cuisine.
    let expected = "Le lieu noir (330 g) à la vapeur, 12 min.";
    let recipe = read(
        &mut alice,
        home,
        "cabillaud",
        &format!("?date={WEEK}&meal=dinner"),
    )
    .await;
    assert_eq!(
        first_phase(&recipe)["rendered"]["text"],
        expected,
        "{recipe}"
    );
    let cooking = cook(&mut alice, home, "cabillaud").await;
    assert_eq!(cooking["current"]["text"], expected);
    // Hors créneau, pas de remplacement : le cabillaud.
    let recipe = read(&mut alice, home, "cabillaud", "").await;
    assert_eq!(
        first_phase(&recipe)["rendered"]["text"],
        "Le cabillaud (300 g) à la vapeur, 12 min."
    );
}

#[sqlx::test]
async fn gabarit_code_inconnu_refuse(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    for text in [
        "Les carottes ({carrot}).",
        "Le porc en {pork:pièces} morceaux.",
        "Le porc ({pork).",
        "Le porc ({pork:poids}).",
    ] {
        let mut recipe = saute();
        recipe["variants"][0]["phases"][0]["text"] = json!(text);
        let response = put_recipe(&mut alice, home, "saute", recipe).await;
        assert_eq!(
            response.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{text} : {}",
            response.text
        );
        // Le message dit quel écran.
        assert!(response.text.contains("Saisir"), "{}", response.text);
    }
    // Aussi dans le texte lu par Alexa, et dans un geste.
    let mut recipe = saute();
    recipe["variants"][0]["phases"][0]["spoken_text"] = json!("{carrot}");
    let response = put_recipe(&mut alice, home, "saute", recipe).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut recipe = saute();
    recipe["variants"][0]["phases"][0]["steps"] = json!([{"text": "Émincer {carrot}."}]);
    let response = put_recipe(&mut alice, home, "saute", recipe).await;
    assert_eq!(response.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[sqlx::test]
async fn badge_textes_a_reprendre(db: PgPool) {
    let app = app(db.clone()).await;
    let (mut alice, home) = family(&app, &db, 2).await;
    let mut recipe = saute();
    recipe["variants"][0]["phases"] = json!([
        {"title": "Saisir", "text": "300 g de porc saisis, 5 min.",
         "steps": [{"text": "Émincer 1,2 kg de porc."}, {"text": "Saisir {pork}, 5 min à 240 °C."}]},
        {"title": "Servir", "text": "Servir chaud."},
    ]);
    put_recipe(&mut alice, home, "saute", recipe).await;
    let recipe = read(&mut alice, home, "saute", "").await;
    // Deux écrans écrivent une quantité en dur ; les durées et températures ne comptent pas.
    assert_eq!(recipe["unrendered"], 2, "{recipe}");
    let recipe = read(&mut alice, home, "saute", "?servings=4").await;
    assert_eq!(
        recipe["variants"][0]["phases"][0]["steps"][1]["rendered"]["text"],
        "Saisir 600 g, 5 min à 240 °C."
    );
}
