//! Cross-node objects of the HomeStation architecture (v0.6 §5, §16.5, E01–E17) and the
//! rules every receiver applies before trusting them. Wire names follow the architecture
//! examples; implementation choices for the items left open in §21 are listed in
//! `design/homestation/HomeStation 协议与实现.md`.

use ndn_lib::{build_named_object_by_json, ObjId};
pub use ndn_lib::{
    feed_tag_dimension, feed_tag_value, is_http_url, validate_feed_mentions, validate_feed_user_status, FeedAct,
    FeedCommentType, FeedContent, FeedContentType, FeedKind, FeedMediaPart, FeedMentions, FeedObject, FeedReference,
    FeedSource, FeedUserStatus, FEED_MAX_MEDIA_PARTS, FEED_MAX_SOURCE_NAME, FEED_MAX_TAG_CHARS, FEED_TAG_LIMITS,
    OBJ_TYPE_EVENT, OBJ_TYPE_FEED, OBJ_TYPE_FOOTPRINT, OBJ_TYPE_MAIL, OBJ_TYPE_ORDER, OBJ_TYPE_PRODUCT,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const OBJ_TYPE_HEAD: &str = "cyfhead";
pub const OBJ_TYPE_FOLLOW: &str = "cyfollow";
pub const OBJ_TYPE_EVALUATION: &str = "cyfeval";
pub const OBJ_TYPE_CONSUMPTION: &str = "cyfproof";
pub const OBJ_TYPE_FILE: &str = ndn_lib::OBJ_TYPE_FILE;
pub const OBJ_TYPE_DIR: &str = ndn_lib::OBJ_TYPE_DIR;

/// Largest dispatched object body (the CYFS named-inbox default).
pub const MAX_OBJECT_BYTES: usize = 65536;

pub const NS_FEED: &str = "feed";
pub const NS_REACTIONS: &str = "reactions";
pub const NS_FOLLOWS: &str = "follows";

/// HomeStation's reading of a FeedObject (`CYFS 标准对象` §18; the type and its rules are ndn-lib's).
pub trait FeedObjectExt {
    /// [`FeedObject::comment_target`] in `type:hex` form, the storage key.
    fn comment_target_key(&self) -> Option<String>;
    /// Every ObjId this object fixes as its content: wrapped object, cover, media parts.
    fn content_parts(&self) -> Vec<String>;
    fn search_text(&self) -> String;
    fn to_value(&self) -> Value;
}

impl FeedObjectExt for FeedObject {
    fn comment_target_key(&self) -> Option<String> {
        self.comment_target().map(normalize_obj_id)
    }

    fn content_parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if let Some(wraps) = &self.wraps {
            parts.push(normalize_obj_id(wraps));
        }
        if let Some(content) = &self.content {
            if let Some(cover) = &content.cover {
                parts.push(normalize_obj_id(cover));
            }
            for media in &content.media {
                parts.push(normalize_obj_id(&media.object));
            }
        }
        parts
    }

    fn search_text(&self) -> String {
        let mut text = String::new();
        if let Some(content) = &self.content {
            for value in [&content.title, &content.summary, &content.text].into_iter().flatten() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(value);
            }
        }
        text
    }

    fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("feed object serializes")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeadState {
    Active,
    Withdrawn,
}

impl HeadState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Withdrawn => "withdrawn",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }
}

/// Entry state (§5.4, §16.5): an independent signed object, not a `PathObject`.
/// `publisher` names the entry controller whose namespace the entry lies in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedHead {
    pub kind: String,
    pub publisher: String,
    pub entry: String,
    pub seq: u64,
    pub state: HeadState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    pub updated_at_ms: u64,
}

pub const HEAD_KIND: &str = "feed_head";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowTarget {
    pub publisher: String,
    pub stream: String,
}

/// Follow declaration (E17): signed by the follower, written to its own stream with the
/// followed person as the only audience; validity is the Head of its entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FollowDeclaration {
    pub kind: String,
    pub publisher: String,
    pub iat: u64,
    pub entry: String,
    pub target: FollowTarget,
}

pub const FOLLOW_KIND: &str = "follow";

