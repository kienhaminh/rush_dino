-- Model and effort routing is removed (docs/features/models.md): a bot's model and effort are set
-- when it is created or edited, so no run freezes a routing policy or applied pair any more.
DROP TABLE IF EXISTS run_model_selections;
