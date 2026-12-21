-- Temps de préparation calculés pour les portions d'un créneau (design-temps.md, plan-temps.md).

-- Barème de découpe d'un ingrédient : parage en s/kg, découpe d'une pièce en s, dureté de la coupe ; ce qui gonfle
-- (riz, pâtes, lentilles) remplit moins une cuve. Nuls : inconnus (le calcul compte alors zéro et le signale).
ALTER TABLE ingredients
    ADD COLUMN trim_s_per_kg real CHECK (trim_s_per_kg >= 0),
    ADD COLUMN prep_s_per_piece real CHECK (prep_s_per_piece >= 0),
    ADD COLUMN hardness real CHECK (hardness > 0),
    ADD COLUMN swells boolean NOT NULL DEFAULT false;

-- Comment le temps d'un geste (ou d'une phase sans gestes) grandit avec les portions : `{"kind": "fixed" | "prep" |
-- "batch", …}`. Nul : pas de données ; une variante en a partout ou nulle part.
ALTER TABLE variant_phases ADD COLUMN time jsonb;
ALTER TABLE variant_steps ADD COLUMN time jsonb;

-- Temps actif maximal de chaque soir, du lundi au dimanche (nul : pas de limite ce jour-là ; la colonne nulle : pas
-- de réglage) ; rythme du foyer, appliqué à la découpe, calculé à partir de ses cuissons mesurées.
ALTER TABLE households
    ADD COLUMN active_max_min smallint[] CHECK (cardinality(active_max_min) = 7),
    ADD COLUMN prep_pace real NOT NULL DEFAULT 1 CHECK (prep_pace BETWEEN 0.6 AND 1.8);

-- Journal de la cuisson partagée : une ligne à chaque changement de phase ou de geste, gardée 90 jours. Sert à
-- mesurer le temps réel d'une recette.
CREATE TABLE cooking_marks (
    household_id  uuid NOT NULL REFERENCES households ON DELETE CASCADE,
    recipe_id     uuid NOT NULL REFERENCES recipes ON DELETE CASCADE,
    variant_label text NOT NULL,
    date          date,
    meal          text CHECK (meal IN ('lunch', 'dinner')),
    phase         smallint NOT NULL CHECK (phase >= 0),
    step          smallint CHECK (step >= 0),
    at            timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX cooking_marks_household_at ON cooking_marks (household_id, at);

-- Le bol du Thermomix TM6.
UPDATE equipment SET rules = rules || '{"max_fill_l": 2.2}' WHERE code = 'thermomix_tm6';