/// Proof of consumption (§11.3): a voluntary signed statement about one concrete version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConsumptionProof {
    pub kind: String,
    pub publisher: String,
    pub iat: u64,
    pub target: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    pub receiver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreement: Option<String>,
    pub nonce: String,
}

pub const CONSUMPTION_KIND: &str = "consumption_proof";

/// `type:hex` form used inside objects and as storage key; ObjIds may arrive in base32.
pub fn normalize_obj_id(value: &str) -> String {
    match ObjId::new(value) {
        Ok(id) => id.to_string(),
        Err(_) => value.to_string(),
    }
}

pub fn parse_obj_id(value: &str) -> Result<ObjId, String> {
    let id = ObjId::new(value).map_err(|e| format!("invalid ObjId {value:?}: {e}"))?;
    if id.obj_type.is_empty() || id.obj_hash.len() != 32 {
        return Err(format!("invalid ObjId {value:?}"));
    }
    Ok(id)
}

pub fn obj_id_of(obj_type: &str, claims: &Value) -> Result<(String, String), String> {
    let jcs = serde_jcs_string(obj_type, claims)?;
    let (id, _) = build_named_object_by_json(obj_type, claims);
    Ok((id.to_string(), jcs))
}

/// The locked ndn-lib silently hashes `{}` when canonicalization fails; refuse such values.
/// HomeStation's own objects are integer only. A `cyfile` is a CYFS standard object whose
/// common meta (`geo`, `exposure`) holds floats, and so does a `cyevent`'s `place.geo`.
fn serde_jcs_string(obj_type: &str, value: &Value) -> Result<String, String> {
    fn check(value: &Value, floats_allowed: bool) -> Result<(), String> {
        match value {
            Value::Number(n) if n.as_f64().is_some_and(|f| !f.is_finite()) => Err("non-finite number".into()),
            Value::Number(n) if n.is_f64() && !floats_allowed => Err("floating point numbers are not allowed in objects".into()),
            Value::Array(items) => items.iter().try_for_each(|item| check(item, floats_allowed)),
            Value::Object(map) => map.values().try_for_each(|item| check(item, floats_allowed)),
            _ => Ok(()),
        }
    }
    check(value, matches!(obj_type, OBJ_TYPE_FILE | OBJ_TYPE_EVENT | OBJ_TYPE_FOOTPRINT))?;
    let (_, jcs) = build_named_object_by_json("x", value);
    if jcs == "{}" && value.as_object().is_none_or(|m| !m.is_empty()) {
        return Err("object cannot be canonicalized".into());
    }
    Ok(jcs)
}

pub fn obj_type_of(id: &str) -> Option<String> {
    ObjId::new(id).ok().map(|id| id.obj_type)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryNamespace {
    Feed,
    Reactions,
    Follows,
}

impl EntryNamespace {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Feed => NS_FEED,
            Self::Reactions => NS_REACTIONS,
            Self::Follows => NS_FOLLOWS,
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            NS_FEED => Some(Self::Feed),
            NS_REACTIONS => Some(Self::Reactions),
            NS_FOLLOWS => Some(Self::Follows),
            _ => None,
        }
    }
}

/// Path segment of the zone feed list (§4.6). Usernames may not contain `~`, so it cannot
/// collide with a user's home.
pub const ZONE_FEED: &str = "~zone";

/// Where a publisher's HomeStation lives: a zone and the user's segment under `/home/`.
/// A zone serves every one of its users; each user has an own stream and inbox (§4.4).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HomeRef {
    pub zone: String,
    pub user: String,
}

impl HomeRef {
    pub fn new(zone: &str, user: &str) -> Self {
        Self { zone: zone.trim_end_matches('.').to_ascii_lowercase(), user: user.to_string() }
    }

    /// `https://<zone>/home/<user>`: the default Object URL, also across zones (design/key url.md §6).
    pub fn base(&self) -> String {
        format!("https://{}/home/{}", self.zone, self.user)
    }

    /// The current-zone alias `obj://homestation/home/<user>[/<rest>]`.
    pub fn obj_url(&self, rest: &str) -> String {
        let rest = rest.trim_matches('/');
        if rest.is_empty() {
            format!("obj://homestation/home/{}", self.user)
        } else {
            format!("obj://homestation/home/{}/{}", self.user, rest)
        }
    }

