use super::*;
use buckyos_api::{agent_spec_key, AgentId, AgentServiceBinding, AGENT_SPEC_SCHEMA_VERSION};
use name_lib::{generate_ed25519_key_pair, AgentDocument, DID};

fn agent_spec(owner: &str, name: &str) -> AgentSpec {
    let agent_did = DID::new("web", &format!("{name}.example.com"));
    let (_, public_key) = generate_ed25519_key_pair();
    let agent_doc = AgentDocument::new(
        agent_did.clone(),
        DID::new("web", &format!("{owner}.example.com")),
        serde_json::from_value(public_key).unwrap(),
    );
    let (agent_doc_object_id, _) = ndn_lib::build_named_object_by_json(
        "agentdoc",
        &serde_json::to_value(&agent_doc).unwrap(),
    );
    let agent_id = AgentId::from_agent_did(&agent_did).unwrap();
    AgentSpec {
        schema_version: AGENT_SPEC_SCHEMA_VERSION,
        agent_id: agent_id.clone(),
        agent_did: agent_did.clone(),
        agent_doc_object_id: agent_doc_object_id.clone(),
        agent_doc,
        permission_mode: AgentPermissionMode::ReadWrite,
        binding: AgentServiceBinding {
            schema_version: AGENT_SPEC_SCHEMA_VERSION,
            agent_did,
            agent_doc_object_id,
            target_app_instance_id: format!("{agent_id}@{owner}").parse().unwrap(),
            service_name: "www".to_string(),
            generation: 1,
        },
        generation: 1,
    }
}

#[tokio::test]
async fn each_agent_spec_grants_agent_role_to_its_constructed_app() {
    let input = ["xiaobai", "xiaohei"]
        .into_iter()
        .map(|name| {
            let spec = agent_spec("bob", name);
            (
                agent_spec_key("bob", &spec.agent_id),
                serde_json::to_string(&spec).unwrap(),
            )
        })
        .collect::<HashMap<_, _>>();
    let actions = update_rbac(&input, &NodeScheduler::new_empty(1))
        .await
        .unwrap();
    let Some(KVAction::Update(policy)) = actions.get("system/rbac/policy") else {
        panic!("RBAC policy should be generated");
    };
    let lines = policy.lines().collect::<HashSet<_>>();
    for name in ["xiaobai", "xiaohei"] {
        for expected in [
            format!("g, did:web:{name}.example.com, agent"),
            format!("g, app:{name}.example.com, agent_runtime"),
            format!("g, app:{name}.example.com, agent"),
            format!("g, app:{name}.example.com, agent_read_write"),
        ] {
            assert!(lines.contains(expected.as_str()), "missing `{expected}`");
        }
    }
}

