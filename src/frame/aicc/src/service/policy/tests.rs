use super::*;
use crate::service::identity::AccountFacts;
use buckyos_api::{
    AiccAttributionMode, AiUsage, ApiType, CreditAccount, CreditPriceState, PolicyListResponse, RdbBackend,
    UserType,
};

struct Directory {
    accounts: Vec<AccountFacts>,
}

#[async_trait]
impl UserDirectory for Directory {
    async fn account(&self, user_id: &str) -> Result<Option<AccountFacts>, RPCErrors> {
        Ok(self.accounts.iter().find(|account| account.user_id == user_id).cloned())
    }
    async fn agent_owner(&self, _agent_did: &str) -> Result<Option<(String, String)>, RPCErrors> {
        Ok(None)
    }
    async fn accounts(&self) -> Result<Vec<AccountFacts>, RPCErrors> {
        Ok(self.accounts.clone())
    }
    async fn defined_groups(&self) -> Result<BTreeSet<String>, RPCErrors> {
        Ok(BTreeSet::from(["students".to_string()]))
    }
    async fn user_apps(&self, user_id: &str) -> Result<BTreeSet<String>, RPCErrors> {
        Ok(if user_id == "bob" {
            BTreeSet::from(["writer".to_string()])
        } else {
            BTreeSet::new()
        })
    }
}

fn account(user_id: &str, user_type: UserType, groups: &[&str]) -> AccountFacts {
    AccountFacts {
        user_id: user_id.into(),
        user_type,
        active: true,
        groups: groups.iter().map(|group| group.to_string()).collect(),
    }
}

fn caller(facts: &AccountFacts, app_id: &str) -> AuthorizedCaller {
    AuthorizedCaller {
        tenant_id: facts.user_id.clone(),
        user_id: facts.user_id.clone(),
        app_id: Some(app_id.into()),
        token: "token".into(),
        principal: CallerPrincipal::Account {
            user_type: facts.user_type,
            groups: facts.groups.clone(),
            operator_id: Some(facts.user_id.clone()),
            caller: app_id.into(),
            mode: AiccAttributionMode::Direct,
            run_ref: None,
        },
        external: None,
    }
}

fn inventory() -> Inventory {
    let model = |exact: &str, driver: &str, origin: &str| {
        let (id, provider) = exact.rsplit_once('@').unwrap();
        InventoryModel {
            exact_model: exact.into(),
            provider_instance_name: provider.into(),
            provider_model_id: id.into(),
            variant: None,
            model_driver_id: driver.into(),
            origin_model_id: origin.into(),
            provider_cost: None,
        }
    };
    let mut inventory = Inventory::default();
    for model in [
        model("gpt-6@openrouter", "openai", "gpt-6"),
        model("claude@openrouter", "anthropic", "claude"),
        model("llama@local", "", ""),
    ] {
        inventory
            .providers
            .entry(model.provider_instance_name.clone())
            .or_default()
            .insert(model.exact_model.clone(), model);
    }
    inventory
}

struct Fixture {
    service: PolicyService,
    admin: AuthorizedCaller,
    bob: AuthorizedCaller,
    sam: AuthorizedCaller,
}

async fn fixture() -> Fixture {
    let storage = Arc::new(
        AiccStorage::open("sqlite::memory:", RdbBackend::Sqlite)
            .await
            .unwrap(),
    );
    // This fixture represents an existing Zone that granted these two groups access.
    for subject in ["type:user", "type:admin"] {
        storage
            .upsert_policy(
                PolicySource::Admin,
                &PolicySubject::parse(subject).unwrap(),
                true,
                &buckyos_api::PolicyBody {
                    all_providers: Some(true),
                    price_coefficient: Some(0.0),
                    ..Default::default()
                },
                None,
                None,
                "system",
                0,
            )
            .await
            .unwrap();
    }
    let admin = account("alice", UserType::Admin, &[]);
    let bob = account("bob", UserType::User, &[]);
    let sam = account("sam", UserType::User, &["students"]);
    let directory = Arc::new(Directory {
        accounts: vec![admin.clone(), bob.clone(), sam.clone()],
    });
    Fixture {
        service: PolicyService::new(storage, directory),
        admin: caller(&admin, "system:control-panel"),
        bob: caller(&bob, "system:control-panel"),
        sam: caller(&sam, "system:control-panel"),
    }
}

async fn call(service: &PolicyService, caller: &AuthorizedCaller, method: &str, params: Value) -> Result<Value, RPCErrors> {
    service.handle(caller, method, params, &inventory()).await
}

async fn ok<T: DeserializeOwned>(service: &PolicyService, caller: &AuthorizedCaller, method: &str, params: Value) -> T {
    serde_json::from_value(call(service, caller, method, params).await.unwrap()).unwrap()
}

fn code(error: RPCErrors) -> AiccErrorCode {
    AiccError::from_krpc_error(&error).expect("AICC error").code
}

fn error_of(result: Result<ChargePlan, AiccError>) -> AiccError {
    result.expect_err("refused")
}

fn llm_call(exact: &str, driver: &str, origin: &str) -> crate::call::ResolvedProviderCall {
    let (id, provider) = exact.rsplit_once('@').unwrap();
    let mut call = crate::execution::tests::call(provider);
    call.exact_model = exact.into();
    call.provider_model_id = id.into();
    call.model_driver_id = driver.into();
    call.origin_model_id = origin.into();
    call
}

async fn admit(fixture: &Fixture, who: &AuthorizedCaller, call: &crate::call::ResolvedProviderCall) -> Result<ChargePlan, AiccError> {
    fixture
        .service
        .evaluate_call(
            &principal_of(who).unwrap(),
            who.app_id.as_deref(),
            None,
            call,
            "attempt-1",
            "task-1",
            "usage-1",
        )
        .await
}

