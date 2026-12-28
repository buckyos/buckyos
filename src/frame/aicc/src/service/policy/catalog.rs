use super::*;
use buckyos_api::{
    PolicyAssignment, PolicyAssignmentDelete, PolicyAssignmentUpsert, PolicyBody, PolicyCatalog,
    PolicyDefinition, PolicyDefinitionUpsert,
};

fn caller_source(caller: &AuthorizedCaller) -> PolicySource {
    if PolicyService::manages(caller) {
        PolicySource::Admin
    } else {
        PolicySource::User
    }
}

fn definition_editable(caller: &AuthorizedCaller, def: &PolicyDefinition) -> bool {
    match def.source {
        PolicySource::Admin => PolicyService::manages(caller),
        PolicySource::User => def.created_by == caller.user_id,
    }
}

fn check_version(expected: Option<u64>, actual: Option<u64>) -> Result<(), RPCErrors> {
    if expected != actual {
        return Err(conflict_error(expected.unwrap_or(0), actual.unwrap_or(0)));
    }
    Ok(())
}

fn compatible_with_token(body: &PolicyBody, sub_account: bool) -> Result<(), RPCErrors> {
    if sub_account
        && (body.price_coefficient.is_some()
            || body
                .providers
                .values()
                .any(|p| p.price_coefficient.is_some())
            || body.models.values().any(|p| p.price_coefficient.is_some()))
    {
        return Err(invalid(
            "a sub-account token cannot set a price coefficient",
        ));
    }
    Ok(())
}

fn names_visible(body: &PolicyBody, access: &Access) -> bool {
    body.providers.keys().all(|p| access.allows_provider(p))
        && body.models.keys().all(|m| access.allows_model(m))
}

fn redact(def: &mut PolicyDefinition, access: &Access) {
    if !names_visible(&def.body, access) {
        def.assignable = Some(false);
        def.body.providers.retain(|p, _| access.allows_provider(p));
        def.body.models.retain(|m, _| access.allows_model(m));
    }
}

impl PolicyService {
    async fn raw_catalog(&self) -> Result<PolicyCatalog, RPCErrors> {
        self.storage
            .policy_catalog()
            .await
            .map_err(|_| storage_unavailable("policy_configuration"))
    }

    pub(super) async fn revision(&self) -> Result<u64, RPCErrors> {
        self.storage
            .catalog_revision()
            .await
            .map_err(|_| storage_unavailable("policy_configuration"))
    }

    fn assignment_editable(
        caller: &AuthorizedCaller,
        assignment: &PolicyAssignment,
        own_tokens: &BTreeSet<String>,
    ) -> bool {
        match assignment.source {
            PolicySource::Admin => Self::manages(caller),
            PolicySource::User => {
                assignment.subject.user_id() == Some(&caller.user_id)
                    || assignment
                        .subject
                        .token_id()
                        .is_some_and(|id| own_tokens.contains(id))
            }
        }
    }

    pub(super) async fn catalog(
        &self,
        caller: &AuthorizedCaller,
        request: PolicyListRequest,
        inventory: &Inventory,
    ) -> Result<PolicyCatalog, RPCErrors> {
        let manage = request.scope == PolicyListScope::Manage;
        if manage {
            Self::require_admin(caller)?;
        }
        let mut catalog = self.raw_catalog().await?;
        let own_tokens = self.own_tokens(caller).await?;
        let principal = principal_of(caller);
        catalog.assignments.retain_mut(|a| {
            a.editable = Self::assignment_editable(caller, a, &own_tokens);
            manage
                || principal.as_ref().is_some_and(|p| match &a.subject {
                    PolicySubject::UserType(_) => p
                        .user_type
                        .is_some_and(|t| PolicySubject::for_user_type(t) == a.subject),
                    PolicySubject::Group(id) => p.groups.contains(id),
                    PolicySubject::User(id) | PolicySubject::UserApp { user_id: id, .. } => {
                        id == &p.user_id
                    }
                    PolicySubject::Token(id) => own_tokens.contains(id),
                    PolicySubject::App(_) => false,
                })
        });
        let access = self.caller_access(caller, inventory).await?;
        catalog.definitions.retain_mut(|def| {
            def.editable = definition_editable(caller, def);
            if manage {
                return true;
            }
            let referenced = catalog
                .assignments
                .iter()
                .any(|a| a.policy_id == def.policy_id);
            if !referenced
                && !def.editable
                && !(def.source == PolicySource::Admin && names_visible(&def.body, &access))
            {
                return false;
            }
            if !Self::manages(caller) {
                redact(def, &access);
            }
            true
        });
        Ok(catalog)
    }