    pub fn stream(&self) -> String {
        format!("{}/feed", self.base())
    }

    pub fn inbox(&self) -> String {
        format!("{}/inbox", self.base())
    }

    pub fn entry(&self, namespace: EntryNamespace, key: &str) -> String {
        format!("{}/{}/@/{}", self.base(), namespace.as_str(), key)
    }

    /// HTTP path on the zone origin: `/home/<user>/<rest>`.
    pub fn path(&self, rest: &str) -> String {
        format!("/home/{}/{}", self.user, rest.trim_start_matches('/'))
    }
}

/// A user segment: a zone username (`[A-Za-z0-9_.-]`) or the zone feed list.
pub fn valid_user_segment(user: &str) -> bool {
    user == ZONE_FEED
        || (!user.is_empty()
            && user.len() <= 64
            && user.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
            && user != "."
            && user != "..")
}

/// A mutable entry: a path under the publisher's home (`https://<zone>/home/<user>/...`), or a
/// content DID (E08).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryRef {
    Path { home: HomeRef, namespace: EntryNamespace, key: String },
    Did(String),
}

impl EntryRef {
    pub fn parse(entry: &str) -> Result<Self, String> {
        if entry.starts_with("did:") {
            let parts: Vec<&str> = entry.splitn(3, ':').collect();
            if parts.len() != 3 || parts[1].is_empty() || parts[2].is_empty() {
                return Err(format!("invalid entry DID {entry:?}"));
            }
            return Ok(Self::Did(entry.to_string()));
        }
        let rest = entry.strip_prefix("https://").or_else(|| entry.strip_prefix("cyfs://")).ok_or_else(|| format!("entry must be an https URL or DID: {entry:?}"))?;
        let (zone, path) = rest.split_once('/').ok_or_else(|| format!("entry has no path: {entry:?}"))?;
        let zone = zone.to_ascii_lowercase();
        if zone.is_empty() || zone.contains(':') {
            return Err(format!("invalid entry zone {entry:?}"));
        }
        let mut segments = path.split('/');
        let (home, user, ns, at, key) = (segments.next(), segments.next(), segments.next(), segments.next(), segments.next());
        let user = user.unwrap_or_default();
        if home != Some("home") || at != Some("@") || segments.next().is_some() || !valid_user_segment(user) || user == ZONE_FEED {
            return Err(format!("entry must look like https://<zone>/home/<user>/<namespace>/@/<key>: {entry:?}"));
        }
        let namespace = ns.and_then(EntryNamespace::parse).ok_or_else(|| format!("unknown entry namespace in {entry:?}"))?;
        let key = key.unwrap_or_default();
        if !valid_entry_key(key) {
            return Err(format!("invalid entry key in {entry:?}"));
        }
        Ok(Self::Path { home: HomeRef::new(&zone, user), namespace, key: key.to_string() })
    }

    pub fn zone(&self) -> Option<&str> {
        match self {
            Self::Path { home, .. } => Some(&home.zone),
            Self::Did(_) => None,
        }
    }

    pub fn home(&self) -> Option<&HomeRef> {
        match self {
            Self::Path { home, .. } => Some(home),
            Self::Did(_) => None,
        }
    }
}

pub fn valid_entry_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        && key != "."
        && key != ".."
}

pub fn digest32(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            hasher.update(b"\n");
        }
        hasher.update(part.as_bytes());
    }
    hex::encode(&hasher.finalize()[..16])
}

/// Interaction-key digest (§12.4): deterministic from (interactor DID, target version, type),
/// so the same interaction always lands on the same entry of the interactor's stream.
pub fn reaction_key(publisher: &str, target: &str, comment_type: FeedCommentType) -> String {
    let target = normalize_obj_id(target);
    format!(
        "{}-{}",
        comment_type.as_str(),
        digest32(&["homestation/reaction/v1", publisher, &target, comment_type.as_str()])
    )
}

pub fn follow_key(publisher: &str, followed: &str) -> String {
    format!("f-{}", digest32(&["homestation/follow/v1", publisher, followed]))
}

