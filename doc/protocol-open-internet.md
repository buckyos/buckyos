<!-- source: doc/zh_CN/protocol-open-internet.md blob: c6dd5eb6db59eb5b12b3154f6bd6f3d916ed5fd6 -->
# Protocol layer: the Free Internet

The protocol layer of BuckyOS gives a Zone a verifiable identity, names that belong to its owner, and an entry point reachable from the Internet. It consists of three groups of protocols: DID answers "who you are and which key you use", BNS answers "who owns a name and which documents hang under it", and rtcp answers "whether what you connected to is really that device". This article is written for engineers and third-party developers who are new to BuckyOS. After reading it, you should know: what the DIDs of the various subjects in the system look like, where DID Documents live, and how they are resolved and verified; what BNS is currently made of, and how names are registered; what SN does and does not do in all this; and what is already implemented and what is still planned.

## Where trust comes from

For a device at home to be reachable from the Internet, you usually need a DNS provider and a CA certificate, plus a forwarding service when it is behind NAT. BuckyOS still uses these services, but the root of trust is the owner's own key:

- Every subject (owner, Zone, device, user, Agent, app) has a DID. Resolving a DID gives a DID Document, which contains public keys.
- Documents are signed with the owner's key. Where a document is fetched from (BNS, an HTTPS website, DNS, SN, a local cache) does not matter; as long as the client can verify the signature, it can tell whether the document was published by the owner.
- Names, and "who controls a name now", are recorded in BNS smart contracts.
- When connecting to a device, the handshake is done with the device's key (rtcp), instead of trusting only DNS and CAs.

Centralized services still take part in discovery, acceleration and forwarding. By this design, they can make requests fail, but cannot make a client accept a forged document. There are currently two exceptions, both related to SN; see "The role of SN" below.

## Overall structure

```mermaid
flowchart LR
    N["Name<br/>did:bns:alice<br/>did:web:home.example.com"] --> R["Resolver<br/>name-client"]
    R --> S1["BNS contract<br/>(via the BNS resolution service)"]
    R --> S2["Zone resolver<br/>/1.0/identifiers/"]
    R --> S3["HTTPS .well-known"]
    R --> S4["DNS TXT / SN"]
    S1 & S2 & S3 & S4 --> V["Verification<br/>owner signature, time, revocation"]
    V --> D["Trusted DID Document<br/>owner / zone / device / agent / app"]
    D --> U1["Connect to devices over rtcp"]
    D --> U2["Login and cross-Zone authorization"]
    D --> U3["Install apps, verify content"]
```

| Layer | Question it answers | Main implementation |
| --- | --- | --- |
| DID and DID Documents | Who this subject is, what its public key is, who signed the document | `name-lib` (DID and document types) and `name-client` (resolution and verification) in the buckyos-base repository |
| BNS | Who owns a name, and which is the current version of each document type under the name | The BNS contract and the `bns-*` components in the cyfs-gateway repository; SN's BNS proxy |
| rtcp | Whether the connected peer holds the private key of a given device | The rtcp implementation in the cyfs-gateway repository |

## DID: identity

DID (Decentralized Identifier) is the W3C standard format `did:<method>:<identifier>`. BuckyOS uses three methods.

### Three DID methods

| Method | Example | Meaning |
| --- | --- | --- |
| `did:bns` | `did:bns:alice`, `did:bns:ood1.alice` | A name on BNS. Names can be hierarchical; `ood1.alice` is a subname of `alice` |
| `did:web` | `did:web:home.example.com`, `did:web:ood1.home.example.com` | W3C's did:web: the name is a domain, and documents are fetched over HTTPS |
| `did:dev` | `did:dev:<public key x>` | The device public key itself (base64url encoding of the x coordinate of the Ed25519 public key) |

The first two are name DIDs: one resolution is needed to get the public key, and the public key can rotate while the name stays the same. `did:dev` (and `did:key`) are key DIDs: the name is the public key, which neither needs nor can be resolved; the resolver rejects such input outright.

Each kind has its use. Name DIDs let people refer to a subject over the long term, while the devices, keys and addresses behind it can change; key DIDs let both sides of a connection confirm that "the other side holds exactly this private key". So a device's DID Document uses a name DID as its `id` (for example `did:web:ood1.test.buckyos.io`), and the `did:dev:<x>` of the default public key in the document is used where proof of key possession is needed, such as the rtcp handshake and the device logging in to SN.