async fn start_charging(fixture: &Fixture) {
    let policies: PolicyListResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::POLICY_LIST, json!({"scope": "manage"})).await;
    let user_type = policies
        .policies
        .iter()
        .find(|view| view.policy.subject.to_string() == "type:user")
        .unwrap();
    let _: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "type:user", "body": {"all_providers": true, "price_coefficient": 1,
            "providers": {"local": {"price_coefficient": 0}}}},
        "expected_version": user_type.policy.version}))
    .await;
    let _: PriceGetResponse = ok(&fixture.service, &fixture.admin, policy_methods::PRICE_UPDATE, json!({
        "expected_revision": 0,
        "upserts": [{"entry_key": "model:openai:gpt-6", "pricing": {"input_token": 2, "output_token": 8}}]}))
    .await;
}

#[tokio::test]
async fn c01_out_of_the_box_everything_is_free_and_charged_nothing() {
    let fixture = fixture().await;
    let plan = admit(&fixture, &fixture.bob, &llm_call("claude@openrouter", "anthropic", "claude"))
        .await
        .unwrap();
    assert!(!plan.price.needs_payment());
    assert_eq!(plan.subjects, ["type:user"]);
    let charged = fixture
        .service
        .settle(&plan, AttemptSettlement::Usage(AiUsage::default(), ApiType::Llm, None))
        .await;
    assert_eq!(charged, Some((0, CreditChargeStatus::Free)));
    let access = fixture.service.access(&fixture.bob, &inventory()).await.unwrap();
    assert!(access.usable_model("llama@local"));
}

#[tokio::test]
async fn c09_c25_paying_users_need_a_balance_and_a_price() {
    let fixture = fixture().await;
    start_charging(&fixture).await;
    let priced = llm_call("gpt-6@openrouter", "openai", "gpt-6");
    let error = error_of(admit(&fixture, &fixture.bob, &priced).await);
    assert_eq!(error.code, AiccErrorCode::CreditInsufficient);
    assert_eq!(error.details.unwrap()["balance"], "0");
    let error = error_of(admit(&fixture, &fixture.bob, &llm_call("claude@openrouter", "anthropic", "claude")).await);
    assert_eq!(error.code, AiccErrorCode::ResourceNotPermitted);
    assert_eq!(error.details.unwrap()["reason"], "unpriced");
    // Free Provider and the still free admin need nothing.
    admit(&fixture, &fixture.bob, &llm_call("llama@local", "", "")).await.unwrap();
    admit(&fixture, &fixture.admin, &llm_call("claude@openrouter", "anthropic", "claude")).await.unwrap();
    let recharged: CreditEntryResponse = ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_RECHARGE, json!({
        "user_id": "bob", "recharge_id": "order-1", "amount": "0.5",
        "external_ref": {"gateway": "test", "order": "1"}}))
    .await;
    assert_eq!(recharged.account.balance, "0.5");
    let plan = admit(&fixture, &fixture.bob, &priced).await.unwrap();
    let usage = AiUsage {
        input_tokens: Some(1_000_000),
        output_tokens: Some(125_000),
        total_tokens: Some(1_125_000),
        ..AiUsage::default()
    };
    let charged = fixture
        .service
        .settle(&plan, AttemptSettlement::Usage(usage, ApiType::Llm, None))
        .await;
    assert_eq!(charged, Some((3_000_000, CreditChargeStatus::Charged)));
    let account: CreditAccount = ok(&fixture.service, &fixture.bob, policy_methods::CREDIT_ACCOUNT_GET, json!({})).await;
    assert_eq!(account.balance, "-2.5");
    assert_eq!(
        error_of(admit(&fixture, &fixture.bob, &priced).await).code,
        AiccErrorCode::CreditInsufficient
    );
    let ledger: CreditLedgerListResponse =
        ok(&fixture.service, &fixture.bob, policy_methods::CREDIT_LEDGER_LIST, json!({})).await;
    assert_eq!(ledger.items.len(), 2);
    let effective: PolicyEffectiveResponse =
        ok(&fixture.service, &fixture.bob, policy_methods::POLICY_EFFECTIVE, json!({})).await;
    assert_eq!(effective.unpriced_models, ["claude@openrouter"]);
    let gpt = effective.models.iter().find(|model| model.exact_model == "gpt-6@openrouter").unwrap();
    assert_eq!(gpt.price.state, CreditPriceState::Priced);
    assert_eq!(gpt.price.pricing.as_ref().unwrap()["input_token"], json!(2.0));
}

#[tokio::test]
async fn c10_a_used_up_window_refuses_and_says_when_it_resets() {
    let fixture = fixture().await;
    start_charging(&fixture).await;
    let _: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "user:bob", "body": {"limits": [{"period": "5h", "unit": "credit", "amount": "1"}]}}}))
    .await;
    let _: CreditEntryResponse = ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_RECHARGE, json!({
        "user_id": "bob", "recharge_id": "order-1", "amount": "100"}))
    .await;
    let priced = llm_call("gpt-6@openrouter", "openai", "gpt-6");
    let plan = admit(&fixture, &fixture.bob, &priced).await.unwrap();
    assert_eq!(plan.counters.len(), 1);
    let usage = AiUsage {
        input_tokens: Some(1_000_000),
        output_tokens: Some(0),
        total_tokens: Some(1_000_000),
        ..AiUsage::default()
    };
    fixture
        .service
        .settle(&plan, AttemptSettlement::Usage(usage, ApiType::Llm, None))
        .await
        .unwrap();
    let error = error_of(admit(&fixture, &fixture.bob, &priced).await);
    assert_eq!(error.code, AiccErrorCode::QuotaExhausted);
    let details: QuotaDenialDetails = serde_json::from_value(error.details.unwrap()).unwrap();
    assert_eq!(details.blocking[0].used, "2");
    assert_eq!(details.reset_at_ms, Some(plan.admitted_at_ms + 5 * 60 * 60 * 1000));
    let status: PolicyStatusResponse =
        ok(&fixture.service, &fixture.bob, policy_methods::POLICY_STATUS, json!({})).await;
    assert_eq!(status.exhausted_count, 1);
    assert_eq!(status.balance, "98");
    // A zero limit forbids and never resets by itself.
    let _: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "user:bob", "body": {"limits": [{"period": "24h", "unit": "token", "amount": "0"}]}},
        "expected_version": 1}))
    .await;
    let error = error_of(admit(&fixture, &fixture.bob, &priced).await);
    assert_eq!(error.code, AiccErrorCode::QuotaExhausted);
    assert_eq!(error.details.unwrap()["reset_at_ms"], Value::Null);
}

