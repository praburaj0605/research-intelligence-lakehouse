-- US-10.6 (TD-038): a tenant picks one of the deployment's named AI
-- providers (keys stay deployment secrets). NULL is the deployment default.
-- Each run keeps the provider it was asked with.
ALTER TABLE tenant_ai_policy ADD COLUMN provider text CHECK (provider ~ '^[a-z0-9][a-z0-9-]{0,39}$');
ALTER TABLE ai_runs ADD COLUMN provider text;
