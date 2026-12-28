//! `contact.lookup`: find people and groups for whatever the user typed. There
//! is no network directory; results come from the owner's own relations, this
//! Zone, and the name service resolving the input itself (`Contact Mgr.md`).

use crate::group_types::{GroupRole, GroupState, MemberStatus};
use crate::msg_center::MessageCenter;
use crate::network_directory::DirectoryError;
use buckyos_api::{
    contact_tag_kind, Contact, ContactLookupReq, ContactQuery, ContactTagKind, LookupCandidate,
    LookupError, LookupGroupInfo, LookupInputKind, LookupKind, LookupRelation, LookupResult,
    LookupSection, Reachability, ReachabilityState, CONTACT_TAG_ZONE_AGENT,
};
use kRPC::RPCErrors;
use name_lib::DID;
use serde_json::Value;

type Result<T> = std::result::Result<T, RPCErrors>;

const DEFAULT_LOOKUP_LIMIT: usize = 20;
const MAX_LOOKUP_LIMIT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParsedInput {
    Empty,
    Text,
    Did(DID),
    Name(DID),
    Invite(DID, String),
}

fn lookup_error(code: &str, message: impl Into<String>) -> LookupError {
    LookupError {
        code: code.to_string(),
        message: Some(message.into()),
    }
}

fn is_name_like(input: &str) -> bool {
    !input.starts_with('.')
        && !input.ends_with('.')
        && input
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
}

fn lookup_name(input: &str, web_host: bool) -> std::result::Result<DID, LookupError> {
    let canonical = if web_host {
        format!("did:web:{input}")
    } else {
        input.to_string()
    };
    let did = DID::from_friendly_name(&canonical)
        .map_err(|error| lookup_error("invalid-input", error.to_string()))?;
    let default_bridges;
    let bridges = match name_lib::KNOWN_WEB3_BRIDGE_CONFIG.get() {
        Some(bridges) => bridges,
        None => {
            default_bridges = name_client::get_default_web3_bridge_config();
            &default_bridges
        }
    };
    for (method, bridge) in bridges {
        if input
            .strip_suffix(&format!(".{bridge}"))
            .is_some_and(|name| !name.is_empty())
        {
            if let Some(mapped) = DID::from_host_name_by_bridge(input, method, bridge) {
                return DID::from_friendly_name(&mapped.to_string())
                    .map_err(|error| lookup_error("invalid-input", error.to_string()));
            }
        }
    }
    Ok(did)
}

/// `<group_did>?invite=<token>`, a URL carrying `group`/`group_did` and
/// `invite`, a DID, an HTTP(S) origin, a BNS or domain name, or free text.
pub(crate) fn parse_lookup_input(raw: &str) -> std::result::Result<ParsedInput, LookupError> {
    let input = raw.trim();
    if input.is_empty() {
        return Ok(ParsedInput::Empty);
    }
    if let Some((head, query)) = input.split_once('?') {
        let params: Vec<(String, String)> = reqwest::Url::parse(&format!("http://q/?{query}"))
            .map(|url| url.query_pairs().into_owned().collect())
            .unwrap_or_default();
        let param = |key: &str| {
            params
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let group = param("group_did")
            .or_else(|| param("group"))
            .or_else(|| head.starts_with("did:").then(|| head.to_string()));
        return match (group, param("invite")) {
            (Some(group), Some(invite)) => DID::from_friendly_name(&group)
                .map(|did| ParsedInput::Invite(did, invite))
                .map_err(|_| lookup_error("invalid-input", "invalid group DID")),
            _ => Err(lookup_error("invalid-input", "not an invite link")),
        };
    }
    if input.starts_with("did:") {
        return DID::from_friendly_name(input)
            .map(ParsedInput::Did)
            .map_err(|error| lookup_error("invalid-input", error.to_string()));
    }
    if input.contains("://")
        || input.split_once(':').is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        })
    {
        let url = reqwest::Url::parse(input)
            .map_err(|error| lookup_error("invalid-input", error.to_string()))?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(lookup_error("invalid-input", "expected an HTTP(S) origin URL"));
        }
        let host = url
            .host_str()
            .ok_or_else(|| lookup_error("invalid-input", "URL has no host"))?;
        return lookup_name(host, true).map(ParsedInput::Name);
    }
    if is_name_like(input) {
        if let Ok(did) = lookup_name(input, false) {
            return Ok(ParsedInput::Name(did));
        }
    }
    Ok(ParsedInput::Text)
}