Friendly names that users type in the UI or on the command line are completed by `DID::from_friendly_name`: one or two segments (`alice`, `app1.alice`) are treated as BNS names, three or more (`app1.example.com`) as domains.

### Subjects and their DIDs

The Zone's DID depends on how the Zone was activated:

- Activated with a BNS name registered on SN: the owner is `did:bns:alice`, and the Zone's DID is also `did:bns:alice`; the owner document and the Zone document hang separately under the same name. The browser address is `alice.web3.buckyos.ai`.
- Activated with your own domain: the owner is still `did:bns:alice`, and the Zone's DID is `did:web:home.example.com`.
- Without SN or BNS, setting up a single-OOD Zone directly on the machine (`buckyos provision activate --domain <domain>`): the DIDs of both the owner and the Zone are `did:web:<domain>`. This path needs a fixed public domain.

The other subjects in the Zone are all subnames of the Zone DID:

| Subject | How the DID is formed | Example | Where the private key is |
| --- | --- | --- | --- |
| Owner | The name chosen at activation | `did:bns:alice` | Derived from the recovery phrase and kept by the owner; the activation page requires backing up the recovery phrase. The same recovery phrase also derives an EVM address, which holds the BNS name |
| Zone | The owner's name, or your own domain | `did:bns:alice`, `did:web:home.example.com` | No private key of its own; the Zone document is signed by the owner |
| Device (node) | `<device name>.<Zone>` | `did:bns:ood1.alice` | Generated on the device and stored under `security/` in the device's local runtime directory |
| Other users in the Zone | `<username>.<Zone>` | `did:web:bob.test.buckyos.io` | Generated and stored by the Zone when the account is created |
| Agent | `<Agent name>.<Zone>` | `did:bns:jarvis.alice` | Stored in system-config at `users/<owner>/agents/<agent_id>/key`. The Agent's runtime cannot read it; when a signature is needed, it calls control-panel's `agent.sign_app_doc` to sign on its behalf, and every signature is logged |
| App | `<app name>.<publisher>` | `did:bns:demo.tester` | The publisher |

An Agent's DID is not the same thing as the app that hosts it: the Agent has its own DID and key, and `AgentSpec` binds it to an app instance to run in (see `src/kernel/buckyos-api/src/app_schema.rs`). When an Agent moves to another node or runtime, its DID stays the same.

### DID Documents

Several documents can hang under one name, distinguished by document type (`doc_type`). A query always gives "DID + document type":

| Document type | Content | Type in code |
| --- | --- | --- |
| `owner` | The owner: name, display name, avatar, public key, bound Zones (`binded_zone_list`), wallet address | `OwnerDocument` |
| `zone` | The Zone: owner, OOD list, access domain, SN, the compact documents of each device | `ZoneDocument` |
| `boot` | The minimal information for booting the Zone: OOD list, SN, owner, expiry time. Kept as small as possible to fit in a DNS TXT record | `ZoneBootDocument` |
| `device` | A device: its Zone and owner, public key, device type, network type (`net_id`), rtcp port | `DeviceDocument`, `DeviceMiniDocument` |
| `info` | Information the device reports at runtime: IP list, CPU, memory, etc. Not signed, not verified | `DeviceInfo` |
| `user` | A user's public profile, merged with the `owner` document for display | `UserProfile` |
| `agent` | An Agent: owner, public key, contact information, ports of the services it offers | `AgentDocument` |
| `app` | The app's metadata document, AppDoc | `AppDoc` |

`AppDoc` is defined in `src/kernel/buckyos-api/src/app_doc.rs`; the other types are defined in `src/name-lib/` of the buckyos-base repository. Because of early naming, many places in the repositories call them `OwnerConfig`, `ZoneConfig` and `DeviceConfig`; they are DID Documents, not ordinary runtime configuration.

The document format follows W3C DID Documents: `@context` contains `https://www.w3.org/ns/did/v1` and BuckyOS's own context, public keys are written in `verificationMethod` (type `Ed25519VerificationKey2020`; the id of the default key is `#main_key`), plus `iat` (issue time) and `exp` (expiry time). A document can be JSON, or a JWT signed with EdDSA. Documents that need to travel over untrusted channels are all JWTs. The resolver uses `iat` to tell newer and older versions of the same document apart (the BNS contract also has its own incrementing version number).

### Resolution

