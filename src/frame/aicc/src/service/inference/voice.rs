//! Personal voices (notepads/aicc-audio-tts-personal-voice-todo.md).
//!
//! `audio.voice.create` reads the owner's recording with the owner's rights.
//! Who keeps the voice follows the protocol client the chosen model speaks
//! through (local-model-phase2-todo §4.4):
//!
//! - `legacy-openai-audio` (vLLM-Omni): the recording and its transcript are
//!   uploaded to the local device, which extracts and keeps the voice; AICC
//!   keeps only the binding.
//! - `llama-server-tts` (the Zone's own local models): the device keeps no
//!   voices, so AICC keeps the recording (WAV or MP3, at most 30 seconds) and
//!   the transcript until the voice is deleted, and puts them into every
//!   request.
//!
//! The binding is the same for both: owner, model, model version and device.
//! A `voice.voice_ref` in
//! `audio.tts` then pins the route to that model on that device: logical
//! paths, fallbacks and an explicit `exact_model` all go through the same
//! check before any narration leaves AICC, and the binding is read again
//! right before the device is called.

use super::*;
use crate::protocol::{
    decode_voice_create, decode_voice_delete, encode_voice_create, encode_voice_delete,
    CodecContext, CodecLimits, HttpRequest, HttpResponse, HttpTransport, ProtocolError,
    VoiceUpload, LEGACY_OPENAI_AUDIO_ADAPTER_ID, LLAMA_SERVER_TTS_ADAPTER_ID, SPEAKER_REF_B64,
    SPEAKER_REF_TEXT,
};
use crate::runtime::{RuntimeProvider, RuntimeSnapshot};
use crate::storage::{VoiceCustody, VoiceRecord, VoiceSample, VoiceState};
use base64::Engine as _;
use buckyos_api::{
    ApiType, AudioVoiceCreateRequest, AudioVoiceDeleteResponse, AudioVoiceInfo,
    AudioVoiceListResponse, ModelRequirement, ProviderInstanceType, VOICE_REF_PREFIX,
};
use rand::RngCore;

/// Largest recording a voice is registered from (the vLLM-Omni upload limit).
const VOICE_SAMPLE_MAX_BYTES: usize = 10 * 1024 * 1024;
/// Longest recording AICC keeps for a voice (it goes with every request).
const KEPT_SAMPLE_MAX_SECONDS: f64 = 30.0;
/// A registration still pending after this long was interrupted.
const VOICE_PENDING_TIMEOUT_MS: i64 = 30 * 60 * 1000;
/// Prefix of the names AICC stores voices under on a device.
const BACKEND_VOICE_PREFIX: &str = "aicc_";

fn random_hex() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// One answer for "no such voice", "not yours" and "deleted": a reference
/// tells nobody but its owner that it exists.
/// `details.reason` of a refused `voice_ref`.
pub(crate) const VOICE_REF_UNAVAILABLE_REASON: &str = "voice_ref_unavailable";

fn voice_unavailable() -> RPCErrors {
    let mut error = AiccError::new(
        AiccErrorCode::ResourceNotPermitted,
        "voice_ref does not exist or you do not have access to it",
    );
    error.details = Some(json!({"reason": VOICE_REF_UNAVAILABLE_REASON}));
    error.to_krpc_error()
}

fn voice_device_unavailable(record: &VoiceRecord, cause: &str) -> RPCErrors {
    let mut error = AiccError::new(
        AiccErrorCode::NoProviderAvailable,
        format!(
            "the voice was registered on {}, which cannot serve it now: {cause}; \
             no other model or Provider is used for a personal voice",
            record.exact_model
        ),
    );
    error.details = Some(json!({
        "reason": "voice_device_unavailable",
        "exact_model": record.exact_model,
        "provider_instance_name": record.provider_instance_name,
        "cause": cause,
    }));
    error.to_krpc_error()
}

fn voice_target_refused(exact_model: &str, cause: &str) -> RPCErrors {
    let mut error = AiccError::new(
        AiccErrorCode::UnsupportedOperation,
        format!("{exact_model} cannot register a personal voice: {cause}"),
    );
    error.details = Some(json!({
        "reason": "voice_target_unsupported",
        "exact_model": exact_model,
        "cause": cause,
    }));
    error.to_krpc_error()
}

