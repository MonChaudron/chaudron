-- Temps réel des cuissons (design-temps.md, « Le temps réel ») : une ligne par cuisson partagée menée jusqu'au
-- dernier écran, refaite si on y revient ou quand la fin est dite (la même place demandée encore, ou la cuisson
-- terminée). Les temps sont en secondes.
CREATE TABLE cooking_measures (
    household_id     uuid NOT NULL REFERENCES households ON DELETE CASCADE,
    started_at       timestamptz NOT NULL,
    recipe_id        uuid NOT NULL REFERENCES recipes ON DELETE CASCADE,
    variant_label    text NOT NULL,
    date             date,
    meal             text CHECK (meal IN ('lunch', 'dinner')),
    servings         integer NOT NULL,
    ended_at         timestamptz NOT NULL DEFAULT now(),
    -- La fin a été dite : le dernier écran est mesuré, une autre fin n'y change plus rien.
    ended            boolean NOT NULL DEFAULT false,
    -- Toute la cuisson, service compris : le calculé (au rythme du foyer) et le réel.
    computed_s       integer NOT NULL,
    measured_s       integer NOT NULL,
    -- Écrans de découpe passés sans pause : le réel et le calculé au barème seul (nuls : pas de découpe mesurée).
    prep_measured_s  integer,
    prep_computed_s  integer,
    -- `[{title, computed_s, measured_s}]` dans l'ordre des phases.
    phases           jsonb NOT NULL,
    -- Écrans de découpe : `[{cuts: [{ingredient, cut}], measured_s, computed_s}]`, pour caler le barème.
    parts            jsonb NOT NULL DEFAULT '[]',
    PRIMARY KEY (household_id, started_at)
);
CREATE INDEX cooking_measures_recipe ON cooking_measures (household_id, recipe_id, ended_at);
