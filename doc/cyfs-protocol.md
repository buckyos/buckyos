<!-- source: doc/zh_CN/cyfs-protocol.md blob: f405f463db092af76de4a707210076b316daf112 -->
# CYFS protocol: the new Content Network

CYFS is the content network protocol of BuckyOS: it specifies how published content is named, how it is read between Zones, and how the bytes read are verified. This article is for engineers and third-party developers who want to understand the CYFS protocol itself. The protocol's main documents are in the cyfs-ndn repository; this article summarizes them and states, item by item, what is already implemented in cyfs-ndn and BuckyOS and what is still planned. For how the content network works as a whole (publishing, curation, consumption, attribution), see [Protocol layer: (Agent) Content Network](protocol-content-network.md).

## Positioning: a thin semantic protocol

CYFS deals only with the semantic layer of content: how a piece of published content is identified by an object ID, how content moves between Zones, and how the data read is verified. A "node" in CYFS means a Zone, not a particular device: a person's phone, computer and home server usually belong to the same Zone as far as CYFS is concerned.

In engineering terms, CYFS is a minimal extension of HTTP: a few extra `cyfs-*` headers in responses, and one extra notation in URLs for addressing inside an object. Anything HTTP, JWT, W3C DID or RFC 8785 can already do, CYFS does not redefine. The following capabilities are deliberately left out of the protocol:

| Capability | Handled by |
| --- | --- |
| Identity | W3C DID; in BuckyOS mainly BNS and `did:web`, see [Protocol layer: the Free Internet](protocol-open-internet.md) |
| Trusted connections between nodes | cyfs-gateway's tunnel framework, such as [rtcp](rtcp.md) |
| Payment and settlement | The protocol only requires a verifiable proof of purchase when protected content is accessed; it does not specify how the proof is obtained |
| Global metadata | Smart contracts. CYFS does not use a DHT |
| Piece-level P2P exchange, Tracker | Not defined separately. A Chunk can be pulled from any source and then verified by its Chunk ID |

Two principles run through the protocol:

- **Pull, never push (No-Push / Pull-first).** Content reaches a Zone because the receiver (or a curator working on its behalf) decides to pull it, not because the publisher pushes it there. Small objects such as messages and comments can be delivered across Zones, but attachments and large content are always pulled by the receiver on demand.
- **Finding sources is separate from verification.** Who may say "this data might be over there" can be very loose; whether the data a source returns can be trusted depends only on whether it passes the object ID check. So mirrors, caches and intermediate nodes can all be untrusted.

## Main documents and implementation status

The protocol documents are in the `doc/CYFS Protocol/` directory of the cyfs-ndn repository:

- [CYFS Protocol](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS%20Protocol.md): the protocol text. It is a draft under revision and describes itself as ahead of the current implementation.
- [CYFS standard objects](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS%20标准对象.md): the rules for computing object IDs and the fields of each standard object.
- [Instances of the existing CYFS standard objects](https://github.com/buckyos/cyfs-ndn/blob/main/doc/CYFS%20Protocol/CYFS协议现有标准对象实例.md): JSON instances of the standard objects.

The implementation is spread over several repositories: in cyfs-ndn, `ndn-lib` (object model, URLs and HTTP headers), `named_store` (local named object storage, i.e. NamedStore), `bucket_store` (buckets and the `/ndn/` read logic) and `ndn-toolkit` (client and directory server); two server types in cyfs-gateway; and the system services in BuckyOS that use them. The `ndn` module of the TypeScript SDK (npm package `buckyos`) implements the same object ID computation.

Status by protocol section:

| Protocol content | Status |
| --- | --- |
| Object IDs, Chunk IDs, canonical JSON, standard objects | Implemented |
| `FileObject` → `ChunkList` → Chunk, standard 32 MiB chunking | Implemented |
| Reading by object ID (O Link), `inner_path`, `resp=raw`, Range, `hint` | Implemented, served externally by BuckyOS's `/ndn/`; `inner_path` follows containment only and does not return field values |
| Semantic paths and `PathObject` signatures (R Link) | Partly implemented: code for both signing and verification exists, but bindings signed by the existing servers fail the default verifier; BuckyOS Zones do not provide it by default |
| Path bindings signed by sub-host DIDs | Planned |
| `SameAs` (a large Chunk served by concatenating a ChunkList) | Implemented (storage side) |
| Partial verification of large containers (`cyfs-inner-proof`) | Planned; only the HTTP header is defined |
| Cross-Zone small-object delivery `dispatch` and delivery results | Implemented, used by HomeStation and msg-center |
| Receiver-side cache (the gateway holds deliveries while the upstream is unavailable) | Partly implemented: cyfs-gateway has an implementation; BuckyOS's default gateway does not enable it |
| Best-effort directories (`?list=loose`) | Planned; `ndn-lib` has only parsing helpers |
| Request context headers (`cyfs-original-user` and others) | Partly implemented: they can be parsed and set; BuckyOS services do not use them yet |
| Purchase receipt verification | Partly implemented: only the fields are checked, signatures are not verified |
| Multi-source download, Tracker, incentives, transparent acceleration | Planned |
| Content distribution documents, inclusion proofs, versions and revocation | Planned; the object type for inclusion proofs is implemented |

The sections below follow this order.

## Objects and object IDs

### The form of an object ID

CYFS identifies content by its hash. The text form of an object ID (ObjId) is:

```text
{obj_type}:{hex(obj_hash)}
```

For example `sha256:d1127e66…` or `cyfile:7d28f1f3…`. The left side is the type; the right side is the byte string computed by that type's rules. The same ID also has a base32 form: the UTF-8 bytes of `obj_type`, `:` and the `obj_hash` bytes are concatenated and encoded with the RFC 4648 alphabet, lowercase, without padding. By protocol convention the base32 form is used only in URLs (especially host names), and the hex form in JSON fields.

### Chunks and Chunk IDs

A Chunk is an immutable run of bytes, and a Chunk ID is one kind of object ID. The current implementation accepts the types `sha256`, `sha512`, `blake2s256` and `keccak256`, and their mix variants `mix256`, `mix512`, `mixblake2s256` and `mixkeccak256`. The mix types put the data length in front of the hash:

```text
obj_hash = varint(u64(data_length)) || hash(data)
```

`varint` is unsigned LEB128. This way the ID alone tells how big the Chunk is, and a download scheduler does not need to open it first. `mix256` is the most widely used in the system.

There is also `qcid`: for files smaller than 12 KiB it is the SHA-256 of the whole file; otherwise it hashes only 4 KiB each from the start, the middle and the end, plus a length prefix. It is used only for quick deduplication and for detecting whether a local file has changed, and cannot serve as proof of integrity.

### Named objects

Structured content is a named object (NamedObject): a JSON object that is canonicalized according to RFC 8785 (JSON Canonicalization Scheme), hashed with SHA-256 and given a type prefix, which yields its object ID. Canonicalization ensures that different languages and implementations compute the same ID for the same object. Note that a missing field and a field set to `null` are two different JSON values and give different IDs, so an optional field without a value must be omitted.

Objects can also be transported as JWTs. The object ID is then computed from the JWT's claims only, independently of the JWT header and signature. Verifying the object ID and verifying the signature are two separate things: the former proves "the content has not been changed", the latter proves "who signed it"; the latter belongs to trust and authorization in the upper layers.

### Standard objects

Types currently enabled in `ndn-lib`:

| Type | Object | Purpose |
| --- | --- | --- |
| `cyfile` | `FileObject` | File: metadata such as name and size; `content` points to a Chunk or a ChunkList |
| `cydir` | `DirObject` | Directory |
| `clist` | `ChunkList` | A list of Chunks concatenated in order into one file |
| `cymap` | `SimpleObjectMap` | A map from keys to objects, used as a building block of containers |
| `cypath` | `PathObject` | A signed statement of which object a semantic path currently points to |
| `cyinc` | `InclusionProof` | A curator's inclusion proof for content |
| `cyact` | `ActionObject` | A subject performed an action on a target, such as download, install, purchase |
| `cyrel` | `RelationObject` | A relation between objects, such as equivalence or membership |
| `cymsg` | `MsgObject` | Message |
| `cyrece` | `ReceiptObj` | Delivery receipt |
| `pkg` | `PackageMeta` | Software package metadata, implemented in `package-lib` |

`cylist` and `cypack` are only reserved type names, with no corresponding structures yet. JSON is extensible: standard objects can carry custom fields, and apps can build objects with their own type names.

### Large files: FileObject, ChunkList and 32 MiB

A large file is not put into a single Chunk but organized as:

```text
FileObject --content--> ChunkList --> Chunk, Chunk, ...
```

So that all implementations cut exactly the same ChunkList from the same file, the protocol specifies standard chunking: one Chunk per 32 MiB in order (the last one may be smaller), each hashed with `mix256`. The object ID of a `ChunkList` also carries a length prefix, but the length is the total size of the whole file:

```text
clist:hex( varint(total_size) || sha256(canonical JSON of the array of Chunk IDs) )
```

With uniform chunking, downloading a file can pull its Chunks in parallel, Chunks already present in other files need not be downloaded again, and each Chunk can be verified on its own. The current implementation requires the members of a ChunkList to be of a mix type (otherwise the total size cannot be computed), and a single Chunk in NamedStore is also no larger than 32 MiB.

## Reading by object ID: O Link and `/ndn/`

### URL forms

When the object ID is known, reading uses a direct object link (O Link):

```text
http://$zone/ndn/<obj_id>
http://$zone/ndn/<base32_obj_id>
http://<base32_obj_id>.$zone/
```

Because the client knows the ID in advance and can verify the received bytes itself, the content cannot be tampered with even when the transport is plain HTTP; plain text only fails to protect against eavesdropping. The third form puts the object into the host name so that the browser treats it as a separate origin; the protocol allows it, but it is off by default.

### Addressing inside an object: `inner_path`

`/@/` in a URL means "go on to take a field inside the current object". `/ndn/<file_id>/@/content` first locates the `FileObject`, then takes its `content` field; if the field's value is an object ID, it goes on to return the object or data it points to. The protocol's full rule: within one `/@/<step>` segment, values are taken level by level as a JSON Path, and `/@/` is used only at object ID boundaries.

For each level traversed, the response carries a sequentially numbered `cyfs-parents-N` header containing that level's parent object as canonical JSON (`json:` plus base64url) or just its ID (`oid:`). The client can verify along this chain level by level, completing the full check "root object → field → final content" in a single request.

### Response headers and `resp=raw`

| Header | Meaning |
| --- | --- |
| `cyfs-obj-id` | Object ID of the returned content |
| `cyfs-parents-N` | The Nth parent object on the `inner_path` chain |
| `cyfs-chunk-size` | When a Chunk is returned, the full size of that Chunk, unaffected by Range |
| `cyfs-path-obj` | Signed binding of a semantic path, see the next section |

With `?resp=raw`, the server returns the located object's JSON as is, without any verification headers and without expanding references further. It suits a client that has already verified the root object and only wants to read child objects in bulk; using `resp=raw` on a semantic path reduces trust to that of a plain HTTP GET.

### Making plain HTTP tools work too

Links on `/ndn/` must be directly readable by curl, ffmpeg and the browser's `<video>`:

- A link to a `FileObject` returns the file bytes directly, the same as `/@/content`; a `ChunkList` returns the concatenated bytes.
- Single-range Range requests are supported (`bytes=a-b`, `bytes=a-`, `bytes=-n`), including across Chunk boundaries, and return 206; multi-range requests return the full content; unsatisfiable ranges return 416.
- The `cyfs-*` headers are only extra information that ordinary tools can ignore.

These tools cannot easily set custom headers, so read authorization goes in the URL parameter `hint`. `hint` is URL-encoded canonical JSON with two fields, both optional:

```json
{ "path": "<root_obj_id>/@/content/@/3", "token": "<access token>" }
```

`path` gives the authorization root and the path from the root to the target; `token` is a token for reading the authorization root. The protocol defines only the syntax; the Zone decides who can read.

### BuckyOS's `/ndn/`

BuckyOS's ZoneGateway forwards `/ndn/*` to nfs-server (the route is in `src/rootfs/etc/boot_gateway.yaml`); both the access decision and the read happen in nfs-server, with the read logic coming from cyfs-ndn's `bucket_store::ndn_read`. It is the single entry point for reading by object ID across Zones, with these rules:

- **Knowing an object ID does not mean you can read it.** An anonymous request is allowed only if the authorization root is in one of two system buckets: `public-objects` (content this Zone has explicitly made public, such as HomeStation's public items) or `public-cache` (content that is already anonymously readable elsewhere and that this Zone has pulled and cached); otherwise `hint` must contain a `bkt_` read-only token that currently covers this root. Everything else returns 404; unauthorized and nonexistent cannot be told apart.
- **Containment only.** Below the authorization root, only `FileObject.content`, the i-th element of a `ChunkList` and the children of a `DirObject` are followed; both `/` and `/@/` count as one step. The protocol requires the same for reads allowed through an authorization root: otherwise, writing a private object's ID into a public object would make the private object readable through the public one. Values of ordinary fields (such as `/@/name`) are not returned and give 404; `resp=raw` takes effect only when the final target is an object, and returns its JSON without `cyfs-*` headers.
- **Read-only, ignores sign-in state.** Only GET and HEAD are accepted; writes go through the in-Zone `/ndm/` upload protocol. Cookies and Bearer headers are not read, so a web page cannot read objects using the visitor's signed-in state.
- **Caching and rate limiting.** Responses allowed publicly carry `Cache-Control: public, max-age=31536000, immutable`, those allowed by token carry `private`; the `ETag` is the object ID. Responses allowed through the public buckets share one egress rate limit, set by `ndn_anonymous_bytes_per_sec` in `services/nfs-server/settings` (default 32 MiB/s, 0 means unlimited); reads allowed by token alone are not rate-limited.

For the background on tokens and authorization, see [Permissions and privacy](permission-and-privacy.md); for NamedStore and buckets, see [Kernel: RDB, DFS and NamedStore](kernel-storage.md).

You can check this behavior against the NodeGateway (`127.0.0.1:3180`) of a local development Zone. Below, `<file_id>` is a public `FileObject` and `<chunk_id>` is its `content`:

```bash
# Headers only (-I): they include cyfs-obj-id, cyfs-chunk-size, cyfs-parents-0; without -I it returns the file bytes
curl -sI "http://127.0.0.1:3180/ndn/<file_id>"
# Verify yourself: the SHA-256 of the body equals the mix256 ID without its length prefix,
# and the SHA-256 of the JSON returned with resp=raw equals the hash part of the cyfile ID
curl -s "http://127.0.0.1:3180/ndn/<file_id>" | sha256sum
curl -s "http://127.0.0.1:3180/ndn/<file_id>?resp=raw" | sha256sum
# Reading the Chunk directly returns 404; reading it with the FileObject as authorization root returns 200
curl -s -o /dev/null -w "%{http_code}\n" "http://127.0.0.1:3180/ndn/<chunk_id>"
curl -s -o /dev/null -w "%{http_code}\n" \
  "http://127.0.0.1:3180/ndn/<chunk_id>?hint=%7B%22path%22%3A%22<file_id>%2F%40%2Fcontent%22%7D"
```

In BuckyOS, `cyfs://<base32_obj_id>.<zone>/<inner>` is one way of writing an object URL; for reading it is converted to `https://<zone>/ndn/<obj_id>/@/<inner>` (`src/kernel/buckyos-api/src/object_url.rs`). To build `/ndn/` links, use `buckyos_api::ndn_read_url` in Rust or `objectUrl.ndnReadUrl` in the SDK. Links with tokens are assembled only at request time and never written into any persistently stored object, since that would change the object's ID.

`/ndn/` is used for: cross-Zone message attachments (msg-center requests a token from the source Zone, then pulls them and verifies them chunk by chunk), the files of HomeStation's public items, admission to `public-cache` (nfs-server pulls from the source Zone without credentials and caches only after verifying), and workflow handing file links directly to ffmpeg for reading. Pullers in the system use cyfs-ndn's `CyfsNdnClient`, which recomputes the ID of every object and hashes every Chunk while downloading it, failing on any mismatch. Nodes also use it to download model weights by directory object ID, with resumable downloads.

> **Planned:** BuckyOS's `/ndn/` currently reads only by path and does not support the `http://<base32_obj_id>.$zone/` form, which puts the object ID in the host name. cyfs-ndn's `NdnDirServer` supports this form (`obj_id_in_host`).

## Semantic paths and PathObject

Not every link is suited to carrying an object ID directly. The content that a semantic link (R Link) such as `http://$zone/blog/readme.md` points to changes. CYFS lets the server return, in one response, both the content and a verifiable path binding:

```text
cyfs-obj-id: <obj_id>
cyfs-path-obj: <PathObject JWT>
```

A `PathObject` states only one thing: which object ID a path (without the host name) currently points to, plus the statement's issue time `iat` and expiry time `exp`. When the client gets it:

1. It finds the Zone's trusted public keys from the host name, selects the public key by the `kid` in the JWT header, and verifies the signature.
2. It checks that `iat` and `exp` are within an acceptable time range and that the binding is not older than the locally cached one, so that an old binding cannot pass for a new one.
3. It verifies the response body with `target`, or goes on to verify `inner_path` along `cyfs-parents-N`.

The protocol's goal: trust in the path comes from the Zone's signature and trust in the content comes from the hash, with no reliance on TLS certificates or CAs.

### What is implemented

cyfs-ndn and cyfs-gateway contain code for signing and verification:

- **Signing:** `NdnDirServer` in `ndn-toolkit` treats a directory as a semantic root, scans for new files, chunks them and stores them in NamedStore, writes a `<name>.cyobj` record next to each, and, when an Ed25519 private key is configured, uses it to sign `PathObject` JWTs (algorithm `EdDSA`). cyfs-gateway's `cyfs-dir` server type adds a processing chain in front of it, so that paths can be resolved to objects directly by rules, without depending on a disk directory.
- **Verification:** The default verifier of `CyfsNdnClient` treats the host name as the Zone's DID, obtains the verified Zone document through `name_client::resolve_did`, takes the public key by `kid`, and requires that key to be allowed for the `zone:publish` scope; it then verifies the signature, the validity period, and that `iat` is not in the future. For how DIDs are resolved and the role BNS plays in it, see [Protocol layer: the Free Internet](protocol-open-internet.md). Fetching a `did:web` document itself goes over HTTPS, so for now CAs are still in the chain of trust.
- **Host name binding:** The implementation adds a `host` field to `PathObject` to prevent a binding signed for one Zone from being used for another Zone. The default verifier requires it to be present and equal to the requested host name. The signing side writes it only when a host name is configured, and none of the existing uses of `cyfs-dir` and `NdnDirServer` set it, so the bindings they sign currently fail the default verifier.

BuckyOS's ZoneGateway does not deploy `cyfs-dir` by default; externally a Zone provides only `/ndn/` by object ID. The `cyfs:///path` often seen in BuckyOS documents is the notation for logical paths in the Zone's DFS, served by nfs-server according to path permissions; it is not a semantic link with a `PathObject` signature.

> **Planned (partly implemented):** The protocol envisions the Zone's root key being used only to authorize sub-host DIDs, with everyday path bindings signed by each sub-host DID's own key, forming a lightweight key hierarchy; the current implementation only resolves the DID Document by host name to get the public key, with no special handling of sub-host DIDs. The protocol requires clients to reject bindings older than the locally cached one; `CyfsNdnClient` currently neither caches bindings nor makes this comparison. The protocol also lists looking up public keys directly through DNS records or a BNS contract; in the implementation, public keys are always obtained through DID resolution. For signature algorithms the protocol also allows `ES256`; the implementation signs only with `EdDSA`.

## SameAs: compatibility with whole-file hashes

Many publishers publish the `sha256` of a whole file directly, operating system images for example. Users want to read it with `http://$zone/ndn/sha256:<hash>`, but NamedStore stores large files split into 32 MiB pieces. `SameAs` is an equivalence relation on the storage side: the content of a large Chunk equals the concatenation of a ChunkList. When this large Chunk is read, the store reads the Chunks of the ChunkList in order and joins them into a continuous byte stream.

`SameAs` does not change the root of trust: the client requested the large Chunk's ID and uses it to verify the whole stream. The equivalence counts as verified only when the hash of the complete content matches; a Range read can only confirm that "this segment is intact".

NamedStore already implements it: `SameAs` is one of the storage states of a Chunk, created by `add_chunk_by_same_as`, expanded automatically on read, with protection against circular nesting. Data larger than 32 MiB must be stored this way.

## Partial verification of large containers (planned)

> **Planned:** The children of a small container can be verified as usual: get the complete parent object first, then see which child object ID the key points to. When a container has more than 4096 elements, the complete JSON does not fit in a response header. For this the protocol designs partial verification of `container_id/@/key`: the server returns a Merkle-tree-like path proof in the `cyfs-inner-proof` header, and the client can confirm that `container[key]` points to a given object without downloading the whole container. The protocol document itself says this section is an experimental design and not final; `ndn-lib` currently defines only reading and writing this header, with no generation or verification of proofs.

## Cross-Zone delivery: dispatch

Pull-only constrains the content itself; it does not forbid delivering semantic events. Small objects such as messages, comments and notifications can be handed to the target Zone with a standard write operation:

```text
PUT https://<target_zone>/<sem_path>
Content-Type: application/cyfs-named-object+json    (the body is canonical JSON)
Content-Type: application/cyfs-named-object+jwt     (the body is a JWT whose claims are the object)
cyfs-obj-id: <obj_id>
```

`PUT` is used because objects are immutable: delivering the same object again should give the same result. The protocol specifies only a few things:

- The body must be a named object; the receiver recomputes the ID using the type prefix in `cyfs-obj-id` and checks it; plain JSON without this header is computed as type `jobj`.
- The body cannot carry Chunk data directly. For attachments and `FileObject`s referenced in the object, the receiver later decides by itself whether to pull them.
- The path cannot include an `inner_path`: there is no such thing as "writing a field" inside an immutable object; to update, deliver a new object.
- When there is no handler at the path, 404 is returned. The protocol suggests including `cyfs-dispatch-error: no-handler`; the existing implementations (HomeStation, msg-center, cyfs-gateway's receiver-side cache) return `cyfs-dispatch-status: rejected`, with the reason `no-handler` in the status body.
- Whether to accept, where to store, and who may deliver are decided by the target Zone; the protocol defines no permission model.

A confirmable response carries a `cyfs-dispatch-status` header and a JSON status body, with three possible results: `accepted` (the target has received it in its own transaction; only this counts as successful delivery), `cached` (held by a receiver-side cache, and may still be lost later), and `rejected` (explicitly refused, with a reason and whether a retry makes sense). The caller must also handle a fourth case: getting no confirmable response. It can then redeliver the same object idempotently, or query the result with `GET <target>?dispatch-status=<obj_id>`. Delivery targets are always written as `https://<zone-host>/<path>`, generated by `normalize_cyfs_dispatch_target` in `ndn-lib`, so that sender, gateway and receiver use the same string.

Use in BuckyOS:

- **HomeStation**'s delivery endpoint is `https://<zone>/home/<user>/inbox`; it accepts objects in JWT form and also supports `?dispatch-status=` queries.
- **msg-center**'s delivery endpoint is `/kapi/msg-center/<did>/inbox`; group messages follow the same delivery result semantics.
- Permissions are decided by BuckyOS itself: a delivery must carry a session token issued by the local Zone's verify-hub, and senders from other Zones first get a token through cross-Zone login. A signature proves only who wrote the content, not who sent the request. See [Permissions and privacy](permission-and-privacy.md).

> **Planned (partly implemented):** The protocol envisions ZoneGateway holding deliveries while the upstream at home (the OOD) is offline, returning `cached`, and forwarding them once the upstream is back. cyfs-gateway already implements such a server (type `named-inbox-cache`, with limits on per-object size, item count and total bytes, forwarding with backoff retries), but BuckyOS's default gateway configuration does not enable it; for now, when the upstream is unavailable, delivery simply fails and the sender retries.

## Two forms of semantic directories

When a semantic path is used as a directory, the protocol allows two levels of trust:

- **Strongly consistent container:** the path is bound to a fixed container object ID, which can be signed, sealed and pulled verifiably from multiple sources, at the cost of updating the container ID on every write. Suited to versioned directories and archives. `DirObject` together with `PathObject` is this form.
- **Best-effort directory:** the path is not bound to a fixed object; each time, the server aggregates the current list of children and returns it, as an array of child object IDs only, at most 4096 at a time, paged with `before`, `after` and `limit`, with `cyfs-list-truncated` stating whether the list was truncated. The list itself cannot be verified, but each child in it can be verified on its own. Suited to frequently written inboxes, comments and notifications.

> **Planned:** For the best-effort directory request form `GET <path>?list=loose` and the response headers `cyfs-list-mode` and `cyfs-list-truncated`, `ndn-lib` has only parsing and building helpers, and no server or client uses them yet. BuckyOS's group messages and HomeStation's lists currently page through their own services' interfaces.

## Request context and content purchase

The protocol defines four request headers for cross-Zone requests, to express "who is accessing, and why":

| Request header | Meaning |
| --- | --- |
| `cyfs-original-user` | DID of the user who initiated the request. Only a claim, not authentication |
| `cyfs-cascades` | The action chain behind the request (an array of `ActionObject`, at most 6), such as "view page → click buy → request attachment" |
| `cyfs-proofs` | Proofs of various kinds in JWT form, most commonly purchase receipts |
| `cyfs-access-code` | A plain access code, usually with its own expiry |

CYFS's stance on protected content is a "gentlemen's agreement": once data is on the public Internet, there is no reliable way to stop it from spreading further. The protocol records verifiable facts such as "who paid" and "who brought about this spread" as the starting point for revenue sharing; honest nodes return data according to the rules, and nodes that break the rules lose curator endorsement and future revenue. A receipt is first of all an economic fact ("Alice bought this content"); it does not inherently mean "only Alice herself can read it"; business that needs strong constraints should implement them inside the Zone with stronger authentication. When verifying a receipt, the gateway checks the signature or the on-chain state, the content range covered, the validity period and whether it has been revoked, and decides by business rules whether the payer must be the requester.

What is implemented: `ndn-lib` can parse and write these four headers, and `CyfsNdnClient` can set them in requests; `ActionObject` defines action types such as download, install, share and purchase. When serving software packages, BuckyOS's repo-service records an `ActionObject` for each download as a download proof, and stores inclusion proofs.

> **Planned (partly implemented):** BuckyOS services do not read these four request headers yet, and NodeGateway also strips any `cyfs-original-user` the client sends. repo-service requires a receipt for content marked as paid, but only checks that the receipt ID, buyer and signature fields are present and that the content name matches the content (when the seller is omitted, the content's owner is used); it does not verify the signature, and it is not connected to a payment contract (the default the protocol envisions is a content purchase contract on USDB) or to an HTTP 402 flow.

## Multi-source download and acceleration (planned)

> **Planned:** Standard chunking lets different Chunks of one file be pulled in parallel from different sources: the original publisher, sharers (`Reference`), curators, and caches on other devices in the Zone. A pull scheduler decides where to pull each Chunk from based on history, latency, failure rate and distance, and switches sources when one is slow. A curator usually also acts as a Tracker: from download proofs it knows "who got this content recently"; incentivized download proofs make the Zones that got the content recently willing to keep providing acceleration. Network equipment such as routers can also transparently redirect pull requests to a closer cache node. The Tracker and transparent acceleration sections of the protocol document are still placeholders.

Currently `CyfsNdnClient` pulls from a single source, verifies chunk by chunk, and can resume directory downloads; none of the above is implemented yet.

## Content distribution and lifecycle

The second half of the protocol extends a single publisher to a whole distribution ecosystem; for how the content network works as a whole, see [Protocol layer: (Agent) Content Network](protocol-content-network.md). Only a small part at the object level is implemented: the inclusion proof object type `cyinc` (`InclusionProof`) and the software package metadata `pkg`; repo-service and the app installation flow store and pass on inclusion proofs.

> **Planned:** A strong name (by default in the ecosystem, a BNS name) serves as the entry point and trust anchor for content, with the chain of trust "name → Zone → semantic path → object → ChunkList → Chunk". For each independently distributed piece of content, a content distribution document signed by the owner lists the available versions, deprecated versions and security advisories; curators review content, sign inclusion proofs and provide mirrors; revoking a version means publishing a new document with a higher version number that marks it as deprecated.

## Implementation

cyfs-ndn repository:

- `src/ndn-lib/src/lib.rs`: object type constants
- `src/ndn-lib/src/object.rs`: object IDs, ID computation for named objects, JWT encoding and decoding
- `src/ndn-lib/src/hash.rs`, `src/ndn-lib/src/chunk/`: hash methods, Chunk IDs, ChunkList, `qcid`
- `src/ndn-lib/src/fileobj.rs`: `FileObject`, `PathObject`
- `src/ndn-lib/src/dirobj.rs`, `src/ndn-lib/src/simple_object_map.rs`: `DirObject`, `SimpleObjectMap`
- `src/ndn-lib/src/base_content.rs`: `InclusionProof`
- `src/ndn-lib/src/action_obj.rs`, `src/ndn-lib/src/relation_obj.rs`, `src/ndn-lib/src/msgobj.rs`: action, relation, message and delivery receipt objects
- `src/ndn-lib/src/cyfs_http.rs`: URL parsing, `cyfs-*` request and response headers, helpers for the directory forms
- `src/ndn-lib/src/ndn_hint.rs`: the `hint` parameter
- `src/ndn-lib/src/cyfs_dispatch.rs`: dispatch target normalization, body validation, delivery results
- `src/package-lib/src/meta.rs`: `PackageMeta`
- `src/named_store/src/`: NamedStore and NDM, including `SameAs` and the 32 MiB limit per Chunk
- `src/bucket_store/src/ndn_read.rs`, `src/bucket_store/src/http.rs`: `/ndn/` parsing, containment traversal, Range and responses
- `src/bucket_store/src/access.rs`: checking `/ndn/` read tokens
- `src/ndn-toolkit/src/cyfs_ndn_dir_server.rs`: `NdnDirServer`, semantic root directory and `PathObject` signing
- `src/ndn-toolkit/src/cyfs_ndn_client.rs`, `src/ndn-toolkit/src/cyfs_ndn_dir_pull.rs`: `CyfsNdnClient`, the path binding verifier, resumable directory downloads

cyfs-gateway repository:

- `src/components/cyfs-gateway-lib/src/server/cyfs_dir_server.rs`: the `cyfs-dir` server type
- `src/components/cyfs-gateway-lib/src/server/named_inbox_cache_server.rs`, `src/components/cyfs-gateway-lib/src/server/dispatch.rs`: the receiver-side cache `named-inbox-cache`
- `src/components/cyfs-gateway-app-lib/src/server_registry.rs`: registration of the two server types

buckyos-base repository:

- `src/name-lib/src/key_scope.rs`: key scopes such as `zone:publish`
- `src/name-client/src/lib.rs`: `resolve_did`, the entry point the path binding verifier uses to get public keys

BuckyOS repository:

- `src/rootfs/etc/boot_gateway.yaml`: routes for `/ndn/*`, `/ndm/*`, `/home/*`
- `src/frame/nfs_server/src/ndn/`: the decision order of `/ndn/`, admission to the public buckets, anonymous rate limiting, `ambient` fetching from the origin
- `src/frame/nfs_server/src/config.rs`, `src/kernel/buckyos-api/src/nfs_server_client.rs`: settings such as `ndn_anonymous_bytes_per_sec`
- `src/kernel/buckyos-api/src/nfs_share.rs`: the two system buckets `public-objects` and `public-cache`
- `src/kernel/buckyos-api/src/object_url.rs`: parsing `cyfs://` object URLs, and `ndn_read_url`
- `src/frame/homestation/src/ingress.rs`, `src/frame/homestation/src/delivery.rs`, `src/frame/homestation/src/http.rs`: HomeStation's delivery endpoint and sending
- `src/frame/homestation/src/publish.rs`: serving the files of public items through `/ndn/`
- `src/frame/msg_center/src/cyfs_dispatch.rs`, `src/frame/msg_center/src/group_http.rs`: msg-center's delivery endpoint and delivery results
- `src/frame/msg_center/src/remote_attachment.rs`: pulling cross-Zone attachments through `/ndn/`
- `src/frame/repo_service/src/service.rs`: download proofs, inclusion proofs, receipt checks for paid content
- `src/frame/control_panel/src/ndn_download.rs`, `src/frame/control_panel/src/model_apps.rs`: pulling software packages and model weights with `CyfsNdnClient`
- `src/kernel/workflow/src/io.rs`: handing `/ndn/` links to external tools for reading

buckyos-websdk repository:

- `src/ndn_types.ts`: object IDs and standard objects in TypeScript
- `src/object_url.ts`, `src/ndn.ts`: `ndnReadUrl` and the `ndn` module

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [Bucket design](<../design/arch/应用对象桶 Bucket 设计.md>): §4.6 covers the `/ndn/` decision rules, the public buckets and tokens
- [key url](<../design/key url.md>): URL conventions for `cyfs://`, `/ndn/`, delivery targets and others