fn member_status_name(status: &MemberStatus) -> Option<String> {
    serde_json::to_value(status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
}

fn role_name(role: &GroupRole) -> Option<String> {
    serde_json::to_value(role)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
}

fn profile_text(profile: &Value, key: &str) -> Option<String> {
    profile
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

impl MessageCenter {
    fn contact_kind(contact: &Contact) -> LookupKind {
        if contact.did.method == "msgtunnel" {
            LookupKind::Msgtunnel
        } else if contact.tags.iter().any(|t| t == CONTACT_TAG_ZONE_AGENT) {
            LookupKind::Agent
        } else if contact.did.method == "dev" {
            LookupKind::Device
        } else {
            LookupKind::User
        }
    }

    fn cheap_reachability(&self, did: &DID) -> Reachability {
        if self.is_account_without_inbox(did) {
            return Reachability {
                state: ReachabilityState::Unreachable,
                zone: None,
                reason: Some("no-personal-inbox".into()),
            };
        }
        let state = if did.method == "msgtunnel" {
            ReachabilityState::Tunnel
        } else if self.is_local_recipient(did) {
            ReachabilityState::Local
        } else {
            ReachabilityState::Unknown
        };
        Reachability {
            state,
            zone: None,
            reason: None,
        }
    }

    fn directory_reachability(
        zone: std::result::Result<Option<String>, DirectoryError>,
    ) -> Reachability {
        match zone {
            Ok(Some(zone)) => Reachability {
                state: ReachabilityState::Routable,
                zone: Some(zone),
                reason: None,
            },
            Ok(None) => Reachability {
                state: ReachabilityState::Unreachable,
                zone: None,
                reason: Some("no-zone".into()),
            },
            Err(DirectoryError::NotFound(_)) => Reachability {
                state: ReachabilityState::Unreachable,
                zone: None,
                reason: Some("not-found".into()),
            },
            Err(DirectoryError::Unavailable(_) | DirectoryError::Timeout) => Reachability {
                state: ReachabilityState::Unreachable,
                zone: None,
                reason: Some("resolve-failed".into()),
            },
        }
    }

    async fn relation_of(&self, owner: &DID, contact: Option<&Contact>, did: &DID) -> Result<LookupRelation> {
        let now = Self::now_ms();
        let pending = self.pending_friend_request(owner, did).await?;
        Ok(match contact {
            Some(contact) => LookupRelation {
                is_contact: true,
                friend_state: contact.friend_state,
                access_level: Some(contact.access_level.clone()),
                temporary_expires_at_ms: contact
                    .temp_grants
                    .iter()
                    .filter(|grant| grant.expires_at > now)
                    .map(|grant| grant.expires_at)
                    .max(),
                tags: contact.tags.clone(),
                pending_request_id: pending.map(|r| r.request_id),
                ..Default::default()
            },
            None => LookupRelation {
                pending_request_id: pending.map(|r| r.request_id),
                ..Default::default()
            },
        })
    }

    async fn contact_candidate(&self, owner: &DID, contact: &Contact) -> Result<LookupCandidate> {
        let section = if contact
            .tags
            .iter()
            .any(|tag| contact_tag_kind(tag) == ContactTagKind::System)
        {
            LookupSection::Zone
        } else {
            LookupSection::Relation
        };
        Ok(LookupCandidate {
            did: contact.did.clone(),
            kind: Self::contact_kind(contact),
            section,
            name: Some(contact.name.clone()).filter(|n| !n.trim().is_empty()),
            avatar: contact.avatar.clone(),
            note: contact.note.clone(),
            reachability: self.cheap_reachability(&contact.did),
            relation: self.relation_of(owner, Some(contact), &contact.did).await?,
            group: None,
        })
    }

    fn hosted_group_candidate(
        owner: &DID,
        group: &GroupState,
        section: LookupSection,
        invite: Option<String>,
    ) -> LookupCandidate {
        let config = group.config().ok();
        let profile = config.as_ref().map(|c| c.profile.clone()).unwrap_or_default();
        let member = group.members.get(&owner.to_string());
        let active = |m: &&crate::group_types::MemberRecord| m.state == MemberStatus::Active;
        let visible = config.as_ref().is_some_and(|c| {
            c.membership.member_list_visibility == "public"
                || (c.membership.member_list_visibility == "members" && member.filter(active).is_some())
        }) || group.owner == *owner;
        LookupCandidate {
            did: group.group_did.clone(),
            kind: LookupKind::Group,
            section,
            name: profile_text(&profile, "name"),
            avatar: profile_text(&profile, "avatar"),
            note: profile_text(&profile, "description"),
            reachability: Reachability {
                state: ReachabilityState::Local,
                zone: None,
                reason: None,
            },
            relation: LookupRelation {
                group_state: member.and_then(|m| member_status_name(&m.state)),
                group_role: member.filter(active).and_then(|m| role_name(&m.role)),
                ..Default::default()
            },
            group: Some(LookupGroupInfo {
                join_policy: config.as_ref().map(|c| c.membership.join_policy.clone()),
                invite,
                hosted_here: true,
                host: Some(group.host.to_string()),
                owner: Some(group.owner.clone()),
                member_count: visible.then(|| {
                    group
                        .members
                        .values()
                        .filter(|m| m.state == MemberStatus::Active)
                        .count() as u64
                }),
            }),
        }
    }

    /// Groups the owner belongs to: hosted here, or joined in another Zone.
    async fn relation_groups(&self, owner: &DID, keyword: Option<&str>) -> Result<Vec<LookupCandidate>> {
        let keyword = keyword.map(str::to_lowercase);
        let matches = |did: &DID, name: Option<&str>| {
            keyword.as_ref().is_none_or(|k| {
                did.to_string().to_lowercase().contains(k)
                    || name.is_some_and(|n| n.to_lowercase().contains(k))
            })
        };
        let mut out = Vec::new();
        for group in self.groups.list().await? {
            if group.lifecycle == "deleted" {
                continue;
            }
            let Some(member) = group.members.get(&owner.to_string()) else {
                continue;
            };
            if !matches!(
                member.state,
                MemberStatus::Active | MemberStatus::Invited | MemberStatus::PendingAdminApproval
            ) {
                continue;
            }
            let candidate = Self::hosted_group_candidate(owner, &group, LookupSection::Relation, None);
            if matches(&candidate.did, candidate.name.as_deref()) {
                out.push(candidate);
            }
        }
        for joined in self.joined_groups(owner).await? {
            if out.iter().any(|c| c.did == joined.group_did) || !matches(&joined.group_did, None) {
                continue;
            }
            out.push(LookupCandidate {
                did: joined.group_did.clone(),
                kind: LookupKind::Group,
                section: LookupSection::Relation,
                name: None,
                avatar: None,
                note: None,
                reachability: Reachability {
                    state: ReachabilityState::Routable,
                    zone: None,
                    reason: None,
                },
                relation: LookupRelation {
                    group_state: Some("active".into()),
                    ..Default::default()
                },
                group: Some(LookupGroupInfo {
                    hosted_here: false,
                    ..Default::default()
                }),
            });
        }
        Ok(out)
    }

    /// Groups of this Zone the owner is not in yet but may ask to join (any
    /// policy but invite-only), whose name or DID contains the keyword.
    async fn joinable_zone_groups(&self, owner: &DID, keyword: &str) -> Result<Vec<LookupCandidate>> {
        let keyword = keyword.trim().to_lowercase();
        if keyword.is_empty() {
            return Ok(vec![]);
        }
        let mut out = Vec::new();
        for group in self.groups.list().await? {
            if group.lifecycle != "active" || group.blocked(owner) {
                continue;
            }
            let participating = group.members.get(&owner.to_string()).is_some_and(|m| {
                matches!(
                    m.state,
                    MemberStatus::Active | MemberStatus::Invited | MemberStatus::PendingAdminApproval
                )
            });
            let joinable = group
                .config()
                .is_ok_and(|c| c.membership.join_policy != "invite_only");
            if participating || !joinable {
                continue;
            }
            let candidate = Self::hosted_group_candidate(owner, &group, LookupSection::Zone, None);
            if candidate.did.to_string().to_lowercase().contains(&keyword)
                || candidate
                    .name
                    .as_deref()
                    .is_some_and(|name| name.to_lowercase().contains(&keyword))
            {
                out.push(candidate);
            }
        }
        Ok(out)
    }

    /// The input itself as one object: a contact, a group hosted here, a DID
    /// of this Zone, or whatever the name service says.
    async fn resolve_input(
        &self,
        owner: &DID,
        did: &DID,
        invite: Option<String>,
    ) -> Result<std::result::Result<LookupCandidate, LookupError>> {
        if let Some(group) = self.groups.load(did).await?.filter(|g| g.lifecycle != "deleted") {
            return Ok(Ok(Self::hosted_group_candidate(
                owner,
                &group,
                LookupSection::Resolved,
                invite,
            )));
        }
        if let Some(contact) = self
            .contact_mgr
            .get_contact(
                self.contact_mgr
                    .resolve_canonical_did(did.clone(), Some(owner.clone()))
                    .await?,
                Some(owner.clone()),
            )
            .await?
            .filter(|contact| self.contact_visible(Some(owner), contact))
        {
            let mut candidate = self.contact_candidate(owner, &contact).await?;
            // Inferred contacts start with their DID as the address-book name.
            let contact_id = contact.did.to_string();
            let person = matches!(candidate.kind, LookupKind::User | LookupKind::Agent);
            if person {
                candidate.name = candidate.name.filter(|name| name.trim() != contact_id);
            }
            let needs_name = person && candidate.name.is_none();
            let needs_route = candidate.reachability.state == ReachabilityState::Unknown;
            if needs_name || needs_route {
                let profile = self.directory.get().describe(&contact.did, false).await;
                if let Some(public) = profile.as_ref().ok().filter(|p| {
                    needs_name && matches!(p.kind, LookupKind::User | LookupKind::Agent)
                }) {
                    candidate.name = public.name.clone().filter(|name| name.trim() != contact_id);
                    if candidate.avatar.is_none() {
                        candidate.avatar = public.avatar.clone();
                    }
                }
                if needs_route {
                    candidate.reachability = Self::directory_reachability(profile.map(|p| p.zone));
                }
            }
            return Ok(Ok(candidate));
        }
        let profile = self.directory.get().describe(did, false).await;
        if self.is_local_recipient(did) {
            let agent = self
                .token_verifier
                .get()
                .is_zone_agent(did)
                .await
                .unwrap_or(false);
            let profile = profile.ok();
            return Ok(Ok(LookupCandidate {
                did: did.clone(),
                kind: if agent { LookupKind::Agent } else { profile.as_ref().map(|p| p.kind).unwrap_or(LookupKind::User) },
                section: LookupSection::Resolved,
                name: profile.as_ref().and_then(|p| p.name.clone()),
                avatar: profile.as_ref().and_then(|p| p.avatar.clone()),
                note: None,
                reachability: self.cheap_reachability(did),
                relation: self.relation_of(owner, None, did).await?,
                group: None,
            }));
        }
        let profile = match profile {
            Ok(profile) => profile,
            Err(DirectoryError::NotFound(reason)) => return Ok(Err(lookup_error("not-found", reason))),
            Err(error @ (DirectoryError::Unavailable(_) | DirectoryError::Timeout)) => {
                return Ok(Err(lookup_error("unreachable", error.to_string())))
            }
        };
        let reachability = Self::directory_reachability(Ok(profile.zone));
        let mut relation = self.relation_of(owner, None, did).await?;
        if profile.kind == LookupKind::Group {
            relation.group_state = self
                .remote_group_state(owner, did)
                .await?
                .map(str::to_owned);
        }
        Ok(Ok(LookupCandidate {
            did: did.clone(),
            kind: profile.kind,
            section: LookupSection::Resolved,
            name: profile.name,
            avatar: profile.avatar,
            note: None,
            reachability: reachability.clone(),
            relation,
            group: (profile.kind == LookupKind::Group).then(|| LookupGroupInfo {
                invite,
                hosted_here: false,
                host: reachability.zone,
                ..Default::default()
            }),
        }))
    }

    pub(crate) async fn contact_lookup(&self, owner: &DID, req: ContactLookupReq) -> Result<LookupResult> {
        let limit = req
            .limit
            .unwrap_or(DEFAULT_LOOKUP_LIMIT)
            .clamp(1, MAX_LOOKUP_LIMIT);
        let input = req.input.trim().to_string();
        let parsed = parse_lookup_input(&input);
        let input_kind = match &parsed {
            Ok(ParsedInput::Empty) => LookupInputKind::Empty,
            Ok(ParsedInput::Text) | Err(_) => LookupInputKind::Text,
            Ok(ParsedInput::Did(_)) => LookupInputKind::Did,
            Ok(ParsedInput::Name(_)) => LookupInputKind::Name,
            Ok(ParsedInput::Invite(..)) => LookupInputKind::InviteLink,
        };
        let mut candidates: Vec<LookupCandidate> = Vec::new();
        let mut error = None;

        let keyword = match &parsed {
            Ok(ParsedInput::Empty) => Some(None),
            Ok(ParsedInput::Text) | Ok(ParsedInput::Name(_)) => Some(Some(input.clone())),
            _ => None,
        };
        if let Some(keyword) = keyword {
            let contacts = self
                .contact_mgr
                .list_contacts(
                    ContactQuery {
                        keyword: keyword.clone(),
                        limit: Some(MAX_LOOKUP_LIMIT),
                        ..Default::default()
                    },
                    Some(owner.clone()),
                )
                .await?;
            for contact in contacts.iter().filter(|c| &c.did != owner) {
                candidates.push(self.contact_candidate(owner, contact).await?);
            }
            candidates.extend(self.relation_groups(owner, keyword.as_deref()).await?);
            if let Some(keyword) = keyword.as_deref() {
                candidates.extend(self.joinable_zone_groups(owner, keyword).await?);
            }
        }

        // A bare name that already names someone the owner knows is that
        // person; only a full `did:` asks the name service regardless.
        let known_name = |candidates: &[LookupCandidate]| {
            let wanted = input.to_lowercase();
            candidates.iter().any(|c| {
                c.name.as_deref().is_some_and(|n| n.to_lowercase() == wanted)
                    || c.did.id.to_lowercase() == wanted
                    || c.did.id.to_lowercase().starts_with(&format!("{wanted}."))
            })
        };
        let target = match &parsed {
            Ok(ParsedInput::Name(_)) if known_name(&candidates) => None,
            Ok(ParsedInput::Did(did)) | Ok(ParsedInput::Name(did)) => Some((did.clone(), None)),
            Ok(ParsedInput::Invite(did, invite)) => Some((did.clone(), Some(invite.clone()))),
            Err(e) => {
                error = Some(e.clone());
                None
            }
            _ => None,
        };
        if let Some((did, invite)) = target {
            match self.resolve_input(owner, &did, invite).await? {
                Ok(resolved) => {
                    candidates.retain(|c| c.did != resolved.did);
                    candidates.insert(0, resolved);
                }
                Err(e) => {
                    // A name that also matched local people is reported only
                    // when nothing else was found.
                    let named = matches!(parsed, Ok(ParsedInput::Name(_)));
                    if !(named && !candidates.is_empty()) {
                        error = Some(e);
                    }
                }
            }
        }

        if let Some(kinds) = req.kinds.as_ref().filter(|k| !k.is_empty()) {
            candidates.retain(|c| kinds.contains(&c.kind));
        }
        let rank = |section: LookupSection| match section {
            LookupSection::Resolved => 0,
            LookupSection::Relation => 1,
            LookupSection::Zone => 2,
        };
        candidates.sort_by_key(|c| rank(c.section));
        let mut seen = std::collections::HashSet::new();
        candidates.retain(|c| seen.insert(c.did.to_string()));
        candidates.truncate(limit);
        Ok(LookupResult {
            input,
            input_kind,
            candidates,
            error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_are_classified() {
        assert_eq!(parse_lookup_input("  ").unwrap(), ParsedInput::Empty);
        assert_eq!(parse_lookup_input("Bob Chen").unwrap(), ParsedInput::Text);
        assert_eq!(
            parse_lookup_input("bob").unwrap(),
            ParsedInput::Name(DID::new("bns", "bob"))
        );
        assert_eq!(
            parse_lookup_input("alice.example.com").unwrap(),
            ParsedInput::Name(DID::new("web", "alice.example.com"))
        );
        assert_eq!(
            parse_lookup_input("did:web:g.example.com?invite=t1").unwrap(),
            ParsedInput::Invite(DID::new("web", "g.example.com"), "t1".into())
        );
        assert_eq!(
            parse_lookup_input("https://zone.example/messagehub?group=did:web:g.zone.example&invite=t2")
                .unwrap(),
            ParsedInput::Invite(DID::new("web", "g.zone.example"), "t2".into())
        );
        assert_eq!(parse_lookup_input("did:x").unwrap_err().code, "invalid-input");
        assert_eq!(parse_lookup_input("a?b=1").unwrap_err().code, "invalid-input");
    }

    #[test]
    fn origin_urls_and_bridge_domains_resolve_to_canonical_dids() {
        for input in [
            "https://lurenpluto.web3.buckyos.ai",
            "http://lurenpluto.web3.buckyos.ai/",
            "https://lurenpluto.web3.buckyos.ai:443/",
            "http://lurenpluto.web3.buckyos.ai:80/",
            "  https://LURENPLUTO.web3.buckyos.ai/  ",
            "lurenpluto.web3.buckyos.ai",
        ] {
            assert_eq!(
                parse_lookup_input(input).unwrap(),
                ParsedInput::Name(DID::new("bns", "lurenpluto")),
                "{input}"
            );
        }
        for input in ["https://example.com", "https://example.com/"] {
            assert_eq!(
                parse_lookup_input(input).unwrap(),
                ParsedInput::Name(DID::new("web", "example.com"))
            );
        }
        for host in ["notweb3.buckyos.ai", "web3.buckyos.ai"] {
            assert_eq!(
                parse_lookup_input(&format!("https://{host}/")).unwrap(),
                ParsedInput::Name(DID::new("web", host))
            );
        }
        assert_eq!(
            parse_lookup_input("did:web:lurenpluto.web3.buckyos.ai").unwrap(),
            ParsedInput::Did(DID::new("web", "lurenpluto.web3.buckyos.ai"))
        );
    }

    #[test]
    fn unsupported_urls_report_invalid_input() {
        for input in [
            "https://",
            "ftp://lurenpluto.web3.buckyos.ai",
            "https://user:password@lurenpluto.web3.buckyos.ai",
            "https://lurenpluto.web3.buckyos.ai:8443",
            "https://lurenpluto.web3.buckyos.ai/profile",
            "https://lurenpluto.web3.buckyos.ai?user=lurenpluto",
            "https://lurenpluto.web3.buckyos.ai/#profile",
        ] {
            assert_eq!(
                parse_lookup_input(input).unwrap_err().code,
                "invalid-input",
                "{input}"
            );
        }
    }
}
