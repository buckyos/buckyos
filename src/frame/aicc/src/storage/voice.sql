-- Personal voices (schema version 8). A row outlives its voice: a revoked
-- reference stays as a tombstone so it can never be issued or used again.
CREATE TABLE IF NOT EXISTS aicc_voice (
 voice_ref TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, user_id TEXT NOT NULL, name TEXT,
 exact_model TEXT NOT NULL, provider_instance_name TEXT NOT NULL, provider_model_id TEXT NOT NULL,
 model_driver_id TEXT NOT NULL, origin_model_id TEXT NOT NULL, device_origin TEXT NOT NULL,
 backend_voice TEXT NOT NULL UNIQUE, state TEXT NOT NULL,
 created_at_ms BIGINT NOT NULL, revoked_at_ms BIGINT);
CREATE INDEX IF NOT EXISTS idx_aicc_voice_owner ON aicc_voice(tenant_id, user_id, created_at_ms);
CREATE INDEX IF NOT EXISTS idx_aicc_voice_state ON aicc_voice(state, created_at_ms);