BuckyOS system services and cyfs-gateway use the same resolver: `name-client` in the buckyos-base repository, with the entry points `resolve_did(did, doc_type)` and `resolve_did_ex`, which takes options. It looks for answers in this order:

1. Local locker: fixed answers written by the local administrator or a test framework, similar to `/etc/hosts`.
2. Zone locker: this Zone's resolver, at the local NodeGateway `127.0.0.1:3180`. For the Zone's own names, its answer is final; for names outside the Zone, unless the Zone's management side has registered an answer for the name under `resolver/cache/` in system-config, it answers "no opinion", and the resolver keeps looking.
3. The local cache.
4. Sources registered per DID method, in three tiers: authority, trust and normal. Answers from authoritative sources are adopted directly; normal sources only provide candidates, which are adopted only if they pass verification. No trusted source is registered by default. Documents of type `owner` are only queried from authoritative sources, never from normal ones.

The default source registration is as follows (`register_default_sources` in `name-client`):

| DID method | Authoritative source | Normal sources |
| --- | --- | --- |
| `did:bns` | The BNS resolution service (`BnsProvider`; address from `bns_host` in `machine.json`, default `bns.buckyos.ai`) | The name's HTTPS publication point on the web3 bridge domain, and the resolution interface of the host of the parent name; DNS TXT (only used during this Zone's boot); SN's resolution interface (when `web3_bridge.sn` is configured) |
| `did:web` | The HTTPS publication point on the domain, and the resolution interface of the host of the parent name (`WebProvider`) | DNS TXT (only used during this Zone's boot); SN's resolution interface (when `web3_bridge.sn` is configured) |
| `did:dev`, `did:key` | Not registered, not resolved | — |

All parties serve documents through the same HTTP interface, aligned with W3C DID Resolution:

```text
GET /1.0/identifiers/<did>?type=<doc_type>    Resolution interface, returns a DID Resolution envelope
GET /.well-known/did.json                      did:web-compatible entry point, returns the document of the default type
GET /.well-known/<doc_type>.json               Gets a document by type (BuckyOS extension)
```

In the envelope of the resolution interface, `didDocumentMetadata.buckyos.documentStatus` gives the status: `active`, `missing` (the authority explicitly answers that it was never published), `revoked`, `expired`, `migrated`, etc. The status codes also follow conventions: `200` means there is a document; `404` with `missing` is an authoritative negative answer; `410` means revoked or deleted (`revoked`, `tombstoned`); `503` means this resolver has no opinion on the name, and the client should try another source; key DIDs such as `did:dev` get `400`; for historical version queries with `versionId` or `versionTime`, a party that does not support them returns `501`, and never passes off the current version as a historical one.

Every Zone runs such a resolver. It is attached to the system-config service (`src/kernel/sys_config_service/src/zone_did_resolver.rs`) and served externally through the ZoneGateway, with data from system-config: owner and user documents in `users/<user>/doc`, devices in `devices/<name>/doc` and `devices/<name>/info`, Agent documents taken from the `AgentSpec` in `users/<owner>/agents/<agent_id>/spec`, and the Zone document from `boot/config`. You can query it directly on any node:

```bash
curl 'http://127.0.0.1:3180/1.0/identifiers/did:web:test.buckyos.io?type=zone'
curl 'http://127.0.0.1:3180/1.0/identifiers/did:web:ood1.test.buckyos.io?type=device'
```

### Verification

The resolver verifies each candidate document on its own, and never trusts one just because it "comes from some service":

- Answers from authoritative and trusted sources are exempt from signature verification, but their identity, time and known revocation status are still checked.
- Documents from normal sources must be JWTs and must declare `owner`, and `owner` must equal the "expected owner". The expected owner is taken first from the owner binding given by the authoritative source; for `did:bns`, when the authoritative source gives none, it falls back to the parent name: the owner of `did:bns:ood1.alice` should be `did:bns:alice`. `did:web` has no such fallback. A document cannot establish trust in itself by naming itself as its owner. When a document from a normal source is identical to the latest hash published by the authoritative source, its signature is not verified again.
- Signatures are verified with the owner's key at the time the document was issued, including historical keys that have since been rotated out. So after the owner changes keys, old documents still verify.
- Zone-hosted signatures: documents of the Zone's direct subnames (for example `did:bns:g1.alice`) can also be signed by the Zone's OOD; the signing device's document must have the same owner and the same Zone as the Zone. The trust chain is: owner → OOD device document issued by the owner → subname document. This way the Zone can issue documents for the subnames it hosts, such as groups, without using the owner's private key every time.
- The `info` type (device runtime information) is neither signed nor verified; it is only taken from lockers and the local cache, and is only shared within the Zone.

The verification result records which source the document came from, whether it was signed, and which parent documents it relied on. Verification only says "this document was published by the owner"; whether the peer really holds the private key in the document must be proven separately by the application, for example with the rtcp handshake.

The Agent documents served by the Zone resolver are unsigned JSON. For a `did:web` Zone, the resolution interface is the authoritative source, so other Zones can adopt them directly; for a `did:bns` Zone, Agent documents are not published to BNS, and unsigned documents fetched from normal sources fail verification, so other Zones currently cannot resolve `did:bns:<Agent name>.<owner>`.

Node boot is an exception: it does not resolve the owner document online. `$BUCKYOS_ROOT/etc/node_identity.json`, written at activation, records the owner public key and the Zone DID; this is the node's root of trust. Zone document candidates obtained from the network at boot (including from DNS TXT) are accepted only if they are JWTs that verify with this local public key; updating the owner document requires the maintenance procedure. For details of the boot process, see [Kernel flow: boot](flow-boot.md).

### Public profiles and DID Objects

Where a person is shown, such as in contacts or group member lists, `resolve_user_profile` in `name-client` first resolves the `owner` document, then fetches the public profile of type `user`, merges them and returns the result, noting where each field came from.

DIDs are not only for people and devices. A path-style `did:web` (for example `did:web:myhome.com:devices:cam01`) can identify any object: its DID Document is called a DID Object Card and points to a DID Object Profile, which uses a restricted subset of the W3C Web of Things description to declare the object's properties, actions and events. This way Agents operate on objects that are verified through DIDs and whose capabilities are declared, rather than on arbitrary URLs. `name-lib` has the Card and Profile types, and `name-client` has the corresponding client, `DIDObjectClient`. On the command line, `buckyos obj read` fetches the Card and Profile directly over HTTP and displays them; `buckyos obj call` hands the call to the xcall of the Agent tools, which invokes the action through `DIDObjectClient`.

> **Planned (partly implemented):** The DID Object Protocol is still a draft. What is implemented: resolving Cards and Profiles, reading properties and invoking actions as declared; Profiles can declare events and indexing capability (Index Trait). The event subscription interface only exists in the `agent-did-object-lib` library and is not yet wired to services or commands; `buckyos obj read` does not yet verify the Card's signature when reading.

## BNS: the decentralized name system

BNS is the name system of BuckyOS. It plays a role similar to DNS, but names and control over them are recorded in smart contracts. Its scope is narrow: it only stores facts that must not be rewritten unilaterally by any centralized service.

- Whether a name exists, who owns it, and when it expires.
- Which keys and controllers manage the name.
- The current version, content hash and revocation status of each document type under the name.

Large documents, app packages and the content itself are not stored on BNS; BNS only records their hashes or references, and the actual content is verified by object ID.

### Names and records

Names are label sequences similar to DNS: a top-level name such as `alice`, a subname such as `ood1.alice`, corresponding to the DIDs `did:bns:alice` and `did:bns:ood1.alice`. For each name the contract records:

- Name status: the title holder (an EVM address), the effective owner (the title holder unless someone else is designated), the registration time, the expiry time and the grace period. Names can be renewed, transferred and released.
- authority keys: public keys that can be registered under the name for authentication and signing documents; they can be rotated and revoked.
- controller policies: authorize controllers to perform operations such as publishing documents, which can be restricted by document type and validity period, for example to let SN publish documents on the user's behalf. Operations not authorized to a controller can only be done by the owner.
- Documents: for each document type, one current document and its historical versions; short documents can be stored directly on chain, and long ones as a reference and a hash; documents can be revoked.
- Aliases: when a name migrates to another name, resolution returns `migrated` and the migration target.
- Payment targets: a name can register a payment address, for future payments and revenue sharing.

Device documents do not get their own subnames on BNS; they are registered under the owner's name, in a slot whose document type is the device name (for example `ood1` under `alice`). When the BNS resolution service receives a query that explicitly carries `type=device` (such as `did:bns:ood1.alice?type=device`), it maps it to this slot.

### Components and read/write paths

```mermaid
flowchart LR
    W["Writers<br/>(SN proxy, wallets)"] -- "Signed EVM transactions" --> SRV["bns-server<br/>/kapi/bns"]
    SRV -- "eth_sendRawTransaction" --> C["BNS contract"]
    C -- "Events" --> IDX["bns-indexer<br/>SQLite read projection"]
    IDX --> SRV
    SRV -- "/1.0/identifiers/" --> NC["name-client<br/>BnsProvider"]
```

- The contract (`src/apps/bns/` in the cyfs-gateway repository) is a Solidity implementation on EVM, and the only source of truth of BNS. Write operations are all signed EVM transactions; the contract decides permissions by the signer of the transaction and does not trust the identity the caller claims.
- `bns-indexer` listens for contract events and organizes them into a read projection in SQLite. The projection can be fully rebuilt from on-chain data and is not authoritative state.
- `bns-server` is the read projection plus transaction forwarding: the kRPC interface `/kapi/bns` provides read-only queries of name status, authority keys, documents, events, etc., as well as interfaces for preparing transactions, forwarding signed transactions (`tx.submit_raw`) and querying transaction status. It holds no private keys and does not interpret transaction content. It also provides the HTTP resolution interface `/1.0/identifiers/`, and answers authoritatively only for `did:bns`.
- `bns-client` is the Rust client; `BnsProvider` in `name-client` reads BNS through the HTTP resolution interface.

### Registering a name

Names are currently registered through SN, in a process completed on the activation page:

1. The activation page generates a recovery phrase, derives from it the owner's Ed25519 key and an EVM address, and asks the user to back up the recovery phrase.
2. The user registers an account on SN with an invitation code. SN registers the BNS name in a single transaction: it creates the name and writes the initial owner document and SN's controller policy. The title holder of the name is the EVM address from step 1; no authority key is registered at registration, so the effective owner is also this address. SN pays the transaction fee. SN creates the local account only after the transaction is confirmed.
3. At activation commit, the node publishes the Zone document and the device document (JWTs) to BNS through SN's `bns.publish_document` interface, together with the owner document when it needs updating, and only considers this complete once these documents appear in the read projection.

> **Planned:** The contract already has the following capabilities in full or in part, but there is no complete user-facing entry point for them yet: users writing to BNS directly with their own wallets (the BNS web management interface is currently read-only); user flows for name transfer, renaming and alias migration; changing or revoking SN's publishing authorization; querying historical documents by time through the HTTP resolution interface (it currently returns `501`); purchase receipts, payments and revenue sharing based on names (the contract only has payment targets, no receipt mechanism).

### Relationship with DNS and did:web

BNS names must be reachable from ordinary browsers, so each `did:bns` name corresponds to a web3 bridge domain: `did:bns:alice` corresponds to `alice.web3.buckyos.ai`. The root domain of the bridge is configured in `web3_bridge.bns` in `machine.json`, default `web3.buckyos.ai`. It only determines the conversion between DIDs and domains, and is configured independently of the address of the BNS resolution service (`bns_host`). These bridge domains are answered by SN's DNS service, with answers taken from the documents on BNS and the online status of the devices.

DNS TXT records are another carrier of Zone boot information, used to get the minimal boot material before the Zone's HTTP services are up:

```text
BOOT=<JWT of the boot document>;
PKX=<owner public key x>;
DEV=<JWT of the gateway device's compact document>;
```

When SN answers TXT queries, it composes these records from documents on BNS such as `zone` and `boot`. `name-client` uses DNS as a normal source only during this Zone's boot, and what it gets must verify with the owner public key. Here DNS is only a transport channel, not a root of trust.

When you use your own domain, the Zone's DID is `did:web:<domain>`, and the Zone document is also published under the owner's BNS name. The domain can be resolved by SN, configured manually, or handed to the node, which writes the records through the DNS provider's API. All three methods need a TXT record `_pkx.<domain>` proving that the domain belongs to this owner, with the value `PKX(<owner public key x>)`; the domain's own resolution records are A/AAAA records when the gateway has a fixed public IP (`net_id` is `wan`), and otherwise a CNAME to `<owner name>.web3.<SN root domain>` on SN. For the steps, see the "Activation" section of the [Enterprise deployment guide](../sdk/enterprise/deploy.md) and [DNS provider setup](../sdk/enterprise/dns-providers/README.md).

`did:web` documents are fetched over HTTPS following the W3C did:web rules: `https://<domain>/.well-known/did.json`. The BuckyOS ZoneGateway serves the Zone document at this address and the other document types at `/.well-known/<doc_type>.json`; for subnames within the Zone (devices, users, Agents), clients can also query `/1.0/identifiers/` on the host of the parent name.

### The role of SN

SN (Super Node) is a helper node on the Internet. At this stage it handles:

- Accounts and invitation codes, as well as the BNS name registration described above and document publishing with the fees paid on the user's behalf.
- Authoritative DNS for the web3 bridge domains and for users' own domains hosted with it.
- DDNS-like address reporting: devices periodically report their online status and addresses, and SN answers with the addresses that are currently reachable.
- DNS challenges for certificate requests: nodes write `_acme-challenge` TXT records through SN.
- Relaying: when the gateway is behind NAT, traffic is forwarded through a relay node assigned by SN (rtcp).
- HTTPS for the default domain: until the gateway has reported its own certificate to SN, SN terminates TLS for the default domain.

SN is not a root of trust. Clients treat SN's resolution interface as a normal source: every document it returns is verified against the owner signature, and all it can do is make requests fail. There are two exceptions:

- For names registered through SN, SN is a delegated controller: the controller policy written at registration allows SN to publish documents of any type under the name to BNS on the user's behalf, including the owner document. BNS is the authoritative source for `did:bns`, and clients adopt the documents on BNS directly. SN's server has additional checks on owner documents and does not allow changes to existing identity fields. These writes are all on-chain transactions and can be inspected publicly; the owner of the name (the EVM address derived from the user's recovery phrase) can change or revoke this authorization on chain.
- For Zones that use SN's default domain, until the gateway reports its own certificate to SN, SN terminates HTTPS for this domain with its own wildcard certificate and can see the request content; see the "SN relay" section of [Kernel: cyfs-gateway](kernel-gateway.md).

A Zone whose gateway has a fixed public IP needs neither the SN relay nor address reporting; if it also uses its own domain with A/AAAA records written directly, everyday access does not go through SN. A `did:web` Zone set up with `buckyos provision activate` does not depend on SN or BNS at all.

> **Planned:** SN is transitional infrastructure. The long-term goal is for BNS, local resolvers and gateways controlled by users themselves to take over its current duties, gradually reducing the Zone's dependence on SN to zero.

## rtcp: connections based on device identity

rtcp is the tunnel protocol implemented by cyfs-gateway; it works like "TLS with device DIDs instead of certificates". The initiator first resolves and verifies the DID Document of the peer device to get the peer's public key; during the handshake both sides sign with their device private keys, exchange ephemeral keys and derive session keys, and each data stream after that is encrypted separately. A successful handshake proves that the peer holds the device's private key, without depending on a CA. Each node's rtcp port is written in `rtcp_port` in the device document; the default is 2980.

rtcp is already used in two places: routing between nodes within a Zone (the scheduler generates routes of the form `rtcp://ood2.<Zone hostname>/`, and nodes behind NAT are relayed through SN); and system service calls between Zones. The latter currently include msg-center, HomeStation, and AICC when it uses the AICC of another Zone as its model provider: they connect over rtcp to the other side's gateway through the local gateway's SOCKS entry point `127.0.0.1:3186`; when the other gateway has not verified this device before, it refuses the connection, and when they cannot connect they fall back to HTTPS and retry rtcp every 5 minutes. HTTP requests that arrive over rtcp are tagged by the gateway with the identity of the peer device, which verify-hub uses when handling cross-Zone login; see [Permissions and privacy](permission-and-privacy.md).

For protocol details, key derivation and the security model, see [rtcp: TLS based on DIDs](rtcp.md).

## Two ways to access a Zone

The same Zone supports two ways of access at the same time, serving compatibility and strong verification respectively:

| | Browsers (maximum compatibility) | BuckyOS nodes and clients (strong verification) |
| --- | --- | --- |
| Finding the entry point | DNS: `alice.web3.buckyos.ai` or your own domain | Resolve and verify the `owner`, `zone` and `device` documents |
| Confirming the peer | A TLS certificate issued by a CA | The rtcp handshake verifies the device private key |
| Transport | HTTPS to the ZoneGateway, or relayed through SN | An rtcp tunnel, falling back to HTTPS when it cannot connect |
| Content verification | Relies on TLS | Object IDs are verified in addition (see [CYFS protocol](cyfs-protocol.md)) |

The browser path works as long as there is DNS and a certificate, so that any device can access the Zone. The strong verification path does not depend on the honesty of DNS and CAs: DNS, SN and HTTPS websites can all provide candidate material, but without the owner's private key and the device's private key, nobody can make the client accept a forged document or connection.

> **Planned (partly implemented):** The strong verification path is currently used between nodes within a Zone and for system service calls between Zones. A general way for external clients (phones, desktop apps, third-party programs) to access a Zone directly by DID without going through any CA, and end-to-end verification of `cyfs://` content links, are still being worked on.

## Implementation

- `src/name-lib/` in the buckyos-base repository: DID types, `DidDocType`, and the definitions of `OwnerDocument`, `ZoneDocument`, `ZoneBootDocument`, `DeviceDocument`, `AgentDocument`, and the DID Object Card and Profile
- `src/name-client/` in the buckyos-base repository: the resolver `resolve_did` / `resolve_did_ex`, source registration, verification and Zone-hosted signatures, `BnsProvider`, `WebProvider`, `DnsProvider`, merging of public profiles, the DID Object client
- `src/buckyos-kit/src/machine_config.rs` in the buckyos-base repository: the defaults of `bns_host` and `web3_bridge` in `machine.json`
- `src/kernel/sys_config_service/src/zone_did_resolver.rs`: the Zone's DID resolver (`/1.0/identifiers/`, `/.well-known/`)
- `src/kernel/node_daemon/src/active_server.rs`: key derivation, name mapping and publishing documents to BNS during activation
- `src/kernel/buckyos-api/src/domain_hosting.rs`, `src/kernel/node_daemon/src/domain/`: the three ways of configuring your own domain, the `_pkx` ownership proof and the resolution records
- `src/kernel/node_daemon/src/zone_boot_resolve.rs`: resolution and local signature verification of the Zone document at boot
- `src/kernel/node_active/`: the activation page (recovery phrase, EVM address, SN registration, domain configuration)
- `src/frame/control_panel/src/user_mgr.rs`: DIDs and keys of the users in the Zone
- `src/frame/control_panel/src/agent_mgr.rs`, `src/frame/control_panel/src/agent_signing.rs`: Agent DIDs, documents and signing on their behalf
- `src/frame/control_panel/src/app_install_resolver.rs`: resolving the `app` document of an app DID
- `src/kernel/buckyos-api/src/app_doc.rs`: `AppDoc`
- `src/kernel/buckyos-api/src/app_schema.rs`: `AgentSpec` and the path of Agent keys in system-config
- `src/kernel/buckyos-api/src/cross_zone_client.rs`, `src/kernel/buckyos-api/src/cross_zone_auth.rs`: calls between Zones over rtcp, falling back to HTTPS, and login assertions
- `src/frame/aicc/src/provider/builtin/zone_aicc.rs`: cross-Zone calls when AICC uses the AICC of another Zone as its provider
- `src/frame/agent-did-object-lib/`: the library for invoking DID Objects and subscribing to their events
- `src/kernel/scheduler/src/zone_route_builder.rs`: rtcp routes between nodes within a Zone
- `src/apps/bns/` in the cyfs-gateway repository: the BNS contract
- `src/components/bns-client/`, `bns-evm/`, `bns-indexer/`, `bns-server/` in the cyfs-gateway repository: the BNS client (including SN's controller policy), EVM transactions, event indexing and the read projection, the kRPC and HTTP resolution services
- `src/components/cyfs-sn/` in the cyfs-gateway repository: SN (accounts, BNS proxy, DNS resolution, device online information, relay assignment)
- `src/components/cyfs-gateway-lib/src/rtcp/` in the cyfs-gateway repository: rtcp
- `cli/modules/provision.ts` in the buckyos-websdk repository: local setup without SN or BNS
- `cli/modules/obj.ts` in the buckyos-websdk repository: the `buckyos obj` command

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Getting to know BNS](<../design/arch/认识BNS.md>)
- [BNS, the decentralized name system](<../design/arch/BNS 去中心的名字系统.md>)
- [Unifying the terms Zone DID and hostname](<../design/arch/zone_did和host_name用语统一.md>)
- [Special handling of resolve DID Document during BuckyOS booting](<../design/arch/BuckyOS Booting阶段 resolve-did-document的特殊处理说明.md>)