    pub(super) async fn save_definition(
        &self,
        caller: &AuthorizedCaller,
        mut request: PolicyDefinitionUpsert,
        inventory: &Inventory,
    ) -> Result<PolicyDefinition, RPCErrors> {
        let revision = self.revision().await?;
        let catalog = self.raw_catalog().await?;
        let existing = request
            .policy_id
            .as_ref()
            .map(|id| {
                catalog
                    .definitions
                    .iter()
                    .find(|d| &d.policy_id == id)
                    .ok_or_else(|| invalid("the policy was not found"))
            })
            .transpose()?;
        if existing.is_some_and(|d| !definition_editable(caller, d)) {
            return Err(denied("you cannot edit this policy"));
        }
        check_version(request.expected_version, existing.map(|d| d.version))?;
        let source = existing.map_or_else(|| caller_source(caller), |d| d.source);
        let name = request.name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(invalid(
                "a quota policy needs a name of at most 100 characters",
            ));
        }
        // Validate the definition against the broadest subject its author may
        // configure. Every actual binding is checked against its own subject.
        let subject = match source {
            PolicySource::Admin => PolicySubject::User(caller.user_id.clone()),
            PolicySource::User => PolicySubject::UserApp {
                user_id: caller.user_id.clone(),
                app_id: "aiworkspace".into(),
            },
        };
        let viewer_access = if source == PolicySource::User {
            let access = self.caller_access(caller, inventory).await?;
            if !names_visible(&request.body, &access) {
                return Err(not_permitted_error().to_krpc_error());
            }
            // A partially redacted editor can change only the entries it saw.
            if let Some(previous) = existing {
                for (id, entry) in &previous.body.providers {
                    if !access.allows_provider(id) {
                        request.body.providers.insert(id.clone(), entry.clone());
                    }
                }
                for (id, entry) in &previous.body.models {
                    if !access.allows_model(id) {
                        request.body.models.insert(id.clone(), entry.clone());
                    }
                }
            }
            Some(access)
        } else {
            None
        };
        validate_body(source, &subject, &request.body).map_err(invalid)?;
        if let Some(def) = existing {
            for a in catalog
                .assignments
                .iter()
                .filter(|a| a.policy_id == def.policy_id)
            {
                validate_body(a.source, &a.subject, &request.body).map_err(invalid)?;
                if let Some(id) = a.subject.token_id() {
                    let token = self
                        .storage
                        .api_token(id)
                        .await
                        .map_err(|_| storage_unavailable("api_token"))?;
                    compatible_with_token(
                        &request.body,
                        token.is_some_and(|t| t.kind == buckyos_api::ApiTokenKind::SubAccount),
                    )?;
                }
            }
        }
        let mut def = PolicyDefinition {
            assignable: None,
            policy_id: request
                .policy_id
                .unwrap_or_else(|| crate::storage::new_policy_id("pol_", name)),
            name: name.into(),
            source,
            enabled: request.enabled,
            body: request.body,
            version: existing.map_or(1, |d| d.version + 1),
            created_by: existing.map_or_else(|| caller.user_id.clone(), |d| d.created_by.clone()),
            editable: true,
        };
        self.storage
            .save_definition(&def, revision, &caller.user_id, now_i64())
            .await
            .map_err(write_error)?;
        if let Some(access) = viewer_access {
            redact(&mut def, &access);
        }
        Ok(def)
    }

    pub(super) async fn delete_definition(
        &self,
        caller: &AuthorizedCaller,
        request: PolicyDeleteRequest,
    ) -> Result<Value, RPCErrors> {
        let revision = self.revision().await?;
        let catalog = self.raw_catalog().await?;
        let def = catalog
            .definitions
            .iter()
            .find(|d| d.policy_id == request.policy_id && definition_editable(caller, d))
            .ok_or_else(|| invalid("the editable policy was not found"))?;
        check_version(Some(request.expected_version), Some(def.version))?;
        self.storage
            .remove_definition(&def.policy_id, revision, &caller.user_id, now_i64())
            .await
            .map_err(write_error)?;
        Ok(json!({"ok":true}))
    }

    async fn assignable_definition(
        &self,
        caller: &AuthorizedCaller,
        id: &str,
        source: PolicySource,
    ) -> Result<PolicyDefinition, RPCErrors> {
        self.raw_catalog()
            .await?
            .definitions
            .into_iter()
            .find(|d| {
                d.policy_id == id
                    && (d.source == PolicySource::Admin
                        || (d.created_by == caller.user_id && source == PolicySource::User))
            })
            .ok_or_else(|| invalid("the policy was not found"))
    }

    pub(super) async fn apply_assignment(
        &self,
        caller: &AuthorizedCaller,
        request: PolicyAssignmentUpsert,
        inventory: &Inventory,
    ) -> Result<PolicyAssignment, RPCErrors> {
        let revision = self.revision().await?;
        let source = request.source.unwrap_or_else(|| caller_source(caller));
        if source == PolicySource::Admin {
            Self::require_admin(caller)?;
        }
        let def = self
            .assignable_definition(caller, &request.policy_id, source)
            .await?;
        let draft = PolicyDraft {
            source: Some(source),
            subject: request.subject.clone(),
            enabled: def.enabled,
            body: def.body,
        };
        self.validate_draft(caller, &draft, inventory).await?;
        let previous = self
            .raw_catalog()
            .await?
            .assignments
            .into_iter()
            .find(|a| a.source == source && a.subject == request.subject);
        check_version(
            request.expected_version,
            previous.as_ref().map(|a| a.version),
        )?;
        let assignment = PolicyAssignment {
            source,
            subject: request.subject,
            policy_id: request.policy_id,
            version: previous.map_or(1, |a| a.version + 1),
            editable: true,
        };
        self.storage
            .save_assignment(&assignment, revision, &caller.user_id, now_i64())
            .await
            .map_err(write_error)?;
        Ok(assignment)
    }

    pub(super) async fn unassign(
        &self,
        caller: &AuthorizedCaller,
        request: PolicyAssignmentDelete,
    ) -> Result<Value, RPCErrors> {
        let revision = self.revision().await?;
        let a = self
            .raw_catalog()
            .await?
            .assignments
            .into_iter()
            .find(|a| a.subject == request.subject && a.source == request.source)
            .ok_or_else(|| invalid("the assignment was not found"))?;
        if !Self::assignment_editable(caller, &a, &self.own_tokens(caller).await?) {
            return Err(denied("you cannot remove this assignment"));
        }
        check_version(Some(request.expected_version), Some(a.version))?;
        self.storage
            .remove_assignment(&a.subject, a.source, revision, &caller.user_id, now_i64())
            .await
            .map_err(write_error)?;
        Ok(json!({"ok":true}))
    }

    /// Validate before issuing the secret. The revision pins the result until
    /// the token and its subject binding are committed in one transaction.
    pub(in crate::service) async fn new_token_assignment(
        &self,
        caller: &AuthorizedCaller,
        id: &str,
        token_id: &str,
        kind: buckyos_api::ApiTokenKind,
        inventory: &Inventory,
    ) -> Result<(u64, PolicyAssignment), RPCErrors> {
        let revision = self.revision().await?;
        let def = self
            .assignable_definition(caller, id, caller_source(caller))
            .await?;
        if !def.enabled {
            return Err(invalid("the selected policy is disabled"));
        }
        let source = caller_source(caller);
        let subject = PolicySubject::Token(token_id.to_owned());
        validate_body(source, &subject, &def.body).map_err(invalid)?;
        compatible_with_token(&def.body, kind == buckyos_api::ApiTokenKind::SubAccount)?;
        if source == PolicySource::User
            && !names_visible(&def.body, &self.caller_access(caller, inventory).await?)
        {
            return Err(not_permitted_error().to_krpc_error());
        }
        Ok((
            revision,
            PolicyAssignment {
                source,
                subject,
                policy_id: id.to_owned(),
                version: 1,
                editable: true,
            },
        ))
    }
}
