-- Recettes pour une portion (design-portions.md).

-- Arrondi de cuisine d'une ligne comptée en pièces : à la pièce ou au demi, au-dessus ; nul = quantité exacte.
ALTER TABLE recipe_ingredients ADD COLUMN round text CHECK (round IN ('piece', 'half'));

-- Fournée et tour en cours d'une cuisson (servis à partir de la PR F) ; 0 pour une session d'avant.
ALTER TABLE cooking_sessions
    ADD COLUMN batch smallint NOT NULL DEFAULT 0 CHECK (batch >= 0),
    ADD COLUMN round smallint NOT NULL DEFAULT 0 CHECK (round >= 0);

-- Idem dans le journal de mesure ; nuls pour les marques d'avant.
ALTER TABLE cooking_marks
    ADD COLUMN batch smallint CHECK (batch >= 0),
    ADD COLUMN round smallint CHECK (round >= 0);