#[tokio::test]
async fn c06_users_only_narrow_their_own_apps() {
    let fixture = fixture().await;
    let own: AiccPolicyView = ok(&fixture.service, &fixture.bob, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "user_app:bob/writer", "body": {
            "limits": [{"period": "5h", "unit": "credit", "amount": "10"}]}}}))
    .await;
    assert_eq!(own.policy.source, PolicySource::User);
    assert!(own.editable);
    for draft in [
        json!({"subject": "user_app:alice/writer", "body": {}}),
        json!({"subject": "user_app:bob/not-mine", "body": {}}),
        json!({"subject": "user:bob", "body": {}}),
        json!({"subject": "type:user", "body": {}, "source": "admin"}),
    ] {
        assert_eq!(
            code(call(&fixture.service, &fixture.bob, policy_methods::POLICY_UPSERT, json!({"draft": draft}))
                .await
                .unwrap_err()),
            AiccErrorCode::PolicyDenied,
            "{draft}"
        );
    }
    assert_eq!(
        code(call(&fixture.service, &fixture.bob, policy_methods::POLICY_UPSERT, json!({"draft": {
            "subject": "user_app:bob/writer", "body": {"price_coefficient": 0}}, "expected_version": 1}))
        .await
        .unwrap_err()),
        AiccErrorCode::InvalidRequest
    );
    let mine: PolicyListResponse = ok(&fixture.service, &fixture.bob, policy_methods::POLICY_LIST, json!({})).await;
    assert!(mine.policies.iter().any(|view| view.policy.subject.to_string() == "type:user" && !view.editable));
    assert_eq!(
        code(call(&fixture.service, &fixture.bob, policy_methods::POLICY_LIST, json!({"scope": "manage"}))
            .await
            .unwrap_err()),
        AiccErrorCode::PolicyDenied
    );
    let admin_list: PolicyListResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::POLICY_LIST, json!({"scope": "manage"})).await;
    assert!(admin_list
        .policies
        .iter()
        .any(|view| view.policy.source == PolicySource::User && !view.editable));
    // Through the Agent only.
    let mut through_writer = fixture.bob.clone();
    through_writer.app_id = Some("writer".into());
    let plan = admit(&fixture, &through_writer, &llm_call("gpt-6@openrouter", "openai", "gpt-6")).await.unwrap();
    assert_eq!(plan.counters.len(), 1);
    let plan = admit(&fixture, &fixture.bob, &llm_call("gpt-6@openrouter", "openai", "gpt-6")).await.unwrap();
    assert!(plan.counters.is_empty());
}

#[tokio::test]
async fn c02_effective_preview_names_sources_and_what_a_draft_changes() {
    let fixture = fixture().await;
    let preview: PolicyEffectiveResponse = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_EFFECTIVE, json!({
        "user_id": "sam",
        "draft": {"subject": "group:students", "body": {"providers": {"openrouter": {"visible": "hidden"}}}}}))
    .await;
    assert_eq!(
        preview.models.iter().map(|model| model.exact_model.as_str()).collect::<Vec<_>>(),
        ["llama@local"]
    );
    assert_eq!(preview.removed, ["claude@openrouter", "gpt-6@openrouter"]);
    assert_eq!(preview.affected_users, ["sam"]);
    assert!(preview.caller_loses.is_empty());
    let self_loss: PolicyEffectiveResponse = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_EFFECTIVE, json!({
        "draft": {"subject": "type:admin", "body": {}}}))
    .await;
    assert_eq!(self_loss.caller_loses.len(), 3);
    assert_eq!(
        code(call(&fixture.service, &fixture.bob, policy_methods::POLICY_EFFECTIVE, json!({"user_id": "sam"}))
            .await
            .unwrap_err()),
        AiccErrorCode::PolicyDenied
    );
    let stored: PolicyEffectiveResponse =
        ok(&fixture.service, &fixture.sam, policy_methods::POLICY_EFFECTIVE, json!({})).await;
    assert_eq!(stored.models[0].visible_from, ["type:user"]);
    assert_eq!(
        code(call(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({"draft": {
            "subject": "group:gone", "body": {}}}))
        .await
        .unwrap_err()),
        AiccErrorCode::InvalidRequest
    );
}

#[tokio::test]
async fn c04_hidden_resources_do_not_leak_through_policies_or_admission() {
    let fixture = fixture().await;
    let _: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "user:bob", "body": {"models": {
            "gpt-6@openrouter": {"visible": false}}}}}))
    .await;
    let error = error_of(admit(&fixture, &fixture.bob, &llm_call("gpt-6@openrouter", "openai", "gpt-6")).await);
    assert_eq!(error.code, AiccErrorCode::ResourceNotPermitted);
    assert!(error.details.is_none());
    let mine: PolicyListResponse = ok(&fixture.service, &fixture.bob, policy_methods::POLICY_LIST, json!({})).await;
    let own = mine
        .policies
        .iter()
        .find(|view| view.policy.subject.to_string() == "user:bob")
        .unwrap();
    assert!(own.policy.body.models.is_empty());
    let prices: PriceGetResponse = ok(&fixture.service, &fixture.bob, policy_methods::PRICE_GET, json!({})).await;
    assert!(prices.credit_rates.is_empty());
}