#[tokio::test]
async fn agent_permissions_preserve_owner_limits_and_read_only_runtime_state() {
    let writable = agent_spec("bob", "writer");
    let mut readonly = agent_spec("bob", "reader");
    readonly.permission_mode = AgentPermissionMode::ReadOnly;
    let input = [&writable, &readonly]
        .into_iter()
        .map(|spec| {
            (
                agent_spec_key("bob", &spec.agent_id),
                serde_json::to_string(spec).unwrap(),
            )
        })
        .collect();
    let mut scheduler = NodeScheduler::new_empty(1);
    scheduler.users.insert(
        "bob".into(),
        UserItem {
            userid: "bob".into(),
            user_type: ApiUserType::User,
            groups: Vec::new(),
            res_pool_id: None,
        },
    );
    let mut service = create_service_spec_by_app_config(
        "reader.example.com@bob",
        "bob",
        &super::app_lifecycle_tests::app_spec(),
        &input,
    );
    service.app_id = readonly.agent_id.to_string();
    scheduler.specs.insert(service.id.clone(), service);
    let actions = update_rbac(&input, &scheduler).await.unwrap();
    let Some(KVAction::Update(policy)) = actions.get("system/rbac/policy") else {
        panic!("RBAC policy should be generated");
    };
    assert!(!policy.contains("g, app:reader.example.com, app"));
    assert!(!policy.contains("g, app:reader.example.com, agent_runtime"));
    assert!(!policy.contains("g, did:web:reader.example.com, agent"));
    let _rbac = super::RBAC_ENFORCER_TEST_LOCK.lock().await;
    let config = buckyos_api::build_current_rbac_config(Some(policy));
    rbac::create_enforcer(&config.model, &config.policy)
        .await
        .unwrap();
    let writer = "app:writer.example.com";
    let reader = "app:reader.example.com";
    let contacts = MailboxAddress::new(writable.agent_doc.owner.clone(), None).unwrap().contacts_resource();
    let foreign_contacts = MailboxAddress::new(DID::new("web", "outside.example.com"), None).unwrap().contacts_resource();
    for (app, spec, writable) in [(writer, &writable, true), (reader, &readonly, false)] {
        for sub in ["bob".to_string(), spec.agent_did.to_string()] {
            assert!(rbac::enforce(&sub, app, &contacts, "read", None).await);
            assert_eq!(rbac::enforce(&sub, app, &contacts, "write", None).await, writable);
        }
        let agent = spec.agent_did.to_string();
        assert!(rbac::enforce(&agent, "system:control-panel", &contacts, "read", None).await);
        assert_eq!(rbac::enforce(&agent, "system:control-panel", &contacts, "write", None).await, writable);
        assert!(!rbac::enforce(&agent, "system:control-panel", &foreign_contacts, "write", None).await);
    }
    for resource in [
        "obj://config/users/bob/profile",
        "obj://config/users/bob/apps/notes/settings",
    ] {
        assert!(rbac::enforce("bob", writer, resource, "write", None).await);
        assert!(rbac::enforce("bob", reader, resource, "read", None).await);
        assert!(!rbac::enforce("bob", reader, resource, "write", None).await);
    }
    for resource in [
        "obj://config/users/alice/profile",
        "obj://config/security/alice/key",
    ] {
        for app in [writer, reader] {
            assert!(!rbac::enforce("bob", app, resource, "read", None).await);
            assert!(!rbac::enforce("bob", app, resource, "write", None).await);
        }
    }
    assert!(!rbac::enforce(
        "bob",
        writer,
        "obj://config/users/bob/settings",
        "write",
        None
    )
    .await);
    for resource in [
        "obj://config/users/bob/settings",
        "obj://config/users/bob/agents/writer.example.com/key",
        "obj://config/users/bob/agents/reader.example.com/key",
        "obj://config/security/bob/key",
    ] {
        assert!(!rbac::enforce("bob", reader, resource, "read", None).await);
        assert!(!rbac::enforce("root", reader, resource, "read", None).await);
    }
    for key in ["settings", "profile", "spec", "key"] {
        let resource = format!(
            "obj://config/users/bob/agents/reader.example.com/{key}"
        );
        for action in ["write", "create", "delete", "update", "delegate"] {
            assert!(!rbac::enforce("root", reader, &resource, action, None).await);
        }
    }
    for resource in [
        "obj://config/users/bob/agents/reader.example.com/info",
        "obj://config/users/bob/apps/reader.example.com/info",
        "obj://config/services/reader.example.com@bob/instances/ood1",
    ] {
        assert!(rbac::enforce("bob", reader, resource, "write", None).await);
    }
    assert!(!rbac::enforce(
        "root",
        reader,
        "obj://config/users/bob/agents/readerXexampleXcom/info",
        "write",
        None
    )
    .await);
    let mailbox = MailboxAddress::new(
        readonly.agent_did.clone(),
        Some("session.1".into()),
    )
    .unwrap();
    for resource in [
        mailbox.owner_resource(),
        mailbox.resource(MailboxKind::Inbox),
        mailbox.resource(MailboxKind::Sent),
        mailbox.resource(MailboxKind::RequestBox),
    ] {
        assert!(rbac::enforce("bob", reader, &resource, "write", None).await);
        assert!(rbac::enforce(
            &readonly.agent_did.to_string(),
            "system:control-panel",
            &resource,
            "write",
            None
        )
        .await);
    }
    let owner_mailbox = MailboxAddress::new(
        DID::new("web", "bob.example.com"),
        Some("session.1".into()),
    )
    .unwrap();
    for resource in [
        owner_mailbox.owner_resource(),
        owner_mailbox.resource(MailboxKind::Inbox),
        owner_mailbox.resource(MailboxKind::Sent),
    ] {
        assert!(!rbac::enforce("bob", reader, &resource, "write", None).await);
        assert!(!rbac::enforce(
            &readonly.agent_did.to_string(),
            "system:control-panel",
            &resource,
            "write",
            None
        )
        .await);
    }
}

