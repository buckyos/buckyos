-- Personal voices (schema version 9). A row outlives its voice: a revoked
-- reference stays as a tombstone so it can never be issued or used again.
-- `custody`: `device` (the voice lives on the device, `backend_voice` names
-- it there) or `aicc` (AICC keeps the recording in aicc_voice_sample and
-- sends it with each request).
CREATE TABLE IF NOT EXISTS aicc_voice (
 voice_ref TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, user_id TEXT NOT NULL, name TEXT,
 exact_model TEXT NOT NULL, provider_instance_name TEXT NOT NULL, provider_model_id TEXT NOT NULL,
 model_driver_id TEXT NOT NULL, origin_model_id TEXT NOT NULL, device_origin TEXT NOT NULL,
 backend_voice TEXT NOT NULL UNIQUE, state TEXT NOT NULL,
 created_at_ms BIGINT NOT NULL, revoked_at_ms BIGINT, custody TEXT NOT NULL DEFAULT 'device');
CREATE INDEX IF NOT EXISTS idx_aicc_voice_owner ON aicc_voice(tenant_id, user_id, created_at_ms);
CREATE INDEX IF NOT EXISTS idx_aicc_voice_state ON aicc_voice(state, created_at_ms);
-- The recording and transcript of a voice AICC keeps, until the voice is deleted.
CREATE TABLE IF NOT EXISTS aicc_voice_sample (
 voice_ref TEXT PRIMARY KEY, mime TEXT NOT NULL, audio_b64 TEXT NOT NULL,
 reference_text TEXT NOT NULL, created_at_ms BIGINT NOT NULL)