#[tokio::test]
async fn credit_methods_check_amounts_targets_and_readers() {
    let fixture = fixture().await;
    for (method, params) in [
        (policy_methods::CREDIT_RECHARGE, json!({"user_id": "bob", "recharge_id": "r", "amount": "0"})),
        (policy_methods::CREDIT_RECHARGE, json!({"user_id": "bob", "recharge_id": "r", "amount": "-1"})),
        (policy_methods::CREDIT_RECHARGE, json!({"user_id": "nobody", "recharge_id": "r", "amount": "1"})),
        (policy_methods::CREDIT_ADJUST, json!({"user_id": "bob", "adjust_id": "a", "amount": "-1", "note": " "})),
        (policy_methods::CREDIT_ADJUST, json!({"user_id": "bob", "adjust_id": "a", "amount": "0", "note": "x"})),
    ] {
        assert_eq!(
            code(call(&fixture.service, &fixture.admin, method, params.clone()).await.unwrap_err()),
            AiccErrorCode::InvalidRequest,
            "{params}"
        );
    }
    let adjusted: CreditEntryResponse = ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_ADJUST, json!({
        "user_id": "bob", "adjust_id": "refund-1", "amount": "-1.25", "note": "refund"}))
    .await;
    assert_eq!(adjusted.account.balance, "-1.25");
    let found: CreditRechargeGetResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_RECHARGE_GET, json!({"recharge_id": "refund-1"})).await;
    assert_eq!(found.account.unwrap().balance, "-1.25");
    let accounts: CreditAccountListResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_ACCOUNT_LIST, json!({})).await;
    assert_eq!(accounts.accounts.len(), 3);
    let students: CreditAccountListResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_ACCOUNT_LIST, json!({"group": "students"})).await;
    assert_eq!(students.accounts.len(), 1);
    assert_eq!(
        code(call(&fixture.service, &fixture.bob, policy_methods::CREDIT_ACCOUNT_GET, json!({"user_id": "sam"}))
            .await
            .unwrap_err()),
        AiccErrorCode::PolicyDenied
    );
    assert_eq!(
        code(call(&fixture.service, &fixture.bob, policy_methods::CREDIT_ACCOUNT_LIST, json!({}))
            .await
            .unwrap_err()),
        AiccErrorCode::PolicyDenied
    );
    assert_eq!(
        code(call(&fixture.service, &fixture.admin, policy_methods::PRICE_UPDATE, json!({
            "expected_revision": 0,
            "upserts": [{"entry_key": "exact:missing@openrouter", "pricing": {"input_token": 1}}]}))
        .await
        .unwrap_err()),
        AiccErrorCode::InvalidRequest
    );
    assert_eq!(
        code(call(&fixture.service, &fixture.admin, policy_methods::PRICE_UPDATE, json!({
            "expected_revision": 0, "credit_rates": {"USD": -1}}))
        .await
        .unwrap_err()),
        AiccErrorCode::InvalidRequest
    );
    let unknown_instance: PriceGetResponse = ok(&fixture.service, &fixture.admin, policy_methods::PRICE_UPDATE, json!({
        "expected_revision": 0,
        "upserts": [{"entry_key": "exact:gpt-6@future-provider", "pricing": {"input_token": 1}}]}))
    .await;
    assert_eq!(unknown_instance.entries.len(), 1, "a price may come before its Provider");
}

#[tokio::test]
async fn c19_unreadable_policy_state_refuses_instead_of_allowing() {
    let fixture = fixture().await;
    sqlx::query("DROP TABLE aicc_policy_assignment")
        .execute(fixture.service.storage.pool_for_tests())
        .await
        .unwrap();
    let error = error_of(admit(&fixture, &fixture.bob, &llm_call("gpt-6@openrouter", "openai", "gpt-6")).await);
    assert_eq!(error.code, AiccErrorCode::QuotaUnavailable);
    assert!(error.retriable);
    assert_eq!(
        code(fixture.service.access(&fixture.bob, &inventory()).await.unwrap_err()),
        AiccErrorCode::QuotaUnavailable
    );
}

#[tokio::test]
async fn c13_a_running_attempt_keeps_the_price_and_coefficients_it_was_admitted_with() {
    let fixture = fixture().await;
    start_charging(&fixture).await;
    let _: CreditEntryResponse = ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_RECHARGE, json!({
        "user_id": "bob", "recharge_id": "order-1", "amount": "100"}))
    .await;
    let plan = admit(&fixture, &fixture.bob, &llm_call("gpt-6@openrouter", "openai", "gpt-6")).await.unwrap();
    // Mid-call: the price triples and Bob becomes free.
    let _: PriceGetResponse = ok(&fixture.service, &fixture.admin, policy_methods::PRICE_UPDATE, json!({
        "expected_revision": 1,
        "upserts": [{"entry_key": "model:openai:gpt-6", "pricing": {"input_token": 6, "output_token": 24}}]}))
    .await;
    let _: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "user:bob", "body": {"price_coefficient": 0}}}))
    .await;
    let usage = AiUsage {
        input_tokens: Some(1_000_000),
        output_tokens: Some(0),
        total_tokens: Some(1_000_000),
        ..AiUsage::default()
    };
    let charged = fixture
        .service
        .settle(&plan, AttemptSettlement::Usage(usage.clone(), ApiType::Llm, None))
        .await;
    assert_eq!(charged, Some((2_000_000, CreditChargeStatus::Charged)));
    let next = admit(&fixture, &fixture.bob, &llm_call("gpt-6@openrouter", "openai", "gpt-6")).await.unwrap();
    let mut next = next;
    next.attempt_id = "attempt-2".into();
    assert_eq!(
        fixture
            .service
            .settle(&next, AttemptSettlement::Usage(usage, ApiType::Llm, None))
            .await,
        Some((0, CreditChargeStatus::Free))
    );
}

async fn issue(service: &PolicyService, who: &AuthorizedCaller, request: Value) -> Result<buckyos_api::ApiTokenCreateResponse, RPCErrors> {
    service
        .handle_api_token(
            who,
            buckyos_api::api_token_methods::API_TOKEN_CREATE,
            request,
            &inventory(),
        )
        .await
        .map(|value| serde_json::from_value(value).unwrap())
}

fn group_token_caller(token: &buckyos_api::ApiTokenView) -> AuthorizedCaller {
    let user_id = token.subject();
    AuthorizedCaller {
        tenant_id: user_id.clone(),
        user_id,
        app_id: Some(crate::service::identity::EXTERNAL_CALLER_APP.into()),
        token: "bkai".into(),
        principal: CallerPrincipal::GroupToken {
            token_id: token.token_id.clone(),
            group_id: token.group_id.clone().unwrap_or_default(),
            issued_by: token.created_by.clone(),
        },
        external: Some(ExternalVia::ApiToken {
            token_id: token.token_id.clone(),
        }),
    }
}