fn check_obj_ref(field: &str, value: &str) -> Result<(), String> {
    if value.contains("://") {
        return Err(format!("{field} must be an ObjId, not a URL (§5.5)"));
    }
    parse_obj_id(value).map(|_| ()).map_err(|e| format!("{field}: {e}"))
}

/// The rules of the standard object (ndn-lib) plus HomeStation's own: an entry is a path under
/// the publisher's home or a content DID (E08). Namespace ownership of the entry needs a
/// directory and is checked by the verifier.
pub fn validate_feed_object(obj: &FeedObject) -> Result<(), String> {
    obj.validate().map_err(ndn_message)?;
    if let Some(entry) = &obj.entry {
        EntryRef::parse(entry)?;
    }
    Ok(())
}

/// The message of an ndn-lib error without its kind prefix.
pub fn ndn_message(error: ndn_lib::NdnError) -> String {
    match error {
        ndn_lib::NdnError::InvalidData(message) | ndn_lib::NdnError::DecodeError(message) => message,
        other => other.to_string(),
    }
}

pub fn validate_head(head: &FeedHead) -> Result<(), String> {
    if head.kind != HEAD_KIND {
        return Err("not a feed_head".into());
    }
    if !head.publisher.starts_with("did:") {
        return Err("head publisher must be a DID".into());
    }
    EntryRef::parse(&head.entry)?;
    if head.seq == 0 {
        return Err("head seq starts at 1".into());
    }
    match (head.state, &head.current) {
        (HeadState::Active, None) => Err("an active head names its current version".into()),
        (HeadState::Withdrawn, Some(_)) => Err("a withdrawn head points at no version".into()),
        (_, Some(current)) => check_obj_ref("current", current),
        _ => Ok(()),
    }
}