fn storage_failed(error: crate::error::StorageError) -> RPCErrors {
    log::error!("AICC voice storage failed: {error}");
    inference_error(AiccErrorCode::InternalError, "voice storage failed")
}

/// `scheme://host:port` of a base URL: the device a voice lives on.
fn device_origin(base_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(base_url).ok()?;
    Some(format!(
        "{}://{}:{}",
        url.scheme(),
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

/// The `voice_ref` a TTS route requirement names.
pub(super) fn requested_voice_ref(requirements: &ModelRequirement) -> Option<String> {
    requirements
        .canonical_fields
        .get("/voice")
        .and_then(|requirement| requirement.value.get("voice_ref"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// A local voice-cloning model as the snapshot has it now.
struct VoiceTarget<'a> {
    provider: &'a RuntimeProvider,
    model: &'a crate::model::RegisteredModel,
    origin: String,
    custody: VoiceCustody,
}

/// Why `exact_model` cannot hold a personal voice, or where it lives.
fn voice_target<'a>(
    snapshot: &'a RuntimeSnapshot,
    exact_model: &str,
) -> Result<VoiceTarget<'a>, &'static str> {
    let model = snapshot
        .models
        .exact_model(exact_model)
        .ok_or("the model is not connected")?;
    if !model.api_types.contains(&ApiType::AudioTextToSpeech)
        || !model
            .canonical_fields
            .get("/voice")
            .is_some_and(|mapping| mapping.converter.speaks_personal_voices())
    {
        return Err("the model does not speak with registered voices");
    }
    let name = &model.identity.provider_instance_name;
    let settings = snapshot
        .settings
        .providers
        .iter()
        .find(|provider| &provider.provider_instance_name == name)
        .ok_or("the Provider instance was removed")?;
    if settings.provider_type != ProviderInstanceType::LocalInference {
        return Err("the Provider instance is not a local inference device");
    }
    if !settings.enabled {
        return Err("the Provider instance is disabled");
    }
    if settings.marked_faulty {
        return Err("an administrator marked the Provider instance faulty");
    }
    let provider = snapshot
        .providers
        .get(name)
        .ok_or("the Provider instance is not running")?;
    // The client the model speaks through decides who keeps the voice.
    let client = model
        .operations
        .get(&crate::protocol::api_type_name(ApiType::AudioTextToSpeech))
        .and_then(|binding| binding.split_once('/'))
        .map(|(client, _)| client)
        .ok_or("the model has no speech operation")?;
    let custody = match client {
        LEGACY_OPENAI_AUDIO_ADAPTER_ID => VoiceCustody::Device,
        LLAMA_SERVER_TTS_ADAPTER_ID => VoiceCustody::Aicc,
        _ => return Err("the model's protocol client takes no personal voices"),
    };
    if !provider.profile.protocol_clients().contains(client) {
        return Err("the Provider does not take voice uploads");
    }
    let origin = device_origin(&provider.config.base_url).ok_or("the Provider URL is invalid")?;
    Ok(VoiceTarget {
        provider,
        model,
        origin,
        custody,
    })
}

/// A recording AICC keeps: WAV or MP3 (what the engine decodes and AICC can
/// measure), at most 30 seconds.
fn kept_sample(audio: &[u8], reference_text: &str) -> Result<VoiceSample, RPCErrors> {
    let refused = || {
        inference_error(
            AiccErrorCode::ResourceInvalid,
            "reference_audio must be a WAV or MP3 recording of at most 30 seconds",
        )
    };
    let facts = crate::media::probe(audio).map_err(|_| refused())?;
    if !matches!(
        facts.container,
        crate::media::MediaContainer::Wav | crate::media::MediaContainer::Mp3
    ) {
        return Err(refused());
    }
    match facts.duration_seconds {
        Some(seconds) if seconds > 0.0 && seconds <= KEPT_SAMPLE_MAX_SECONDS => {}
        _ => return Err(refused()),
    }
    Ok(VoiceSample {
        mime: facts.container.mime().to_owned(),
        audio_b64: base64::engine::general_purpose::STANDARD.encode(audio),
        reference_text: reference_text.to_owned(),
    })
}

fn voice_info(record: &VoiceRecord) -> AudioVoiceInfo {
    AudioVoiceInfo {
        voice_ref: record.voice_ref.clone(),
        exact_model: record.exact_model.clone(),
        name: record.name.clone(),
        created_at_ms: u64::try_from(record.created_at_ms).unwrap_or_default(),
    }
}

impl RuntimeInferencePort {
    /// The voice a request names, if it is the caller's and usable.
    pub(super) async fn caller_voice(
        &self,
        caller: &AuthorizedCaller,
        voice_ref: &str,
    ) -> Result<VoiceRecord, RPCErrors> {
        // Callers from outside the Zone have no personal voices here.
        if caller.is_external() {
            return Err(voice_unavailable());
        }
        self.storage
            .voice(voice_ref)
            .await
            .map_err(storage_failed)?
            .filter(|record| {
                record.state == VoiceState::Active
                    && record.tenant_id == caller.tenant_id
                    && record.user_id == caller.user_id
            })
            .ok_or_else(voice_unavailable)
    }

    /// A TTS route that names a personal voice goes to the voice's model on
    /// the voice's device and nowhere else: the speaker is a hard
    /// requirement, the device a local one, and no fallback applies.
    pub(super) async fn pin_voice_route(
        &self,
        caller: &AuthorizedCaller,
        input: &mut InferenceRouteInput,
        snapshot: &RuntimeSnapshot,
    ) -> Result<Option<VoiceRecord>, RPCErrors> {
        let Some(voice_ref) = requested_voice_ref(&input.requirements) else {
            return Ok(None);
        };
        if input.api_type != ApiType::AudioTextToSpeech {
            return Err(inference_error(
                AiccErrorCode::InvalidRequest,
                "voice_ref only applies to audio.tts",
            ));
        }
        buckyos_api::validate_voice_ref(&voice_ref).map_err(|error| error.to_krpc_error())?;
        let record = self.caller_voice(caller, &voice_ref).await?;
        if input.model.contains('@') && input.model != record.exact_model {
            let mut error = AiccError::new(
                AiccErrorCode::InvalidRequest,
                format!(
                    "the voice speaks only through {}; request that model or a usecase path",
                    record.exact_model
                ),
            );
            error.details = Some(json!({
                "reason": "voice_ref_model_mismatch",
                "exact_model": record.exact_model,
            }));
            return Err(error.to_krpc_error());
        }
        check_voice_device(snapshot, &record)?;
        check_voice_options(snapshot, &record, &input.requirements)?;
        input.model = record.exact_model.clone();
        let mut policy = input.policy.take().unwrap_or_default();
        policy.local_only = true;
        policy.no_fallback = true;
        input.policy = Some(policy);
        Ok(Some(record))
    }

    /// Reads the binding again right before the device is called: a voice
    /// deleted while the request was prepared is not used.
    pub(super) async fn recheck_voice(
        &self,
        caller: &AuthorizedCaller,
        pinned: &VoiceRecord,
    ) -> Result<(), RPCErrors> {
        let current = self.caller_voice(caller, &pinned.voice_ref).await?;
        if current.backend_voice != pinned.backend_voice
            || current.exact_model != pinned.exact_model
        {
            return Err(voice_unavailable());
        }
        Ok(())
    }

    async fn voice_context(&self, target: &VoiceTarget<'_>) -> Result<CodecContext, RPCErrors> {
        let credential = target
            .provider
            .resolve_client_credential(LEGACY_OPENAI_AUDIO_ADAPTER_ID)
            .await
            .map_err(|error| {
                inference_error(AiccErrorCode::NoProviderAvailable, error.to_string())
            })?;
        Ok(CodecContext {
            base_url: target.provider.config.base_url.clone(),
            state_coordinate: buckyos_api::ProviderStateCoordinate {
                provider_profile_id: target.provider.profile.provider_profile_id.clone(),
                adapter_type: LEGACY_OPENAI_AUDIO_ADAPTER_ID.to_owned(),
                origin_provider: target.model.identity.model_driver_id.clone(),
                origin_model: target.model.identity.origin_model_id.clone(),
            },
            state_namespace: None,
            credential: Some(credential),
            resources: BTreeMap::new(),
            limits: CodecLimits {
                request_timeout: target.provider.config.request_timeout,
                max_request_bytes: VOICE_SAMPLE_MAX_BYTES + 64 * 1024,
                max_response_bytes: 1024 * 1024,
            },
        })
    }

    async fn send_voice_request(
        context: &CodecContext,
        request: HttpRequest,
    ) -> Result<HttpResponse, ProtocolError> {
        HttpTransport::new(HttpTransportConfig {
            request_timeout: context.limits.request_timeout,
            max_request_bytes: context.limits.max_request_bytes,
            max_response_bytes: context.limits.max_response_bytes,
            max_json_bytes: context.limits.max_response_bytes,
            ..HttpTransportConfig::default()
        })?
        .send(request)
        .await
    }

    /// Removes a voice from its device. `Ok(true)` once the device no longer
    /// has it.
    async fn clear_device_voice(&self, record: &VoiceRecord) -> Result<bool, String> {
        let snapshot = self.runtime.capture().await;
        let Some(provider) = snapshot.providers.get(&record.provider_instance_name) else {
            return Err("the Provider instance is gone".into());
        };
        if device_origin(&provider.config.base_url).as_deref()
            != Some(record.device_origin.as_str())
        {
            return Err("the Provider instance points at another device".into());
        }
        let credential = provider
            .resolve_client_credential(LEGACY_OPENAI_AUDIO_ADAPTER_ID)
            .await
            .map_err(|error| error.to_string())?;
        let context = CodecContext {
            base_url: provider.config.base_url.clone(),
            state_coordinate: buckyos_api::ProviderStateCoordinate {
                provider_profile_id: provider.profile.provider_profile_id.clone(),
                adapter_type: LEGACY_OPENAI_AUDIO_ADAPTER_ID.to_owned(),
                origin_provider: record.model_driver_id.clone(),
                origin_model: record.origin_model_id.clone(),
            },
            state_namespace: None,
            credential: Some(credential),
            resources: BTreeMap::new(),
            limits: CodecLimits {
                request_timeout: Duration::from_secs(60),
                max_request_bytes: 64 * 1024,
                max_response_bytes: 64 * 1024,
            },
        };
        let request =
            encode_voice_delete(&context, &record.backend_voice).map_err(|error| error.message)?;
        let response = Self::send_voice_request(&context, request)
            .await
            .map_err(|error| error.message)?;
        decode_voice_delete(&response).map_err(|error| error.message)?;
        Ok(true)
    }

    /// Reads the recording with the caller's own rights.
    async fn read_voice_sample(
        &self,
        caller: &AuthorizedCaller,
        request_id: &str,
        exact_model: &str,
        resource: &ResourceRef,
    ) -> Result<(Bytes, String), RPCErrors> {
        let context = ResourceAccessContext::new(
            caller.tenant_id.clone(),
            caller.user_id.clone(),
            request_id.to_owned(),
        )
        .map_err(resource_rpc_error)?
        .with_app(caller.artifact_app())
        .with_bucket_owner(caller.bucket_owner());
        let authorizer = Arc::new(AuthenticatedResourceAuthorizer {
            tenant_id: caller.tenant_id.clone(),
            caller_id: caller.user_id.clone(),
            storage: self.storage.clone(),
            token: Some(caller.token.clone()),
        });
        let manager = ResourceManager::new(
            authorizer,
            self.resource_store.clone(),
            self.url_fetcher.clone(),
            ResourceLimits::default(),
        )
        .map_err(resource_rpc_error)?
        .with_input_form(ResourceInputForm::BytesOnly);
        let inspected = manager
            .inspect(&context, std::slice::from_ref(resource))
            .await
            .map_err(resource_rpc_error)?;
        let materialized = manager
            .materialize_after_provider_selected(&context, exact_model, inspected)
            .await
            .map_err(resource_rpc_error)?;
        let parts = materialized
            .into_iter()
            .next()
            .ok_or_else(|| {
                inference_error(AiccErrorCode::ResourceInvalid, "reference_audio is empty")
            })?
            .into_codec_parts()
            .map_err(resource_rpc_error)?;
        let mime = parts
            .mime
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if !mime.starts_with("audio/") {
            return Err(inference_error(
                AiccErrorCode::ResourceInvalid,
                "reference_audio must be an audio recording",
            ));
        }
        if parts.bytes.is_empty() || parts.bytes.len() > VOICE_SAMPLE_MAX_BYTES {
            return Err(inference_error(
                AiccErrorCode::ResourceInvalid,
                "reference_audio must be a recording of at most 10 MiB",
            ));
        }
        Ok((Bytes::from(parts.bytes), mime))
    }

    pub(super) async fn create_voice(
        &self,
        caller: &AuthorizedCaller,
        request: AudioVoiceCreateRequest,
    ) -> Result<AudioVoiceInfo, RPCErrors> {
        request.validate().map_err(|error| error.to_krpc_error())?;
        if caller.is_external() {
            return Err(inference_error(
                AiccErrorCode::ResourceNotPermitted,
                "personal voices are registered only from inside the Zone",
            ));
        }
        let snapshot = self.runtime.capture().await;
        let access = self.access(caller, snapshot.as_ref()).await?;
        if !access.allows_model(&request.exact_model) {
            return Err(not_permitted());
        }
        let target = voice_target(snapshot.as_ref(), &request.exact_model)
            .map_err(|cause| voice_target_refused(&request.exact_model, cause))?;
        let context = match target.custody {
            VoiceCustody::Device => Some(self.voice_context(&target).await?),
            VoiceCustody::Aicc => None,
        };
        let request_id = request.trace_id.clone().unwrap_or_else(next_inference_id);
        // Read with the caller's rights before anything is recorded or sent.
        let (audio, mime) = self
            .read_voice_sample(
                caller,
                &request_id,
                &request.exact_model,
                &request.reference_audio,
            )
            .await?;
        let identity = &target.model.identity;
        let record = VoiceRecord {
            voice_ref: format!("{VOICE_REF_PREFIX}{}", random_hex()),
            tenant_id: caller.tenant_id.clone(),
            user_id: caller.user_id.clone(),
            name: request.name.clone(),
            exact_model: request.exact_model.clone(),
            provider_instance_name: identity.provider_instance_name.clone(),
            provider_model_id: identity.provider_model_id.clone(),
            model_driver_id: identity.model_driver_id.clone(),
            origin_model_id: identity.origin_model_id.clone(),
            device_origin: target.origin.clone(),
            backend_voice: format!("{BACKEND_VOICE_PREFIX}{}", random_hex()),
            state: VoiceState::Pending,
            created_at_ms: now_ms() as i64,
            revoked_at_ms: None,
            custody: target.custody,
        };
        let Some(context) = context else {
            return self.keep_voice(record, &audio, &request.reference_text).await;
        };
        self.storage
            .insert_pending_voice(&record)
            .await
            .map_err(storage_failed)?;
        let started = Instant::now();
        let upload = encode_voice_create(
            &context,
            VoiceUpload {
                name: record.backend_voice.clone(),
                consent: record.voice_ref.clone(),
                reference_text: request.reference_text,
                audio,
                mime,
            },
        );
        // `answered`: the device replied, so it is no longer working on it.
        let (result, answered) = match upload {
            Ok(http) => match Self::send_voice_request(&context, http).await {
                Ok(response) => (decode_voice_create(&response, &record.backend_voice), true),
                Err(error) => (Err(error), false),
            },
            Err(error) => (Err(error), true),
        };
        if let Err(error) = result {
            log::warn!(
                "aicc.voice.create failed: voice_ref={} exact_model={} elapsed_ms={} error={}",
                record.voice_ref,
                record.exact_model,
                started.elapsed().as_millis(),
                error.message
            );
            // Remove whatever the device kept, then forget the registration.
            // A device that did not answer may still be extracting the voice:
            // the sweep removes it once the registration is stale.
            if answered && matches!(self.clear_device_voice(&record).await, Ok(true)) {
                let _ = self.storage.remove_pending_voice(&record.voice_ref).await;
            }
            let mut failure = AiccError::new(
                AiccErrorCode::ProviderError,
                format!("the device did not register the voice: {}", error.message),
            );
            failure.details = Some(json!({
                "reason": "voice_registration_failed",
                "exact_model": record.exact_model,
            }));
            return Err(failure.to_krpc_error());
        }
        if !self
            .storage
            .activate_voice(&record.voice_ref)
            .await
            .map_err(storage_failed)?
        {
            return Err(inference_error(
                AiccErrorCode::InternalError,
                "the voice registration was interrupted",
            ));
        }
        log::info!(
            "aicc.voice.create: voice_ref={} exact_model={} device={} elapsed_ms={}",
            record.voice_ref,
            record.exact_model,
            record.device_origin,
            started.elapsed().as_millis()
        );
        Ok(voice_info(&record))
    }

    /// Registers a voice whose recording AICC keeps: nothing goes to the
    /// device until the voice speaks.
    async fn keep_voice(
        &self,
        record: VoiceRecord,
        audio: &[u8],
        reference_text: &str,
    ) -> Result<AudioVoiceInfo, RPCErrors> {
        let sample = kept_sample(audio, reference_text)?;
        self.storage
            .insert_pending_voice(&record)
            .await
            .map_err(storage_failed)?;
        let kept = self
            .storage
            .insert_voice_sample(&record.voice_ref, &sample, record.created_at_ms)
            .await;
        if let Err(error) = kept {
            let _ = self.storage.remove_pending_voice(&record.voice_ref).await;
            return Err(storage_failed(error));
        }
        if !self
            .storage
            .activate_voice(&record.voice_ref)
            .await
            .map_err(storage_failed)?
        {
            return Err(inference_error(
                AiccErrorCode::InternalError,
                "the voice registration was interrupted",
            ));
        }
        log::info!(
            "aicc.voice.create: voice_ref={} exact_model={} kept_by=aicc sample_bytes={}",
            record.voice_ref,
            record.exact_model,
            audio.len()
        );
        Ok(voice_info(&record))
    }

    /// What a voice adds to the resolved parameters of a speech call: the
    /// device's name for it, or the recording and transcript AICC keeps.
    pub(super) async fn voice_parameters(
        &self,
        voice: &VoiceRecord,
    ) -> Result<Vec<(String, Value)>, RPCErrors> {
        match voice.custody {
            // The name the device keeps the voice under; never the reference.
            VoiceCustody::Device => Ok(vec![(
                "voice".to_owned(),
                Value::String(voice.backend_voice.clone()),
            )]),
            VoiceCustody::Aicc => {
                let sample = self
                    .storage
                    .voice_sample(&voice.voice_ref)
                    .await
                    .map_err(storage_failed)?
                    .ok_or_else(voice_unavailable)?;
                Ok(vec![
                    (SPEAKER_REF_B64.to_owned(), Value::String(sample.audio_b64)),
                    (SPEAKER_REF_TEXT.to_owned(), Value::String(sample.reference_text)),
                ])
            }
        }
    }

    pub(super) async fn list_voices(
        &self,
        caller: &AuthorizedCaller,
    ) -> Result<AudioVoiceListResponse, RPCErrors> {
        if caller.is_external() {
            return Ok(AudioVoiceListResponse::default());
        }
        let voices = self
            .storage
            .active_voices(&caller.tenant_id, &caller.user_id)
            .await
            .map_err(storage_failed)?;
        Ok(AudioVoiceListResponse {
            voices: voices.iter().map(voice_info).collect(),
        })
    }

    pub(super) async fn delete_voice(
        &self,
        caller: &AuthorizedCaller,
        voice_ref: &str,
    ) -> Result<AudioVoiceDeleteResponse, RPCErrors> {
        buckyos_api::validate_voice_ref(voice_ref).map_err(|error| error.to_krpc_error())?;
        if caller.is_external() {
            return Err(voice_unavailable());
        }
        // Revoked first: from here on no request can use the reference.
        let record = self
            .storage
            .revoke_voice(
                voice_ref,
                &caller.tenant_id,
                &caller.user_id,
                now_ms() as i64,
            )
            .await
            .map_err(storage_failed)?
            .ok_or_else(voice_unavailable)?;
        let device_cleared = match record.state {
            VoiceState::Deleted => true,
            _ => self.finish_voice_removal(&record).await,
        };
        log::info!(
            "aicc.voice.delete: voice_ref={} exact_model={} device_cleared={device_cleared}",
            record.voice_ref,
            record.exact_model
        );
        Ok(AudioVoiceDeleteResponse {
            voice_ref: record.voice_ref,
            deleted: true,
            device_cleared,
        })
    }

    async fn finish_voice_removal(&self, record: &VoiceRecord) -> bool {
        let cleared = match record.custody {
            VoiceCustody::Device => self.clear_device_voice(record).await,
            VoiceCustody::Aicc => self
                .storage
                .remove_voice_sample(&record.voice_ref)
                .await
                .map(|_| true)
                .map_err(|error| error.to_string()),
        };
        match cleared {
            Ok(true) => {
                let cleared = match record.state {
                    VoiceState::Pending => {
                        self.storage.remove_pending_voice(&record.voice_ref).await
                    }
                    _ => {
                        self.storage
                            .mark_voice_device_cleared(&record.voice_ref)
                            .await
                    }
                };
                if let Err(error) = cleared {
                    log::error!("aicc.voice: recording device removal failed: {error}");
                    return false;
                }
                true
            }
            Ok(false) => false,
            Err(cause) => {
                log::warn!(
                    "aicc.voice: device removal pending: voice_ref={} provider_instance_name={} cause={cause}",
                    record.voice_ref,
                    record.provider_instance_name
                );
                false
            }
        }
    }

    /// Finishes removals the device could not confirm and registrations that
    /// were interrupted. Run at startup and periodically.
    pub(crate) async fn sweep_voices(&self) {
        let records = match self
            .storage
            .voices_to_clean(now_ms() as i64 - VOICE_PENDING_TIMEOUT_MS)
            .await
        {
            Ok(records) => records,
            Err(error) => {
                log::warn!("aicc.voice: sweep could not read voices: {error}");
                return;
            }
        };
        for record in records {
            self.finish_voice_removal(&record).await;
        }
    }
}

/// The language and style the request asks of the voice's model are ones it
/// takes; otherwise the caller learns which, instead of "no candidate".
fn check_voice_options(
    snapshot: &RuntimeSnapshot,
    record: &VoiceRecord,
    requirements: &ModelRequirement,
) -> Result<(), RPCErrors> {
    let (Some(model), Some(requirement)) = (
        snapshot.models.exact_model(&record.exact_model),
        requirements.canonical_fields.get("/voice"),
    ) else {
        return Ok(());
    };
    let resolved = crate::canonical::resolve_canonical_field(
        model.canonical_fields.get("/voice"),
        requirement,
    );
    if resolved.quality != crate::canonical::CanonicalMatchQuality::Unsupported {
        return Ok(());
    }
    let value = &requirement.value;
    let cause = if value.get("style").is_some() || value.get("instructions").is_some() {
        "it takes no style or instructions with a personal voice".to_owned()
    } else if let Some(language) = value.get("language").and_then(Value::as_str) {
        format!("it does not speak {language}")
    } else {
        "it cannot take these voice options".to_owned()
    };
    let mut error = AiccError::new(
        AiccErrorCode::UnsupportedOperation,
        format!("{} cannot serve this request: {cause}", record.exact_model),
    );
    error.details = Some(json!({
        "reason": "voice_option_unsupported",
        "exact_model": record.exact_model,
        "field": "/voice",
    }));
    Err(error.to_krpc_error())
}

/// The device a voice lives on still serves the voice's model version.
fn check_voice_device(snapshot: &RuntimeSnapshot, record: &VoiceRecord) -> Result<(), RPCErrors> {
    let target = voice_target(snapshot, &record.exact_model)
        .map_err(|cause| voice_device_unavailable(record, cause))?;
    if target.custody != record.custody {
        return Err(voice_device_unavailable(
            record,
            "the model now keeps voices another way; register the voice again",
        ));
    }
    let identity = &target.model.identity;
    if identity.provider_model_id != record.provider_model_id
        || identity.model_driver_id != record.model_driver_id
        || identity.origin_model_id != record.origin_model_id
    {
        return Err(voice_device_unavailable(
            record,
            "the model version changed since the voice was registered",
        ));
    }
    if target.origin != record.device_origin {
        return Err(voice_device_unavailable(
            record,
            "the Provider instance points at another device",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    /// A silent 16 kHz mono 16-bit WAV of `seconds`.
    fn wav(seconds: u32) -> Vec<u8> {
        let data = 16_000 * 2 * seconds;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&16_000u32.to_le_bytes());
        out.extend_from_slice(&32_000u32.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        out
    }

    #[test]
    fn aicc_keeps_a_short_recording_with_its_transcript_and_refuses_the_rest() {
        let audio = wav(30);
        let sample = kept_sample(&audio, "Good morning.").unwrap();
        assert_eq!(sample.mime, "audio/wav");
        assert_eq!(sample.reference_text, "Good morning.");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(&sample.audio_b64)
                .unwrap(),
            audio
        );
        for refused in [wav(31), wav(0), b"not audio at all".to_vec()] {
            let error = kept_sample(&refused, "Good morning.").unwrap_err();
            assert!(format!("{error:?}").contains("at most 30 seconds"), "{error:?}");
        }
    }
}