fn sub_token_caller(owner: &AuthorizedCaller, token: &buckyos_api::ApiTokenView) -> AuthorizedCaller {
    let mut caller = owner.clone();
    caller.app_id = Some(crate::service::identity::EXTERNAL_CALLER_APP.into());
    if let CallerPrincipal::Account { operator_id, caller: target, .. } = &mut caller.principal {
        *operator_id = Some(token.subject());
        *target = crate::service::identity::EXTERNAL_CALLER_APP.into();
    }
    caller.external = Some(ExternalVia::ApiToken {
        token_id: token.token_id.clone(),
    });
    caller
}

async fn upsert(fixture: &Fixture, who: &AuthorizedCaller, draft: Value) -> Result<AiccPolicyView, RPCErrors> {
    call(&fixture.service, who, policy_methods::POLICY_UPSERT, json!({"draft": draft}))
        .await
        .map(|value| serde_json::from_value(value).unwrap())
}

#[tokio::test]
async fn z1_group_token_is_an_independent_user_of_its_group() {
    let fixture = fixture().await;
    start_charging(&fixture).await;
    let refused = issue(&fixture.service, &fixture.bob, json!({"name": "zone-a", "group_id": "students"})).await;
    assert_eq!(code(refused.unwrap_err()), AiccErrorCode::PolicyDenied);
    let missing = issue(&fixture.service, &fixture.admin, json!({"name": "zone-a", "group_id": "peers"})).await;
    assert_eq!(code(missing.unwrap_err()), AiccErrorCode::InvalidRequest);
    let created = issue(&fixture.service, &fixture.admin, json!({"name": "zone-a", "group_id": "students"}))
        .await
        .unwrap();
    assert!(created.api_key.starts_with(&format!("bkai_{}_", created.token.token_id)));
    assert_eq!(created.token.kind, buckyos_api::ApiTokenKind::Group);
    assert_eq!(created.token.state, buckyos_api::ApiTokenState::Active);
    assert_eq!(created.token.balance.as_deref(), Some("0"));
    let token = group_token_caller(&created.token);
    let principal = principal_of(&token).unwrap();
    assert_eq!(principal.user_type, None);
    assert_eq!(principal.subjects(), ["group:students"]);

    // No type:* layer: nothing is open until the group's policy opens it.
    let priced = llm_call("gpt-6@openrouter", "openai", "gpt-6");
    assert_eq!(error_of(admit(&fixture, &token, &priced).await).code, AiccErrorCode::ResourceNotPermitted);
    upsert(&fixture, &fixture.admin, json!({"subject": "group:students", "body": {"all_providers": true,
        "limits": [{"period": "24h", "unit": "credit", "amount": "100"}]}}))
    .await
    .unwrap();
    assert_eq!(error_of(admit(&fixture, &token, &priced).await).code, AiccErrorCode::CreditInsufficient);
    let recharged: CreditEntryResponse = ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_RECHARGE,
        json!({"user_id": created.token.subject(), "recharge_id": "peer-1", "amount": "5"}))
    .await;
    assert_eq!(recharged.account.balance, "5");
    let plan = admit(&fixture, &token, &priced).await.unwrap();
    assert_eq!(plan.user_id, created.token.subject());
    assert!(plan.price.needs_payment());
    assert!(plan.counters.iter().any(|scope| scope.counter
        == buckyos_api::LimitCounter::User { user_id: created.token.subject() }));

    // `token:<id>` overrides its group like `user:` does for an account.
    upsert(&fixture, &fixture.admin, json!({"subject": created.token.subject(), "body": {"price_coefficient": 0}}))
        .await
        .unwrap();
    assert!(!admit(&fixture, &token, &priced).await.unwrap().price.needs_payment());
    let balance: CreditAccount = ok(&fixture.service, &token, policy_methods::CREDIT_ACCOUNT_GET, json!({})).await;
    assert_eq!(balance.balance, "5");
    let accounts: buckyos_api::CreditAccountListResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_ACCOUNT_LIST, json!({})).await;
    let listed = accounts.accounts.iter().find(|account| account.user_id == created.token.subject()).unwrap();
    assert_eq!((listed.label.as_deref(), listed.balance.as_str()), (Some("zone-a"), "5"));
    let error = upsert(&fixture, &fixture.admin, json!({"subject": created.token.subject(), "body": {"provider_access": true}}))
        .await
        .unwrap_err();
    assert_eq!(code(error), AiccErrorCode::InvalidRequest);
}