pub fn validate_follow(follow: &FollowDeclaration) -> Result<(), String> {
    if follow.kind != FOLLOW_KIND {
        return Err("not a follow declaration".into());
    }
    if !follow.publisher.starts_with("did:") || !follow.target.publisher.starts_with("did:") {
        return Err("follow publisher and target must be DIDs".into());
    }
    match EntryRef::parse(&follow.entry)? {
        EntryRef::Path { namespace: EntryNamespace::Follows, .. } => Ok(()),
        _ => Err("a follow declaration lives in the follows namespace".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn objid(n: u8) -> String {
        ObjId::new_by_raw("cyfile".into(), vec![n; 32]).to_string()
    }

    #[test]
    fn entry_urls_round_trip() {
        let home = HomeRef::new("Example.org", "alice");
        let url = home.entry(EntryNamespace::Feed, "garden-0001");
        assert_eq!(url, "https://example.org/home/alice/feed/@/garden-0001");
        assert_eq!(home.stream(), "https://example.org/home/alice/feed");
        assert_eq!(home.inbox(), "https://example.org/home/alice/inbox");
        assert_eq!(home.obj_url("feed"), "obj://homestation/home/alice/feed");
        assert_eq!(home.path("objects/x"), "/home/alice/objects/x");
        let parsed = EntryRef::parse(&url).unwrap();
        assert_eq!(parsed.zone(), Some("example.org"));
        assert_eq!(parsed.home(), Some(&home));
        assert!(EntryRef::parse("https://example.org/home/feed/@/garden").is_err());
        assert!(EntryRef::parse("https://example.org/home/alice/feed/garden").is_err());
        assert_eq!(EntryRef::parse("cyfs://example.org/home/alice/feed/@/x").unwrap(), EntryRef::parse("https://example.org/home/alice/feed/@/x").unwrap());
        for other in ["https://other.org/home/alice/feed/@/x", "https://example.org/home/bob/feed/@/x", "https://example.org/home/alice/follows/@/x", "https://example.org/home/alice/feed/@/y"] {
            assert_ne!(EntryRef::parse("cyfs://example.org/home/alice/feed/@/x").unwrap(), EntryRef::parse(other).unwrap());
        }
        assert!(EntryRef::parse("cyfs://example.org/home/alice/feed/@/a/b").is_err());
        assert!(EntryRef::parse("cyfs://example.org:80/home/alice/feed/@/x").is_err());
        assert!(EntryRef::parse("http://example.org/home/alice/feed/@/x").is_err());
        assert!(EntryRef::parse("obj://homestation/home/alice/feed/@/x").is_err());
        assert!(EntryRef::parse("https://example.org/home/alice/feed/@/a/b").is_err());
        assert!(EntryRef::parse("https://example.org/home/~zone/feed/@/x").is_err());
        assert!(EntryRef::parse("https://example.org/home/a%2Fb/feed/@/x").is_err());
        assert!(matches!(EntryRef::parse("did:bns:plant-stand").unwrap(), EntryRef::Did(_)));
    }

    #[test]
    fn reaction_key_is_deterministic_and_typed() {
        let a = reaction_key("did:bns:bob", &objid(1), FeedCommentType::Like);
        let b = reaction_key("did:bns:bob", &ObjId::new(&objid(1)).unwrap().to_base32(), FeedCommentType::Like);
        assert_eq!(a, b);
        assert!(a.starts_with("like-"));
        assert_ne!(a, reaction_key("did:bns:bob", &objid(1), FeedCommentType::Repost));
        assert_ne!(a, reaction_key("did:bns:carol", &objid(1), FeedCommentType::Like));
        assert!(valid_entry_key(&a));
    }

    #[test]
    fn urls_are_not_content_references() {
        let mut obj: FeedObject = serde_json::from_value(json!({
            "kind": "post", "publisher": "did:bns:alice", "iat": 1,
            "content": { "type": "image", "media": [{ "object": "https://cdn.example/a.png" }] }
        }))
        .unwrap();
        assert!(validate_feed_object(&obj).unwrap_err().contains("not a URL"));
        obj.content.as_mut().unwrap().media[0].object = objid(2);
        validate_feed_object(&obj).unwrap();
        obj.link = Some("ftp://example.org".into());
        assert!(validate_feed_object(&obj).is_err());
    }

    #[test]
    fn comment_shapes() {
        let like: FeedObject = serde_json::from_value(json!({
            "kind": "comment", "comment_type": "like", "publisher": "did:bns:bob", "iat": 1,
            "references": [{ "relation": "comment_on", "object_id": objid(3) }]
        }))
        .unwrap();
        validate_feed_object(&like).unwrap();
        assert_eq!(like.comment_target_key(), Some(objid(3)));
        let repost: FeedObject = serde_json::from_value(json!({
            "kind": "comment", "comment_type": "repost", "publisher": "did:bns:bob", "iat": 1, "wraps": objid(3)
        }))
        .unwrap();
        validate_feed_object(&repost).unwrap();
        assert_eq!(repost.comment_target_key(), Some(objid(3)));
        let bad_quote: FeedObject = serde_json::from_value(json!({
            "kind": "comment", "comment_type": "quote", "publisher": "did:bns:bob", "iat": 1, "wraps": objid(3)
        }))
        .unwrap();
        assert!(validate_feed_object(&bad_quote).is_err());
    }

    #[test]
    fn tags_by_dimension_mentions_and_status() {
        let mut obj: FeedObject = serde_json::from_value(json!({ "kind": "post", "publisher": "did:bns:alice", "iat": 1, "content": { "type": "text", "text": "hi" } })).unwrap();
        assert_eq!((feed_tag_dimension("person:Ann"), feed_tag_dimension("place:LA"), feed_tag_dimension("garden")), ("person", "place", "topic"));
        assert_eq!((feed_tag_value("place:Los Angeles"), feed_tag_value("garden")), ("Los Angeles", "garden"));
        obj.tags = (0..16).map(|i| format!("t{i}")).chain((0..16).map(|i| format!("person:p{i}"))).chain((0..4).map(|i| format!("place:l{i}"))).collect();
        validate_feed_object(&obj).unwrap();
        obj.tags.push("place:one more".into());
        assert_eq!(validate_feed_object(&obj).unwrap_err(), "at most 4 place tags");
        obj.tags = vec!["t".repeat(65)];
        assert!(validate_feed_object(&obj).is_err());
        obj.tags = vec!["person:".into()];
        assert!(validate_feed_object(&obj).is_err());
        obj.tags = vec![];
        obj.mentions = Some(FeedMentions { dids: vec!["did:bns:bob".into(), "did:bns:bob".into()] });
        assert!(validate_feed_object(&obj).is_err(), "distinct");
        obj.mentions = Some(FeedMentions { dids: (0..21).map(|i| format!("did:bns:u{i}")).collect() });
        assert!(validate_feed_object(&obj).is_err(), "at most 20");
        obj.mentions = Some(FeedMentions { dids: vec!["did:bns:bob".into()] });
        validate_feed_object(&obj).unwrap();
        assert!(obj.mentions_did("did:bns:bob") && !obj.mentions_did("did:bns:carol"));
        let content = obj.content.as_mut().unwrap();
        content.user_status = Some(FeedUserStatus { preset: None, text: Some(" ".into()) });
        assert!(validate_feed_object(&obj).is_err(), "a status says something");
        obj.content.as_mut().unwrap().user_status = Some(FeedUserStatus { preset: Some("swimming".into()), text: Some("在泳池".repeat(14)) });
        assert!(validate_feed_object(&obj).is_err(), "at most 40 characters");
        obj.content.as_mut().unwrap().user_status = Some(FeedUserStatus { preset: Some("swimming".into()), text: None });
        validate_feed_object(&obj).unwrap();
        assert_eq!(obj.to_value()["content"]["user_status"], json!({ "preset": "swimming" }));
    }

    #[test]
    fn head_shapes() {
        let mut head = FeedHead {
            kind: HEAD_KIND.into(),
            publisher: "did:bns:alice".into(),
            entry: HomeRef::new("example.org", "alice").entry(EntryNamespace::Feed, "p1"),
            seq: 1,
            state: HeadState::Active,
            current: Some(objid(4)),
            updated_at_ms: 1,
        };
        validate_head(&head).unwrap();
        head.state = HeadState::Withdrawn;
        assert!(validate_head(&head).is_err());
        head.current = None;
        validate_head(&head).unwrap();
    }

    #[test]
    fn object_ids_are_stable_and_reject_floats() {
        let (a, _) = obj_id_of(OBJ_TYPE_FEED, &json!({ "b": 1, "a": "x" })).unwrap();
        let (b, _) = obj_id_of(OBJ_TYPE_FEED, &json!({ "a": "x", "b": 1 })).unwrap();
        assert_eq!(a, b);
        assert!(a.starts_with("cyfeed:"));
        assert!(obj_id_of(OBJ_TYPE_FEED, &json!({ "a": 0.5 })).is_err());
        // Except the common meta of a standard `cyfile`, hashed as Rust and the SDK both do.
        let (file, _) = obj_id_of(OBJ_TYPE_FILE, &json!({ "geo": { "lat": 34.9949 }, "create_time": 0, "last_update_time": 0 })).unwrap();
        assert!(file.starts_with("cyfile:"));
    }

    // Written by the helper, with floats that hold whole numbers: serde_json prints `2.0`
    // but JCS writes `2`. The ObjId is the one the SDK computes for the same object.
    #[test]
    fn a_cyfile_with_common_meta_has_the_sdks_object_id() {
        let mut file = ndn_lib::FileObject::new("a.jpg".to_string(), 3, "mix256:00".to_string());
        file.apply_media_meta(&ndn_lib::MediaMeta {
            mime: Some("image/jpeg".to_string()),
            width: Some(10),
            height: Some(20),
            geo: Some(ndn_lib::MediaGeo { lat: 34.9949, lon: -135.7567, alt: Some(-7.5), heading: Some(90.0), accuracy_m: Some(0.0) }),
            exposure: Some(ndn_lib::MediaExposure {
                iso: Some(100),
                f_number: Some(2.0),
                focal_length_mm: Some(50.0),
                exposure_time: Some("1/120".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        });
        let (id, _) = obj_id_of(OBJ_TYPE_FILE, &serde_json::to_value(&file).unwrap()).unwrap();
        assert_eq!(id, "cyfile:fd3c8a8b83f78d4475957c428ef6061c6d2e760ca52c28beac590dfcc3520269");
    }
}