#[tokio::test]
async fn read_only_binding_restricts_a_shared_runtime() {
    let mut reader = agent_spec("bob", "reader");
    reader.permission_mode = AgentPermissionMode::ReadOnly;
    let mut writer = agent_spec("bob", "writer");
    writer.binding.target_app_instance_id = reader.binding.target_app_instance_id.clone();
    let input = [&reader, &writer]
        .into_iter()
        .map(|spec| {
            (
                agent_spec_key("bob", &spec.agent_id),
                serde_json::to_string(spec).unwrap(),
            )
        })
        .collect();
    let actions = update_rbac(&input, &NodeScheduler::new_empty(1))
        .await
        .unwrap();
    let Some(KVAction::Update(policy)) = actions.get("system/rbac/policy") else {
        panic!("RBAC policy should be generated");
    };
    assert!(policy.contains("g, app:reader.example.com, agent_read_only"));
    assert!(!policy.contains("agent_read_write"));
}

#[tokio::test]
async fn policy_text_does_not_depend_on_map_order() {
    let mut input: HashMap<String, String> = ["reader-a", "reader-b", "reader-c"]
        .into_iter()
        .map(|name| {
            let mut spec = agent_spec("bob", name);
            spec.permission_mode = AgentPermissionMode::ReadOnly;
            (
                agent_spec_key("bob", &spec.agent_id),
                serde_json::to_string(&spec).unwrap(),
            )
        })
        .collect();
    let app = create_service_spec_by_app_config(
        "notes@bob",
        "bob",
        &super::app_lifecycle_tests::app_spec(),
        &input,
    );
    let mut specs = Vec::new();
    for spec_type in [ServiceSpecType::Kernel, ServiceSpecType::Service, ServiceSpecType::App] {
        for n in 0..4 {
            let mut spec = app.clone();
            spec.app_id = format!("{spec_type:?}-{n}").to_lowercase();
            spec.id = format!("{}@bob", spec.app_id);
            spec.spec_type = spec_type.clone();
            specs.push(spec);
        }
    }
    let nodes = [("ood1", NodeType::OOD), ("ood2", NodeType::OOD), ("node3", NodeType::Server)]
        .map(|(id, node_type)| NodeItem {
            id: id.to_string(),
            node_type,
            labels: Vec::new(),
            network_zone: String::new(),
            support_container: false,
            state: NodeState::Ready,
            available_cpu_mhz: 0,
            total_cpu_mhz: 0,
            available_memory: 0,
            total_memory: 0,
            available_gpu_memory: 0,
            total_gpu_memory: 0,
            gpu_tflops: 0.0,
            resources: HashMap::new(),
            op_tasks: Vec::new(),
            model_runtime: None,
        });
    let scheduler = |round: usize| {
        let mut scheduler = NodeScheduler::new_empty(1);
        for i in 0..nodes.len() {
            scheduler.add_node(nodes[(i + round) % nodes.len()].clone());
        }
        for i in 0..specs.len() {
            scheduler.add_service_spec(specs[(i + round) % specs.len()].clone());
        }
        scheduler
    };

    let mut policies = Vec::new();
    for round in 0..8 {
        let actions = update_rbac(&input, &scheduler(round)).await.unwrap();
        let Some(KVAction::Update(policy)) = actions.get("system/rbac/policy") else {
            panic!("RBAC policy should be generated");
        };
        policies.push(policy.clone());
    }
    assert!(policies.iter().all(|policy| *policy == policies[0]));

    input.insert("system/rbac/policy".to_string(), policies[0].clone());
    for round in 0..8 {
        assert!(update_rbac(&input, &scheduler(round)).await.unwrap().is_empty());
    }
}