#[tokio::test]
async fn z1_sub_account_token_narrows_and_charges_its_account() {
    let fixture = fixture().await;
    start_charging(&fixture).await;
    let refused = issue(&fixture.service, &fixture.bob, json!({"name": "script"})).await.unwrap_err();
    assert_eq!(code(refused), AiccErrorCode::PolicyDenied);
    upsert(&fixture, &fixture.admin, json!({"subject": "user:bob", "body": {"provider_access": true}}))
        .await
        .unwrap();
    let effective: PolicyEffectiveResponse = ok(&fixture.service, &fixture.bob, policy_methods::POLICY_EFFECTIVE, json!({})).await;
    assert_eq!((effective.provider_access, effective.provider_access_from.as_deref()), (true, Some("user:bob")));
    let created = issue(&fixture.service, &fixture.bob, json!({"name": "script"})).await.unwrap();
    assert_eq!(created.token.kind, buckyos_api::ApiTokenKind::SubAccount);
    assert_eq!(created.token.owner_user_id.as_deref(), Some("bob"));
    let token = sub_token_caller(&fixture.bob, &created.token);
    let principal = principal_of(&token).unwrap();
    assert!(principal.requires_provider_access);
    assert_eq!(principal.sub_token.as_deref(), Some(created.token.token_id.as_str()));

    let _: CreditEntryResponse = ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_RECHARGE,
        json!({"user_id": "bob", "recharge_id": "bob-1", "amount": "5"}))
    .await;
    let priced = llm_call("gpt-6@openrouter", "openai", "gpt-6");
    assert_eq!(admit(&fixture, &token, &priced).await.unwrap().user_id, "bob");

    // The owner narrows the token: hide a model, add a limit of its own.
    let subject = created.token.subject();
    let error = upsert(&fixture, &fixture.bob, json!({"subject": subject, "body": {"price_coefficient": 0}}))
        .await
        .unwrap_err();
    assert_eq!(code(error), AiccErrorCode::InvalidRequest);
    let view = upsert(&fixture, &fixture.bob, json!({"subject": subject, "body": {
        "models": {"llama@local": {"visible": false}},
        "limits": [{"period": "5h", "unit": "credit", "amount": "1"}]}}))
    .await
    .unwrap();
    assert!(view.editable);
    assert_eq!(error_of(admit(&fixture, &token, &llm_call("llama@local", "", "")).await).code,
        AiccErrorCode::ResourceNotPermitted);
    admit(&fixture, &fixture.bob, &llm_call("llama@local", "", "")).await.unwrap();
    let plan = admit(&fixture, &token, &priced).await.unwrap();
    assert!(plan.counters.iter().any(|scope| scope.counter
        == buckyos_api::LimitCounter::Token { token_id: created.token.token_id.clone() }));
    let sams = issue(&fixture.service, &fixture.sam, json!({"name": "x", "user_id": "bob"})).await.unwrap_err();
    assert_eq!(code(sams), AiccErrorCode::PolicyDenied);
    let error = upsert(&fixture, &fixture.sam, json!({"subject": subject, "body": {"models": {"llama@local": {"visible": false}}}}))
        .await
        .unwrap_err();
    assert_eq!(code(error), AiccErrorCode::PolicyDenied);

    // Turning provider_access off stops the token at once; it is not deleted.
    let policies: PolicyListResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::POLICY_LIST, json!({"scope": "manage"})).await;
    let user_bob = policies.policies.iter().find(|view| view.policy.subject.to_string() == "user:bob").unwrap();
    let _: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "user:bob", "body": {"provider_access": false}},
        "expected_version": user_bob.policy.version}))
    .await;
    let error = error_of(admit(&fixture, &token, &priced).await);
    assert_eq!(error.code, AiccErrorCode::ResourceNotPermitted);
    assert_eq!(error.details.unwrap()["reason"], "provider_access_disabled");
    assert!(fixture.service.check_provider_access(&token).await.is_err());
    assert!(fixture.service.check_provider_access(&fixture.bob).await.is_ok());
    let listed: buckyos_api::ApiTokenListResponse = serde_json::from_value(
        fixture
            .service
            .handle_api_token(
                &fixture.bob,
                buckyos_api::api_token_methods::API_TOKEN_LIST,
                json!({}),
                &inventory(),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(listed.tokens[0].state, buckyos_api::ApiTokenState::Suspended);

    let foreign = fixture
        .service
        .handle_api_token(
            &fixture.sam,
            buckyos_api::api_token_methods::API_TOKEN_REVOKE,
            json!({"token_id": created.token.token_id}),
            &inventory(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(foreign), AiccErrorCode::InvalidRequest);
    let revoked: buckyos_api::ApiTokenRevokeResponse = serde_json::from_value(
        fixture
            .service
            .handle_api_token(
                &fixture.bob,
                buckyos_api::api_token_methods::API_TOKEN_REVOKE,
                json!({"token_id": created.token.token_id}),
                &inventory(),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(revoked.token.state, buckyos_api::ApiTokenState::Revoked);
    let listed: buckyos_api::ApiTokenListResponse = serde_json::from_value(
        fixture
            .service
            .handle_api_token(
                &fixture.bob,
                buckyos_api::api_token_methods::API_TOKEN_LIST,
                json!({}),
                &inventory(),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(listed.tokens.is_empty());
    let others = fixture
        .service
        .handle_api_token(
            &fixture.bob,
            buckyos_api::api_token_methods::API_TOKEN_LIST,
            json!({"user_id": "sam"}),
            &inventory(),
        )
        .await
        .unwrap_err();
    assert_eq!(code(others), AiccErrorCode::PolicyDenied);
}

#[tokio::test]
async fn z1_provider_access_is_a_user_side_switch() {
    let fixture = fixture().await;
    for subject in ["app:writer", "user_app:bob/writer"] {
        let error = upsert(&fixture, &fixture.admin, json!({"subject": subject, "body": {"provider_access": true}}))
            .await
            .unwrap_err();
        assert_eq!(code(error), AiccErrorCode::InvalidRequest, "{subject}");
    }
    upsert(&fixture, &fixture.admin, json!({"subject": "group:students", "body": {"provider_access": true}}))
        .await
        .unwrap();
    let effective: PolicyEffectiveResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::POLICY_EFFECTIVE, json!({"user_id": "sam"})).await;
    assert_eq!((effective.provider_access, effective.provider_access_from.as_deref()), (true, Some("group:students")));
    upsert(&fixture, &fixture.admin, json!({"subject": "user:sam", "body": {"provider_access": false}}))
        .await
        .unwrap();
    let effective: PolicyEffectiveResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::POLICY_EFFECTIVE, json!({"user_id": "sam"})).await;
    assert_eq!((effective.provider_access, effective.provider_access_from.as_deref()), (false, Some("user:sam")));
    let effective: PolicyEffectiveResponse =
        ok(&fixture.service, &fixture.bob, policy_methods::POLICY_EFFECTIVE, json!({})).await;
    assert_eq!((effective.provider_access, effective.provider_access_from), (false, None));
}

#[tokio::test]
async fn z1_api_keys_authenticate_by_hash_and_stop_when_revoked_or_expired() {
    let storage = Arc::new(AiccStorage::open("sqlite::memory:", RdbBackend::Sqlite).await.unwrap());
    let admin = account("alice", UserType::Admin, &[]);
    let bob = account("bob", UserType::User, &[]);
    let directory = Arc::new(Directory { accounts: vec![admin.clone(), bob.clone()] });
    let service = PolicyService::new(storage.clone(), directory.clone());
    let authorizer = crate::service::RuntimeAuthorizer::new(directory).with_api_tokens(storage.clone());
    let context = |token: &str| {
        let mut context = RPCContext::default();
        context.token = Some(token.to_string());
        context
    };
    let group = issue(&service, &caller(&admin, "system:control-panel"), json!({"name": "zone-a", "group_id": "students"}))
        .await
        .unwrap();
    let caller_of = authorizer.authorize_opened(&context(&group.api_key), "read", "obj://config/services/aicc/info").await.unwrap();
    assert_eq!(caller_of.user_id, group.token.subject());
    assert!(matches!(caller_of.principal, CallerPrincipal::GroupToken { ref issued_by, .. } if issued_by == "alice"));
    assert_eq!(caller_of.bucket_owner().as_deref(), Some("alice"));
    assert!(caller_of.is_external());
    let refused = authorizer.authorize(&context(&group.api_key), "read", "obj://config/services/aicc/info").await.unwrap_err();
    assert_eq!(code(refused), AiccErrorCode::PolicyDenied);
    let mut forged = group.api_key.clone();
    let last = forged.pop().unwrap();
    forged.push(if last == '0' { '1' } else { '0' });
    assert!(matches!(
        authorizer.authorize_opened(&context(&forged), "read", "obj://config/services/aicc/info").await,
        Err(RPCErrors::InvalidToken(_))
    ));
    let expiring = issue(&service, &caller(&admin, "system:control-panel"),
        json!({"name": "soon", "user_id": "bob", "expires_at_ms": now_i64() + 50}))
    .await
    .unwrap();
    let sub = authorizer.authorize_opened(&context(&expiring.api_key), "read", "obj://config/services/aicc/info").await.unwrap();
    assert_eq!(sub.user_id, "bob");
    assert_eq!(sub.attribution().operator_id, Some(expiring.token.subject()));
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert!(matches!(
        authorizer.authorize_opened(&context(&expiring.api_key), "read", "obj://config/services/aicc/info").await,
        Err(RPCErrors::InvalidToken(_))
    ));
    storage.revoke_api_token(&group.token.token_id, now_i64()).await.unwrap();
    assert!(matches!(
        authorizer.authorize_opened(&context(&group.api_key), "read", "obj://config/services/aicc/info").await,
        Err(RPCErrors::InvalidToken(_))
    ));
    assert!(storage.api_token(&group.token.token_id).await.unwrap().unwrap().last_used_at_ms.is_some());
}

#[tokio::test]
async fn quota_definitions_are_reused_by_entities_and_tokens() {
    let f = fixture().await;
    let admin = &f.admin;
    let def: buckyos_api::PolicyDefinition = ok(&f.service, admin, policy_methods::POLICY_DEFINITION_UPSERT,
        json!({"name":"Inference", "enabled":true,"body":{"all_providers":true,"price_coefficient":0}})).await;
    let catalog: buckyos_api::PolicyCatalog = ok(
        &f.service,
        admin,
        policy_methods::POLICY_CATALOG_LIST,
        json!({"scope":"manage"}),
    )
    .await;
    assert!(catalog
        .assignments
        .iter()
        .all(|a| a.policy_id != def.policy_id));

    let assigned: buckyos_api::PolicyAssignment = ok(
        &f.service,
        admin,
        policy_methods::POLICY_ASSIGNMENT_UPSERT,
        json!({"subject":"user:bob","policy_id":def.policy_id}),
    )
    .await;
    assert!(call(
        &f.service,
        &f.sam,
        policy_methods::POLICY_ASSIGNMENT_DELETE,
        json!({"subject":"user:bob","source":"admin","expected_version":assigned.version})
    )
    .await
    .is_err());
    let token = issue(
        &f.service,
        admin,
        json!({"kind":"group","policy_id":def.policy_id,"name":"Workstation"}),
    )
    .await
    .unwrap();
    assert_eq!(
        token.token.policy_id.as_deref(),
        Some(def.policy_id.as_str())
    );
    assert!(token.token.group_id.is_none());
    let identity = group_token_caller(&token.token);
    let model = llm_call("gpt-6@openrouter", "openai", "gpt-6");
    assert!(admit(&f, &identity, &model).await.is_ok());
    let updated:buckyos_api::PolicyDefinition=ok(&f.service,admin,policy_methods::POLICY_DEFINITION_UPSERT,
        json!({"name":"Inference","body":{"all_providers":true,"price_coefficient":0,"limits":[{"period":"24h","unit":"token","amount":"0"}]},
               "enabled":true,"policy_id":def.policy_id,"expected_version":def.version})).await;
    for who in [&f.bob, &identity] {
        assert_eq!(
            admit(&f, who, &model).await.unwrap_err().code,
            AiccErrorCode::QuotaExhausted
        );
    }
    let delete = json!({"policy_id":def.policy_id, "expected_version":updated.version});
    assert!(call(
        &f.service,
        admin,
        policy_methods::POLICY_DEFINITION_DELETE,
        delete.clone()
    )
    .await
    .is_err());
    assert!(call(
        &f.service,
        admin,
        policy_methods::POLICY_ASSIGNMENT_DELETE,
        json!({"subject":"user:bob","source":"admin","expected_version":assigned.version})
    )
    .await
    .is_err());
    call(
        &f.service,
        admin,
        policy_methods::POLICY_ASSIGNMENT_DELETE,
        json!({"subject":"user:bob","source":"admin","expected_version":assigned.version+1}),
    )
    .await
    .unwrap();
    f.service
        .handle_api_token(
            admin,
            buckyos_api::api_token_methods::API_TOKEN_REVOKE,
            json!({"token_id":token.token.token_id}),
            &inventory(),
        )
        .await
        .unwrap();
    call(
        &f.service,
        admin,
        policy_methods::POLICY_DEFINITION_DELETE,
        delete,
    )
    .await
    .unwrap();
    let count = f.service.storage().api_tokens().await.unwrap().len();
    assert!(issue(
        &f.service,
        admin,
        json!({"kind":"group","policy_id":def.policy_id,"name":"No policy"})
    )
    .await
    .is_err());
    assert_eq!(f.service.storage().api_tokens().await.unwrap().len(), count);
}

#[tokio::test]
async fn unassigned_direct_sub_account_tokens_cannot_fall_back_to_owner_quota() {
    let f = fixture().await;
    call(
        &f.service,
        &f.admin,
        policy_methods::POLICY_UPSERT,
        json!({"draft":{"subject":"user:bob","body":{"provider_access":true}}}),
    )
    .await
    .unwrap();
    let def: buckyos_api::PolicyDefinition = ok(&f.service,&f.bob,policy_methods::POLICY_DEFINITION_UPSERT,
        json!({"name":"Personal limit","enabled":true,"body":{"limits":[{"amount":"10","unit":"token","period":"24h"}]}})).await;
    let token = issue(
        &f.service,
        &f.bob,
        json!({"kind":"sub_account","policy_id":def.policy_id,"name":"Client"}),
    )
    .await
    .unwrap();
    assert_eq!(token.token.state, buckyos_api::ApiTokenState::Active);
    let token_caller = sub_token_caller(&f.bob, &token.token);
    let model = llm_call("gpt-6@openrouter", "openai", "gpt-6");
    assert!(admit(&f, &token_caller, &model).await.is_ok());
    call(
        &f.service,
        &f.bob,
        policy_methods::POLICY_ASSIGNMENT_DELETE,
        json!({"source":"user","subject":token.token.subject(),"expected_version":1}),
    )
    .await
    .unwrap();
    let listed = f
        .service
        .handle_api_token(
            &f.bob,
            buckyos_api::api_token_methods::API_TOKEN_LIST,
            json!({}),
            &inventory(),
        )
        .await
        .unwrap();
    assert_eq!(listed["tokens"][0]["state"], "suspended");
    assert_eq!(
        admit(&f, &token_caller, &model).await.unwrap_err().code,
        AiccErrorCode::ResourceNotPermitted
    );
    assert!(admit(&f, &f.bob, &model).await.is_ok());
}

/// Notepad §13: a Provider charged at its cost × `credit_rates` has no price
/// for its ratio-priced models until the price items arrive; a free Provider
/// is usable either way.
#[tokio::test]
async fn ratio_prices_price_provider_cost_billing_only_after_the_first_pull() {
    let fixture = fixture().await;
    let policies: PolicyListResponse =
        ok(&fixture.service, &fixture.admin, policy_methods::POLICY_LIST, json!({"scope": "manage"})).await;
    let version = policies
        .policies
        .iter()
        .find(|view| view.policy.subject.to_string() == "type:user")
        .unwrap()
        .policy
        .version;
    let charged: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "type:user", "body": {"all_providers": true, "price_coefficient": 1}},
        "expected_version": version}))
    .await;
    let _: PriceGetResponse = ok(&fixture.service, &fixture.admin, policy_methods::PRICE_UPDATE, json!({
        "expected_revision": 0, "credit_rates": {"USD": 100}}))
    .await;
    let _: CreditEntryResponse = ok(&fixture.service, &fixture.admin, policy_methods::CREDIT_RECHARGE, json!({
        "user_id": "bob", "recharge_id": "order-ratio", "amount": "10",
        "external_ref": {"gateway": "test", "order": "ratio"}}))
    .await;
    let ratio_call = |catalog: &crate::catalog::CatalogSnapshot| {
        let mut call = llm_call("gpt-6.1-terra@openai", "openai", "gpt-6.1-terra");
        if let Some((pricing, basis)) = catalog.basis_pricing(
            "openai",
            "openai",
            "gpt-6.1-terra",
            &["https://api.openai.com/v1".to_string()],
            None,
        ) {
            call.pricing.source = crate::call::PricingSource::ProviderBasis;
            call.pricing.pricing = Some(pricing);
            call.pricing.basis = Some(basis);
        }
        call
    };
    let before = ratio_call(&crate::catalog::preinstalled_catalog());
    assert!(before.pricing.pricing.is_none());
    let error = error_of(admit(&fixture, &fixture.bob, &before).await);
    assert_eq!(error.code, AiccErrorCode::ResourceNotPermitted);
    assert_eq!(error.details.unwrap()["reason"], "unpriced");

    let after = ratio_call(&crate::catalog::pulled_catalog());
    let plan = admit(&fixture, &fixture.bob, &after).await.unwrap();
    assert!(plan.price.needs_payment());
    let PinnedCreditKind::ProviderCost { currency, rate, provider_pricing } = &plan.price.kind else {
        panic!("expected a Provider cost price: {:?}", plan.price.kind);
    };
    assert_eq!((currency.as_str(), *rate), ("USD", 100.0));
    let origin = provider_pricing.as_ref().unwrap();
    assert_eq!(origin.source, crate::call::PricingSource::ProviderBasis);
    let basis = origin.basis.as_ref().unwrap();
    assert_eq!((basis.model_driver.as_str(), basis.group.as_str()), ("openai", "token"));
    let recorded = serde_json::to_value(&plan.price).unwrap();
    assert_eq!(recorded["provider_pricing"]["basis"]["currency"], "USD");
    let charged_credit = fixture
        .service
        .settle(
            &plan,
            AttemptSettlement::Usage(
                AiUsage {
                    input_tokens: Some(1_000_000),
                    output_tokens: Some(0),
                    ..AiUsage::default()
                },
                ApiType::Llm,
                Some(buckyos_api::AiCost {
                    amount: 1.0,
                    currency: "USD".into(),
                }),
            ),
        )
        .await;
    assert_eq!(charged_credit, Some((100_000_000, CreditChargeStatus::Charged)));

    // The same Provider made free: usable before and after the pull.
    let _: AiccPolicyView = ok(&fixture.service, &fixture.admin, policy_methods::POLICY_UPSERT, json!({
        "draft": {"subject": "type:user", "body": {"all_providers": true, "price_coefficient": 1,
            "providers": {"openai": {"price_coefficient": 0}}}},
        "expected_version": charged.policy.version}))
    .await;
    for call in [before, after] {
        let plan = admit(&fixture, &fixture.bob, &call).await.unwrap();
        assert!(!plan.price.needs_payment());
    }
}
